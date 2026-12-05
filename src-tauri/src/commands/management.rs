use serde::{Deserialize, Serialize};
use tauri::AppHandle;

use crate::commands::adb;
use crate::commands::cli_runner;
use crate::commands::device_workflow::{
    self, operation_name, DeviceOperation, DeviceOutcome, DeviceReport, DeviceWorkflowStart,
};
use crate::commands::operations::{AdbOperation, DeviceSerial};
use crate::commands::product::{install_transaction_id, PackagedProduct};
pub(crate) use crate::device_core::{
    ContentRelation, DaemonStatus, Health, LastOperation, ManagementActions, StartupMode,
    VersionRelation,
};
use crate::device_core::{InstalledState, RecoveryStatus};
use crate::BackendTransactionState;

const INSTALLER_VERSION: &str = env!("VOBOOST_PRODUCT_VERSION");

#[derive(Clone, Debug, Deserialize, Serialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct InstalledProbe {
    schema_version: u8,
    installed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    installed_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    health: Option<Health>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    startup_mode: Option<StartupMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    daemon_status: Option<DaemonStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    active_generation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    manifest_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_operation: Option<LastOperation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    recovery_status: Option<RecoveryStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    startup_control_available: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    logs_available: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    upgrade_compatible: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    diagnostic: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StartupModeReceipt {
    schema_version: u8,
    operation: String,
    requested: StartupMode,
    confirmed: StartupMode,
    installed_version: String,
}

/// The device names the resulting admission of new injection workers.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, Eq, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Admission {
    Open,
    Paused,
}

#[derive(Clone, Debug, Deserialize, Serialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct InjectionAdmissionReceipt {
    schema_version: u8,
    operation: String,
    requested: Admission,
    confirmed: Admission,
    installed_version: String,
}

#[derive(Clone, Debug, Serialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CurrentOperation {
    operation: String,
    transaction_id: String,
    boot_id: String,
    reboot_count: u32,
    status_sequence: u64,
    phase: String,
    outcome: String,
    error_code: Option<String>,
    error_message: Option<String>,
    retry_available: bool,
}

#[derive(Clone, Debug, Serialize, Eq, PartialEq)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "route"
)]
pub(crate) enum StartupInspection {
    Absent {
        device_serial: String,
        installer_version: String,
    },
    #[serde(rename = "cluster-install-pending")]
    ClusterInstallPending {
        device_serial: String,
        installer_version: String,
        diagnostic: Option<String>,
    },
    #[serde(rename = "current-operation")]
    CurrentOperation {
        device_serial: String,
        installer_version: String,
        operation: CurrentOperation,
    },
    Management {
        device_serial: String,
        installer_version: String,
        installed_version: String,
        version_relation: VersionRelation,
        content_relation: ContentRelation,
        health: Health,
        startup_mode: StartupMode,
        daemon_status: DaemonStatus,
        active_generation: Option<String>,
        last_operation: Option<LastOperation>,
        actions: ManagementActions,
        diagnostic: Option<String>,
    },
    Unknown {
        device_serial: String,
        installer_version: String,
        diagnostic: String,
        logs_available: bool,
    },
}

fn valid_text(value: &str, maximum: usize) -> bool {
    !value.is_empty() && value.chars().count() <= maximum && !value.chars().any(char::is_control)
}

fn parse_installed_probe(bytes: &[u8]) -> Result<InstalledProbe, String> {
    if bytes.is_empty() || bytes.len() > 64 * 1024 || bytes.last() != Some(&b'\n') {
        return Err("installed inspection byte envelope is invalid".to_string());
    }
    let probe: InstalledProbe = serde_json::from_slice(bytes)
        .map_err(|_| "installed inspection is not strict schema-1 JSON".to_string())?;
    if probe.schema_version != 1 {
        return Err("installed inspection schema is unsupported".to_string());
    }
    if !probe.installed {
        let exact = InstalledProbe {
            schema_version: 1,
            installed: false,
            installed_version: None,
            health: None,
            startup_mode: None,
            daemon_status: None,
            active_generation: None,
            manifest_sha256: None,
            last_operation: None,
            recovery_status: None,
            startup_control_available: None,
            logs_available: None,
            upgrade_compatible: None,
            diagnostic: None,
        };
        if probe != exact {
            return Err("absent installation inspection contains extra state".to_string());
        }
    } else {
        let health = probe
            .health
            .ok_or_else(|| "installed inspection lacks health".to_string())?;
        let version_valid = match probe.installed_version.as_deref() {
            Some(version) => semver::Version::parse(version)
                .ok()
                .is_some_and(|parsed| parsed.to_string() == version),
            None => health == Health::Unknown,
        };
        if !version_valid
            || probe.startup_mode.is_none()
            || probe.daemon_status.is_none()
            || probe.recovery_status.is_none()
            || probe.startup_control_available.is_none()
            || probe.logs_available.is_none()
            || probe.upgrade_compatible.is_none()
            || probe
                .active_generation
                .as_deref()
                .is_some_and(|value| !valid_text(value, 128))
            || probe.manifest_sha256.as_deref().is_some_and(|value| {
                value.len() != 64
                    || !value
                        .bytes()
                        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            })
            || probe
                .diagnostic
                .as_deref()
                .is_some_and(|value| !valid_text(value, 512))
        {
            return Err("installed inspection fields are invalid".to_string());
        }
    }
    let mut canonical = serde_json::to_vec(&probe)
        .map_err(|_| "installed inspection cannot be canonicalized".to_string())?;
    canonical.push(b'\n');
    if canonical != bytes {
        return Err("installed inspection is not canonical".to_string());
    }
    Ok(probe)
}

