//! Shared GUI and headless entrypoints for the three no-argument device workflows.

#[cfg(any(test, feature = "emulator-driver"))]
use std::io::Write;

use crate::utils::logger;
use tauri::{AppHandle, Manager, State};

use crate::commands::device_workflow::{self, DeviceOperation};
use crate::commands::operations::DeviceSerial;
use crate::commands::product::PackagedProduct;
use crate::commands::{adb, device_lock};
use crate::device_core::{
    select_device_attempt, DeviceSerial as CoreDeviceSerial, InjectionAdmission, WaitBudget,
    DEVICE_WAIT_ATTEMPTS, DEVICE_WAIT_BUDGET,
};

async fn within_budget<T>(
    budget: WaitBudget,
    future: impl std::future::Future<Output = Result<T, String>>,
) -> Result<T, String> {
    let expired = || {
        format!(
            "{}-second device wait deadline expired",
            DEVICE_WAIT_BUDGET.as_secs()
        )
    };
    let remaining = budget.remaining().ok_or_else(expired)?;
    tokio::time::timeout(remaining, future)
        .await
        .map_err(|_| expired())?
}

pub(crate) async fn selected_device(
    app: &AppHandle,
    requested: Option<String>,
) -> Result<DeviceSerial, String> {
    let requested = app
        .state::<crate::LaunchOptions>()
        .resolve_device(requested.map(CoreDeviceSerial::parse).transpose()?)?;
    let budget = WaitBudget::new();
    logger::log("INFO", "Connecting to the head unit over USB");
    let mut last_reason = "no authorized device became available".to_string();
    for attempt in 0..DEVICE_WAIT_ATTEMPTS {
        let Some(remaining) = budget.remaining() else {
            break;
        };
        logger::log(
            "DEBUG",
            &format!(
                "device selection: attempt {}/{}, starting ADB server",
                attempt + 1,
                DEVICE_WAIT_ATTEMPTS
            ),
        );
        if let Err(error) = adb::start_adb_server_bounded(app.clone(), remaining).await {
            last_reason = error.clone();
            logger::log("DEBUG", &format!("ADB server start failed: {error}"));
            if attempt + 1 < DEVICE_WAIT_ATTEMPTS {
                if let Some(pause) = budget.pause() {
                    tokio::time::sleep(pause).await;
                }
            }
            continue;
        }
        let Some(remaining) = budget.remaining() else {
            break;
        };
        let devices = match adb::get_devices_bounded(app.clone(), remaining).await {
            Ok(devices) => devices,
            Err(error) => {
                last_reason = error.clone();
                logger::log("DEBUG", &format!("device enumeration failed: {error}"));
                if attempt + 1 == DEVICE_WAIT_ATTEMPTS {
                    break;
                }
                if let Some(pause) = budget.pause() {
                    tokio::time::sleep(pause).await;
                }
                continue;
            }
        };
        let snapshot = devices
            .iter()
            .map(|device| (device.serial.as_str(), device.state.as_str()))
            .collect::<Vec<_>>();
        logger::log("DEBUG", &format!("observed ADB devices: {snapshot:?}"));
        match select_device_attempt(
            requested.as_ref(),
            &snapshot,
            attempt + 1 == DEVICE_WAIT_ATTEMPTS,
        ) {
            Ok(Some(selected)) => {
                logger::log(
                    "DEBUG",
                    &format!("Connected to the head unit: {}", selected.as_str()),
                );
                logger::log("INFO", "Connected to the head unit");
                return DeviceSerial::parse(selected.as_str().to_string());
            }
            Ok(None) => {}
            Err(error) => {
                last_reason = error.clone();
                logger::log("DEBUG", &format!("device selection failed: {error}"));
                if attempt + 1 == DEVICE_WAIT_ATTEMPTS
                    || snapshot
                        .iter()
                        .filter(|(_, state)| *state == "device")
                        .count()
                        > 1
                {
                    break;
                }
            }
        }
        if attempt + 1 < DEVICE_WAIT_ATTEMPTS {
            if let Some(pause) = budget.pause() {
                tokio::time::sleep(pause).await;
            } else {
                break;
            }
        }
    }
    Err(last_reason)
}

pub(crate) async fn wait_until_ready(
    app: &AppHandle,
    serial: &DeviceSerial,
    expected_version: Option<&str>,
) -> Result<String, String> {
    let budget = WaitBudget::new();
    let mut last_reason = "installed state was not observed".to_string();
    let mut progress = crate::progress::Progress::default();
    logger::log(
        "INFO",
        "Waiting for the application to start and become ready",
    );
    logger::log(
        "DEBUG",
        &format!(
            "Waiting for Voboost on {} to start and become ready (up to {} seconds)",
            serial.as_str(),
            DEVICE_WAIT_BUDGET.as_secs()
        ),
    );
    for attempt in 0..DEVICE_WAIT_ATTEMPTS {
        let inspection = within_budget(
            budget,
            crate::commands::management::inspect_selected_device(app, serial),
        )
        .await;
        match inspection {
            Ok(crate::commands::management::StartupInspection::Management {
                installed_version,
                health,
                daemon_status,
                diagnostic,
                ..
            }) => {
                if crate::device_core::installed_ready(
                    &installed_version,
                    health,
                    daemon_status,
                    diagnostic.as_deref(),
                    expected_version,
                ) {
                    progress.recovered();
                    logger::log(
                        "INFO",
                        &format!("installed product is ready: {installed_version}"),
                    );
                    return Ok(installed_version);
                }
                last_reason = crate::device_core::readiness_reason(
                    &installed_version,
                    health,
                    daemon_status,
                    diagnostic.as_deref(),
                    expected_version,
                );
            }
            Ok(_) => last_reason = "inspector did not report installed management".to_string(),
            Err(error) => last_reason = error,
        }
        if let Some(message) =
            progress.wait(&format!("Waiting for application readiness: {last_reason}"))
        {
            logger::log("DEBUG", &message);
        }
        if attempt + 1 < DEVICE_WAIT_ATTEMPTS {
            if let Some(pause) = budget.pause() {
                tokio::time::sleep(pause).await;
            } else {
                break;
            }
        }
    }
    logger::log(
        "ERROR",
        &format!("readiness was not confirmed: {last_reason}"),
    );
    Err(format!(
        "device operation completed, but readiness was not confirmed: {last_reason}"
    ))
}