fn parse_startup_mode_receipt(
    bytes: &[u8],
    expected: StartupMode,
) -> Result<StartupModeReceipt, String> {
    if bytes.is_empty() || bytes.len() > 4096 || bytes.last() != Some(&b'\n') {
        return Err("startup-mode receipt byte envelope is invalid".to_string());
    }
    let receipt: StartupModeReceipt = serde_json::from_slice(bytes)
        .map_err(|_| "startup-mode receipt is not strict schema-1 JSON".to_string())?;
    let version_valid = semver::Version::parse(&receipt.installed_version)
        .ok()
        .is_some_and(|version| version.to_string() == receipt.installed_version);
    if receipt.schema_version != 1
        || receipt.operation != "startup-mode"
        || receipt.requested != expected
        || receipt.confirmed != expected
        || !version_valid
    {
        return Err("startup-mode receipt fields are invalid".to_string());
    }
    let mut canonical = serde_json::to_vec(&receipt)
        .map_err(|_| "startup-mode receipt cannot be canonicalized".to_string())?;
    canonical.push(b'\n');
    if canonical != bytes {
        return Err("startup-mode receipt is not canonical".to_string());
    }
    Ok(receipt)
}

fn parse_injection_admission_receipt(
    bytes: &[u8],
    paused: bool,
) -> Result<InjectionAdmissionReceipt, String> {
    let expected = if paused {
        Admission::Paused
    } else {
        Admission::Open
    };
    if bytes.is_empty() || bytes.len() > 4096 || bytes.last() != Some(&b'\n') {
        return Err("injection-admission receipt byte envelope is invalid".to_string());
    }
    let receipt: InjectionAdmissionReceipt = serde_json::from_slice(bytes)
        .map_err(|_| "injection-admission receipt is not strict schema-1 JSON".to_string())?;
    let version_valid = semver::Version::parse(&receipt.installed_version)
        .ok()
        .is_some_and(|version| version.to_string() == receipt.installed_version);
    if receipt.schema_version != 1
        || receipt.operation != "injection-admission"
        || receipt.requested != expected
        || receipt.confirmed != expected
        || !version_valid
    {
        return Err("injection-admission receipt fields are invalid".to_string());
    }
    let mut canonical = serde_json::to_vec(&receipt)
        .map_err(|_| "injection-admission receipt cannot be canonicalized".to_string())?;
    canonical.push(b'\n');
    if canonical != bytes {
        return Err("injection-admission receipt is not canonical".to_string());
    }
    Ok(receipt)
}

fn classify_probe(
    serial: &DeviceSerial,
    probe: InstalledProbe,
    expected_manifest_sha256: Option<&str>,
) -> Result<StartupInspection, String> {
    let mut bytes = serde_json::to_vec(&probe)
        .map_err(|_| "installed inspection cannot be canonicalized".to_string())?;
    bytes.push(b'\n');
    Ok(
        match crate::device_core::installed_state(
            &bytes,
            INSTALLER_VERSION,
            expected_manifest_sha256,
        )? {
            InstalledState::Absent { installer_version } => StartupInspection::Absent {
                device_serial: serial.as_str().to_string(),
                installer_version,
            },
            InstalledState::Unknown {
                installer_version,
                diagnostic,
                logs_available,
            } => StartupInspection::Unknown {
                device_serial: serial.as_str().to_string(),
                installer_version,
                diagnostic,
                logs_available,
            },
            InstalledState::Management {
                installer_version,
                installed_version,
                version_relation,
                content_relation,
                health,
                startup_mode,
                daemon_status,
                active_generation,
                last_operation,
                actions,
                diagnostic,
            } => StartupInspection::Management {
                device_serial: serial.as_str().to_string(),
                installer_version,
                installed_version,
                version_relation,
                content_relation,
                health,
                startup_mode,
                daemon_status,
                active_generation,
                last_operation,
                actions,
                diagnostic,
            },
        },
    )
}