pub(crate) fn acquire_device_lock(
    app: &AppHandle,
    serial: &DeviceSerial,
) -> Result<device_lock::DeviceTransactionLock, String> {
    let app_data = app
        .path()
        .app_data_dir()
        .map_err(|_| "failed to resolve private app-data".to_string())?;
    device_lock::acquire(&app_data, serial.as_str())
}

fn resumes_packaged_install(
    start: &device_workflow::DeviceWorkflowStart,
    transaction: &str,
) -> bool {
    matches!(start, device_workflow::DeviceWorkflowStart::Existing(report)
        if report.operation == DeviceOperation::Install && report.transaction_id == transaction)
}

async fn prepare_clean_install(
    app: &AppHandle,
    serial: &DeviceSerial,
    manifest_identity: &str,
    start: &device_workflow::DeviceWorkflowStart,
) -> Result<(), String> {
    if matches!(start, device_workflow::DeviceWorkflowStart::New) {
        let result = adb::execute_operation(
            app.clone(),
            crate::commands::operations::AdbOperation::InspectPendingInstallStage(
                manifest_identity.into(),
            ),
            Some(serial.clone()),
        )
        .await?;
        if !result.success {
            return Err(device_workflow::command_failure(&result));
        }
        crate::device_core::require_no_pending_install_stage(
            result.stdout.as_bytes(),
            manifest_identity,
        )?;
    }
    let (outcome, qnx_evidence) = device_workflow::uninstall_for_clean_install(app, serial).await?;
    logger::log(
        "INFO",
        "Clean install preflight passed; Android absence verified before staging",
    );
    logger::log(
        "INFO",
        &crate::device_core::clean_install_observation(outcome.boot_id(), qnx_evidence),
    );
    Ok(())
}

async fn completed_install(
    app: &AppHandle,
    serial: &DeviceSerial,
    product: &PackagedProduct,
    start: &device_workflow::DeviceWorkflowStart,
) -> Result<Option<String>, String> {
    let manifest_sha256 = product.manifest_sha256()?;
    let (size, sha256) = product.identity("voboost-app.apk")?;
    completed_install_with(
        start,
        &manifest_sha256,
        (size, &sha256),
        async {
            let installed = adb::execute_operation(
                app.clone(),
                crate::commands::operations::AdbOperation::InspectInstalled,
                Some(serial.clone()),
            )
            .await?;
            if !installed.success {
                return Err(
                    "installed inspection failed before product content verification".into(),
                );
            }
            Ok(installed.stdout.into_bytes())
        },
        device_workflow::verify_completed_install_policy(app, serial, start),
        finish_install_readiness(app, serial, product),
    )
    .await
}

async fn finish_install_readiness(
    app: &AppHandle,
    serial: &DeviceSerial,
    product: &PackagedProduct,
) -> Result<String, String> {
    device_workflow::wait_for_cluster_install(app, serial, product).await?;
    wait_until_ready(app, serial, Some(product.release_identity())).await
}

async fn completed_install_with<I, E, R>(
    start: &device_workflow::DeviceWorkflowStart,
    manifest_sha256: &str,
    apk: (u64, &str),
    inspect: I,
    enforce: E,
    ready: R,
) -> Result<Option<String>, String>
where
    I: std::future::Future<Output = Result<Vec<u8>, String>>,
    E: std::future::Future<Output = Result<(), String>>,
    R: std::future::Future<Output = Result<String, String>>,
{
    let device_workflow::DeviceWorkflowStart::Existing(report) = start else {
        return Ok(None);
    };
    if report.outcome != device_workflow::DeviceOutcome::Complete {
        return Ok(None);
    }
    device_workflow::verify_completed_install(report, &inspect.await?, manifest_sha256, apk)?;
    enforce.await?;
    ready.await?;
    Ok(Some(report.transaction_id.clone()))
}

#[tauri::command]
pub async fn run_device_install(
    app: AppHandle,
    transactions: State<'_, crate::BackendTransactionState>,
    device_serial: String,
    force: bool,
) -> Result<(), String> {
    let _transaction = transactions.begin()?;
    let serial = selected_device(&app, Some(device_serial)).await?;
    let _lock = acquire_device_lock(&app, &serial)?;
    let product = PackagedProduct::open(&app)?;
    if force {
        let transaction = reinstall_transaction_id()?;
        device_workflow::apply_existing_product(&app, &serial, &product, &transaction, true)
            .await?;
        wait_until_ready(&app, &serial, Some(product.release_identity())).await?;
        return Ok(());
    }
    let mut start =
        device_workflow::inspect_device_workflow(&app, &serial, DeviceOperation::Install).await?;
    let transaction_id = crate::commands::product::install_transaction_id(&product)?;
    let expected_transaction = if resumes_packaged_install(&start, &transaction_id) {
        match completed_install(&app, &serial, &product, &start).await {
            Ok(Some(transaction)) => {
                logger::log(
                    "DEBUG",
                    &format!("Verified existing installation: {transaction}"),
                );
                logger::log("INFO", "Existing installation verified");
                return Ok(());
            }
            Ok(None) => (),
            Err(error) => return Err(error),
        }
        None
    } else {
        prepare_clean_install(&app, &serial, &transaction_id, &start).await?;
        start = device_workflow::DeviceWorkflowStart::New;
        device_workflow::stage_product(&app, &serial, &product, &transaction_id).await?;
        Some(transaction_id)
    };
    finish_install(
        &app,
        &serial,
        &product,
        start,
        expected_transaction.as_deref(),
    )
    .await
}

pub(crate) async fn finish_install(
    app: &AppHandle,
    serial: &DeviceSerial,
    product: &PackagedProduct,
    start: device_workflow::DeviceWorkflowStart,
    expected_transaction: Option<&str>,
) -> Result<(), String> {
    let report = device_workflow::run_device_workflow(
        app,
        serial,
        DeviceOperation::Install,
        start,
        expected_transaction,
    )
    .await?;
    let (apk_size, apk_sha256) = product.identity("voboost-app.apk")?;
    device_workflow::verify_installed_product_content(app, serial, product).await?;
    device_workflow::verify_installed_apk(report.device_report()?, apk_size, &apk_sha256)?;
    finish_install_readiness(app, serial, product).await?;
    Ok(())
}

#[tauri::command]
pub async fn run_device_restore(
    app: AppHandle,
    transactions: State<'_, crate::BackendTransactionState>,
    device_serial: String,
) -> Result<(), String> {
    let _transaction = transactions.begin()?;
    let serial = selected_device(&app, Some(device_serial)).await?;
    let _lock = acquire_device_lock(&app, &serial)?;
    let start =
        device_workflow::inspect_device_workflow(&app, &serial, DeviceOperation::Restore).await?;
    device_workflow::run_device_workflow(&app, &serial, DeviceOperation::Restore, start, None)
        .await?;
    wait_until_ready(&app, &serial, None).await?;
    Ok(())
}

#[tauri::command]
pub async fn run_device_uninstall(
    app: AppHandle,
    transactions: State<'_, crate::BackendTransactionState>,
    device_serial: String,
) -> Result<serde_json::Value, String> {
    let _transaction = transactions.begin()?;
    let serial = selected_device(&app, Some(device_serial)).await?;
    let _lock = acquire_device_lock(&app, &serial)?;
    let outcome = device_workflow::uninstall(&app, &serial).await?;
    serde_json::to_value(outcome).map_err(|_| "Cannot encode removal result".into())
}

fn reinstall_transaction_id() -> Result<String, String> {
    let mut nonce = [0u8; 32];
    getrandom::fill(&mut nonce).map_err(|_| "cannot allocate reinstall identity")?;
    Ok(hex::encode(nonce))
}

async fn update_selected(app: &AppHandle, serial: &DeviceSerial) -> Result<String, String> {
    let _lock = acquire_device_lock(app, serial)?;
    let product = PackagedProduct::open(app)?;
    let transaction =
        crate::device_core::offline_update_transaction_id(&product.manifest_sha256()?);
    let transaction =
        device_workflow::apply_existing_product(app, serial, &product, &transaction, false).await?;
    wait_until_ready(app, serial, Some(product.release_identity())).await?;
    Ok(transaction)
}

#[tauri::command]
pub async fn run_device_update(
    app: AppHandle,
    transactions: State<'_, crate::BackendTransactionState>,
    device_serial: String,
) -> Result<(), String> {
    let _transaction = transactions.begin()?;
    let serial = selected_device(&app, Some(device_serial)).await?;
    update_selected(&app, &serial).await.map(|_| ())
}

pub async fn run_update(app: AppHandle, requested: Option<String>) -> ! {
    let result = async {
        let serial = selected_device(&app, requested).await?;
        update_selected(&app, &serial).await
    }
    .await;
    exit_transaction_result("Update", result)
}