fn current_operation(
    serial: &DeviceSerial,
    start: &DeviceWorkflowStart,
) -> Option<StartupInspection> {
    let DeviceWorkflowStart::Existing(report) = start else {
        return None;
    };
    if report.outcome == DeviceOutcome::Complete {
        return None;
    }
    Some(StartupInspection::CurrentOperation {
        device_serial: serial.as_str().to_string(),
        installer_version: INSTALLER_VERSION.to_string(),
        operation: CurrentOperation {
            operation: operation_name(report.operation).to_string(),
            transaction_id: report.transaction_id.clone(),
            boot_id: report.boot_id.clone(),
            reboot_count: report.reboot_count,
            status_sequence: report.status_sequence,
            phase: report.phase.clone(),
            outcome: match report.outcome {
                DeviceOutcome::Running => "running",
                DeviceOutcome::RebootRequired => "reboot-required",
                DeviceOutcome::Failed => "failed",
                DeviceOutcome::Complete => unreachable!(),
            }
            .to_string(),
            error_code: report.error.as_ref().map(|error| error.code.clone()),
            error_message: report.error.as_ref().map(|error| error.message.clone()),
            retry_available: report.outcome == DeviceOutcome::Failed
                && report.operation != DeviceOperation::Update,
        },
    })
}

async fn with_cluster_install_observation(
    route: StartupInspection,
    start: &DeviceWorkflowStart,
    observe: impl AsyncFnOnce(&DeviceReport) -> Result<bool, String>,
) -> Result<StartupInspection, String> {
    if let (
        StartupInspection::Management {
            content_relation: ContentRelation::Same,
            health: Health::Healthy | Health::Degraded,
            device_serial,
            installer_version,
            diagnostic,
            ..
        },
        DeviceWorkflowStart::Existing(report),
    ) = (&route, start)
    {
        if report.operation == DeviceOperation::Install
            && report.outcome == DeviceOutcome::Complete
            && !observe(report).await?
        {
            return Ok(StartupInspection::ClusterInstallPending {
                device_serial: device_serial.clone(),
                installer_version: installer_version.clone(),
                diagnostic: diagnostic.clone(),
            });
        }
    }
    Ok(route)
}

pub(crate) async fn required(
    app: &AppHandle,
    serial: &DeviceSerial,
    operation: AdbOperation,
) -> Result<adb::CommandResult, String> {
    let result = adb::execute_operation(app.clone(), operation, Some(serial.clone())).await?;
    if result.success {
        Ok(result)
    } else {
        let detail = if result.stderr.trim().is_empty() {
            result.stdout.trim()
        } else {
            result.stderr.trim()
        };
        Err(if detail.is_empty() {
            "bounded device inspection failed".to_string()
        } else {
            detail.chars().take(512).collect()
        })
    }
}

#[tauri::command]
pub async fn inspect_installer_startup(
    app: AppHandle,
    device_serial: String,
) -> Result<StartupInspection, String> {
    let serial = cli_runner::selected_device(&app, Some(device_serial)).await?;
    inspect_device(&app, &serial, true).await
}

pub(crate) async fn inspect_selected_device(
    app: &AppHandle,
    serial: &DeviceSerial,
) -> Result<StartupInspection, String> {
    inspect_device(app, serial, false).await
}

async fn inspect_device(
    app: &AppHandle,
    serial: &DeviceSerial,
    observe_cluster: bool,
) -> Result<StartupInspection, String> {
    required(app, serial, AdbOperation::WaitForDevice).await?;
    required(app, serial, AdbOperation::Root).await?;
    required(app, serial, AdbOperation::WaitForDevice).await?;
    let operation = required(app, serial, AdbOperation::InspectOperation).await?;
    let parsed = device_workflow::parse_operation_inspection(operation.stdout.as_bytes())?;
    if let Some(route) = current_operation(serial, &parsed) {
        return Ok(route);
    }
    let installed = required(app, serial, AdbOperation::InspectInstalled).await?;
    let installed = installed.stdout.as_bytes();
    let expected = crate::commands::product::packaged_manifest_sha256().ok();
    let route = classify_probe(
        serial,
        parse_installed_probe(installed)?,
        expected.as_deref(),
    )?;
    if !observe_cluster {
        return Ok(route);
    }
    with_cluster_install_observation(route, &parsed, async |report| {
        let product = tokio::task::spawn_blocking(PackagedProduct::open_current)
            .await
            .map_err(|_| "Could not verify the packaged release")??;
        if report.transaction_id != install_transaction_id(&product)? {
            return Ok(true);
        }
        let (size, identity) = product.identity("voboost-app.apk")?;
        device_workflow::verify_completed_install(
            report,
            installed,
            &product.manifest_sha256()?,
            (size, &identity),
        )?;
        device_workflow::cluster_install_ready(app, serial, &product).await
    })
    .await
}

#[tauri::command]
pub async fn set_startup_mode(
    app: AppHandle,
    transactions: tauri::State<'_, BackendTransactionState>,
    device_serial: String,
    mode: StartupMode,
) -> Result<(), String> {
    let _transaction = transactions.begin()?;
    let serial = cli_runner::selected_device(&app, Some(device_serial)).await?;
    set_startup_mode_selected(&app, &serial, mode)
        .await
        .map(|_| ())
}