pub async fn run_install(
    app: AppHandle,
    requested: Option<String>,
    force: bool,
    #[cfg(any(test, feature = "emulator-driver"))] emulator_install_acceptance: bool,
) -> ! {
    let dry_run = app.state::<crate::LaunchOptions>().dry_run();
    if dry_run {
        let result = (|| {
            PackagedProduct::open(&app)?;
            Ok(())
        })();
        exit_result("Install", true, result);
    }
    let result = async {
        let serial = selected_device(&app, requested).await?;
        logger::log("DEBUG", "acquiring the device transaction lock");
        let _lock = acquire_device_lock(&app, &serial)?;
        #[cfg(any(test, feature = "emulator-driver"))]
        if emulator_install_acceptance {
            crate::commands::emulator_check::admit_install_acceptance(&app, &serial).await?;
        }
        logger::log("DEBUG", "device transaction lock acquired");
        if force {
            let product = PackagedProduct::open(&app)?;
            let transaction = reinstall_transaction_id()?;
            let transaction = device_workflow::apply_existing_product(&app, &serial, &product, &transaction, true).await?;
            wait_until_ready(&app, &serial, Some(product.release_identity())).await?;
            return Ok(transaction);
        }

        logger::log("DEBUG", "inspecting the active device operation");
        let mut start =
            device_workflow::inspect_device_workflow(&app, &serial, DeviceOperation::Install)
                .await?;
        #[cfg(any(test, feature = "emulator-driver"))]
        if emulator_install_acceptance && !matches!(&start, device_workflow::DeviceWorkflowStart::New) {
            return Err("emulator acceptance resume requires the original armed observer identity".into());
        }
        logger::log("INFO", "Verifying the installation package");
        let product = PackagedProduct::open(&app)?;
        let transaction_id = crate::commands::product::install_transaction_id(&product)?;
        let expected_transaction = if resumes_packaged_install(&start, &transaction_id) {
            if let Some(transaction) = completed_install(&app, &serial, &product, &start).await? {
                return Ok(transaction);
            }
            logger::log(
                "INFO",
                "Resuming the installation already running on the head unit",
            );
            None
        } else {
            prepare_clean_install(&app, &serial, &transaction_id, &start).await?;
            start = device_workflow::DeviceWorkflowStart::New;
            logger::log("INFO", "Sending the verified installation files to the head unit");
            #[cfg(any(test, feature = "emulator-driver"))]
            let attempt = if emulator_install_acceptance {
                let mut bytes = [0u8; 32];
                getrandom::fill(&mut bytes).map_err(|_| "cannot allocate install acceptance identity")?;
                Some(hex::encode(bytes))
            } else { None };
            #[cfg(not(any(test, feature = "emulator-driver")))]
            let attempt: Option<String> = None;
            #[cfg(any(test, feature = "emulator-driver"))]
            if let Some(token) = attempt.as_deref() {
                println!("install-acceptance-armed {}", serde_json::json!({"schemaVersion":1,"transactionId":transaction_id,"manifestSha256":product.manifest_sha256()?,"attemptToken":token}));
                std::io::stdout().flush().map_err(|_| "cannot publish install acceptance arm")?;
            }
            device_workflow::stage_product_with_acceptance(&app, &serial, &product, &transaction_id, attempt.as_deref()).await?;
            logger::log("INFO", "All installation files were transferred and verified");
            Some(transaction_id)
        };
        logger::log(
            "INFO",
            "Starting installation on the head unit; progress will continue through restarts",
        );
        let report = device_workflow::run_device_workflow(
            &app,
            &serial,
            DeviceOperation::Install,
            start,
            expected_transaction.as_deref(),
        )
        .await?;
        logger::log(
            "INFO",
            "Device installation finished; verifying the application and installed files",
        );
        let (apk_size, apk_sha256) = product.identity("voboost-app.apk")?;
        device_workflow::verify_installed_product_content(&app, &serial, &product).await?;
        device_workflow::verify_installed_apk(report.device_report()?, apk_size, &apk_sha256)?;
        logger::log(
            "INFO",
            "The application and all installed files were verified",
        );
        finish_install_readiness(&app, &serial, &product).await?;
        Ok(report.device_report()?.transaction_id.clone())
    }
    .await;
    exit_transaction_result("Install", result)
}

pub async fn run_restore(app: AppHandle, requested: Option<String>) -> ! {
    let dry_run = app.state::<crate::LaunchOptions>().dry_run();
    if dry_run {
        exit_result("Restore", true, Ok(()));
    }
    let result = async {
        let serial = selected_device(&app, requested).await?;
        logger::log("DEBUG", "acquiring the device transaction lock");
        let _lock = acquire_device_lock(&app, &serial)?;
        let start =
            device_workflow::inspect_device_workflow(&app, &serial, DeviceOperation::Restore)
                .await?;
        logger::log("INFO", "Restoring Voboost on the head unit");
        let report = device_workflow::run_device_workflow(
            &app,
            &serial,
            DeviceOperation::Restore,
            start,
            None,
        )
        .await?;
        logger::log(
            "INFO",
            "Recovery finished; waiting for the application to become ready",
        );
        wait_until_ready(&app, &serial, None).await?;
        Ok(report.device_report()?.transaction_id.clone())
    }
    .await;
    exit_transaction_result("Restore", result)
}

pub async fn run_uninstall(
    app: AppHandle,
    requested: Option<String>,
    #[cfg(any(test, feature = "emulator-driver"))] recovery_acceptance: bool,
) -> ! {
    let dry_run = app.state::<crate::LaunchOptions>().dry_run();
    if dry_run {
        exit_result("Uninstall", true, Ok(()));
    }
    let result = async {
        let serial = selected_device(&app, requested).await?;
        logger::log("DEBUG", "acquiring the device transaction lock");
        let _lock = acquire_device_lock(&app, &serial)?;
        #[cfg(any(test, feature = "emulator-driver"))]
        if recovery_acceptance {
            crate::commands::emulator_check::admit_install_acceptance(&app, &serial).await?;
        }
        device_workflow::uninstall(&app, &serial).await
    }
    .await;
    exit_uninstall_result(result)
}

fn diagnostic_observation(result: Result<adb::CommandResult, String>) -> serde_json::Value {
    use sha2::{Digest, Sha256};
    match result {
        Ok(output) => serde_json::json!({
            "operation": "inspect-operation", "execution": "adb-shell-sh-c",
            "success": output.success, "exitCode": output.exit_code,
            "stdoutBytes": output.stdout.len(), "stdoutSha256": hex::encode(Sha256::digest(output.stdout.as_bytes())),
            "stderrBytes": output.stderr.len(), "stderrSha256": hex::encode(Sha256::digest(output.stderr.as_bytes())),
            "failure": (!output.success).then(|| device_workflow::observation_failure("inspect-operation", &output)),
        }),
        Err(error) => serde_json::json!({
            "operation": "inspect-operation", "execution": "adb-shell-sh-c", "success": false,
            "class": "transport-failed", "errorBytes": error.len(), "errorSha256": hex::encode(Sha256::digest(error.as_bytes())),
        }),
    }
}

fn diagnostic_receipt(
    serial: &str,
    output: &adb::CommandResult,
    observation: serde_json::Value,
) -> serde_json::Value {
    serde_json::json!({"schemaVersion":1,"deviceSerial":serial,"body":output.stdout,"stderr":output.stderr,"inspectOperation":observation})
}

pub async fn run_diagnostics(app: AppHandle, requested: Option<String>) -> ! {
    let result: Result<(), String> = async {
        let serial = selected_device(&app, requested).await?;
        let inspect = crate::commands::operations::AdbOperation::InspectOperation;
        let observation = diagnostic_observation(
            adb::execute_operation_bounded(
                app.clone(),
                inspect.clone(),
                Some(serial.clone()),
                inspect.deadline(),
            )
            .await,
        );
        logger::log(
            "DEBUG",
            &format!("InspectOperation diagnostic: {observation}"),
        );
        let output = adb::execute_operation(
            app,
            crate::commands::operations::AdbOperation::UninstallFailureDiagnostics,
            Some(serial.clone()),
        )
        .await?;
        if !output.success {
            return Err("fixed device diagnostics failed".into());
        }
        println!(
            "{}",
            diagnostic_receipt(serial.as_str(), &output, observation)
        );
        Ok(())
    }
    .await;
    exit_result("Diagnostics", false, result)
}

pub async fn run_status(app: AppHandle, requested: Option<String>) -> ! {
    let result: Result<(), String> = async {
        let serial = selected_device(&app, requested).await?;
        let status = crate::commands::management::inspect_selected_device(&app, &serial).await?;
        println!(
            "{}",
            serde_json::to_string(&status)
                .map_err(|_| "cannot serialize installed status".to_string())?
        );
        Ok(())
    }
    .await;
    match result {
        Ok(()) => std::process::exit(0),
        Err(error) => {
            logger::error(&format!("Status failed: {error}"));
            std::process::exit(1)
        }
    }
}

pub async fn run_mode(
    app: AppHandle,
    requested: Option<String>,
    mode: crate::device_core::StartupMode,
) -> ! {
    let result: Result<String, String> = async {
        let serial = selected_device(&app, requested).await?;
        let _lock = acquire_device_lock(&app, &serial)?;
        crate::commands::management::set_startup_mode_selected(&app, &serial, mode).await
    }
    .await;
    match result {
        Ok(installed) => {
            logger::log(
                "INFO",
                &format!(
                    "Startup mode {} confirmed by installed {}",
                    mode.as_str(),
                    installed
                ),
            );
            std::process::exit(0)
        }
        Err(error) => {
            logger::error(&format!("Startup mode failed: {error}"));
            std::process::exit(1)
        }
    }
}

/// Hold or release the admission of new injection workers for the running
/// boot. The device owner confirms the resulting admission.
pub async fn run_injection_admission(app: AppHandle, requested: Option<String>, paused: bool) -> ! {
    let result: Result<String, String> = async {
        let serial = selected_device(&app, requested).await?;
        let _lock = acquire_device_lock(&app, &serial)?;
        crate::commands::management::set_injection_admission_selected(&app, &serial, paused).await
    }
    .await;
    match result {
        Ok(installed) => {
            logger::log(
                "INFO",
                &format!(
                    "Injection admission {} confirmed by installed {}",
                    InjectionAdmission::from(paused).as_str(),
                    installed
                ),
            );
            std::process::exit(0)
        }
        Err(error) => {
            logger::error(&format!(
                "Injection {} failed: {error}",
                if paused { "pause" } else { "resume" }
            ));
            std::process::exit(1)
        }
    }
}

pub(crate) fn run_install_dry_run() -> ! {
    let result = PackagedProduct::open_current().map(|_| ());
    exit_result("Install", true, result)
}

#[derive(Debug, Eq, PartialEq)]
enum CliExitSurface {
    Stdout(String),
    Stderr(String),
}

impl CliExitSurface {
    const fn exit_code(&self) -> i32 {
        match self {
            Self::Stdout(_) => 0,
            Self::Stderr(_) => 1,
        }
    }
}

fn cli_exit_surface(label: &str, dry_run: bool, result: Result<(), String>) -> CliExitSurface {
    match result {
        Ok(()) if dry_run => CliExitSurface::Stdout(format!(
            "{label} dry-run completed; no ADB binary was resolved and no device operation was performed.\n"
        )),
        Ok(()) => CliExitSurface::Stdout(format!("{label} completed.\n")),
        Err(error) if dry_run => {
            CliExitSurface::Stderr(format!("{label} dry-run failed: {error}\n"))
        }
        Err(error) => CliExitSurface::Stderr(format!("{label} failed: {error}\n")),
    }
}

fn cli_transaction_exit_surface(label: &str, result: Result<String, String>) -> CliExitSurface {
    match result {
        Ok(transaction_id) => {
            CliExitSurface::Stdout(format!("{label} completed: transaction {transaction_id}\n"))
        }
        Err(error) => CliExitSurface::Stderr(format!("{label} failed: {error}\n")),
    }
}