pub(crate) async fn set_startup_mode_selected(
    app: &AppHandle,
    serial: &DeviceSerial,
    mode: StartupMode,
) -> Result<String, String> {
    let result = required(app, serial, AdbOperation::RequestStartupMode(mode)).await?;
    let receipt = parse_startup_mode_receipt(result.stdout.as_bytes(), mode)?;
    Ok(receipt.installed_version)
}

/// Pause or resume the admission of new injection workers through the owner
/// daemon. The device owner refuses a request without an installed product.
pub(crate) async fn set_injection_admission_selected(
    app: &AppHandle,
    serial: &DeviceSerial,
    paused: bool,
) -> Result<String, String> {
    let StartupInspection::Management { actions, .. } =
        inspect_selected_device(app, serial).await?
    else {
        return Err("injection admission is unavailable outside installed management".to_string());
    };
    if !actions.injection_admission {
        return Err("installed health does not authorize injection-admission changes".to_string());
    }
    let result = required(app, serial, AdbOperation::RequestInjectionAdmission(paused)).await?;
    let receipt = parse_injection_admission_receipt(result.stdout.as_bytes(), paused)?;
    Ok(receipt.installed_version)
}

/// Pure retry identity fence (I3): `None` only when the live report is the
/// exact failed snapshot the UI confirmed. A replaced transaction or an
/// advanced sequence of the same transaction is refused before admission.
fn retry_identity_mismatch(
    report: &DeviceReport,
    operation: DeviceOperation,
    expected_transaction_id: &str,
    expected_status_sequence: u64,
) -> Option<&'static str> {
    if report.operation != operation {
        return Some("only the same device operation can be retried");
    }
    if report.transaction_id != expected_transaction_id {
        return Some("only the same device transaction can be retried");
    }
    if report.status_sequence != expected_status_sequence {
        return Some("the retried device transaction has changed since confirmation");
    }
    if report.outcome != DeviceOutcome::Failed {
        return Some("only an explicitly failed operation can be retried");
    }
    None
}

#[tauri::command]
pub async fn retry_current_operation(
    app: AppHandle,
    transactions: tauri::State<'_, BackendTransactionState>,
    device_serial: String,
    operation: DeviceOperation,
    expected_transaction_id: String,
    expected_status_sequence: u64,
) -> Result<Option<serde_json::Value>, String> {
    if operation == DeviceOperation::Update {
        return Err("app-owned update has no desktop retry authority".to_string());
    }
    let _transaction = transactions.begin()?;
    let serial = cli_runner::selected_device(&app, Some(device_serial)).await?;
    let _lock = cli_runner::acquire_device_lock(&app, &serial)?;
    if operation == DeviceOperation::Uninstall {
        let outcome = device_workflow::retry_uninstall(
            &app,
            &serial,
            &expected_transaction_id,
            expected_status_sequence,
        )
        .await?;
        return serde_json::to_value(outcome)
            .map(Some)
            .map_err(|_| "Cannot encode removal result".into());
    }
    let product = if operation == DeviceOperation::Install {
        Some(PackagedProduct::open(&app)?)
    } else {
        None
    };
    let start = device_workflow::inspect_retained_operation(&app, &serial).await?;
    let DeviceWorkflowStart::Existing(report) = &start else {
        return Err("there is no existing device operation to retry".to_string());
    };
    if let Some(reason) = retry_identity_mismatch(
        report,
        operation,
        &expected_transaction_id,
        expected_status_sequence,
    ) {
        return Err(reason.to_string());
    }
    if let Some(product) = product {
        let transaction_id = install_transaction_id(&product)?;
        if report.transaction_id != transaction_id {
            return Err("the failed install belongs to a different signed product package".into());
        }
        cli_runner::finish_install(&app, &serial, &product, start, Some(&transaction_id)).await?;
    } else {
        device_workflow::run_device_workflow(
            &app,
            &serial,
            operation,
            start,
            Some(&expected_transaction_id),
        )
        .await?;
        cli_runner::wait_until_ready(&app, &serial, None).await?;
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn serial() -> DeviceSerial {
        DeviceSerial::parse("vehicle-1".to_string()).unwrap()
    }

    /// A canonical failed restore report — the live device state a retry must
    /// match before admission (I3 retry identity). Phase and reboot count are
    /// derived from the sequence so the wire stays canonical per phase.
    fn failed_restore_report(transaction: &str, status_sequence: u64) -> String {
        let phase_number = ((status_sequence - 3) / 3) + 1;
        let phase = format!("restore-{}", restore_phase_word(phase_number));
        let reboot_count = u32::from(phase_number >= 5) + u32::from(phase_number >= 7);
        format!(
            "{{\"schemaVersion\":1,\"operation\":\"restore\",\"transactionId\":\"{transaction}\",\"journal\":\"recovery/{transaction}/restore-journal.json\",\"phase\":\"{phase}\",\"outcome\":\"failed\",\"rebootCount\":{reboot_count},\"bootId\":\"00000000-0000-0000-0000-000000000001\",\"statusSequence\":{status_sequence},\"journalSha256\":\"{}\",\"error\":{{\"code\":\"restore-failed\",\"message\":\"candidate rejected\"}},\"installedApk\":null}}\n",
            "22".repeat(32),
        )
    }

    /// A canonical running restore report at the given phase, used to prove
    /// the retry fence refuses non-failed live state.
    fn running_restore_report(transaction: &str, status_sequence: u64) -> String {
        let phase_number = ((status_sequence - 1) / 3) + 1;
        let reboot_count = u32::from(phase_number >= 5) + u32::from(phase_number >= 7);
        format!(
            "{{\"schemaVersion\":1,\"operation\":\"restore\",\"transactionId\":\"{transaction}\",\"journal\":\"recovery/{transaction}/restore-journal.json\",\"phase\":\"restore-{phase}\",\"outcome\":\"running\",\"rebootCount\":{reboot_count},\"bootId\":\"00000000-0000-0000-0000-000000000001\",\"statusSequence\":{status_sequence},\"journalSha256\":\"{}\",\"error\":null,\"installedApk\":null}}\n",
            "22".repeat(32),
            phase = restore_phase_word(phase_number),
        )
    }

    fn restore_phase_word(phase_number: u64) -> &'static str {
        match phase_number {
            1 => "prepare",
            2 => "firmware-verify",
            3 => "policy-backup",
            4 => "policy-apply",
            5 => "reboot-first",
            6 => "runtime-apply",
            7 => "reboot-second",
            8 => "runtime-verify",
            9 => "inventory-commit",
            10 => "cleanup",
            11 => "complete",
            _ => panic!("phase number out of the restore vocabulary"),
        }
    }

    fn parsed_failed_restore_report(transaction: &str, status_sequence: u64) -> DeviceReport {
        let start = device_workflow::parse_operation_inspection(
            failed_restore_report(transaction, status_sequence).as_bytes(),
        )
        .unwrap();
        match start {
            DeviceWorkflowStart::Existing(report) => *report,
            _ => panic!("failed restore report did not parse as an existing operation"),
        }
    }

    #[test]
    fn retry_admits_only_the_confirmed_failed_identity() {
        let transaction = "11".repeat(32);
        let report = parsed_failed_restore_report(&transaction, 18);

        // Positive control: the exact UI-confirmed transaction and sequence
        // pass the fence (I3 matching retry).
        assert_eq!(
            retry_identity_mismatch(&report, DeviceOperation::Restore, &transaction, 18),
            None
        );
    }

    #[test]
    fn retry_refuses_a_replacing_operation_with_the_same_transaction_and_sequence() {
        let transaction = "11".repeat(32);
        let report = parsed_failed_restore_report(&transaction, 18);
        assert_eq!(
            retry_identity_mismatch(&report, DeviceOperation::Uninstall, &transaction, 18),
            Some("only the same device operation can be retried")
        );
    }

    #[test]
    fn retry_refuses_a_replacing_transaction_or_an_advanced_sequence() {
        let transaction = "11".repeat(32);

        // A foreign transaction T2 replaced the confirmed T1: refused.
        let replacement = parsed_failed_restore_report(&"33".repeat(32), 21);
        assert_eq!(
            retry_identity_mismatch(&replacement, DeviceOperation::Restore, &transaction, 18),
            Some("only the same device transaction can be retried")
        );

        // The same transaction advanced its sequence after confirmation: the
        // retried snapshot is no longer the live one, refused.
        let advanced = parsed_failed_restore_report(&transaction, 21);
        assert_eq!(
            retry_identity_mismatch(&advanced, DeviceOperation::Restore, &transaction, 18),
            Some("the retried device transaction has changed since confirmation")
        );
    }

    #[test]
    fn retry_refuses_a_report_that_is_no_longer_failed() {
        let transaction = "11".repeat(32);
        // A running report at its canonical running sequence must not be
        // retried even with a matching identity payload.
        let start = device_workflow::parse_operation_inspection(
            running_restore_report(&transaction, 16).as_bytes(),
        )
        .unwrap();
        let DeviceWorkflowStart::Existing(report) = start else {
            panic!("running restore report did not parse as an existing operation");
        };
        assert_eq!(report.status_sequence, 16);
        assert_eq!(
            retry_identity_mismatch(&report, DeviceOperation::Restore, &transaction, 16),
            Some("only an explicitly failed operation can be retried")
        );
    }

    fn older_healthy_probe() -> Vec<u8> {
        String::from_utf8(
            include_bytes!("../../tests/fixtures/wire/installed-healthy.json").to_vec(),
        )
        .unwrap()
        .replace("1.0.0-beta1", "0.9.0")
        .replace(
            "\"startupMode\":\"interface\"",
            "\"startupMode\":\"hidden\"",
        )
        .into_bytes()
    }

    #[test]
    fn installed_probe_is_strict_and_derives_the_management_matrix() {
        let bytes = older_healthy_probe();
        let probe = parse_installed_probe(&bytes).unwrap();
        let StartupInspection::Management {
            health,
            startup_mode,
            actions,
            ..
        } = classify_probe(&serial(), probe, Some(&"a".repeat(64))).unwrap()
        else {
            panic!("healthy installation did not route to management");
        };
        assert_eq!(health, Health::Healthy);
        assert_eq!(startup_mode, StartupMode::Hidden);
        assert!(actions.startup_mode);
        assert!(actions.restore);
        assert!(actions.logs);
        assert!(actions.uninstall);
        assert!(actions.upgrade);

        let hostile = [b"{\"extra\":true,".as_slice(), &bytes[1..]].concat();
        assert!(parse_installed_probe(&hostile).is_err());
    }

    #[test]
    fn management_consumes_the_product_wire_golden_bytes() {
        let healthy = include_bytes!("../../tests/fixtures/wire/installed-healthy.json");
        let probe = parse_installed_probe(healthy).unwrap();
        let StartupInspection::Management {
            version_relation,
            health,
            startup_mode,
            actions,
            ..
        } = classify_probe(&serial(), probe, None).unwrap()
        else {
            panic!("healthy product golden did not reach management");
        };
        assert_eq!(version_relation, VersionRelation::Equal);
        assert_eq!(health, Health::Healthy);
        assert_eq!(startup_mode, StartupMode::Interface);
        assert!(!actions.upgrade);

        let unknown = include_bytes!("../../tests/fixtures/wire/installed-unknown-no-version.json");
        assert!(matches!(
            classify_probe(&serial(), parse_installed_probe(unknown).unwrap(), None).unwrap(),
            StartupInspection::Unknown { .. }
        ));

        let receipt = parse_startup_mode_receipt(
            include_bytes!("../../tests/fixtures/wire/startup-mode-hidden.json"),
            StartupMode::Hidden,
        )
        .unwrap();
        assert_eq!(receipt.installed_version, "1.0.0-beta1");
    }

    #[tokio::test]
    async fn cluster_observation_gates_management_after_android_completion() {
        let device = serial();
        let installed = include_bytes!("../../tests/fixtures/wire/installed-healthy.json");
        let installed = parse_installed_probe(installed).unwrap();
        let terminal = device_workflow::parse_operation_inspection(include_bytes!(
            "../../tests/fixtures/wire/operation-install-complete.json"
        ))
        .unwrap();
        let matching = classify_probe(&device, installed.clone(), Some(&"88".repeat(32))).unwrap();
        let pending =
            with_cluster_install_observation(matching.clone(), &terminal, async |_| Ok(false))
                .await
                .unwrap();
        assert_eq!(
            serde_json::to_value(pending).unwrap(),
            serde_json::json!({
                "route": "cluster-install-pending",
                "deviceSerial": "vehicle-1",
                "installerVersion": INSTALLER_VERSION,
                "diagnostic": null
            }),
        );
        assert_eq!(
            with_cluster_install_observation(matching.clone(), &terminal, async |_| { Ok(true) })
                .await
                .unwrap(),
            matching,
        );
        assert_eq!(
            with_cluster_install_observation(matching.clone(), &terminal, async |_| {
                Err("invalid Cluster installation evidence".into())
            })
            .await
            .unwrap_err(),
            "invalid Cluster installation evidence",
        );

        let foreign_release = classify_probe(&device, installed, Some(&"99".repeat(32))).unwrap();
        assert_eq!(
            with_cluster_install_observation(foreign_release.clone(), &terminal, async |_| {
                panic!("a foreign release must not be checked")
            })
            .await
            .unwrap(),
            foreign_release,
        );
        assert_eq!(
            with_cluster_install_observation(
                matching.clone(),
                &DeviceWorkflowStart::New,
                async |_| { panic!("missing operation must not be checked") },
            )
            .await
            .unwrap(),
            matching,
        );
    }

    #[test]
    fn startup_inspection_serializes_the_exact_frontend_camel_case_contract() {
        let route = StartupInspection::Management {
            device_serial: "vehicle-1".into(),
            installer_version: "1.0.0-beta1".into(),
            installed_version: "1.0.0-beta1".into(),
            version_relation: VersionRelation::Equal,
            content_relation: ContentRelation::Same,
            health: Health::Healthy,
            startup_mode: StartupMode::Interface,
            daemon_status: DaemonStatus::Running,
            active_generation: Some("11".repeat(32)),
            last_operation: None,
            actions: ManagementActions {
                startup_mode: true,
                restore: true,
                logs: true,
                uninstall: true,
                upgrade: false,
                injection_admission: true,
            },
            diagnostic: None,
        };
        let value = serde_json::to_value(route).unwrap();
        assert_eq!(value["deviceSerial"], "vehicle-1");
        assert_eq!(value["installerVersion"], "1.0.0-beta1");
        assert_eq!(value["installedVersion"], "1.0.0-beta1");
        assert_eq!(value["startupMode"], "interface");
        assert_eq!(value["daemonStatus"], "running");
        assert_eq!(value["activeGeneration"], "11".repeat(32));
        assert_eq!(value["contentRelation"], "same");
        assert!(value.get("device_serial").is_none());
    }

    #[test]
    fn unknown_health_disables_mutations_and_retains_bounded_diagnostics() {
        let bytes = include_bytes!("../../tests/fixtures/wire/installed-unknown-no-version.json");
        let route = classify_probe(&serial(), parse_installed_probe(bytes).unwrap(), None).unwrap();
        assert!(matches!(
            route,
            StartupInspection::Unknown {
                logs_available: true,
                ..
            }
        ));

        let without_release = b"{\"schemaVersion\":1,\"installed\":true,\"health\":\"unknown\",\"startupMode\":\"none\",\"daemonStatus\":\"unknown\",\"recoveryStatus\":\"unknown\",\"startupControlAvailable\":false,\"logsAvailable\":true,\"upgradeCompatible\":false,\"diagnostic\":\"signed manifest is unavailable\"}\n";
        let route = classify_probe(
            &serial(),
            parse_installed_probe(without_release).unwrap(),
            None,
        )
        .unwrap();
        assert!(matches!(route, StartupInspection::Unknown { .. }));
    }

    #[test]
    fn failed_app_owned_update_has_no_desktop_retry_authority() {
        let transaction = "11".repeat(32);
        let bytes = format!(
            "{{\"schemaVersion\":1,\"operation\":\"update\",\"transactionId\":\"{transaction}\",\"journal\":\"recovery/{transaction}/product-proposal.json\",\"phase\":\"update-product-copying\",\"outcome\":\"failed\",\"rebootCount\":0,\"bootId\":\"00000000-0000-0000-0000-000000000001\",\"statusSequence\":3,\"journalSha256\":\"{}\",\"error\":{{\"code\":\"update-failed\",\"message\":\"candidate rejected\"}},\"installedApk\":null}}\n",
            "22".repeat(32)
        );
        let start = device_workflow::parse_operation_inspection(bytes.as_bytes()).unwrap();
        let StartupInspection::CurrentOperation { operation, .. } =
            current_operation(&serial(), &start).unwrap()
        else {
            panic!("failed update did not route to Current Operation");
        };
        assert_eq!(operation.operation, "update");
        assert!(!operation.retry_available);
    }

    #[test]
    fn current_operation_serializes_canonical_report_correlation() {
        let transaction = "11".repeat(32);
        let boot_id = "00000000-0000-0000-0000-000000000001";
        let bytes = format!(
            "{{\"schemaVersion\":1,\"operation\":\"restore\",\"transactionId\":\"{transaction}\",\"journal\":\"recovery/{transaction}/restore-journal.json\",\"phase\":\"restore-prepare\",\"outcome\":\"running\",\"rebootCount\":0,\"bootId\":\"{boot_id}\",\"statusSequence\":1,\"journalSha256\":\"{}\",\"error\":null,\"installedApk\":null}}\n",
            "22".repeat(32)
        );
        let start = device_workflow::parse_operation_inspection(bytes.as_bytes()).unwrap();
        let route = current_operation(&serial(), &start).unwrap();
        let value = serde_json::to_value(route).unwrap();
        assert_eq!(
            value["operation"],
            serde_json::json!({
                "operation": "restore",
                "transactionId": transaction,
                "bootId": boot_id,
                "rebootCount": 0,
                "statusSequence": 1,
                "phase": "restore-prepare",
                "outcome": "running",
                "errorCode": null,
                "errorMessage": null,
                "retryAvailable": false
            })
        );
    }

    #[test]
    fn degraded_and_unrecoverable_probes_expose_only_recovery_authorized_actions() {
        let healthy = older_healthy_probe();
        let mut degraded = parse_installed_probe(&healthy).unwrap();
        degraded.health = Some(Health::Degraded);
        degraded.recovery_status = Some(RecoveryStatus::Recoverable);
        degraded.startup_control_available = Some(false);
        let StartupInspection::Management { actions, .. } =
            classify_probe(&serial(), degraded, None).unwrap()
        else {
            panic!("degraded installation did not route to management");
        };
        assert!(!actions.startup_mode);
        assert!(actions.restore);
        assert!(actions.logs);
        assert!(actions.uninstall);
        assert!(!actions.upgrade);

        let mut unrecoverable = parse_installed_probe(&healthy).unwrap();
        unrecoverable.health = Some(Health::Unrecoverable);
        unrecoverable.recovery_status = Some(RecoveryStatus::Unrecoverable);
        let StartupInspection::Management { actions, .. } =
            classify_probe(&serial(), unrecoverable, None).unwrap()
        else {
            panic!("unrecoverable installation did not route to management");
        };
        assert!(!actions.restore);
        assert!(!actions.logs);
        assert!(!actions.uninstall);
        assert!(!actions.upgrade);
    }

    #[test]
    fn paused_probe_keeps_management_and_offers_the_admission_action() {
        let healthy = older_healthy_probe();
        let mut paused = parse_installed_probe(&healthy).unwrap();
        paused.health = Some(Health::Paused);
        paused.recovery_status = Some(RecoveryStatus::Managed);
        paused.startup_control_available = Some(true);
        let route = classify_probe(&serial(), paused, None).unwrap();
        let StartupInspection::Management {
            health, actions, ..
        } = &route
        else {
            panic!("paused installation did not route to management");
        };
        assert_eq!(*health, Health::Paused);
        assert_eq!(serde_json::to_value(&route).unwrap()["health"], "paused");
        assert_eq!(
            serde_json::to_value(&route).unwrap()["actions"]["injectionAdmission"],
            true
        );
        // The hold is not a fault: management stays available. Only an update
        // to other content waits for a resume.
        assert!(actions.startup_mode);
        assert!(actions.restore);
        assert!(actions.logs);
        assert!(actions.uninstall);
        assert!(!actions.upgrade);
        assert!(actions.injection_admission);

        // A healthy running product may be paused; a faulty or stopped product
        // needs its own recovery or start first.
        let StartupInspection::Management { actions, .. } =
            classify_probe(&serial(), parse_installed_probe(&healthy).unwrap(), None).unwrap()
        else {
            panic!("healthy installation did not route to management");
        };
        assert!(actions.injection_admission);
        let mut stopped = parse_installed_probe(&healthy).unwrap();
        stopped.daemon_status = Some(DaemonStatus::Stopped);
        let StartupInspection::Management { actions, .. } =
            classify_probe(&serial(), stopped, None).unwrap()
        else {
            panic!("stopped installation did not route to management");
        };
        assert!(!actions.injection_admission);
        for (health, recovery) in [
            (Health::Degraded, RecoveryStatus::Recoverable),
            (Health::Unrecoverable, RecoveryStatus::Unrecoverable),
        ] {
            let mut faulty = parse_installed_probe(&healthy).unwrap();
            faulty.health = Some(health);
            faulty.recovery_status = Some(recovery);
            let StartupInspection::Management { actions, .. } =
                classify_probe(&serial(), faulty, None).unwrap()
            else {
                panic!("faulty installation did not route to management");
            };
            assert!(!actions.injection_admission, "{health:?}");
        }
    }

    #[test]
    fn injection_admission_receipt_must_confirm_the_requested_admission() {
        let paused = b"{\"schemaVersion\":1,\"operation\":\"injection-admission\",\"requested\":\"paused\",\"confirmed\":\"paused\",\"installedVersion\":\"1.0.0-beta1\"}\n";
        let open = b"{\"schemaVersion\":1,\"operation\":\"injection-admission\",\"requested\":\"open\",\"confirmed\":\"open\",\"installedVersion\":\"1.0.0-beta1\"}\n";
        let receipt = parse_injection_admission_receipt(paused, true).unwrap();
        assert_eq!(receipt.installed_version, "1.0.0-beta1");
        parse_injection_admission_receipt(open, false).unwrap();
        // The acknowledgement must name the requested resulting admission.
        assert!(parse_injection_admission_receipt(open, true).is_err());
        assert!(parse_injection_admission_receipt(paused, false).is_err());
        let text = String::from_utf8(paused.to_vec()).unwrap();
        for invalid in [
            // No final LF, pretty printing and a trailing space are not canonical.
            text.trim_end().to_string(),
            serde_json::to_string_pretty(
                &serde_json::from_str::<serde_json::Value>(&text).unwrap(),
            )
            .unwrap()
                + "\n",
            format!("{text} "),
            text.replace("\"paused\"", "\"held\""),
            text.replace("injection-admission", "startup-mode"),
            text.replace("1.0.0-beta1", "01.0.0"),
            text.replace(
                "\"installedVersion\":\"1.0.0-beta1\"",
                "\"installedVersion\":\"1.0.0-beta1\",\"userRevision\":3",
            ),
        ] {
            assert!(
                parse_injection_admission_receipt(invalid.as_bytes(), true).is_err(),
                "{invalid}"
            );
        }
        assert!(parse_injection_admission_receipt(b"", true).is_err());
    }

    #[test]
    fn daemon_operations_use_only_the_reborn_fixed_binary() {
        assert_eq!(
            AdbOperation::RequestDesktopUninstall
                .adb_args()
                .last()
                .unwrap(),
            "/data/voboost/voboost-inject --request-desktop-uninstall || exit $?; setprop ctl.start voboost-inject || { printf '%s\\n' 'Uninstall request retained, but the installed injection service could not be started; retry uninstall.' >&2; exit 75; }"
        );
        assert_eq!(
            AdbOperation::RequestStartupMode(StartupMode::None)
                .adb_args()
                .last()
                .unwrap(),
            "exec /data/voboost/voboost-daemon --request-startup-mode none"
        );
        assert_eq!(
            AdbOperation::DownloadLogs.adb_args(),
            [
                "shell",
                "-T",
                "sh",
                "-c",
                "exec /data/voboost/voboost-daemon --logs"
            ]
        );
    }
}