fn cli_uninstall_exit_surface(
    result: Result<device_workflow::UninstallOutcome, String>,
) -> CliExitSurface {
    match result {
        Ok(outcome) => match serde_json::to_string(&outcome) {
            Ok(json) => CliExitSurface::Stdout(format!("{json}\n")),
            Err(_) => CliExitSurface::Stderr(
                "Uninstall failed: cannot serialize uninstall result\n".to_string(),
            ),
        },
        Err(error) => CliExitSurface::Stderr(format!("Uninstall failed: {error}\n")),
    }
}

fn exit_surface(surface: CliExitSurface) -> ! {
    let exit_code = surface.exit_code();
    match surface {
        CliExitSurface::Stdout(message) => print!("{message}"),
        CliExitSurface::Stderr(message) => logger::error(message.trim_end_matches(['\r', '\n'])),
    }
    std::process::exit(exit_code)
}

fn exit_transaction_result(label: &str, result: Result<String, String>) -> ! {
    exit_surface(cli_transaction_exit_surface(label, result))
}

fn exit_uninstall_result(result: Result<device_workflow::UninstallOutcome, String>) -> ! {
    exit_surface(cli_uninstall_exit_surface(result))
}

pub(crate) fn exit_result(label: &str, dry_run: bool, result: Result<(), String>) -> ! {
    exit_surface(cli_exit_surface(label, dry_run, result))
}

pub fn print_help() {
    let probe = if cfg!(all(target_os = "macos", voboost_native_adb)) {
        "\n      --probe-device --device ID   Read ADB authorization and OEM compatibility without root"
    } else {
        ""
    };
    println!("Voboost Installer\n\nUsage: voboost-installer [-i|--install|--update|-r|--restore|-u|--uninstall|--status|--mode <mode>|--pause-injection|--resume-injection|--logs <directory>|--verify-package] [OPTIONS]\n\n  -i, --install          Install or resume; clean install removes existing Voboost settings\n  --update               Apply the signed package to an installed product and keep its settings\n  -r, --restore          Run the installed device restore workflow\n  -u, --uninstall        Run the installed verifiable uninstall workflow\n  --observe              Read existing product files without preparation\n  --observe-native-can CURSOR Read one bounded actual native CAN RX page\n  --status               Inspect the active operation or installed product{probe}\n  --diagnostics          Read bounded fixed device diagnostics\n  --mode <mode>          Set interface, hidden, or none\n  --pause-injection      Hold new injection work for the running boot\n  --resume-injection     Release the hold on new injection work\n  --logs <directory>     Save one bounded diagnostic archive\n  --licenses DIRECTORY   Windows only: export bundled license texts to a new directory\n  --verify-package       Verify the complete embedded signed product closure\n  --device <id>          Select one exact ADB device for GUI or CLI\n  --force                Reapply the signed package and preserve user settings (with --install)\n  --dry-run              Resolve no ADB binary and perform no device operation\n  --platform <variant>   Override GUI instructions with one exact variant:\n                         win-old, win-new, mac-old, mac-new, linux-old, linux-new\n  -h, --help             Show this help");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_failure_exit_uses_canonical_error() {
        const CHILD: &str = "VOBOOST_TEST_CLI_FAILURE_EXIT";
        if std::env::var_os(CHILD).is_some() {
            exit_surface(cli_transaction_exit_surface(
                "Install",
                Err("observer rejected status".into()),
            ));
        }
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "commands::cli_runner::tests::cli_failure_exit_uses_canonical_error",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(CHILD, "1")
            .env("VOBOOST_LOG", "info")
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        let stderr = String::from_utf8(output.stderr).unwrap();
        let lines: Vec<_> = stderr.lines().collect();
        assert_eq!(lines.len(), 1, "{stderr}");
        let record: serde_json::Value = serde_json::from_str(lines[0]).unwrap();
        assert_eq!(record["schemaVersion"], 1);
        assert_eq!(record["source"]["kind"], "installer");
        assert_eq!(record["level"], "error");
        assert_eq!(
            record["message"],
            "Install failed: observer rejected status"
        );
        assert!(!String::from_utf8(output.stdout)
            .unwrap()
            .contains("Install failed:"));
    }

    #[test]
    fn cli_result_selects_one_mutually_exclusive_output_and_exit_surface() {
        let surfaces = [
            (
                cli_exit_surface("Restore", false, Ok(())),
                CliExitSurface::Stdout("Restore completed.\n".to_string()),
                0,
            ),
            (
                cli_exit_surface(
                    "Restore",
                    false,
                    Err("observer rejected status".to_string()),
                ),
                CliExitSurface::Stderr("Restore failed: observer rejected status\n".to_string()),
                1,
            ),
            (
                cli_exit_surface("Install", true, Ok(())),
                CliExitSurface::Stdout(
                "Install dry-run completed; no ADB binary was resolved and no device operation was performed.\n"
                    .to_string(),
                ),
                0,
            ),
            (
                cli_exit_surface("Install", true, Err("invalid closure".to_string())),
                CliExitSurface::Stderr("Install dry-run failed: invalid closure\n".to_string()),
                1,
            ),
        ];
        for (actual, expected, exit_code) in surfaces {
            assert_eq!(actual, expected);
            assert_eq!(actual.exit_code(), exit_code);
        }
    }

    #[test]
    fn desktop_cli_success_serializes_linux_equivalent_transaction_receipts() {
        let transaction_id = "11".repeat(32);
        assert_eq!(
            cli_transaction_exit_surface("Install", Ok(transaction_id.clone())),
            CliExitSurface::Stdout(format!("Install completed: transaction {transaction_id}\n"))
        );
        assert_eq!(
            cli_transaction_exit_surface("Restore", Ok(transaction_id.clone())),
            CliExitSurface::Stdout(format!("Restore completed: transaction {transaction_id}\n"))
        );

        let checks = [
            "root",
            "app-data",
            "init-file",
            "package",
            "app-op",
            "mounts",
            "processes",
            "init-services",
            "localization-overlays",
            "policy",
        ]
        .into_iter()
        .map(str::to_string)
        .collect();
        let receipt = device_workflow::UninstallReceipt {
            transaction_id: transaction_id.clone(),
            boot_id: "01234567-89ab-cdef-0123-456789abcdef".to_string(),
            checks,
        };
        assert_eq!(
            cli_uninstall_exit_surface(Ok(device_workflow::UninstallOutcome::Receipt(receipt))),
            CliExitSurface::Stdout(format!(
                "{{\"transactionId\":\"{transaction_id}\",\"bootId\":\"01234567-89ab-cdef-0123-456789abcdef\",\"checks\":[\"root\",\"app-data\",\"init-file\",\"package\",\"app-op\",\"mounts\",\"processes\",\"init-services\",\"localization-overlays\",\"policy\"]}}\n"
            ))
        );
        assert_eq!(
            cli_transaction_exit_surface("Install", Err("observer rejected status".into())),
            CliExitSurface::Stderr("Install failed: observer rejected status\n".into())
        );
        assert_eq!(
            cli_uninstall_exit_surface(Err("absence predicate failed".into())),
            CliExitSurface::Stderr("Uninstall failed: absence predicate failed\n".into())
        );
        let already_absent = device_workflow::UninstallAlreadyAbsent::new(
            "01234567-89ab-cdef-0123-456789abcdef".to_string(),
        );
        assert_eq!(
            cli_uninstall_exit_surface(Ok(device_workflow::UninstallOutcome::AlreadyAbsent(
                already_absent
            ))),
            CliExitSurface::Stdout(
                "{\"state\":\"already-absent\",\"bootId\":\"01234567-89ab-cdef-0123-456789abcdef\",\"checks\":[\"root\",\"app-data\",\"init-file\",\"package\",\"app-op\",\"mounts\",\"processes\",\"init-services\",\"localization-overlays\",\"policy\"]}\n".into()
            )
        );
    }
}

#[cfg(test)]
mod diagnostic_observation_tests {
    use super::*;
    #[test]
    fn one_shot_diagnostic_retains_hashes_without_unknown_operation_bytes() {
        let result = adb::CommandResult {
            success: false,
            exit_code: Some(1),
            stdout: "attemptToken=secret".into(),
            stderr: "private argv".into(),
        };
        let value = diagnostic_observation(Ok(result));
        assert_eq!(value["success"], false);
        assert_eq!(value["exitCode"], 1);
        assert_eq!(value["stdoutSha256"].as_str().unwrap().len(), 64);
        assert!(value["failure"]
            .as_str()
            .unwrap()
            .contains("class=unrecognized"));
        let encoded = value.to_string();
        assert!(!encoded.contains("secret"));
        assert!(!encoded.contains("private argv"));
        let value = diagnostic_observation(Err("private transport capability".into()));
        assert_eq!(value["class"], "transport-failed");
        assert_eq!(value["errorSha256"].as_str().unwrap().len(), 64);
        assert!(!value.to_string().contains("private transport"));
    }
}

#[cfg(test)]
mod diagnostic_contract_tests {
    use super::*;

    #[test]
    fn actual_cli_diagnostic_receipts_match_cross_language_fixture() {
        let output = adb::CommandResult {
            success: true,
            exit_code: Some(0),
            stdout: "fixture diagnostic body\n".into(),
            stderr: String::new(),
        };
        let successful = diagnostic_observation(Ok(adb::CommandResult {
            success: true,
            exit_code: Some(0),
            stdout: "fixture operation bytes\n".into(),
            stderr: String::new(),
        }));
        let rejected = diagnostic_observation(Ok(adb::CommandResult {
            success: false,
            exit_code: Some(73),
            stdout: String::new(),
            stderr: "inspect-operation stage=metadata\nmetadata=0:0:644:1:81a4\n".into(),
        }));
        let transport = diagnostic_observation(Err("fixture unavailable transport".into()));
        let receipts: Vec<_> = [successful, rejected, transport]
            .into_iter()
            .map(|observation| diagnostic_receipt("fixture-device", &output, observation))
            .collect();
        let generated = serde_json::to_string_pretty(&receipts).unwrap() + "\n";
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/diagnostics.json");
        if std::env::var("VOBOOST_UPDATE_DIAGNOSTIC_FIXTURES").as_deref() == Ok("1") {
            std::fs::write(&path, &generated).unwrap();
        }
        assert_eq!(std::fs::read_to_string(path).unwrap(), generated, "CLI diagnostics changed: regenerate with VOBOOST_UPDATE_DIAGNOSTIC_FIXTURES=1 and verify the product consumer before committing");
    }
}

#[cfg(test)]
mod completed_install_tests {
    use std::cell::RefCell;

    struct CompletedTransport {
        calls: RefCell<Vec<&'static str>>,
        inspection: Result<Vec<u8>, String>,
        enforcement: Result<(), String>,
        readiness: Result<String, String>,
    }

    impl CompletedTransport {
        async fn inspect(&self) -> Result<Vec<u8>, String> {
            self.calls.borrow_mut().push("inspect-installed");
            self.inspection.clone()
        }

        async fn enforce(&self) -> Result<(), String> {
            self.calls.borrow_mut().push("enforce-selinux");
            self.enforcement.clone()
        }

        async fn ready(&self) -> Result<String, String> {
            self.calls.borrow_mut().push("wait-ready");
            self.readiness.clone()
        }
    }

    #[tokio::test]
    async fn completed_existing_transport_checks_exact_content_before_any_continuation() {
        use crate::commands::device_workflow::{parse_device_report, DeviceWorkflowStart};
        let report = parse_device_report(include_bytes!(
            "../../tests/fixtures/wire/operation-install-complete.json"
        ))
        .unwrap();
        let transaction = report.transaction_id.clone();
        let apk = report.installed_apk.as_ref().unwrap().clone();
        let start = DeviceWorkflowStart::Existing(Box::new(report));
        let current = "8".repeat(64);
        let healthy = include_str!("../../tests/fixtures/wire/installed-healthy.json");
        let missing = healthy.replace(&format!("\"manifestSha256\":\"{current}\","), "");
        for case in [
            "same",
            "different",
            "unknown",
            "wrong-apk",
            "inspection",
            "enforce",
            "ready",
        ] {
            let transport = CompletedTransport {
                calls: RefCell::new(Vec::new()),
                inspection: if case == "inspection" {
                    Err("transport disconnected".into())
                } else {
                    Ok(if case == "unknown" {
                        missing.as_bytes().to_vec()
                    } else {
                        healthy.as_bytes().to_vec()
                    })
                },
                enforcement: if case == "enforce" {
                    Err("SELinux enforcement failed".into())
                } else {
                    Ok(())
                },
                readiness: if case == "ready" {
                    Err("readiness not confirmed".into())
                } else {
                    Ok("1.0.0-beta1".into())
                },
            };
            let requested = if case == "different" {
                "9".repeat(64)
            } else {
                current.clone()
            };
            let stale_apk = matches!(case, "different" | "unknown" | "wrong-apk");
            let expected_hash = if stale_apk {
                "9".repeat(64)
            } else {
                apk.sha256.clone()
            };
            let result = super::completed_install_with(
                &start,
                &requested,
                (apk.size + u64::from(stale_apk), &expected_hash),
                transport.inspect(),
                transport.enforce(),
                transport.ready(),
            )
            .await;
            let expected_calls = match case {
                "same" | "ready" => vec!["inspect-installed", "enforce-selinux", "wait-ready"],
                "enforce" => vec!["inspect-installed", "enforce-selinux"],
                _ => vec!["inspect-installed"],
            };
            assert_eq!(*transport.calls.borrow(), expected_calls, "{case}");
            match case {
                "same" => assert_eq!(result.unwrap(), Some(transaction.clone())),
                "different" => {
                    let error = result.unwrap_err();
                    assert!(error.starts_with("different-product-content:"));
                    assert!(error.starts_with("different-product-content:"));
                    assert!(!error.contains("installed APK differs"));
                }
                "unknown" => {
                    let error = result.unwrap_err();
                    assert!(error.starts_with("installed content identity is unavailable"));
                    assert!(!error.contains("--uninstall"));
                }
                "wrong-apk" => assert_eq!(
                    result.unwrap_err(),
                    "installed APK differs from the verified product APK"
                ),
                "inspection" => assert_eq!(result.unwrap_err(), "transport disconnected"),
                "enforce" => assert_eq!(result.unwrap_err(), "SELinux enforcement failed"),
                "ready" => assert_eq!(result.unwrap_err(), "readiness not confirmed"),
                _ => unreachable!(),
            }
        }
        let transport = CompletedTransport {
            calls: RefCell::new(Vec::new()),
            inspection: Err("must not inspect".into()),
            enforcement: Err("must not enforce".into()),
            readiness: Err("must not wait".into()),
        };
        assert_eq!(
            super::completed_install_with(
                &DeviceWorkflowStart::New,
                &current,
                (apk.size, &apk.sha256),
                transport.inspect(),
                transport.enforce(),
                transport.ready(),
            )
            .await
            .unwrap(),
            None
        );
        assert!(transport.calls.borrow().is_empty());
    }

    #[test]
    fn completed_install_is_checked_before_workflow_or_staging() {
        let source = include_str!("cli_runner.rs");
        let helper = source
            .split("async fn completed_install(")
            .nth(1)
            .unwrap()
            .split("#[tauri::command]")
            .next()
            .unwrap();
        assert!(helper.contains("completed_install_with("));
        assert!(!helper.contains("run_device_workflow"));
        assert!(!helper.contains("stage_product"));
        let gui = source
            .split("pub async fn run_device_install(")
            .nth(1)
            .unwrap()
            .split("pub async fn run_device_restore(")
            .next()
            .unwrap();
        assert!(
            gui.find("completed_install(&app").unwrap() < gui.find("stage_product(&app").unwrap()
        );
        assert!(
            gui.find("completed_install(&app").unwrap() < gui.find("run_device_workflow(").unwrap()
        );
        let cli = source
            .split("pub async fn run_install(")
            .nth(1)
            .unwrap()
            .split("pub async fn run_restore(")
            .next()
            .unwrap();
        assert!(
            cli.find("completed_install(&app").unwrap()
                < cli
                    .find("Resuming the installation already running")
                    .unwrap()
        );
        assert!(
            cli.find("completed_install(&app").unwrap() < cli.find("run_device_workflow(").unwrap()
        );
    }
}
