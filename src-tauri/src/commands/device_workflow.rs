use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Manager};

use crate::commands::adb;
use crate::commands::install_preparation::{self, Context, Preparation};
use crate::commands::operations::{AdbOperation, DeviceSerial};
use crate::commands::product::PackagedProduct;
use crate::device_core::{product_stage_plan, CleanInstallQnx};
use crate::utils::logger;

#[cfg(all(target_os = "macos", voboost_native_adb))]
#[path = "../cluster_recovery_observer.rs"]
mod recovery_observer;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, Eq, PartialEq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum DeviceOperation {
    Install,
    Update,
    Restore,
    Uninstall,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DeviceProgram {
    Install,
    Restore,
}

impl DeviceProgram {
    pub(crate) const fn executable(self) -> &'static str {
        match self {
            Self::Install => "/data/voboost/voboost-install",
            Self::Restore => "/data/voboost/voboost-restore",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum DeviceOutcome {
    Running,
    RebootRequired,
    Complete,
    Failed,
}

#[derive(Clone, Debug, Deserialize, Serialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct InstalledApk {
    pub(crate) certificate_sha256: String,
    pub(crate) package_name: String,
    pub(crate) path: String,
    pub(crate) sha256: String,
    pub(crate) size: u64,
    pub(crate) version_code: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct DeviceError {
    pub(crate) code: String,
    pub(crate) message: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct DeviceReport {
    schema_version: u32,
    pub(crate) operation: DeviceOperation,
    pub(crate) transaction_id: String,
    pub(crate) journal: String,
    pub(crate) phase: String,
    pub(crate) outcome: DeviceOutcome,
    pub(crate) reboot_count: u32,
    pub(crate) boot_id: String,
    pub(crate) status_sequence: u64,
    pub(crate) journal_sha256: String,
    pub(crate) error: Option<DeviceError>,
    pub(crate) installed_apk: Option<InstalledApk>,
}

#[derive(Clone, Debug, Deserialize, Serialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AbsenceCheck {
    name: String,
    absent: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UninstallAbsenceObservation {
    schema_version: u32,
    boot_id: String,
    checks: Vec<AbsenceCheck>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct UninstallReceipt {
    pub(crate) transaction_id: String,
    pub(crate) boot_id: String,
    pub(crate) checks: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UninstallAlreadyAbsent {
    state: &'static str,
    pub(crate) boot_id: String,
    pub(crate) checks: Vec<String>,
}

impl UninstallAlreadyAbsent {
    pub(crate) fn new(boot_id: String) -> Self {
        Self {
            state: "already-absent",
            boot_id,
            checks: ABSENCE_CHECKS.into_iter().map(str::to_string).collect(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UninstallAndroidClean {
    state: &'static str,
    transaction_id: String,
    boot_id: String,
    checks: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UninstallPartial {
    state: &'static str,
    android: Box<UninstallOutcome>,
    pending_domains: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(untagged)]
pub(crate) enum UninstallOutcome {
    Partial(UninstallPartial),
    AndroidClean(UninstallAndroidClean),
    Receipt(UninstallReceipt),
    AlreadyAbsent(UninstallAlreadyAbsent),
    EmergencyRemoval(UninstallAlreadyAbsent),
}

impl UninstallOutcome {
    pub(crate) fn with_pending_cluster(self, reason: String) -> Self {
        Self::Partial(UninstallPartial {
            state: "partial",
            android: Box::new(self),
            pending_domains: vec![format!("cluster: {reason}")],
        })
    }

    pub(crate) fn boot_id(&self) -> &str {
        match self {
            Self::Partial(outcome) => outcome.android.boot_id(),
            Self::AndroidClean(outcome) => &outcome.boot_id,
            Self::Receipt(outcome) => &outcome.boot_id,
            Self::AlreadyAbsent(outcome) | Self::EmergencyRemoval(outcome) => &outcome.boot_id,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum DeviceWorkflowResult {
    Device(Box<DeviceReport>),
    Uninstall(UninstallOutcome),
}

impl DeviceWorkflowResult {
    pub(crate) fn device_report(&self) -> Result<&DeviceReport, String> {
        match self {
            Self::Device(report) => Ok(report),
            Self::Uninstall(_) => Err("uninstall completed with an external receipt".to_string()),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum AbsenceDecision {
    Complete,
    Failed(String),
}

#[derive(Clone, Debug, Deserialize, Serialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PreTransactionFailureReport {
    schema_version: u32,
    operation: DeviceOperation,
    failure_type: String,
    error: DeviceError,
}

enum DeviceProgramOutput {
    Transaction(Box<DeviceReport>),
    PreTransactionFailure(PreTransactionFailureReport),
}

#[derive(Clone, Debug, Deserialize, Serialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AbsentOperation {
    schema_version: u32,
    state: String,
}

pub(crate) enum DeviceWorkflowStart {
    New,
    Existing(Box<DeviceReport>),
    UninstallAdmitted {
        authority: crate::device_core::UninstallRequestedAuthority,
        boot_policy: Option<crate::policy_recovery::BootPolicy>,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum HostAction {
    ObserveAgain,
    ReconnectThenObserve,
    Complete,
}

pub(crate) fn host_action(report: &DeviceReport) -> Result<HostAction, String> {
    match report.outcome {
        DeviceOutcome::Running => Ok(HostAction::ObserveAgain),
        DeviceOutcome::RebootRequired if report.operation == DeviceOperation::Uninstall => {
            Ok(HostAction::ObserveAgain)
        }
        DeviceOutcome::RebootRequired => Ok(HostAction::ReconnectThenObserve),
        DeviceOutcome::Complete if report.operation == DeviceOperation::Uninstall => {
            Err("device-local uninstall completion is forbidden".to_string())
        }
        DeviceOutcome::Complete
            if report.operation == DeviceOperation::Update
                && report.phase == "update-product-rolled-back" =>
        {
            Err("update operation rolled back".into())
        }
        DeviceOutcome::Complete => Ok(HostAction::Complete),
        DeviceOutcome::Failed => Err(report
            .error
            .as_ref()
            .map(|error| error.code.clone())
            .unwrap_or_else(|| "device-operation-failed".to_string())),
    }
}

fn host_reboot_relay(report: &DeviceReport, device_owns_removal: bool) -> bool {
    !device_owns_removal
        && report.outcome == DeviceOutcome::RebootRequired
        && match report.operation {
            DeviceOperation::Install => report.phase == "install-reboot-first",
            DeviceOperation::Restore => true,
            DeviceOperation::Update | DeviceOperation::Uninstall => false,
        }
}

/// Continuity guard for canonical stdout. This is transient observer state,
/// not a host copy of the device WAL.
#[derive(Debug)]
#[allow(dead_code)]
pub(crate) struct DeviceWorkflowObserver {
    operation: DeviceOperation,
    observer: crate::operation_lifecycle::Observer,
}

#[allow(dead_code)]
impl DeviceWorkflowObserver {
    pub(crate) fn new(operation: DeviceOperation) -> Self {
        Self {
            operation,
            observer: crate::operation_lifecycle::Observer::default(),
        }
    }

    pub(crate) fn observe(&mut self, bytes: &[u8]) -> Result<(DeviceReport, HostAction), String> {
        let report = self.record(bytes)?;
        let action = host_action(&report)?;
        Ok((report, action))
    }

    fn adopt_failed(&mut self, bytes: &[u8]) -> Result<DeviceReport, String> {
        let report = self.record(bytes)?;
        if report.outcome != DeviceOutcome::Failed {
            return Err("retry adoption requires a failed operation".to_string());
        }
        self.observer.permit_failed_retry()?;
        Ok(report)
    }

    fn record(&mut self, bytes: &[u8]) -> Result<DeviceReport, String> {
        let report = parse_device_report(bytes)?;
        if report.operation != self.operation {
            return Err("device report operation changed".to_string());
        }
        self.observer.observe(report_status(&report), bytes)?;
        Ok(report)
    }
}

/// Parses one bounded canonical report printed by a no-argument system program.
/// The host never persists this report; `/data/voboost/operation.json` remains
/// the only operation authority after initial admission.
pub(crate) fn parse_device_report(bytes: &[u8]) -> Result<DeviceReport, String> {
    match parse_device_output(bytes)? {
        DeviceProgramOutput::Transaction(report) => Ok(*report),
        DeviceProgramOutput::PreTransactionFailure(_) => {
            Err("pre-transaction failure is not a transaction report".to_string())
        }
    }
}

fn parse_device_output(bytes: &[u8]) -> Result<DeviceProgramOutput, String> {
    if bytes.is_empty() || bytes.len() > 16 * 1024 || bytes.last() != Some(&b'\n') {
        return Err("device status byte envelope is invalid".to_string());
    }
    if let Ok(status) = serde_json::from_slice::<DeviceReport>(bytes) {
        validate_device_report(bytes, status)
            .map(Box::new)
            .map(DeviceProgramOutput::Transaction)
    } else {
        let failure: PreTransactionFailureReport = serde_json::from_slice(bytes)
            .map_err(|_| "device report is not strict schema-1 JSON".to_string())?;
        if failure.schema_version != 1
            || !matches!(
                failure.operation,
                DeviceOperation::Install | DeviceOperation::Restore
            )
            || failure.failure_type != "pre-transaction"
            || failure.error.code
                != match failure.operation {
                    DeviceOperation::Install => "install-pre-transaction-failed",
                    DeviceOperation::Restore => "restore-pre-transaction-failed",
                    _ => unreachable!(),
                }
            || !valid_error_message(&failure.error.message)
        {
            return Err("pre-transaction failure report fields are invalid".to_string());
        }
        require_canonical(bytes, &failure)?;
        Ok(DeviceProgramOutput::PreTransactionFailure(failure))
    }
}

pub(crate) fn parse_operation_inspection(bytes: &[u8]) -> Result<DeviceWorkflowStart, String> {
    if bytes.is_empty() || bytes.len() > 16 * 1024 || bytes.last() != Some(&b'\n') {
        return Err("operation inspection byte envelope is invalid".to_string());
    }
    if let Ok(absent) = serde_json::from_slice::<AbsentOperation>(bytes) {
        if absent.schema_version != 1 || absent.state != "absent" {
            return Err("absent operation inspection is invalid".to_string());
        }
        require_canonical(bytes, &absent)?;
        return Ok(DeviceWorkflowStart::New);
    }
    parse_device_report(bytes).map(|report| DeviceWorkflowStart::Existing(Box::new(report)))
}

fn report_bytes(report: &DeviceReport) -> Result<Vec<u8>, String> {
    let mut bytes = serde_json::to_vec(report).map_err(|error| error.to_string())?;
    bytes.push(b'\n');
    Ok(bytes)
}

fn validate_device_report(bytes: &[u8], status: DeviceReport) -> Result<DeviceReport, String> {
    if status.schema_version != 1
        || !is_transaction_id(&status.transaction_id)
        || status.journal
            != format!(
                "recovery/{}/{}",
                status.transaction_id,
                crate::operation_lifecycle::journal_basename(operation_name(status.operation))
                    .unwrap()
            )
        || !is_phase(status.operation, &status.phase)
        || crate::operation_lifecycle::status_sequence(
            operation_name(status.operation),
            &status.phase,
            outcome_name(status.outcome),
        ) != Some(status.status_sequence)
        || !is_boot_id(&status.boot_id)
        || status.status_sequence == 0
        || !is_sha256(&status.journal_sha256)
        || status.error.as_ref().is_some_and(|error| {
            !is_error_code(&error.code) || !valid_error_message(&error.message)
        })
    {
        return Err("device report fields are invalid".to_string());
    }
    crate::operation_lifecycle::validate_status(report_status(&status))?;
    match (&status.outcome, &status.error) {
        (DeviceOutcome::Failed, Some(_)) => {}
        (DeviceOutcome::Failed, None) => {
            return Err("failed device report requires an error".to_string())
        }
        (_, Some(_)) => return Err("non-failed device report cannot contain an error".to_string()),
        (_, None) => {}
    }
    if let Some(apk) = &status.installed_apk {
        if status.operation != DeviceOperation::Install
            || status.outcome != DeviceOutcome::Complete
            || apk.package_name != "ru.voboost"
            || apk.version_code == 0
            || !is_sha256(&apk.certificate_sha256)
            || !is_installed_apk_path(&apk.path)
            || apk.size == 0
            || !is_sha256(&apk.sha256)
        {
            return Err("installed APK evidence is invalid".to_string());
        }
    } else if status.operation == DeviceOperation::Install
        && status.outcome == DeviceOutcome::Complete
    {
        return Err("complete install status lacks installed APK evidence".to_string());
    }
    let terminal_complete_phase = match status.operation {
        DeviceOperation::Update => matches!(
            status.phase.as_str(),
            "update-product-complete" | "update-product-rolled-back"
        ),
        _ => status.phase == format!("{}-complete", operation_name(status.operation)),
    };
    if status.outcome == DeviceOutcome::Complete && !terminal_complete_phase {
        return Err("complete device report has a nonterminal phase".to_string());
    }
    require_canonical(bytes, &status)?;
    Ok(status)
}

fn require_canonical<T: Serialize>(bytes: &[u8], value: &T) -> Result<(), String> {
    let canonical = serde_json::to_vec(value)
        .map_err(|_| "device report cannot be serialized canonically".to_string())?;
    if bytes != [canonical.as_slice(), b"\n"].concat() {
        return Err("device report is not canonical".to_string());
    }
    Ok(())
}

fn valid_error_message(message: &str) -> bool {
    !message.is_empty() && message.chars().count() <= 512 && !message.chars().any(char::is_control)
}

const ABSENCE_CHECKS: [&str; 10] = [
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
];

#[cfg(any(test, feature = "emulator-driver"))]
pub(crate) fn parse_normal_uninstall_receipt(bytes: &[u8]) -> Result<UninstallReceipt, String> {
    if bytes.is_empty() || bytes.len() > 4096 {
        return Err("normal uninstall receipt byte envelope is invalid".into());
    }
    let receipt: UninstallReceipt = serde_json::from_slice(bytes)
        .map_err(|_| "selected installer did not publish a normal removal receipt")?;
    if !is_transaction_id(&receipt.transaction_id)
        || !is_boot_id(&receipt.boot_id)
        || receipt.checks.iter().map(String::as_str).ne(ABSENCE_CHECKS)
    {
        return Err("normal uninstall receipt did not prove complete removal".into());
    }
    require_canonical(bytes, &receipt)?;
    Ok(receipt)
}

#[cfg(test)]
#[test]
fn normal_uninstall_receipt_requires_all_checks_and_a_transaction() {
    let transaction = "a".repeat(64);
    let boot = "12345678-1234-1234-1234-123456789abc";
    let body = format!(
        "{{\"transactionId\":\"{transaction}\",\"bootId\":\"{boot}\",\"checks\":{}}}\n",
        serde_json::to_string(&ABSENCE_CHECKS).unwrap(),
    );
    let receipt = parse_normal_uninstall_receipt(body.as_bytes()).unwrap();
    assert_eq!(receipt.transaction_id, transaction);
    assert!(parse_normal_uninstall_receipt(body.trim_end().as_bytes()).is_err());
    assert!(parse_normal_uninstall_receipt(body.replace(",\"policy\"", "").as_bytes()).is_err());
    let emergency = body.replace(
        &format!("\"transactionId\":\"{transaction}\""),
        "\"state\":\"emergency-removed\"",
    );
    assert!(parse_normal_uninstall_receipt(emergency.as_bytes()).is_err());
}

fn parse_uninstall_absence(bytes: &[u8]) -> Result<UninstallAbsenceObservation, String> {
    if bytes.is_empty() || bytes.len() > 4096 || bytes.last() != Some(&b'\n') {
        return Err("uninstall absence observation byte envelope is invalid".to_string());
    }
    let observation: UninstallAbsenceObservation = serde_json::from_slice(bytes)
        .map_err(|_| "uninstall absence observation is not strict schema-1 JSON".to_string())?;
    if observation.schema_version != 1 || !is_boot_id(&observation.boot_id) {
        return Err("uninstall absence observation identity is invalid".to_string());
    }
    let names = observation
        .checks
        .iter()
        .map(|check| check.name.as_str())
        .collect::<Vec<_>>();
    if names != ABSENCE_CHECKS {
        return Err("uninstall absence observation check set is not exact".to_string());
    }
    require_canonical(bytes, &observation)?;
    Ok(observation)
}

fn absence_decision(observation: &UninstallAbsenceObservation) -> AbsenceDecision {
    let failed = observation
        .checks
        .iter()
        .filter(|check| !check.absent)
        .map(|check| check.name.as_str())
        .collect::<Vec<_>>();
    if failed.is_empty() {
        return AbsenceDecision::Complete;
    }
    AbsenceDecision::Failed(format!(
        "external uninstall absence predicate failed: {}",
        failed.join(",")
    ))
}

fn is_boot_id(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_digit() || matches!(byte, b'a'..=b'f')
            }
        })
}

#[allow(dead_code)]
pub(crate) fn verify_installed_apk(
    status: &DeviceReport,
    expected_size: u64,
    expected_sha256: &str,
) -> Result<(), String> {
    let apk = status
        .installed_apk
        .as_ref()
        .ok_or_else(|| "installed APK evidence is absent".to_string())?;
    if apk.size != expected_size || apk.sha256 != expected_sha256 {
        return Err("installed APK differs from the verified product APK".to_string());
    }
    Ok(())
}

pub(crate) fn verify_completed_install(
    report: &DeviceReport,
    installed: &[u8],
    manifest_sha256: &str,
    apk: (u64, &str),
) -> Result<(), String> {
    let mut observer = DeviceWorkflowObserver::new(DeviceOperation::Install);
    observer.observe(&report_bytes(report)?)?;
    verify_installed_content(
        crate::device_core::installed_content_identity(installed)?,
        manifest_sha256,
    )?;
    verify_installed_apk(report, apk.0, apk.1)
}

pub(crate) async fn verify_completed_install_policy(
    app: &AppHandle,
    serial: &DeviceSerial,
    start: &DeviceWorkflowStart,
) -> Result<(), String> {
    let DeviceWorkflowStart::Existing(report) = start else {
        return Err("completed install requires an existing operation".into());
    };
    run_preparation_required(
        app, serial,
        &Preparation::correlated(Context::Completion, None, Some(report)),
        AdbOperation::VerifyEnforcing,
    )
        .await
        .map_err(|error| format!("The installed head unit did not confirm SELinux Enforcing: {error}"))
}

/// Proves that the completed install transaction contains exactly the
/// requested product content. A completed transaction alone only proves the
/// product that transaction installed; admission of the requested kit
/// additionally requires the installed verified content identity to equal
/// the requested kit's manifest bytes. A missing identity is an explicit
/// failure, never an implicit match.
pub(crate) async fn verify_installed_product_content(
    app: &AppHandle,
    serial: &DeviceSerial,
    product: &PackagedProduct,
) -> Result<(), String> {
    let requested_manifest_sha256 = product.manifest_sha256()?;
    let installed = adb::execute_operation(
        app.clone(),
        AdbOperation::InspectInstalled,
        Some(serial.clone()),
    )
    .await?;
    if !installed.success {
        return Err("installed inspection failed before product content verification".to_string());
    }
    verify_installed_content(
        crate::device_core::installed_content_identity(installed.stdout.as_bytes())?,
        &requested_manifest_sha256,
    )
}

fn verify_installed_content(
    current: Option<String>,
    requested_manifest_sha256: &str,
) -> Result<(), String> {
    match current {
        Some(current) if current == requested_manifest_sha256 => Ok(()),
        Some(current) => Err(format!(
            "different-product-content: the completed install transaction contains different \
             product content (current manifest sha256 {current}, requested \
             {requested_manifest_sha256}); the requested kit was not applied"
        )),
        None => Err(format!(
            "installed content identity is unavailable; the requested kit (manifest sha256 \
             {requested_manifest_sha256}) cannot be confirmed as applied"
        )),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OfflineAdmissionReceipt {
    schema_version: u8,
    operation: String,
    admission: String,
}

fn bounded_admission_text(text: &str) -> String {
    text.chars().take(2048).collect()
}

/// A known daemon reply is definitive; a lost transport never authorizes replay.
fn check_offline_admission(
    result: &Result<adb::CommandResult, String>,
    reapply: bool,
) -> Result<(), String> {
    let output = match result {
        Err(error) => {
            logger::log(
                "DEBUG",
                &format!(
                    "Reinstall admission transport outcome uncertain: {:?}",
                    bounded_admission_text(error)
                ),
            );
            logger::log("INFO", "Installation admission could not be confirmed; observing the head unit without sending the request again");
            return Ok(());
        }
        Ok(output) => output,
    };
    logger::log("DEBUG", &format!("Reinstall admission result: success={} exit={:?} stdoutBytes={} stderrBytes={} stdout={:?} stderr={:?}", output.success, output.exit_code, output.stdout.len(), output.stderr.len(), bounded_admission_text(&output.stdout), bounded_admission_text(&output.stderr)));
    if !output.success {
        // These are the daemon's explicit usage/rejection/authority/execution
        // failures. ADB's generic exit 1 and missing exit status remain uncertain.
        if matches!(output.exit_code, Some(2 | 5 | 126 | 127)) {
            return Err(format!(
                "offline product admission command failed (exit {:?}): {}",
                output.exit_code,
                bounded_admission_text(&command_failure(output))
            ));
        }
        logger::log(
            "INFO",
            "Installation admission has an uncertain command result; observing without replay",
        );
        return Ok(());
    }
    if output.stdout.len() > 4096 || !output.stdout.ends_with('\n') {
        return Err("offline product admission receipt is missing or exceeds bounds".into());
    }
    let receipt: OfflineAdmissionReceipt = serde_json::from_str(&output.stdout)
        .map_err(|_| "offline product admission receipt is invalid")?;
    let expected = if reapply {
        "offline-reapply"
    } else {
        "offline-update"
    };
    if receipt.schema_version != 1 || receipt.operation != expected {
        return Err("offline product admission receipt identity differs".into());
    }
    match receipt.admission.as_str() {
        "pending" | "accepted" | "install-apk" | "reboot-required" => Ok(()),
        "metadata-only-unavailable"
        | "transaction-collision"
        | "unsupported-activation-class"
        | "activation-failed"
        | "apk-identity-invalid" => Err(format!(
            "offline product admission rejected: {}",
            receipt.admission
        )),
        _ => Err("offline product admission outcome is unsupported".into()),
    }
}

fn retained_update_transaction(
    report: &DeviceReport,
    bytes: &[u8],
    manifest: &str,
) -> Result<String, String> {
    if report.operation != DeviceOperation::Update
        || report.outcome == DeviceOutcome::Complete
        || !is_transaction_id(&report.transaction_id)
        || report.journal != format!("recovery/{}/product-proposal.json", report.transaction_id)
        || bytes.len() > 65536
    {
        return Err("retained update does not match its operation".into());
    }
    let proposal = crate::product_core::validate_unique_json_value(bytes)?;
    if proposal.get("schemaVersion").and_then(|v| v.as_u64()) != Some(1)
        || proposal.get("operation").and_then(|v| v.as_str()) != Some("product-update-proposal")
        || proposal
            .pointer("/candidate/transactionId")
            .and_then(|v| v.as_str())
            != Some(report.transaction_id.as_str())
        || proposal
            .pointer("/candidate/manifestSha256")
            .and_then(|v| v.as_str())
            != Some(manifest)
    {
        return Err("unfinished update belongs to a different installation package".into());
    }
    Ok(report.transaction_id.clone())
}

/// Applies a verified package to an installed product without wiping user configuration.
pub(crate) async fn apply_existing_product(
    app: &AppHandle,
    serial: &DeviceSerial,
    product: &PackagedProduct,
    transaction: &str,
    reapply: bool,
) -> Result<String, String> {
    use crate::commands::operations::OfflineStage;
    if !is_transaction_id(transaction) {
        return Err("invalid update transaction".into());
    }
    logger::milestone(crate::progress::Milestone::Prepare);
    prepare_connection_bounded(app, serial, None).await?;
    let observed = read_only_operation_bounded(app, serial, AdbOperation::InspectOperation, None)
        .await
        .map_err(ObservationFailure::message)?;
    if let DeviceWorkflowStart::Existing(report) =
        parse_operation_inspection(observed.stdout.as_bytes())?
    {
        if !reapply
            && report.operation == DeviceOperation::Update
            && report.transaction_id == transaction
        {
            run_device_workflow(
                app,
                serial,
                DeviceOperation::Update,
                DeviceWorkflowStart::Existing(report),
                Some(transaction),
            )
            .await?;
            verify_installed_product_content(app, serial, product).await?;
            return Ok(transaction.into());
        }
        if report.operation == DeviceOperation::Update && report.outcome != DeviceOutcome::Complete
        {
            let proposal = read_only_operation_bounded(
                app,
                serial,
                AdbOperation::InspectUpdateProposal(report.transaction_id.clone()),
                None,
            )
            .await
            .map_err(ObservationFailure::message)?;
            let retained = retained_update_transaction(
                &report,
                proposal.stdout.as_bytes(),
                &product.manifest_sha256()?,
            )?;
            logger::log(
                "INFO",
                "Continuing the unfinished update for this installation package",
            );
            run_device_workflow(
                app,
                serial,
                DeviceOperation::Update,
                DeviceWorkflowStart::Existing(report),
                Some(&retained),
            )
            .await?;
            verify_installed_product_content(app, serial, product).await?;
            return Ok(retained);
        }
        if report.outcome != DeviceOutcome::Complete {
            return Err("another active or failed operation prevents updating the product".into());
        }
    }
    let installed = read_only_operation_bounded(app, serial, AdbOperation::InspectInstalled, None)
        .await
        .map_err(ObservationFailure::message)?;
    if reapply {
        crate::device_core::validate_reinstall_admission(
            installed.stdout.as_bytes(),
            product.release_identity(),
        )?;
    }
    let expected_manifest =
        crate::device_core::installed_content_identity(installed.stdout.as_bytes())?
            .ok_or("installed content identity is unavailable")?;
    let requested_manifest = product.manifest_sha256()?;
    if !reapply && expected_manifest == requested_manifest {
        verify_installed_product_content(app, serial, product).await?;
        return Ok(transaction.into());
    }
    if !reapply {
        crate::device_core::validate_update_admission(
            installed.stdout.as_bytes(),
            product.release_identity(),
        )?;
    }
    let installed_manifest = adb::execute_binary_operation(
        app.clone(),
        AdbOperation::ReadUpdateManifest,
        serial.clone(),
        crate::device_core::UPDATE_MANIFEST_LIMIT,
    )
    .await
    .map_err(|error| format!("Could not read the installed update manifest: {error}"))?;
    if !installed_manifest.success {
        return Err("Could not read the signed installed manifest. Reconnect the head unit or check device status.".into());
    }
    crate::device_core::verify_offline_update_plan(
        &installed_manifest.stdout,
        &expected_manifest,
        product.verified().manifest_bytes(),
        product.verified().public_key(),
        reapply,
    )?;
    let expected_transaction = transaction.to_string();
    let preparation = Preparation::staging(transaction, &requested_manifest);
    prepare_write_access(app, serial, &preparation).await?;
    let result = async {
        run_required(
            app,
            serial,
            AdbOperation::OfflineStage(OfflineStage::Prepare {
                transaction: transaction.into(),
            }),
        )
        .await?;
        logger::milestone(crate::progress::Milestone::Transfer);
        let mut names = product.names()?;
        names.sort();
        for file in names {
            let (size, sha256) = product.identity(&file)?;
            logger::log(
                "DEBUG",
                &format!("Reinstall staging {file}: {size} bytes, sha256 {sha256}"),
            );
            run_required(
                app,
                serial,
                AdbOperation::OfflineStage(OfflineStage::PrepareFile {
                    transaction: transaction.into(),
                    file: file.clone(),
                }),
            )
            .await?;
            let result = adb::execute_stream_operation(
                app.clone(),
                AdbOperation::OfflineStage(OfflineStage::StreamFile {
                    transaction: transaction.into(),
                    file: file.clone(),
                }),
                serial.clone(),
                product.open_reader(&file)?,
                size,
                &sha256,
            )
            .await?;
            if !result.success {
                return Err(command_failure(&result));
            }
            run_required(
                app,
                serial,
                AdbOperation::OfflineStage(OfflineStage::CommitFile {
                    transaction: transaction.into(),
                    file,
                    size,
                    sha256,
                }),
            )
            .await?;
        }
        logger::milestone(crate::progress::Milestone::Apply);
        logger::log(
            "INFO",
            "Applying the verified installation package; user settings are preserved",
        );
        // Admission may disconnect after the device has durably accepted it. Never replay it.
        let operation = if reapply {
            AdbOperation::ReapplyOfflineProduct {
                expected_manifest,
                transaction: transaction.into(),
            }
        } else {
            AdbOperation::ApplyOfflineProduct {
                expected_manifest,
                transaction: transaction.into(),
            }
        };
        let admission = adb::execute_operation(app.clone(), operation, Some(serial.clone())).await;
        // The first phase prepares the policy and native files before reboot.
        // Keep its admitted write access until the device handoff; the new boot
        // starts Enforcing. The outer cleanup restores Enforcing on every error.
        check_offline_admission(&admission, reapply)?;
        let budget = crate::device_core::WaitBudget::operation();
        loop {
            match read_only_operation_bounded(app, serial, AdbOperation::InspectOperation, None)
                .await
            {
                Err(ObservationFailure::Integrity(error)) => return Err(error),
                Err(error) => logger::log(
                    "DEBUG",
                    &format!("Reinstall admission observation: {}", error.message()),
                ),
                Ok(result) => match parse_operation_inspection(result.stdout.as_bytes())? {
                    DeviceWorkflowStart::Existing(report) => {
                        if report.transaction_id == expected_transaction {
                            if report.operation != DeviceOperation::Update {
                                return Err("reinstall operation changed".into());
                            }
                            run_device_workflow(
                                app,
                                serial,
                                DeviceOperation::Update,
                                DeviceWorkflowStart::Existing(report),
                                Some(&expected_transaction),
                            )
                            .await?;
                            logger::milestone(crate::progress::Milestone::Verify);
                            verify_installed_product_content(app, serial, product).await?;
                            return Ok(expected_transaction);
                        }
                        if report.outcome != DeviceOutcome::Complete {
                            return Err("reinstall transaction changed".into());
                        }
                    }
                    DeviceWorkflowStart::New => {}
                    DeviceWorkflowStart::UninstallAdmitted { .. } => {
                        return Err("unexpected uninstall authority during reinstall".into())
                    }
                },
            }
            if let Some(pause) = budget.pause() {
                tokio::time::sleep(pause).await;
            } else {
                return Err(format!(
                    "reinstall admission was not observed: {}",
                    match admission {
                        Ok(ref output) => output.stderr.as_str(),
                        Err(ref error) => error.as_str(),
                    }
                ));
            }
        }
    }
    .await;
    let enforced = run_required(app, serial, AdbOperation::EnforceSelinux).await;
    match (result, enforced) {
        (Ok(transaction), Ok(())) => Ok(transaction),
        (Err(error), Ok(())) => Err(error),
        (Ok(_), Err(enforce)) => Err(format!("restoring Enforcing failed: {enforce}")),
        (Err(error), Err(enforce)) => {
            Err(format!("{error}; restoring Enforcing failed: {enforce}"))
        }
    }
}

pub(crate) async fn stage_product(
    app: &AppHandle,
    serial: &DeviceSerial,
    product: &PackagedProduct,
    transaction: &str,
) -> Result<(), String> {
    stage_product_with_acceptance(app, serial, product, transaction, None).await
}

pub(crate) async fn stage_product_with_acceptance(
    app: &AppHandle,
    serial: &DeviceSerial,
    product: &PackagedProduct,
    transaction: &str,
    attempt_token: Option<&str>,
) -> Result<(), String> {
    if !is_transaction_id(transaction) {
        return Err("install transaction id is invalid".to_string());
    }
    let cluster = cluster_install_selected(app, serial, product).await?;
    if cluster && !cfg!(target_os = "macos") {
        return Err("Cluster install provisioning requires macOS system LibreSSL".into());
    }
    logger::milestone(crate::progress::Milestone::Prepare);
    logger::log("DEBUG", "staging: preparing write access");
    let preparation = Preparation::staging(transaction, &product.manifest_sha256()?);
    prepare_write_access(app, serial, &preparation).await?;
    let result = async {
        logger::log(
            "DEBUG",
            &format!("staging: preparing the product stage directory ({transaction})"),
        );
        run_required(
            app,
            serial,
            AdbOperation::PrepareProductStage {
                transaction: transaction.to_string(),
            },
        )
        .await?;
        logger::milestone(crate::progress::Milestone::Transfer);
        let mut plan = product_stage_plan(product.names()?)?;
        logger::log(
            "DEBUG",
            &format!(
                "staging: upload plan is {} files in order",
                plan.upload_order.len()
            ),
        );
        let mut descriptor = crate::product_core::StagingDescriptor::parse(
            &product.staging_descriptor_bytes(transaction)?,
        )?;
        descriptor.emulator_acceptance =
            attempt_token.map(|token| crate::product_core::EmulatorAcceptance {
                attempt_token: token.to_string(),
            });
        let staging_bytes = descriptor.canonical_bytes()?;
        let staging_size = staging_bytes.len() as u64;
        let staging_sha256 = hex::encode(Sha256::digest(&staging_bytes));
        let staging_name = crate::product_core::STAGING_DESCRIPTOR_NAME.to_string();
        logger::log(
            "INFO",
            "Transferring the installation package to the head unit",
        );
        logger::log(
            "DEBUG",
            &format!(
                "Transferring installation files: 1/{} (installation descriptor)",
                plan.upload_order.len()
            ),
        );
        run_required(
            app,
            serial,
            AdbOperation::PrepareInstallFile {
                transaction: transaction.to_string(),
                relative_path: staging_name.clone(),
            },
        )
        .await?;
        let result = adb::execute_stream_operation(
            app.clone(),
            AdbOperation::StreamProductFile {
                transaction: transaction.to_string(),
                file: staging_name.clone(),
            },
            serial.clone(),
            Box::new(std::io::Cursor::new(staging_bytes)),
            staging_size,
            &staging_sha256,
        )
        .await?;
        if !result.success {
            return Err(command_failure(&result));
        }
        run_required(
            app,
            serial,
            AdbOperation::CommitInstallFile {
                transaction: transaction.to_string(),
                relative_path: staging_name.clone(),
                size: staging_size,
                sha256: staging_sha256,
            },
        )
        .await?;
        let upload_total = plan.upload_order.len() as u64;
        for (upload_index, file) in plan.upload_order.iter().enumerate().skip(1) {
            let (size, sha256) = product.identity(file)?;
            logger::log(
                "DEBUG",
                &format!(
                    "Transferring installation files: {}/{} — {} ({} bytes)",
                    upload_index + 1,
                    upload_total,
                    file,
                    size
                ),
            );
            run_required(
                app,
                serial,
                AdbOperation::PrepareInstallFile {
                    transaction: transaction.to_string(),
                    relative_path: file.clone(),
                },
            )
            .await?;
            let result = adb::execute_stream_operation(
                app.clone(),
                AdbOperation::StreamProductFile {
                    transaction: transaction.to_string(),
                    file: file.clone(),
                },
                serial.clone(),
                product.open_reader(file)?,
                size,
                &sha256,
            )
            .await?;
            if !result.success {
                return Err(command_failure(&result));
            }
            run_required(
                app,
                serial,
                AdbOperation::CommitInstallFile {
                    transaction: transaction.to_string(),
                    relative_path: file.clone(),
                    size,
                    sha256,
                },
            )
            .await?;
        }
        if cluster {
            stage_cluster_install(app, serial, transaction, &descriptor.manifest_sha256).await?;
            plan.sealed_inventory.push(voboost_contract_core::qnx_pairing::INSTALL_SETUP_FILE.into());
            plan.sealed_inventory.sort();
        }
        let (bootstrap_size, bootstrap_sha256) = product.identity("voboost-install")?;
        logger::log("DEBUG", "staging: recovering the install bootstrap");
        run_required(
            app,
            serial,
            AdbOperation::RecoverInstallBootstrap {
                size: bootstrap_size,
                sha256: bootstrap_sha256.clone(),
            },
        )
        .await?;
        logger::log("DEBUG", "staging: sealing the product stage");
        run_required(
            app,
            serial,
            AdbOperation::SealProductStage {
                transaction: transaction.to_string(),
                files: plan.sealed_inventory,
                bootstrap_size,
                bootstrap_sha256,
            },
        )
        .await
    }
    .await;
    if let Err(error) = result {
        return match run_required(app, serial, AdbOperation::EnforceSelinux).await {
            Ok(()) => Err(error),
            Err(enforce) => Err(format!("{error}; restoring Enforcing failed: {enforce}")),
        };
    }
    result
}

pub(crate) async fn inspect_retained_operation(
    app: &AppHandle,
    serial: &DeviceSerial,
) -> Result<DeviceWorkflowStart, String> {
    prepare_connection_bounded(app, serial, None).await?;
    let result = observe_operation_bounded(app, serial, None)
        .await
        .map_err(ObservationFailure::message)?;
    parse_operation_inspection(result.stdout.as_bytes())
}

pub(crate) async fn inspect_device_workflow(
    app: &AppHandle,
    serial: &DeviceSerial,
    operation: DeviceOperation,
) -> Result<DeviceWorkflowStart, String> {
    let preparation = (operation == DeviceOperation::Install).then(Preparation::preflight);
    if operation == DeviceOperation::Install {
        prepare_connection_bounded(app, serial, preparation.as_ref()).await?;
    }
    let result = observe_operation_bounded(app, serial, preparation.as_ref())
        .await
        .map_err(ObservationFailure::message)?;
    let inspection = parse_operation_inspection(result.stdout.as_bytes())?;
    if operation == DeviceOperation::Install {
        return Ok(inspection);
    }
    let DeviceWorkflowStart::Existing(report) = inspection else {
        return Ok(DeviceWorkflowStart::New);
    };
    // An explicit uninstall asks a live foreign worker to yield before its
    // next mutation. A terminal failed transaction goes straight to the
    // existing emergency fallback instead of waiting for a nonexistent worker.
    if uninstall_takes_over_foreign(operation, &report)? {
        return take_over_foreign_operation_for_uninstall(app, serial).await;
    }
    let current_boot_id = if report.outcome == DeviceOutcome::Complete {
        Some(read_current_boot_id(app, serial, preparation.as_ref()).await?)
    } else {
        None
    };
    classify_existing_operation(operation, *report, current_boot_id.as_deref())
}

/// A live foreign worker may yield to an explicit uninstall request. A failed
/// foreign transaction has no worker to yield; let the existing uninstall
/// wrapper restore its retained recovery authority through emergency cleanup.
fn uninstall_takes_over_foreign(
    requested: DeviceOperation,
    report: &DeviceReport,
) -> Result<bool, String> {
    if requested != DeviceOperation::Uninstall || report.operation == DeviceOperation::Uninstall {
        return Ok(false);
    }
    match report.outcome {
        DeviceOutcome::Failed => Err(format!(
            "retained failed {} operation requires emergency removal",
            operation_name(report.operation)
        )),
        DeviceOutcome::Running | DeviceOutcome::RebootRequired => Ok(true),
        DeviceOutcome::Complete => Ok(false),
    }
}

/// Publish the durable desktop uninstall request and wait for the device to
/// converge on a correlated uninstall transaction. The superseded worker and
/// the resident daemon both observe the fixed request contract; the takeover
/// never starts a second competing writer.
async fn take_over_foreign_operation_for_uninstall(
    app: &AppHandle,
    serial: &DeviceSerial,
) -> Result<DeviceWorkflowStart, String> {
    let boot_policy = capture_uninstall_boot_policy(app, serial).await?;
    prepare_connection_bounded(app, serial, None).await?;
    let result = adb::execute_operation(
        app.clone(),
        AdbOperation::RequestDesktopUninstall,
        Some(serial.clone()),
    )
    .await;
    let requested_authority = match result {
        Ok(result) if result.success => {
            logger::log("INFO", "Uninstall request published; daemon service start requested; waiting for the device to accept removal");
            crate::device_core::uninstall_requested_authority(result.stdout.as_bytes())
                .map_err(removal_observation_rejected)?
        }
        Ok(result) => return Err(admission_failure(&result)),
        Err(error) => return Err(error),
    };
    let budget = crate::device_core::WaitBudget::new();
    // Every loop exit follows an assignment, so the placeholder below is
    // never observable; it exists only to satisfy the compiler's init
    // requirement without an Option dance.
    #[allow(unused_assignments)]
    let mut last_reason =
        "uninstall takeover request published; no uninstall transaction appeared".to_string();
    loop {
        let observe = observe_operation_with_budget(app, serial, budget, None).await;
        let result = match observe {
            Ok(result) => result,
            Err(ObservationFailure::Integrity(error)) => return Err(error),
            Err(error) => {
                last_reason = error.message();
                let Some(pause) = budget.pause() else {
                    break;
                };
                tokio::time::sleep(pause).await;
                continue;
            }
        };
        match parse_operation_inspection(result.stdout.as_bytes()) {
            Ok(DeviceWorkflowStart::Existing(report))
                if report.operation == DeviceOperation::Uninstall =>
            {
                record_removal_transaction(&report, requested_authority.as_ref(), &mut None)?;
                return Ok(DeviceWorkflowStart::Existing(report));
            }
            Ok(_) => {
                if let Some(authority) = &requested_authority {
                    let observed =
                        inspect_uninstall_preparation_failure(app, serial, authority, budget)
                            .await?;
                    if let Some(start) =
                        takeover_admission_start(observed, authority, boot_policy.clone())
                    {
                        return Ok(start);
                    }
                }
                last_reason =
                    "superseded operation has not yielded to the uninstall request".to_string();
            }
            Err(error) => {
                last_reason = error;
            }
        }
        let Some(pause) = budget.pause() else {
            break;
        };
        tokio::time::sleep(pause).await;
    }
    Err(format!(
        "uninstall takeover did not converge: {last_reason}"
    ))
}

#[derive(Debug, Eq, PartialEq)]
enum UninstallAdmissionObservation {
    Pending,
    Removed,
}

fn takeover_admission_start(
    observed: UninstallAdmissionObservation,
    authority: &crate::device_core::UninstallRequestedAuthority,
    boot_policy: Option<crate::policy_recovery::BootPolicy>,
) -> Option<DeviceWorkflowStart> {
    match observed {
        UninstallAdmissionObservation::Pending => None,
        UninstallAdmissionObservation::Removed => Some(DeviceWorkflowStart::UninstallAdmitted {
            authority: authority.clone(),
            boot_policy,
        }),
    }
}

async fn inspect_uninstall_preparation_failure(
    app: &AppHandle,
    serial: &DeviceSerial,
    authority: &crate::device_core::UninstallRequestedAuthority,
    budget: crate::device_core::WaitBudget,
) -> Result<UninstallAdmissionObservation, String> {
    observe_uninstall_admission(
        authority,
        budget,
        |operation, remaining| async move {
            let result = adb::execute_operation_bounded(
                app.clone(),
                operation,
                Some(serial.clone()),
                remaining,
            )
            .await?;
            if result.success {
                Ok(result.stdout.into_bytes())
            } else {
                Err(admission_failure(&result))
            }
        },
        |pause| tokio::time::sleep(pause),
    )
    .await
}

// Shared by both owning GUI workflow continuations. Only a transport failure
// switches to installed-state observation; malformed/foreign endpoint envelopes
// keep their fail-closed behavior. This helper never publishes a request.
async fn observe_uninstall_admission<Read, ReadFuture, Pause, PauseFuture>(
    authority: &crate::device_core::UninstallRequestedAuthority,
    budget: crate::device_core::WaitBudget,
    mut read: Read,
    mut pause: Pause,
) -> Result<UninstallAdmissionObservation, String>
where
    Read: FnMut(AdbOperation, std::time::Duration) -> ReadFuture,
    ReadFuture: std::future::Future<Output = Result<Vec<u8>, String>>,
    Pause: FnMut(std::time::Duration) -> PauseFuture,
    PauseFuture: std::future::Future<Output = ()>,
{
    use crate::device_core::ADMISSION_OBSERVATION_REJECTED as PREFIX;
    if !authority.has_correlated_result() {
        return Ok(UninstallAdmissionObservation::Pending);
    }
    let mut installed_probe = false;
    let mut last_reason = String::new();
    loop {
        let remaining = budget.remaining().ok_or_else(|| {
            format!("{PREFIX} GUI admission observation deadline expired: {last_reason}")
        })?;
        let operation = if installed_probe {
            AdbOperation::InspectInstalled
        } else {
            AdbOperation::InspectUninstallAdmission
        };
        match read(operation, remaining.min(std::time::Duration::from_secs(20))).await {
            Ok(bytes) if !installed_probe => {
                if let Some(reason) =
                    crate::device_core::uninstall_preparation_failure(&bytes, authority)?
                {
                    return Err(reason);
                }
                return Ok(UninstallAdmissionObservation::Pending);
            }
            Ok(bytes) => match crate::device_core::installed_state(
                &bytes,
                env!("VOBOOST_PRODUCT_VERSION"),
                None,
            ) {
                Ok(crate::device_core::InstalledState::Absent { .. }) => {
                    logger::log("INFO", "GUI uninstall confirms canonical installation absence; continuing fresh-boot and full surface verification without replay");
                    return Ok(UninstallAdmissionObservation::Removed);
                }
                Ok(_) => {
                    return Err(format!(
                        "{PREFIX} GUI installed inspection still reports an installation"
                    ))
                }
                Err(error) => {
                    return Err(format!(
                        "{PREFIX} GUI installed inspection rejected: {error}"
                    ))
                }
            },
            Err(error) => {
                if error != last_reason {
                    logger::log("DEBUG", &format!("GUI uninstall {} unavailable: {error}; observing without request replay", if installed_probe { "installed inspection" } else { "admission endpoint" }));
                    last_reason = error;
                }
                let was_installed_probe = installed_probe;
                installed_probe = true;
                if was_installed_probe {
                    let duration = budget.pause().ok_or_else(|| {
                        format!(
                            "{PREFIX} GUI admission observation deadline expired: {last_reason}"
                        )
                    })?;
                    pause(duration).await;
                }
            }
        }
    }
}

async fn read_current_boot_id(
    app: &AppHandle,
    serial: &DeviceSerial,
    preparation: Option<&Preparation>,
) -> Result<String, String> {
    let result = read_only_operation_bounded(app, serial, AdbOperation::ReadBootId, preparation)
        .await
        .map_err(ObservationFailure::message)?;
    canonical_boot_id(&result.stdout).map(str::to_string)
}

fn classify_existing_operation(
    requested: DeviceOperation,
    report: DeviceReport,
    current_boot_id: Option<&str>,
) -> Result<DeviceWorkflowStart, String> {
    if report.outcome != DeviceOutcome::Complete {
        return if report.operation == requested {
            Ok(DeviceWorkflowStart::Existing(Box::new(report)))
        } else {
            Err(format!(
                "device is owned by an existing {} operation",
                operation_name(report.operation)
            ))
        };
    }
    match requested {
        DeviceOperation::Install if report.operation == DeviceOperation::Install => {
            Ok(DeviceWorkflowStart::Existing(Box::new(report)))
        }
        DeviceOperation::Install => Err(
            "Voboost is already installed; install cannot replace a completed operation"
                .to_string(),
        ),
        DeviceOperation::Restore
            if report.operation == DeviceOperation::Restore
                && current_boot_id == Some(report.boot_id.as_str()) =>
        {
            Ok(DeviceWorkflowStart::Existing(Box::new(report)))
        }
        DeviceOperation::Restore | DeviceOperation::Uninstall => Ok(DeviceWorkflowStart::New),
        DeviceOperation::Update => Err("update has no desktop device workflow".to_string()),
    }
}

/// Classification of an observed operation whose `operation` field does not
/// match the requested desktop workflow operation.
#[derive(Debug, Eq, PartialEq)]
enum ForeignOperation {
    /// A prior completed operation whose `operation.json` has not yet been
    /// overwritten by the daemon after admission. The loop should wait for the
    /// requested operation to appear.
    StaleComplete { reason: String },
    /// A foreign operation that is still running or pending reboot. The
    /// device is owned by another active operation and the workflow must
    /// fail closed.
    Active,
}

struct UninstallHostPairing {
    #[cfg(target_os = "macos")]
    retirement: Option<crate::cluster_pairing::Retirement>,
    identity: Option<crate::cluster_pairing::Identity>,
    android_public_key: Option<[u8; 32]>,
}
impl UninstallHostPairing {
    fn capture(app: &AppHandle, serial: &DeviceSerial) -> Result<Self, String> {
        #[cfg(target_os = "macos")]
        {
            let path = app
                .path()
                .app_data_dir()
                .map_err(|_| "cannot resolve retained Cluster authority")?
                .join("cluster-pairing")
                .join(hex::encode(Sha256::digest(serial.as_str().as_bytes())));
            let (retirement, identity, android_public_key) = match std::fs::symlink_metadata(&path)
            {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => (None, None, None),
                Err(_) => return Err("cannot inspect retained Cluster pairing".into()),
                Ok(_) => {
                    let (paths, identity, _) = crate::cluster_pairing::resume_recorded(
                        &cluster_pairing_profile(None),
                        &path,
                    )?;
                    (
                        Some(crate::cluster_pairing::Retirement::capture(&path)?),
                        Some(identity),
                        Some(paths.android_public_key()?),
                    )
                }
            };
            Ok(Self {
                retirement,
                identity,
                android_public_key,
            })
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (app, serial);
            Ok(Self {
                identity: None,
                android_public_key: None,
            })
        }
    }
    fn retained(&self) -> bool {
        #[cfg(target_os = "macos")]
        return self.identity.is_some();
        #[cfg(not(target_os = "macos"))]
        false
    }

    fn require_no_retained_pairing(&self) -> Result<(), String> {
        if self.retained() {
            return Err("QNX absence unknown: retained host pairing requires signed removal; pairing and recovery state retained".into());
        }
        Ok(())
    }

    fn finish(self, outcome: UninstallOutcome) -> Result<UninstallOutcome, String> {
        retire_after_verified_uninstall(outcome, || {
            #[cfg(target_os = "macos")]
            if let Some(retirement) = self.retirement {
                retirement.retire()?;
            }
            Ok(())
        })
    }

    fn preserve(self, outcome: UninstallOutcome) -> Result<UninstallOutcome, String> {
        #[cfg(target_os = "macos")]
        if let Some(retirement) = self.retirement {
            retirement.preserve(outcome.boot_id())?;
        }
        Ok(outcome)
    }
}
fn retire_after_verified_uninstall(
    outcome: UninstallOutcome,
    retire: impl FnOnce() -> Result<(), String>,
) -> Result<UninstallOutcome, String> {
    let checks = match &outcome {
        UninstallOutcome::Partial(_) | UninstallOutcome::AndroidClean(_) => {
            return Err("Host pairing retained: removal has pending domains".into())
        }
        UninstallOutcome::Receipt(value) => &value.checks,
        UninstallOutcome::AlreadyAbsent(value) | UninstallOutcome::EmergencyRemoval(value) => {
            &value.checks
        }
    };
    let actual: std::collections::BTreeSet<&str> = checks.iter().map(String::as_str).collect();
    let expected: std::collections::BTreeSet<&str> = ABSENCE_CHECKS.into_iter().collect();
    if checks.len() != ABSENCE_CHECKS.len() || actual != expected {
        return Err("Host pairing retained: complete uninstall absence proof missing".into());
    }
    retire()?;
    Ok(outcome)
}

#[derive(Clone, Copy)]
enum Removal {
    #[cfg(test)]
    Normal,
    Recovery,
}

async fn removal_fallback<F, Fut>(
    policy: Removal,
    reason: &str,
    recover: F,
) -> Result<UninstallOutcome, String>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<UninstallOutcome, String>>,
{
    #[cfg(not(test))]
    let _ = (policy, reason);
    #[cfg(test)]
    if matches!(policy, Removal::Normal) {
        return Err(reason.to_string());
    }
    recover()
        .await
        .map_err(|error| format!("Normal removal: {reason}; emergency cleanup: {error}"))
}

fn terminal_removal_failure(start: DeviceWorkflowStart) -> Result<DeviceReport, String> {
    match start {
        DeviceWorkflowStart::Existing(report)
            if report.operation == DeviceOperation::Uninstall
                && report.outcome == DeviceOutcome::Failed => Ok(*report),
        _ => Err("Recovery requires a verified terminal uninstall failure; operation and authority retained".into()),
    }
}

fn record_removal_transaction(
    report: &DeviceReport,
    authority: Option<&crate::device_core::UninstallRequestedAuthority>,
    recorded: &mut Option<String>,
) -> Result<(), String> {
    if let Some(authority) = authority {
        authority
            .check_report(&report.transaction_id, &report.boot_id, report.reboot_count)
            .map_err(removal_observation_rejected)?;
    }
    if recorded
        .as_deref()
        .is_some_and(|expected| expected != report.transaction_id)
    {
        return Err(removal_observation_rejected(
            "Uninstall transaction changed before recovery; authority retained".into(),
        ));
    }
    *recorded = Some(report.transaction_id.clone());
    Ok(())
}

fn removal_observation_rejected(error: String) -> String {
    format!(
        "{} {error}",
        crate::device_core::ADMISSION_OBSERVATION_REJECTED
    )
}

async fn stop_failed_removal_writers(
    app: &AppHandle,
    serial: &DeviceSerial,
    expected_transaction: &str,
) -> Result<(), String> {
    let failed = terminal_removal_failure(inspect_retained_operation(app, serial).await?)?;
    if expected_transaction != failed.transaction_id {
        return Err("Failed uninstall changed before recovery; authority retained".into());
    }
    let result = adb::execute_operation(
        app.clone(),
        AdbOperation::StopRecoveryWriters,
        Some(serial.clone()),
    )
    .await?;
    if !result.success || result.stdout != "recovery-writers-stopped\n" {
        return Err(
            "Recovery writer stop was not confirmed; operation and authority retained".into(),
        );
    }
    let stopped = terminal_removal_failure(inspect_retained_operation(app, serial).await?)?;
    if report_bytes(&failed)? != report_bytes(&stopped)? {
        return Err("Failed uninstall changed while stopping writers; authority retained".into());
    }
    Ok(())
}

pub(crate) async fn uninstall(
    app: &AppHandle,
    serial: &DeviceSerial,
) -> Result<UninstallOutcome, String> {
    uninstall_with_policy(app, serial, Removal::Recovery, None, false)
        .await
        .map(|(outcome, _)| outcome)
}

pub(crate) async fn uninstall_for_clean_install(
    app: &AppHandle,
    serial: &DeviceSerial,
) -> Result<(UninstallOutcome, CleanInstallQnx), String> {
    let result = uninstall_with_policy(app, serial, Removal::Recovery, None, true).await?;
    if matches!(
        result.0,
        UninstallOutcome::Partial(_) | UninstallOutcome::AndroidClean(_)
    ) {
        return Err(
            "Android removal completed; QNX recovery must finish before a new installation".into(),
        );
    }
    if read_current_boot_id(app, serial, None).await? != result.0.boot_id() {
        return Err("Android boot changed after the clean install absence observation".into());
    }
    Ok(result)
}

#[cfg(test)]
pub(crate) async fn uninstall_normal(
    app: &AppHandle,
    serial: &DeviceSerial,
) -> Result<UninstallOutcome, String> {
    uninstall_with_policy(app, serial, Removal::Normal, None, false)
        .await
        .map(|(outcome, _)| outcome)
}

pub(crate) async fn retry_uninstall(
    app: &AppHandle,
    serial: &DeviceSerial,
    expected_transaction: &str,
    expected_status_sequence: u64,
) -> Result<UninstallOutcome, String> {
    uninstall_with_policy(
        app,
        serial,
        Removal::Recovery,
        Some((expected_transaction, expected_status_sequence)),
        false,
    )
    .await
    .map(|(outcome, _)| outcome)
}

async fn inspect_uninstall_retry(
    app: &AppHandle,
    serial: &DeviceSerial,
    expected_transaction: &str,
    expected_failure_sequence: Option<u64>,
) -> Result<DeviceWorkflowStart, String> {
    let start = inspect_retained_operation(app, serial).await?;
    match &start {
        DeviceWorkflowStart::Existing(report)
            if report.operation == DeviceOperation::Uninstall
                && report.transaction_id == expected_transaction
                && expected_failure_sequence.is_none_or(|sequence| {
                    report.status_sequence == sequence && report.outcome == DeviceOutcome::Failed
                }) =>
        {
            Ok(start)
        }
        _ => Err("The failed uninstall operation changed since confirmation".into()),
    }
}

async fn uninstall_with_policy(
    app: &AppHandle,
    serial: &DeviceSerial,
    policy: Removal,
    expected_retry: Option<(&str, u64)>,
    allow_stock: bool,
) -> Result<(UninstallOutcome, CleanInstallQnx), String> {
    logger::log("INFO", "Removing Voboost and restoring the head unit");
    prepare_connection_bounded(app, serial, None).await?;
    if let Some((transaction, sequence)) = expected_retry {
        inspect_uninstall_retry(app, serial, transaction, Some(sequence)).await?;
    }
    let host_pairing = UninstallHostPairing::capture(app, serial)?;
    if allow_stock && expected_retry.is_none() && host_pairing.retained() {
        let installed = adb::execute_operation(
            app.clone(),
            AdbOperation::InspectInstalled,
            Some(serial.clone()),
        )
        .await?;
        if installed.success
            && matches!(
                crate::device_core::installed_state(
                    installed.stdout.as_bytes(),
                    env!("VOBOOST_PRODUCT_VERSION"),
                    None,
                ),
                Ok(crate::device_core::InstalledState::Absent { .. })
            )
        {
            verify_stock_cluster(app, serial).await?;
            let outcome = retry_absent_policy_with_stock_boot(app, serial, true)
                .await?
                .ok_or("Stock installation requires complete Android absence")?;
            let outcome = host_pairing.preserve(outcome)?;
            logger::log(
                "INFO",
                "Stock device verified; previous Cluster credentials preserved for recovery",
            );
            return Ok((outcome, CleanInstallQnx::StockStructure));
        }
    }
    if let Some(protocol) = inspect_uninstall_protocol(app, serial).await? {
        let cluster_provisioned = matches!(protocol, DeviceUninstallProtocol::Cluster(_));
        let evidence = if let DeviceUninstallProtocol::Cluster(observed) = protocol {
            #[cfg(target_os = "macos")]
            if host_pairing
                .identity
                .as_ref()
                .is_some_and(|retained| retained != &observed)
            {
                return Err("Cluster removal identity differs from retained pairing".into());
            }
            #[cfg(not(target_os = "macos"))]
            let _ = observed;
            CleanInstallQnx::Verified
        } else {
            host_pairing.require_no_retained_pairing()?;
            CleanInstallQnx::NotApplicable
        };
        let mut removal_transaction = None;
        let normal: Result<UninstallOutcome, String> = async {
            let start = if let Some((transaction, sequence)) = expected_retry {
                inspect_uninstall_retry(app, serial, transaction, Some(sequence)).await?
            } else {
                inspect_device_workflow(app, serial, DeviceOperation::Uninstall).await?
            };
            let result = run_device_workflow_inner(
                app,
                serial,
                DeviceOperation::Uninstall,
                start,
                None,
                &mut false,
                true,
                &mut removal_transaction,
            )
            .await?;
            let DeviceWorkflowResult::Uninstall(outcome) = result else {
                return Err("Device removal did not provide an absence result".into());
            };
            if cluster_provisioned
                && !matches!(
                    outcome,
                    UninstallOutcome::Receipt(_) | UninstallOutcome::Partial(_)
                )
            {
                return Err(
                    "Cluster removal has no correlated completion; pairing retained".into(),
                );
            }
            Ok(outcome)
        }
        .await;
        let outcome = match normal {
            Ok(outcome) => outcome,
            Err(reason) if reason.starts_with(crate::device_core::ADMISSION_OBSERVATION_REJECTED) => return Err(reason),
            Err(reason) => removal_fallback(policy, &reason, || async {
                let transaction = removal_transaction.as_deref()
                    .ok_or("Recovery has no correlated uninstall transaction; authority retained")?;
                if cluster_provisioned {
                    if !continue_cluster_uninstall(app, serial).await? {
                        return Err("Cluster removal completion unproved; pairing and recovery authority retained".into());
                    }
                } else {
                    host_pairing.require_no_retained_pairing()?;
                }
                stop_failed_removal_writers(app, serial, transaction).await?;
                emergency_uninstall(app, serial).await
            }).await?,
        };
        if let UninstallOutcome::Partial(partial) = &outcome {
            if matches!(policy, Removal::Recovery) && cluster_provisioned && host_pairing.retained() {
                if let UninstallOutcome::AndroidClean(android) = partial.android.as_ref() {
                    logger::log("INFO", "Android removal verified; continuing the retained Cluster removal");
                    match finish_retained_cluster_removal(app, serial, android).await {
                        Ok(completed) => {
                            return host_pairing
                                .finish(completed)
                                .map(|outcome| (outcome, CleanInstallQnx::Verified));
                        }
                        Err(reason) => logger::log(
                            "INFO",
                            &format!("Cluster removal still pending: {reason}"),
                        ),
                    }
                }
            }
            return host_pairing
                .preserve(outcome)
                .map(|outcome| (outcome, CleanInstallQnx::Pending));
        }
        if !cluster_provisioned {
            return cleanup_then_verify_unpaired(
                || async { host_pairing.finish(outcome) },
                || async {
                    unpaired_cluster_evidence(cluster_applicability(app, serial).await?, || {
                        verify_stock_cluster(app, serial)
                    })
                    .await
                },
            )
            .await;
        }
        return host_pairing
            .finish(outcome)
            .map(|outcome| (outcome, evidence));
    }
    let mut qnx_verified =
        resume_prior_cluster_before_admission(app, serial, &host_pairing).await?;
    if qnx_verified {
        if let Some(completion) = read_recovery_completion(app, serial).await? {
            let outcome = emergency_uninstall_with_cluster(app, serial, Some(completion)).await?;
            return host_pairing
                .finish(outcome)
                .map(|outcome| (outcome, CleanInstallQnx::Verified));
        }
    }
    let mut unpaired_evidence = CleanInstallQnx::NotApplicable;
    if !host_pairing.retained() {
        let cluster_applicable = cluster_applicability(app, serial).await?;
        if cluster_applicable && allow_stock {
            verify_stock_cluster(app, serial).await?;
            unpaired_evidence = CleanInstallQnx::StockStructure;
        }
        if let Some(outcome) =
            retry_absent_policy_with_stock_boot(app, serial, !cluster_applicable || allow_stock)
                .await?
        {
            if cluster_applicable && !allow_stock {
                return Err("QNX absence unknown: no retained signed removal proof".into());
            }
            return host_pairing
                .finish(outcome)
                .map(|outcome| (outcome, unpaired_evidence));
        }
        require_unpaired_cluster_export(app, serial, cluster_applicable).await?;
        if cluster_applicable && !allow_stock {
            return Err("QNX absence unknown: Android has no Cluster provisioning and no retained signed removal proof; recovery authority retained".into());
        }
    }
    let retry_start = if let Some((transaction, sequence)) = expected_retry {
        Some(inspect_uninstall_retry(app, serial, transaction, Some(sequence)).await?)
    } else {
        None
    };
    let normal = async {
        let start = match retry_start {
            Some(start) => start,
            None => inspect_device_workflow(app, serial, DeviceOperation::Uninstall).await?,
        };
        match run_device_workflow_inner(
            app,
            serial,
            DeviceOperation::Uninstall,
            start,
            None,
            &mut qnx_verified,
            false,
            &mut None,
        )
        .await?
        {
            DeviceWorkflowResult::Uninstall(outcome) => Ok(outcome),
            DeviceWorkflowResult::Device(_) => {
                Err("Uninstall did not provide a verified absence result".to_string())
            }
        }
    }
    .await;
    match normal {
        Ok(outcome) => {
            if !qnx_verified {
                host_pairing.require_no_retained_pairing()?;
            }
            let outcome = host_pairing.finish(outcome)?;
            logger::log("INFO", "Voboost Android absence checks passed");
            let qnx_evidence = if qnx_verified {
                CleanInstallQnx::Verified
            } else {
                unpaired_evidence
            };
            Ok((outcome, qnx_evidence))
        }
        Err(reason) if reason.starts_with(crate::device_core::ADMISSION_OBSERVATION_REJECTED) => {
            Err(reason)
        }
        Err(reason) => {
            if let Some((transaction, _)) = expected_retry {
                inspect_uninstall_retry(app, serial, transaction, None).await?;
            }
            if continue_cluster_uninstall(app, serial).await? {
                let start = if let Some((transaction, _)) = expected_retry {
                    inspect_uninstall_retry(app, serial, transaction, None).await?
                } else {
                    inspect_device_workflow(app, serial, DeviceOperation::Uninstall).await?
                };
                return match run_device_workflow(
                    app,
                    serial,
                    DeviceOperation::Uninstall,
                    start,
                    None,
                )
                .await?
                {
                    DeviceWorkflowResult::Uninstall(outcome) => host_pairing
                        .finish(outcome)
                        .map(|outcome| (outcome, CleanInstallQnx::Verified)),
                    DeviceWorkflowResult::Device(_) => {
                        Err("Uninstall absence result unavailable".into())
                    }
                };
            }
            removal_fallback(policy, &reason, || async {
            host_pairing.require_no_retained_pairing()?;
            logger::log("DEBUG", &format!("Normal removal diagnostic: {reason}"));
            if let Ok(diagnostic) = adb::execute_operation(
                app.clone(),
                AdbOperation::UninstallFailureDiagnostics,
                Some(serial.clone()),
            )
            .await
            {
                if diagnostic.success && !diagnostic.stdout.trim().is_empty() {
                    logger::log(
                        "INFO",
                        &format!(
                            "Uninstall SELinux diagnostic: {}",
                            diagnostic.stdout.chars().take(8192).collect::<String>()
                        ),
                    );
                }
            }
            logger::log(
                "INFO",
                "Normal removal did not finish. Starting emergency cleanup to restore the original policy and remove remaining Voboost files.",
            );
            emergency_uninstall(app, serial)
                .await
            }).await
                .and_then(|outcome| host_pairing.finish(outcome))
                .map(|outcome| (outcome, unpaired_evidence))
        }
    }
}

#[derive(Debug, PartialEq)]
enum DeviceUninstallProtocol {
    Android,
    Cluster(crate::cluster_pairing::Identity),
}

async fn inspect_uninstall_protocol(
    app: &AppHandle,
    serial: &DeviceSerial,
) -> Result<Option<DeviceUninstallProtocol>, String> {
    read_uninstall_protocol(
        || {
            adb::execute_operation(
                app.clone(),
                AdbOperation::InspectUninstallProtocol,
                Some(serial.clone()),
            )
        },
        || wait_for_cluster_android(app, serial),
    )
    .await
}

async fn read_uninstall_protocol<E, EF, W, WF>(
    mut execute: E,
    mut wait_ready: W,
) -> Result<Option<DeviceUninstallProtocol>, String>
where
    E: FnMut() -> EF,
    EF: std::future::Future<Output = Result<adb::CommandResult, String>>,
    W: FnMut() -> WF,
    WF: std::future::Future<Output = Result<(), String>>,
{
    for attempt in 0..3 {
        let result = execute().await;
        if let Ok(reply) = &result {
            return parse_uninstall_protocol(reply);
        }
        if attempt == 2 || !cluster_android_interrupted(&result) {
            return Err(result.expect_err("successful protocol replies return above"));
        }
        wait_ready().await?;
    }
    unreachable!("the final attempt returns its transport error")
}

fn parse_uninstall_protocol(
    result: &adb::CommandResult,
) -> Result<Option<DeviceUninstallProtocol>, String> {
    if result.success {
        if result.stdout == "device-owned-v1 android\n" {
            return Ok(Some(DeviceUninstallProtocol::Android));
        }
        if let Some(identity) = result
            .stdout
            .strip_prefix("device-owned-v1 cluster ")
            .and_then(|line| line.strip_suffix('\n'))
        {
            let mut fields = identity.split(' ');
            if let (Some(pair_id), Some(authority_epoch), Some(qnx_public_key), None) =
                (fields.next(), fields.next(), fields.next(), fields.next())
            {
                if [pair_id, authority_epoch, qnx_public_key]
                    .into_iter()
                    .all(is_transaction_id)
                {
                    return Ok(Some(DeviceUninstallProtocol::Cluster(
                        crate::cluster_pairing::Identity {
                            pair_id: pair_id.into(),
                            authority_epoch: authority_epoch.into(),
                            qnx_public_key: qnx_public_key.into(),
                        },
                    )));
                }
            }
        }
        return Err("Installed uninstall protocol response is invalid".into());
    }
    if result.stdout.is_empty() && matches!(result.exit_code, Some(2 | 127)) {
        return Ok(None);
    }
    Err(format!(
        "Installed uninstall protocol is unavailable: {}",
        command_failure(result)
    ))
}

async fn require_unpaired_cluster_export(
    app: &AppHandle,
    serial: &DeviceSerial,
    cluster_applicable: bool,
) -> Result<(), String> {
    let result = adb::execute_operation_bounded(
        app.clone(),
        AdbOperation::ClusterUninstallExport,
        Some(serial.clone()),
        std::time::Duration::from_secs(30),
    )
    .await?;
    if result.success {
        crate::cluster_uninstall::Export::parse_without_pairing(result.stdout.as_bytes())?;
        return Ok(());
    }
    // A proven noncandidate has no native footprint. An older Android-only
    // install may already have lost its fixed exporter during cleanup.
    if !cluster_applicable
        && result.exit_code == Some(127)
        && result.stdout.is_empty()
        && result.stderr.contains("/data/voboost/voboost-inject")
        && result.stderr.contains("not found")
    {
        return Ok(());
    }
    Err(format!(
        "QNX prior authority unknown: {}; recovery authority retained",
        command_failure(&result)
    ))
}

/// A stock observation admits first installation. It cannot replace the
/// signed restoration receipt for a retained Cluster pairing.
async fn cleanup_then_verify_unpaired<C, CF, V, VF>(
    cleanup: C,
    verify: V,
) -> Result<(UninstallOutcome, CleanInstallQnx), String>
where
    C: FnOnce() -> CF,
    CF: std::future::Future<Output = Result<UninstallOutcome, String>>,
    V: FnOnce() -> VF,
    VF: std::future::Future<Output = Result<CleanInstallQnx, String>>,
{
    let cleaned = cleanup().await?;
    match verify().await {
        Ok(evidence) => Ok((cleaned, evidence)),
        Err(error) => Ok((
            cleaned.with_pending_cluster(error),
            CleanInstallQnx::Pending,
        )),
    }
}

async fn unpaired_cluster_evidence<F, Fut>(
    applicable: bool,
    observe: F,
) -> Result<CleanInstallQnx, String>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<(), String>>,
{
    if !applicable {
        return Ok(CleanInstallQnx::NotApplicable);
    }
    observe().await?;
    Ok(CleanInstallQnx::StockStructure)
}

async fn verify_stock_cluster(app: &AppHandle, serial: &DeviceSerial) -> Result<(), String> {
    #[cfg(all(target_os = "macos", voboost_native_adb))]
    {
        let observed =
            with_stock_cluster_observer(app, serial, |mut transport, app_data, serial| {
                let product = PackagedProduct::open_current()?;
                transport.wait_for_network()?;
                crate::cluster_bootstrap::observe_stock(
                    product.verified(),
                    &mut transport,
                    app_data,
                    serial,
                )
            })
            .await?;
        require_stock_cluster(observed)
    }
    #[cfg(not(all(target_os = "macos", voboost_native_adb)))]
    {
        let _ = (app, serial);
        Err("QNX stock observation requires the native macOS installer transport".into())
    }
}

#[cfg(all(target_os = "macos", voboost_native_adb))]
pub(crate) fn require_stock_cluster(
    observed: crate::cluster_bootstrap::StockObservation,
) -> Result<(), String> {
    use crate::cluster_bootstrap::StockObservation;
    match observed {
        StockObservation::Absent => Ok(()),
        StockObservation::Present(object) => Err(format!(
            "QNX still contains Voboost state ({object}); signed restoration authority required"
        )),
        StockObservation::Unknown(object) => {
            Err(format!("QNX stock observation could not verify {object}"))
        }
    }
}

#[cfg(all(feature = "emulator-driver", target_os = "macos", voboost_native_adb))]
pub(crate) fn require_qnx_stock_unpaired(
    app: &AppHandle,
    serial: &DeviceSerial,
) -> Result<(), String> {
    UninstallHostPairing::capture(app, serial)?.require_no_retained_pairing()
}

#[cfg(all(target_os = "macos", voboost_native_adb))]
pub(crate) async fn with_stock_cluster_observer<T: Send + 'static>(
    app: &AppHandle,
    serial: &DeviceSerial,
    observe: impl FnOnce(
            crate::cluster_bootstrap::NativeTransport,
            &std::path::Path,
            &DeviceSerial,
        ) -> Result<T, String>
        + Send
        + 'static,
) -> Result<T, String> {
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };

    let keys = app
        .path()
        .home_dir()
        .map_err(|_| "cannot resolve native ADB keys")?
        .join(".android");
    let app_data = app
        .path()
        .app_data_dir()
        .map_err(|_| "cannot resolve protected Cluster state")?;
    let supervision = super::device_lock::retain_serial_supervision(serial.as_str());
    let serial = serial.clone();
    let cancelled = Arc::new(AtomicBool::new(false));
    struct Cancellation(Arc<AtomicBool>);
    impl Drop for Cancellation {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Release);
        }
    }
    let _cancellation = Cancellation(Arc::clone(&cancelled));
    tokio::task::spawn_blocking(move || {
        let _supervision = supervision;
        let transport = crate::cluster_bootstrap::NativeTransport::new(&keys, &serial, cancelled);
        observe(transport, &app_data, &serial)
    })
    .await
    .map_err(|_| "QNX stock observation worker failed")?
}

async fn cluster_applicability(app: &AppHandle, serial: &DeviceSerial) -> Result<bool, String> {
    let result = adb::execute_operation_bounded(
        app.clone(),
        AdbOperation::InspectDeviceCompatibility,
        Some(serial.clone()),
        std::time::Duration::from_secs(20),
    )
    .await?;
    if !result.success {
        return Err(format!("QNX absence unknown: {}", command_failure(&result)));
    }
    crate::device_core::qnx_absence_profile::inspect(serial.as_str().to_string(), &result.stdout)?
        .cluster_applicability()
}

async fn prior_cluster_removal_before_admission<E, EF, R, RF>(
    retained_pairing: bool,
    export_state: E,
    continue_removal: R,
) -> Result<bool, String>
where
    E: FnOnce() -> EF,
    EF: std::future::Future<Output = Result<String, String>>,
    R: FnOnce() -> RF,
    RF: std::future::Future<Output = Result<bool, String>>,
{
    if !retained_pairing {
        return Ok(false);
    }
    match export_state().await?.as_str() {
        "not-requested" => Ok(false),
        "absent" => Err("QNX absence unknown: retained host pairing has no matching Android Cluster authority; pairing retained".into()),
        "pending" | "restored" | "completed" => {
            if continue_removal().await? {
                Ok(true)
            } else {
                Err("Existing Cluster removal did not verify completion; no new admission published".into())
            }
        }
        _ => Err("Existing Cluster removal state invalid; no new admission published".into()),
    }
}

async fn resume_prior_cluster_before_admission(
    app: &AppHandle,
    serial: &DeviceSerial,
    host_pairing: &UninstallHostPairing,
) -> Result<bool, String> {
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::MetadataExt;
        let parent = app
            .path()
            .app_data_dir()
            .map_err(|_| "cannot resolve retained Cluster authority")?
            .join("cluster-pairing");
        let pairing = parent.join(hex::encode(Sha256::digest(serial.as_str().as_bytes())));
        let mut retained = true;
        for path in [&parent, &pairing] {
            match std::fs::symlink_metadata(path) {
                Ok(meta)
                    if meta.is_dir()
                        && meta.uid() == unsafe { libc::geteuid() }
                        && meta.mode() & 0o777 == 0o700 =>
                {
                    ()
                }
                Ok(_) => return Err("Retained Cluster authority directory is unsafe".into()),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    retained = false;
                    break;
                }
                Err(_) => return Err("cannot inspect retained Cluster authority".into()),
            }
        }
        if !retained {
            return Ok(false);
        }
        return prior_cluster_removal_before_admission(retained,
            || async {
                let result = cluster_uninstall_export(app, serial).await?;
                if !result.success {
                    return Err(format!(
                        "Reading the retained Cluster removal state failed (ADB exit {:?})",
                        result.exit_code
                    ));
                }
                Ok(crate::cluster_uninstall::Export::parse_before_admission(
                    result.stdout.as_bytes(),
                    host_pairing.identity.as_ref().ok_or("retained Cluster identity missing")?,
                )?.state)
            },
            || async {
                logger::log("INFO", "Continuing existing Cluster removal before publishing a new Android removal request");
                continue_cluster_uninstall(app, serial).await
            },
        ).await;
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app, serial, host_pairing);
        Ok(false)
    }
}

#[cfg(any(test, all(target_os = "macos", voboost_native_adb)))]
async fn retry_empty_cluster_reply<T, F, Fut>(
    mut execute: F,
    empty_failure: impl Fn(&T) -> bool,
) -> Result<T, String>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<T, String>>,
{
    for delay in [100, 200, 400, 800, 1600] {
        let result = execute().await?;
        if !empty_failure(&result) {
            return Ok(result);
        }
        if delay == 100 {
            logger::log("DEBUG", "Waiting for the Cluster removal receipt lock");
        }
        tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
    }
    execute().await
}

fn cluster_android_interrupted(result: &Result<adb::CommandResult, String>) -> bool {
    match result {
        Err(error) => matches!(
            error.as_str(),
            "native ADB transport failed (status -3)"
                | "native ADB transport failed (status -8)"
                | "native ADB transport failed (status -9)"
                | "native ADB transport failed (status -12)"
                | "Selected device is not connected and authorized."
        ),
        Ok(result) => {
            !result.success
                && result.exit_code == Some(127)
                && result.stdout.is_empty()
                && result.stderr.contains("/data/voboost/voboost-inject")
                && result.stderr.contains("not found")
        }
    }
}

async fn retry_cluster_android_reply<E, EF, W, WF>(
    mut execute: E,
    mut wait_ready: W,
) -> Result<adb::CommandResult, String>
where
    E: FnMut() -> EF,
    EF: std::future::Future<Output = Result<adb::CommandResult, String>>,
    W: FnMut() -> WF,
    WF: std::future::Future<Output = Result<(), String>>,
{
    for _ in 0..2 {
        let result = execute().await;
        if !cluster_android_interrupted(&result) {
            return result;
        }
        wait_ready().await?;
    }
    execute().await
}

async fn wait_for_cluster_android(app: &AppHandle, serial: &DeviceSerial) -> Result<(), String> {
    let budget = crate::device_core::WaitBudget::new();
    logger::log(
        "INFO",
        "Waiting for Android to reconnect and finish starting",
    );
    while let Some(remaining) = budget.remaining() {
        if prepare_connection_with_budget(app, serial, budget, None, 1)
            .await
            .is_ok()
        {
            if let Ok(result) = adb::execute_operation_bounded(
                app.clone(),
                AdbOperation::WaitBootCompleted,
                Some(serial.clone()),
                remaining.min(std::time::Duration::from_secs(30)),
            )
            .await
            {
                if result.success && result.stderr.is_empty() {
                    canonical_boot_id(&result.stdout)?;
                    return Ok(());
                }
            }
        }
        if let Some(pause) = budget.pause() {
            tokio::time::sleep(pause).await;
        }
    }
    Err("Android did not become ready after the Cluster reboot; pairing retained".into())
}

async fn cluster_uninstall_export(
    app: &AppHandle,
    serial: &DeviceSerial,
) -> Result<adb::CommandResult, String> {
    let result = retry_cluster_android_reply(
        || {
            adb::execute_operation(
                app.clone(),
                AdbOperation::ClusterUninstallExport,
                Some(serial.clone()),
            )
        },
        || wait_for_cluster_android(app, serial),
    )
    .await?;
    if result.success {
        return Ok(result);
    }
    let mut recovery = adb::execute_operation(
        app.clone(),
        AdbOperation::ClusterRecoveryExport,
        Some(serial.clone()),
    )
    .await?;
    if !recovery.success {
        if recovery.exit_code == Some(71) {
            return Ok(result);
        }
        return Err(observation_failure(
            "offline-cluster-recovery-export",
            &recovery,
        ));
    }
    let pairing = UninstallHostPairing::capture(app, serial)?;
    let authority = crate::cluster_uninstall::Export::parse_recovery(
        recovery.stdout.as_bytes(),
        pairing
            .identity
            .as_ref()
            .ok_or("retained Cluster pairing missing for offline recovery")?,
        pairing
            .android_public_key
            .as_ref()
            .ok_or("retained Android key missing for offline recovery")?,
    )?;
    recovery.stdout = serde_json::to_string(&authority).map_err(|error| error.to_string())? + "\n";
    Ok(recovery)
}

async fn continue_cluster_uninstall(
    app: &AppHandle,
    serial: &DeviceSerial,
) -> Result<bool, String> {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(60);
    let authority = loop {
        let result = cluster_uninstall_export(app, serial).await?;
        if !result.success {
            // The native root guard still owns recovery admission. No host
            // receipt or authority is fabricated when a damaged daemon cannot export.
            return Ok(false);
        }
        let pairing = UninstallHostPairing::capture(app, serial)?;
        let authority = match pairing.identity.as_ref() {
            Some(identity) => crate::cluster_uninstall::Export::parse_before_admission(
                result.stdout.as_bytes(),
                identity,
            )?,
            None => {
                crate::cluster_uninstall::Export::parse_without_pairing(result.stdout.as_bytes())?
            }
        };
        match authority.state.as_str() {
            "absent" | "not-requested" => return Ok(false),
            "restored" | "completed" => break authority,
            "pending" if tokio::time::Instant::now() < deadline => {
                let pairing = app
                    .path()
                    .app_data_dir()
                    .map_err(|_| "cannot resolve retained Cluster authority")?
                    .join("cluster-pairing")
                    .join(hex::encode(Sha256::digest(serial.as_str().as_bytes())));
                match std::fs::symlink_metadata(pairing) {
                    Ok(_) => break authority,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
                    Err(_) => return Err("cannot inspect retained Cluster authority".into()),
                }
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
            _ => return Err("Cluster startup restoration is pending; pairing retained".into()),
        }
    };
    #[cfg(all(target_os = "macos", voboost_native_adb))]
    {
        use std::sync::{
            atomic::{AtomicBool, Ordering},
            Arc,
        };
        let pairing_directory = app
            .path()
            .app_data_dir()
            .map_err(|_| "cannot resolve retained Cluster authority")?
            .join("cluster-pairing")
            .join(hex::encode(Sha256::digest(serial.as_str().as_bytes())));
        let (_, _, profile) = crate::cluster_pairing::resume_recorded(
            &cluster_pairing_profile(None),
            &pairing_directory,
        )?;

        let worker_app = app.clone();
        let accept_app = app.clone();
        let worker_serial = serial.clone();
        let accept_serial = serial.clone();
        let provisional = if matches!(authority.state.as_str(), "pending" | "restored") {
            let provisional_result = retry_empty_cluster_reply(
                || {
                    adb::execute_binary_operation(
                        app.clone(),
                        AdbOperation::ClusterUninstallProvisionalExport,
                        serial.clone(),
                        65536,
                    )
                },
                |result| {
                    !result.success
                        && result.exit_code == Some(1)
                        && result.stdout.is_empty()
                        && result.stderr.is_empty()
                },
            )
            .await?;
            if !provisional_result.success {
                return Err("Cluster provisional receipt export failed; pairing retained".into());
            }
            if provisional_result.stdout.is_empty() {
                None
            } else {
                let bytes = provisional_result.stdout;
                if authority.state == "pending" {
                    authority.verify_pending_absence(&bytes)?;
                } else {
                    authority.verify_receipt(&bytes)?;
                }
                Some(bytes)
            }
        } else {
            None
        };
        let keys = app
            .path()
            .home_dir()
            .map_err(|_| "native ADB keys unavailable")?
            .join(".android");
        let runtime = tokio::runtime::Handle::current();
        let cancelled = Arc::new(AtomicBool::new(false));
        struct Cancellation(Arc<AtomicBool>);
        impl Drop for Cancellation {
            fn drop(&mut self) {
                self.0.store(true, Ordering::Release);
            }
        }
        let _cancellation = Cancellation(Arc::clone(&cancelled));
        tokio::task::spawn_blocking(move || -> Result<(), String> {
            let product = PackagedProduct::open_current()?;
            let send_receipt = |operation: AdbOperation, receipt: &[u8]| -> Result<(), String> {
                if authority.state == "pending" {
                    authority.verify_pending_absence(receipt)?;
                } else {
                    authority.verify_receipt(receipt)?;
                }
                runtime.block_on(async {
                    let provisional =
                        matches!(operation, AdbOperation::ClusterUninstallProvisional);
                    let sha = hex::encode(Sha256::digest(receipt));
                    let result = retry_cluster_android_reply(
                        || {
                            retry_empty_cluster_reply(
                                || {
                                    adb::execute_stream_operation(
                                        accept_app.clone(),
                                        operation.clone(),
                                        accept_serial.clone(),
                                        Box::new(std::io::Cursor::new(receipt.to_vec())),
                                        receipt.len() as u64,
                                        &sha,
                                    )
                                },
                                |result| {
                                    !result.success
                                        && result.exit_code == Some(1)
                                        && result.stdout.is_empty()
                                        && result.stderr.is_empty()
                                },
                            )
                        },
                        || wait_for_cluster_android(&accept_app, &accept_serial),
                    )
                    .await?;
                    if result.success {
                        if provisional
                            && serde_json::from_str::<serde_json::Value>(&result.stdout).ok()
                                != Some(serde_json::json!({"schemaVersion":1,"retained":true}))
                        {
                            return Err(
                                "Cluster provisional receipt retention was not acknowledged".into(),
                            );
                        }
                        Ok(())
                    } else {
                        Err(command_failure(&result))
                    }
                })
            };
            macro_rules! recover_pending {
                ($transport:expr, $observer:expr, $predecessor:expr) => {
                    crate::cluster_bootstrap::recover_uninstall(
                        product.verified(),
                        $observer,
                        $predecessor,
                        $transport,
                        &profile,
                        &pairing_directory,
                        &authority,
                        provisional.as_deref(),
                        |pairing| {
                            runtime.block_on(provision_or_retain_android_cluster(
                                &accept_app,
                                &accept_serial,
                                pairing,
                                &authority,
                            ))
                        },
                        || {
                            runtime.block_on(async {
                                let result =
                                    cluster_uninstall_export(&accept_app, &accept_serial).await?;
                                if !result.success {
                                    return Err(command_failure(&result));
                                }
                                crate::cluster_uninstall::Export::parse(result.stdout.as_bytes())
                            })
                        },
                        |receipt| send_receipt(AdbOperation::ClusterUninstallProvisional, receipt),
                        |receipt| send_receipt(AdbOperation::ClusterUninstallFinalize, receipt),
                    )?
                };
            }
            #[cfg(voboost_native_adb)]
            {
                let _ = worker_app;
                let mut transport = crate::cluster_bootstrap::NativeTransport::new(
                    &keys,
                    &worker_serial,
                    cancelled,
                );
                if authority.state == "pending" {
                    if crate::adb::is_emulator() {
                        let predecessor = recovery_observer::predecessor()?;
                        if let Some(observer) = recovery_observer::open()? {
                            recover_pending!(&mut transport, &observer, predecessor.as_ref());
                        } else {
                            recover_pending!(&mut transport, product.verified(), None);
                        }
                    } else {
                        recover_pending!(&mut transport, product.verified(), None);
                    }
                } else if authority.state == "completed" {
                    crate::cluster_bootstrap::finish_or_absent(
                        &mut transport,
                        authority.request_field("transactionId")?,
                    )?;
                } else {
                    crate::cluster_bootstrap::finalize_uninstall(
                        product.verified(),
                        &mut transport,
                        &authority,
                        provisional.as_deref(),
                        |receipt| send_receipt(AdbOperation::ClusterUninstallProvisional, receipt),
                        |receipt| send_receipt(AdbOperation::ClusterUninstallFinalize, receipt),
                    )?;
                }
            }
            Ok(())
        })
        .await
        .map_err(|_| "Cluster uninstall worker failed; pairing retained")??;
        Ok(true)
    }
    #[cfg(not(all(target_os = "macos", voboost_native_adb)))]
    {
        let _ = authority;
        Err("Cluster uninstall requires the native supported transport; pairing retained".into())
    }
}

async fn retry_absent_policy_with_stock_boot(
    app: &AppHandle,
    serial: &DeviceSerial,
    allow_policy_reboot: bool,
) -> Result<Option<UninstallOutcome>, String> {
    // An inspection failure may mean a damaged installed daemon. Preserve
    // existing partial-product recovery unless absence is positively proven.
    let installed = match adb::execute_operation(
        app.clone(),
        AdbOperation::InspectInstalled,
        Some(serial.clone()),
    )
    .await
    {
        Ok(value) if value.success => value,
        Ok(value) => {
            logger::log(
                "DEBUG",
                &format!(
                    "Android absence preflight could not inspect the installed state (exit {:?}, stdout bytes {}, stderr bytes {})",
                    value.exit_code,
                    value.stdout.len(),
                    value.stderr.len()
                ),
            );
            return Ok(None);
        }
        Err(error) => {
            logger::log(
                "DEBUG",
                &format!(
                    "Android absence preflight transport failed: {}",
                    bounded_admission_text(&error)
                ),
            );
            return Ok(None);
        }
    };
    match crate::device_core::installed_state(
        installed.stdout.as_bytes(),
        env!("VOBOOST_PRODUCT_VERSION"),
        None,
    ) {
        Ok(crate::device_core::InstalledState::Absent { .. }) => {}
        Ok(_) => return Ok(None),
        Err(error) => {
            logger::log(
                "DEBUG",
                &format!("Android absence preflight rejected installed inspection: {error}"),
            );
            return Ok(None);
        }
    }
    let observation =
        read_only_operation_bounded(app, serial, AdbOperation::ObserveUninstallAbsence, None)
            .await
            .map_err(ObservationFailure::message)?;
    let first = parse_uninstall_absence(observation.stdout.as_bytes())?;
    match absence_decision(&first) {
        AbsenceDecision::Complete => {
            return Ok(Some(UninstallOutcome::AlreadyAbsent(
                UninstallAlreadyAbsent::new(first.boot_id),
            )));
        }
        AbsenceDecision::Failed(reason) => logger::log("DEBUG", &reason),
    }
    if first
        .checks
        .iter()
        .any(|check| check.name == "root" && check.absent)
        && first
            .checks
            .iter()
            .any(|check| check.name == "localization-overlays" && !check.absent)
    {
        let details = observation
            .stderr
            .lines()
            .filter(|line| {
                line.starts_with("overlay present:") || line.starts_with("overlay unknown:")
            })
            .collect::<Vec<_>>()
            .join("; ");
        return Err(format!(
            "Android localization-overlays absence unproved with no retained product root: {}",
            bounded_admission_text(&details)
        ));
    }
    if !crate::device_core::already_absent_only_policy_unproven(observation.stdout.as_bytes())? {
        return Ok(None);
    }
    if !allow_policy_reboot {
        return Err("QNX absence unknown: no retained signed removal proof and no protected stock observation route; Android policy remains unproved".into());
    }
    // This operation briefly changes enforcement to read the loaded policy;
    // it must use normal execution, never the read-only reconnect channel.
    let direct = adb::execute_operation(
        app.clone(),
        AdbOperation::ObserveCleanInstallAbsence,
        Some(serial.clone()),
    )
    .await?;
    if !direct.success {
        return Err(observation_failure(
            "observe-clean-install-absence",
            &direct,
        ));
    }
    if let Some(receipt) = crate::device_core::clean_install_absence(direct.stdout.as_bytes())? {
        logger::log("INFO", "Stock system verified without restarting Android");
        return Ok(Some(UninstallOutcome::AlreadyAbsent(
            UninstallAlreadyAbsent::new(receipt.boot_id),
        )));
    }
    logger::log(
        "INFO",
        "Only policy remains unproved; capturing stock policy inputs",
    );
    let metadata = adb::execute_operation(
        app.clone(),
        AdbOperation::ReadCurrentBootPolicyInputs,
        Some(serial.clone()),
    )
    .await?;
    if !metadata.success {
        return Err(observation_failure(
            "read-current-boot-policy-inputs",
            &metadata,
        ));
    }
    let mut policy =
        crate::policy_recovery::BootPolicy::capture_current(metadata.stdout.as_bytes())?;
    let cil = adb::execute_operation(
        app.clone(),
        AdbOperation::ReadBootPolicyInputs,
        Some(serial.clone()),
    )
    .await?;
    if !cil.success {
        return Err(observation_failure("read-boot-policy-inputs", &cil));
    }
    policy.capture_cil(cil.stdout.as_bytes())?;
    let prior = read_current_boot_id(app, serial, None).await?;
    // The only device change is an ordinary reboot; policy remains Enforcing.
    logger::log(
        "INFO",
        "Stock policy inputs verified; restarting to prove the original policy",
    );
    let reboot =
        adb::execute_operation(app.clone(), AdbOperation::Reboot, Some(serial.clone())).await?;
    if !reboot.success {
        return Err(observation_failure("reboot", &reboot));
    }
    wait_for_new_boot_bounded(app, serial, &prior).await?;
    let result = read_only_operation_bounded(
        app,
        serial,
        AdbOperation::ObserveBootPolicyUninstallAbsence(policy),
        None,
    )
    .await
    .map_err(ObservationFailure::message)?;
    let observation = parse_uninstall_absence(result.stdout.as_bytes())?;
    if observation.boot_id == prior {
        return Err("already-absent policy proof did not cross a boot boundary".into());
    }
    match absence_decision(&observation) {
        AbsenceDecision::Complete => {
            logger::log(
                "INFO",
                "Fresh stock boot verified; all absence checks passed",
            );
            Ok(Some(UninstallOutcome::AlreadyAbsent(
                UninstallAlreadyAbsent::new(observation.boot_id),
            )))
        }
        AbsenceDecision::Failed(error) => Err(error),
    }
}

async fn finish_retained_cluster_removal(
    app: &AppHandle,
    serial: &DeviceSerial,
    android: &UninstallAndroidClean,
) -> Result<UninstallOutcome, String> {
    if !continue_cluster_uninstall(app, serial).await? {
        return Err("signed QNX removal confirmation is not available".into());
    }
    let completion = read_recovery_completion(app, serial)
        .await?
        .ok_or("completed QNX recovery is no longer available")?;
    if !completion.matches_android_cleanup(&android.transaction_id, &android.boot_id) {
        return Err("retained Cluster completion belongs to another Android removal".into());
    }
    emergency_uninstall_with_cluster(app, serial, Some(completion)).await
}

async fn read_recovery_completion(
    app: &AppHandle,
    serial: &DeviceSerial,
) -> Result<Option<crate::cluster_uninstall::RecoveryCompletion>, String> {
    let authority = adb::execute_operation(
        app.clone(),
        AdbOperation::ClusterRecoveryExport,
        Some(serial.clone()),
    )
    .await?;
    if !authority.success {
        return if authority.exit_code == Some(71) {
            Ok(None)
        } else {
            Err(observation_failure(
                "completed-cluster-recovery",
                &authority,
            ))
        };
    }
    let report = read_only_operation_bounded(app, serial, AdbOperation::InspectOperation, None)
        .await
        .map_err(ObservationFailure::message)?;
    let operation = crate::operation_lifecycle::operation_report(report.stdout.as_bytes())?;
    let ready_boot = wait_for_new_boot_bounded(app, serial, &operation.boot_id).await?;
    let absence = adb::execute_operation(
        app.clone(),
        AdbOperation::ObserveEmergencyUninstallAbsence,
        Some(serial.clone()),
    )
    .await?;
    if !absence.success {
        return Err(observation_failure("completed-recovery-android", &absence));
    }
    let observation = parse_uninstall_absence(absence.stdout.as_bytes())?;
    if observation.boot_id != ready_boot {
        return Err("completed recovery crossed Android boot".into());
    }
    let receipt = adb::execute_binary_operation(
        app.clone(),
        AdbOperation::ClusterUninstallProvisionalExport,
        serial.clone(),
        65536,
    )
    .await?;
    if !receipt.success {
        return Err("completed QNX receipt could not be read; recovery retained".into());
    }
    let pairing = UninstallHostPairing::capture(app, serial)?;
    crate::cluster_uninstall::RecoveryCompletion::authenticate(
        authority.stdout.as_bytes(),
        &receipt.stdout,
        report.stdout.as_bytes(),
        absence.stdout.as_bytes(),
        pairing
            .identity
            .as_ref()
            .ok_or("completed recovery pairing absent")?,
        pairing
            .android_public_key
            .as_ref()
            .ok_or("completed recovery Android key absent")?,
    )
    .map(Some)
}

async fn emergency_uninstall(
    app: &AppHandle,
    serial: &DeviceSerial,
) -> Result<UninstallOutcome, String> {
    emergency_uninstall_with_cluster(app, serial, None).await
}

async fn emergency_uninstall_with_cluster(
    app: &AppHandle,
    serial: &DeviceSerial,
    completion: Option<crate::cluster_uninstall::RecoveryCompletion>,
) -> Result<UninstallOutcome, String> {
    prepare_connection_bounded(app, serial, None).await?;
    let mut prior_boot = read_current_boot_id(app, serial, None).await?;
    logger::log(
        "INFO",
        "Preparing writable system partitions for emergency removal",
    );
    // Some OEMs deny the first remount until SELinux is relaxed. ADB remains
    // the remount authority; do not fall back to a su-domain mount command.
    let first_remount = run_required(app, serial, AdbOperation::Remount).await;
    let cleaned = async {
        run_required(app, serial, AdbOperation::RelaxFirstPhase).await?;
        if first_remount.is_err() {
            run_required(app, serial, AdbOperation::Remount).await?;
        }
        if completion.is_none() {
            let admission = adb::execute_operation(
                app.clone(),
                AdbOperation::PrepareIconCacheRecovery,
                Some(serial.clone()),
            )
            .await?;
            if !admission.success {
                return Err(observation_failure(
                    "prepare-icon-cache-recovery",
                    &admission,
                ));
            }
            if crate::device_core::icon_cache_recovery_needs_reboot(admission.stdout.as_bytes())? {
                let _ =
                    adb::execute_operation(app.clone(), AdbOperation::Reboot, Some(serial.clone()))
                        .await;
                wait_for_new_boot_bounded(app, serial, &prior_boot).await?;
                prepare_connection_bounded(app, serial, None).await?;
                #[cfg(any(test, feature = "emulator-driver"))]
                if app
                    .state::<crate::LaunchOptions>()
                    .emulator_cache_recovery_acceptance
                {
                    #[cfg(any(test, feature = "emulator-driver"))]
                    crate::commands::emulator_check::admit_install_acceptance(app, serial).await?;
                    let boot = read_current_boot_id(app, serial, None).await?;
                    let identity =
                        crate::cache_recovery_acceptance::Identity::new(&prior_boot, &boot)?;
                    tauri::async_runtime::spawn_blocking(move || {
                        crate::cache_recovery_acceptance::hold(&identity)
                    })
                    .await
                    .map_err(|_| "cache recovery hold task failed")??;
                    #[cfg(any(test, feature = "emulator-driver"))]
                    crate::commands::emulator_check::admit_install_acceptance(app, serial).await?;
                    if read_current_boot_id(app, serial, None).await? != boot {
                        return Err("cache recovery acceptance crossed boot identity".into());
                    }
                }
                run_required(app, serial, AdbOperation::RelaxFirstPhase).await?;
                run_required(app, serial, AdbOperation::Remount).await?;
                prior_boot = read_current_boot_id(app, serial, None).await?;
                let ready = adb::execute_operation(
                    app.clone(),
                    AdbOperation::PrepareIconCacheRecovery,
                    Some(serial.clone()),
                )
                .await?;
                if !ready.success
                    || crate::device_core::icon_cache_recovery_needs_reboot(
                        ready.stdout.as_bytes(),
                    )?
                {
                    return Err(
                        "cache recovery reboot did not establish writer quiescence".to_string()
                    );
                }
            }
        }
        logger::log(
            "INFO",
            "Stopping Voboost, restoring the original SELinux policy and removing product files",
        );
        let backup = adb::execute_operation(
            app.clone(),
            AdbOperation::ReadPolicySidecarBackup,
            Some(serial.clone()),
        )
        .await?;
        if !backup.success {
            return Err(observation_failure("read-policy-sidecar-backup", &backup));
        }
        let policy = crate::policy_recovery::parse(backup.stdout.as_bytes())?;
        let operation = match completion {
            Some(completion) => AdbOperation::EmergencyRecoveryUninstall { policy, completion },
            None => match policy {
                Some(plan) => AdbOperation::EmergencyPolicyUninstall(plan),
                None => AdbOperation::EmergencyUninstall,
            },
        };
        run_required(app, serial, operation).await
    }
    .await;
    if let Err(error) = cleaned {
        let enforcement = run_required(app, serial, AdbOperation::EnforceSelinux).await;
        return Err(match enforcement {
            Ok(()) => error,
            Err(enforce) => format!("{error}; restoring Enforcing also failed: {enforce}"),
        });
    }
    logger::log(
        "INFO",
        "Emergency cleanup finished. Restarting the head unit to load its original policy",
    );
    // Disconnect during this command is expected; a changed boot is required.
    let _ = adb::execute_operation(app.clone(), AdbOperation::Reboot, Some(serial.clone())).await;
    if let Err(error) = wait_for_new_boot_bounded(app, serial, &prior_boot).await {
        let _ = run_required(app, serial, AdbOperation::EnforceSelinux).await;
        return Err(error);
    }
    run_required(app, serial, AdbOperation::EnforceSelinux).await?;
    let result = adb::execute_operation(
        app.clone(),
        AdbOperation::ObserveEmergencyUninstallAbsence,
        Some(serial.clone()),
    )
    .await?;
    if !result.success {
        return Err(observation_failure(
            AdbOperation::ObserveEmergencyUninstallAbsence.id(),
            &result,
        ));
    }
    let observation = parse_uninstall_absence(result.stdout.as_bytes())?;
    if observation.boot_id == prior_boot {
        return Err("Emergency removal did not cross a boot boundary".into());
    }
    match absence_decision(&observation) {
        AbsenceDecision::Complete => {
            logger::log("INFO", "Emergency removal verified: original policy active, Enforcing enabled and no Voboost remains");
            let mut absent = UninstallAlreadyAbsent::new(observation.boot_id);
            absent.state = "emergency-removed";
            Ok(UninstallOutcome::EmergencyRemoval(absent))
        }
        AbsenceDecision::Failed(error) => Err(error),
    }
}

fn progress_wait(progress: &mut crate::progress::Progress, reason: &str) {
    if let Some(message) = progress.wait(reason) {
        logger::log("INFO", &message);
    }
}

async fn read_install_progress(
    app: &AppHandle,
    serial: &DeviceSerial,
    progress: &mut crate::progress::Progress,
    transaction: &str,
) {
    match adb::execute_operation(
        app.clone(),
        AdbOperation::ReadInstallProgress,
        Some(serial.clone()),
    )
    .await
    {
        Ok(result) if result.success => {
            match progress.history(result.stdout.as_bytes(), transaction) {
                Ok(messages) => {
                    for message in messages {
                        logger::log("INFO", &message);
                    }
                    if let Some(value) = progress.milestone {
                        logger::milestone(value);
                    }
                }
                Err(reason) => logger::log(
                    "DEBUG",
                    &format!("Install history could not be read: {reason}"),
                ),
            }
        }
        _ => logger::log(
            "DEBUG",
            "Install history is unavailable during reconnection",
        ),
    }
}

async fn admission_with_progress(
    app: &AppHandle,
    serial: &DeviceSerial,
    command: AdbOperation,
    progress: &mut crate::progress::Progress,
    transaction: Option<&str>,
) -> Result<adb::CommandResult, String> {
    let install = matches!(
        command,
        AdbOperation::DeviceWorkflow(DeviceProgram::Install)
    );
    let admission = adb::execute_operation(app.clone(), command, Some(serial.clone()));
    tokio::pin!(admission);
    loop {
        tokio::select! {
            result = &mut admission => {
                if install { if let Some(transaction) = transaction { read_install_progress(app, serial, progress, transaction).await; } }
                return result;
            }
            _ = tokio::time::sleep(crate::device_core::DEVICE_WAIT_INTERVAL), if install && transaction.is_some() => {
                read_install_progress(app, serial, progress, transaction.expect("guarded transaction")).await;
            }
        }
    }
}

fn classify_foreign_observed_operation(
    requested: DeviceOperation,
    report: &DeviceReport,
) -> ForeignOperation {
    if report.outcome == DeviceOutcome::Complete {
        ForeignOperation::StaleComplete {
            reason: format!(
                "prior complete {} operation awaiting {} overwrite",
                operation_name(report.operation),
                operation_name(requested),
            ),
        }
    } else {
        ForeignOperation::Active
    }
}

fn observation_precedes_admission(
    requested: DeviceOperation,
    observation: &DeviceWorkflowStart,
) -> bool {
    requested == DeviceOperation::Uninstall
        && match observation {
            DeviceWorkflowStart::New => true,
            DeviceWorkflowStart::Existing(report) => {
                report.operation != requested && report.outcome == DeviceOutcome::Complete
            }
            DeviceWorkflowStart::UninstallAdmitted { .. } => false,
        }
}

async fn capture_uninstall_boot_policy(
    app: &AppHandle,
    serial: &DeviceSerial,
) -> Result<Option<crate::policy_recovery::BootPolicy>, String> {
    let authority = adb::execute_operation(
        app.clone(),
        AdbOperation::ReadPolicySidecarBackup,
        Some(serial.clone()),
    )
    .await?;
    if !authority.success {
        return Err(observation_failure(
            "read-policy-sidecar-backup",
            &authority,
        ));
    }
    let mut proof = crate::policy_recovery::parse(authority.stdout.as_bytes())?
        .and_then(|plan| plan.boot_policy());
    if let Some(policy) = &mut proof {
        let inventory = adb::execute_operation(
            app.clone(),
            AdbOperation::ReadBootPolicyInputs,
            Some(serial.clone()),
        )
        .await?;
        if !inventory.success {
            return Err(observation_failure("read-boot-policy-inputs", &inventory));
        }
        policy.capture_cil(inventory.stdout.as_bytes())?;
    }
    Ok(proof)
}

fn validate_admitted_uninstall(
    operation: DeviceOperation,
    authority: &crate::device_core::UninstallRequestedAuthority,
    expected_transaction: Option<&str>,
) -> Result<(), String> {
    if operation != DeviceOperation::Uninstall {
        return Err("uninstall admission cannot authorize another operation".into());
    }
    if expected_transaction.is_some_and(|expected| expected != authority.transaction_id) {
        return Err("device operation transaction differs from the expected transaction".into());
    }
    Ok(())
}

pub(crate) async fn run_device_workflow(
    app: &AppHandle,
    serial: &DeviceSerial,
    operation: DeviceOperation,
    start: DeviceWorkflowStart,
    expected_transaction: Option<&str>,
) -> Result<DeviceWorkflowResult, String> {
    let result = run_device_workflow_inner(
        app,
        serial,
        operation,
        start,
        expected_transaction,
        &mut false,
        false,
        &mut None,
    )
    .await;
    if operation == DeviceOperation::Install {
        if let Err(error) = result {
            return match run_required(app, serial, AdbOperation::EnforceSelinux).await {
                Ok(()) => Err(error),
                Err(enforce) => Err(format!("{error}; restoring Enforcing failed: {enforce}")),
            };
        }
    }
    result
}

async fn run_device_workflow_inner(
    app: &AppHandle,
    serial: &DeviceSerial,
    operation: DeviceOperation,
    start: DeviceWorkflowStart,
    expected_transaction: Option<&str>,
    qnx_verified: &mut bool,
    device_owns_removal: bool,
    removal_transaction: &mut Option<String>,
) -> Result<DeviceWorkflowResult, String> {
    if expected_transaction.is_some_and(|value| !is_transaction_id(value)) {
        return Err("expected device transaction id is invalid".to_string());
    }
    if let DeviceWorkflowStart::UninstallAdmitted {
        authority,
        boot_policy,
    } = start
    {
        validate_admitted_uninstall(operation, &authority, expected_transaction)?;
        *removal_transaction = Some(authority.transaction_id.clone());
        return complete_uninstall_externally(
            app,
            serial,
            authority.transaction_id,
            &authority.boot_id,
            boot_policy,
        )
        .await
        .map(UninstallOutcome::Receipt)
        .map(DeviceWorkflowResult::Uninstall);
    }
    let boot_policy = if operation == DeviceOperation::Uninstall {
        capture_uninstall_boot_policy(app, serial).await?
    } else {
        None
    };
    let mut observer = DeviceWorkflowObserver::new(operation);
    let mut progress = crate::progress::Progress::default();
    let mut last_uninstall_boot_id = None;
    let mut requested_authority: Option<crate::device_core::UninstallRequestedAuthority> = None;
    let mut transaction_id = expected_transaction.map(str::to_string);
    let mut last_accepted_report = None;
    let mut pending_retry_report = None;
    let mut init_owned = match start {
        DeviceWorkflowStart::UninstallAdmitted { .. } => {
            unreachable!("handled before workflow admission")
        }
        DeviceWorkflowStart::New => {
            // Idempotent already-absent path: when no operation is active and
            // this process never observed a prior uninstall transaction, prove
            // absence through the installed inspection and fixed absence
            // predicate without any device mutation. If Voboost is still
            // installed, fall through to the ordinary single-admission path.
            if operation == DeviceOperation::Uninstall {
                if let Some(already_absent) = observe_already_absent_externally(app, serial).await?
                {
                    return Ok(DeviceWorkflowResult::Uninstall(
                        UninstallOutcome::AlreadyAbsent(already_absent),
                    ));
                }
            }
            false
        }
        DeviceWorkflowStart::Existing(report) => {
            if transaction_id
                .as_deref()
                .is_some_and(|expected| expected != report.transaction_id)
            {
                return Err(
                    "device operation transaction differs from the expected transaction"
                        .to_string(),
                );
            }
            transaction_id = Some(report.transaction_id.clone());
            if operation == DeviceOperation::Uninstall {
                record_removal_transaction(&report, None, removal_transaction)?;
            }
            if operation == DeviceOperation::Uninstall {
                if let Some(authority) = &requested_authority {
                    authority.check_report(
                        &report.transaction_id,
                        &report.boot_id,
                        report.reboot_count,
                    )?;
                }
                last_uninstall_boot_id = Some(report.boot_id.clone());
            }
            let bytes = report_bytes(&report)?;
            last_accepted_report = Some(bytes.clone());
            match report.outcome {
                DeviceOutcome::Complete => {
                    observer.observe(&bytes)?;
                    if operation == DeviceOperation::Install {
                        read_install_progress(app, serial, &mut progress, &report.transaction_id)
                            .await;
                        run_preparation_required(
                            app, serial,
                            &Preparation::correlated(Context::Completion, None, Some(&report)),
                            AdbOperation::VerifyEnforcing,
                        ).await?;
                    }
                    return Ok(DeviceWorkflowResult::Device(report));
                }
                DeviceOutcome::Failed => {
                    observer.adopt_failed(&bytes)?;
                    pending_retry_report = Some(bytes);
                    false
                }
                DeviceOutcome::Running | DeviceOutcome::RebootRequired => {
                    observer.observe(&bytes)?;
                    true
                }
            }
        }
    };
    let mut budget = crate::device_core::WaitBudget::operation();
    let mut settling = false;
    let mut last_reason = "device admission did not publish operation.json".to_string();
    let mut admission_reason: Option<String> = None;
    let mut host_reboot_sequence: Option<u64> = None;
    let mut resource_resume_sequence = None;
    loop {
        if init_owned {
            let accepted = last_accepted_report
                .as_deref()
                .map(parse_device_report)
                .transpose()?;
            let preparation = (operation == DeviceOperation::Install).then(|| {
                let context = if accepted
                    .as_ref()
                    .is_some_and(|report| report.outcome == DeviceOutcome::RebootRequired)
                {
                    Context::PostReboot
                } else {
                    Context::Observation
                };
                Preparation::correlated(context, transaction_id.as_deref(), accepted.as_ref())
            });
            let result = match observe_operation_with_budget(
                app,
                serial,
                budget,
                preparation.as_ref(),
            )
            .await
            {
                Ok(result) => result,
                Err(ObservationFailure::Integrity(error)) => return Err(error),
                Err(error) => {
                    let error = error.message();
                    if error != "reconnect deadline expired" {
                        last_reason = error;
                    }
                    logger::log("DEBUG", &format!("Operation observation: {last_reason}"));
                    progress_wait(&mut progress, "Waiting for the head unit to reconnect; the operation will continue automatically");
                    if let Some(pause) = budget.pause() {
                        tokio::time::sleep(pause).await;
                        continue;
                    }
                    break;
                }
            };
            if operation == DeviceOperation::Uninstall
                && !device_owns_removal
                && requested_authority.is_some()
                && observer.observer.transaction_id().is_none()
            {
                // The root may wait for signed Cluster absence before publishing
                // the Android removal transaction. Advance its existing signed
                // handoff now; never redispatch the user request.
                if continue_cluster_uninstall(app, serial).await? {
                    *qnx_verified = true;
                }
            }
            let inspection = parse_operation_inspection(result.stdout.as_bytes())?;
            if let Some(authority) = requested_authority.as_ref().filter(|_| {
                observer.observer.transaction_id().is_none()
                    && observation_precedes_admission(operation, &inspection)
            }) {
                let admission =
                    inspect_uninstall_preparation_failure(app, serial, authority, budget).await?;
                if matches!(&inspection, DeviceWorkflowStart::New)
                    || admission == UninstallAdmissionObservation::Removed
                {
                    return complete_uninstall_externally(
                        app,
                        serial,
                        authority.transaction_id.clone(),
                        &authority.boot_id,
                        boot_policy.clone(),
                    )
                    .await
                    .map(UninstallOutcome::Receipt)
                    .map(DeviceWorkflowResult::Uninstall);
                }
            }
            match inspection {
                DeviceWorkflowStart::New
                    if operation == DeviceOperation::Uninstall
                        && observer.observer.transaction_id().is_some() =>
                {
                    let transaction_id = observer
                        .observer
                        .transaction_id()
                        .map(str::to_string)
                        .ok_or_else(|| {
                            "uninstall absence preceded correlated status".to_string()
                        })?;
                    let prior_boot_id = last_uninstall_boot_id
                        .as_deref()
                        .ok_or_else(|| "uninstall absence lacks prior boot identity".to_string())?;
                    return complete_uninstall_externally(
                        app,
                        serial,
                        transaction_id,
                        prior_boot_id,
                        boot_policy.clone(),
                    )
                    .await
                    .map(UninstallOutcome::Receipt)
                    .map(DeviceWorkflowResult::Uninstall);
                }
                DeviceWorkflowStart::New => {
                    last_reason = "typed operation absence was observed".to_string();
                    progress_wait(
                        &mut progress,
                        "Waiting for the device to publish its next operation stage; keeping the connection open",
                    );
                    if let Some(pause) = budget.pause() {
                        tokio::time::sleep(pause).await;
                        continue;
                    }
                    break;
                }
                DeviceWorkflowStart::Existing(_) => {}
                DeviceWorkflowStart::UninstallAdmitted { .. } => {
                    return Err(
                        "wire operation inspection cannot supply host uninstall admission".into(),
                    )
                }
            }
            let output = parse_device_output(result.stdout.as_bytes());
            let DeviceProgramOutput::Transaction(report) = output? else {
                return Err("successful device observation returned a failure report".to_string());
            };
            if report.operation != operation {
                // After admission the daemon may not have overwritten the
                // previous complete operation.json yet. A prior completed
                // install or restore is not a foreign active operation; wait
                // for the requested operation to appear. An active (running or
                // reboot-required) foreign operation is still a hard error.
                match classify_foreign_observed_operation(operation, &report) {
                    ForeignOperation::StaleComplete { reason } => {
                        last_reason = reason;
                        if let Some(pause) = budget.pause() {
                            tokio::time::sleep(pause).await;
                            continue;
                        }
                        break;
                    }
                    ForeignOperation::Active => {
                        return Err("device report operation changed".to_string())
                    }
                }
            }
            if operation == DeviceOperation::Uninstall {
                record_removal_transaction(
                    &report,
                    requested_authority.as_ref(),
                    removal_transaction,
                )?;
            }
            match transaction_id.as_deref() {
                Some(expected) if expected != report.transaction_id => {
                    return Err(
                        "device operation transaction changed during observation".to_string()
                    )
                }
                None => transaction_id = Some(report.transaction_id.clone()),
                Some(_) => {}
            }
            let bytes = report_bytes(&report)?;
            let duplicate = last_accepted_report.as_deref() == Some(bytes.as_slice());
            if operation == DeviceOperation::Install {
                read_install_progress(app, serial, &mut progress, &report.transaction_id).await;
            }
            if let Some(message) = progress.stage(
                &report.transaction_id,
                operation_name(report.operation),
                &report.phase,
                outcome_name(report.outcome),
                report.reboot_count,
                &report.boot_id,
                report.error.as_ref().map(|error| error.message.as_str()),
            ) {
                logger::log("INFO", &message);
                if let Some(value) = progress.milestone {
                    logger::milestone(value);
                }
            }
            if operation == DeviceOperation::Uninstall {
                last_uninstall_boot_id = Some(report.boot_id.clone());
            }
            if report.outcome == DeviceOutcome::Failed {
                if pending_retry_report.as_deref() == Some(bytes.as_slice()) {
                    if let Some(pause) = budget.pause() {
                        tokio::time::sleep(pause).await;
                        continue;
                    }
                    break;
                }
                let failed = observer.record(&bytes)?;
                return Err(failed.error.expect("validated failed report").message);
            }
            let (report, action) = observer.observe(&bytes)?;
            last_reason = format!(
                "last device phase {} ({:?}, sequence {}, reboot {})",
                report.phase, report.outcome, report.status_sequence, report.reboot_count
            );
            pending_retry_report = None;
            if !duplicate {
                last_accepted_report = Some(bytes);
                settling = false;
                budget = crate::device_core::WaitBudget::operation();
            }
            if report.operation == DeviceOperation::Uninstall
                && report.phase == "uninstall-absence-verify"
                && report.outcome == DeviceOutcome::RebootRequired
                && device_owns_removal
            {
                return complete_device_owned_removal(
                    app,
                    serial,
                    report.transaction_id.clone(),
                    &report.boot_id,
                    boot_policy.clone(),
                )
                .await
                .map(DeviceWorkflowResult::Uninstall);
            }
            match action {
                HostAction::Complete => {
                    if operation == DeviceOperation::Install {
                        run_preparation_required(
                            app, serial,
                            &Preparation::correlated(Context::Completion, None, Some(&report)),
                            AdbOperation::VerifyEnforcing,
                        ).await?;
                    }
                    return Ok(DeviceWorkflowResult::Device(Box::new(report)));
                }
                HostAction::ObserveAgain | HostAction::ReconnectThenObserve => {
                    if report.operation == DeviceOperation::Uninstall
                        && !device_owns_removal
                        && report.phase == "uninstall-app-remove"
                        && report.outcome == DeviceOutcome::RebootRequired
                        && resource_resume_sequence != Some(report.status_sequence)
                    {
                        if let Some(remaining) = budget.remaining() {
                            let operation =
                                AdbOperation::ResumeResourceUninstall(Box::new(report.clone()));
                            match adb::execute_operation_bounded(
                                app.clone(),
                                operation,
                                Some(serial.clone()),
                                remaining,
                            )
                            .await
                            {
                                Ok(result) if result.success && result.stderr.is_empty() => {
                                    match result.stdout.as_str() {
                                        "started\n" => {
                                            resource_resume_sequence = Some(report.status_sequence);
                                            logger::log("INFO", "Requested the Android init service to continue the retained uninstall");
                                        }
                                        "waiting\n" | "observe\n" => {}
                                        _ => {
                                            last_reason =
                                                "invalid Android uninstall resume response".into()
                                        }
                                    }
                                }
                                Ok(result) => {
                                    last_reason =
                                        observation_failure("resume-resource-uninstall", &result);
                                }
                                Err(error) => last_reason = error,
                            }
                        }
                    }
                    // A fresh install's first reboot is requested by the
                    // device-side driver while the kernel still runs the
                    // pristine (unpatched) base policy, which denies the su
                    // domain sys.powerctl set (proven against the OEM
                    // precompiled_sepolicy: su denied, adbd and shell
                    // allowed). The host-side adb reboot travels the adbd
                    // path and is permitted there, so issue it once per
                    // published statusSequence. Subsequent install restarts
                    // belong to init under the installed policy.
                    if matches!(action, HostAction::ReconnectThenObserve)
                        && host_reboot_relay(&report, device_owns_removal)
                        && host_reboot_sequence != Some(report.status_sequence)
                    {
                        if operation == DeviceOperation::Install {
                            run_required(app, serial, AdbOperation::EnforceSelinux).await?;
                        }
                        host_reboot_sequence = Some(report.status_sequence);
                        logger::log(
                            "DEBUG",
                            "relaying the device-requested reboot once for this sequence",
                        );
                        let _ = adb::execute_operation(
                            app.clone(),
                            AdbOperation::Reboot,
                            Some(serial.clone()),
                        )
                        .await;
                    }
                    progress_wait(&mut progress, "Waiting for the next device operation stage");
                    if let Some(pause) = budget.pause() {
                        tokio::time::sleep(pause).await;
                    } else {
                        break;
                    }
                    continue;
                }
            }
        }
        let mut command = if operation == DeviceOperation::Uninstall {
            AdbOperation::RequestDesktopUninstall
        } else {
            let program = match operation {
                DeviceOperation::Install => DeviceProgram::Install,
                DeviceOperation::Restore => DeviceProgram::Restore,
                DeviceOperation::Update | DeviceOperation::Uninstall => {
                    return Err("selected operation has no public device program".to_string())
                }
            };
            AdbOperation::DeviceWorkflow(program)
        };
        if operation == DeviceOperation::Install {
            let accepted = last_accepted_report
                .as_deref()
                .map(parse_device_report)
                .transpose()?;
            let context = if accepted.is_some() {
                Context::Retry
            } else {
                Context::Admission
            };
            let preparation =
                Preparation::correlated(context, transaction_id.as_deref(), accepted.as_ref());
            let bootstrap = accepted
                .as_ref()
                .is_none_or(|report| crate::device_core::install_bootstrap_phase(&report.phase));
            if bootstrap {
                prepare_write_access(app, serial, &preparation).await?;
            } else {
                let report = accepted
                    .as_ref()
                    .ok_or("installed install retry lacks accepted report")?;
                crate::device_core::installed_install_retry(&report.phase)?;
                if transaction_id.as_deref() != Some(report.transaction_id.as_str()) {
                    return Err("install retry transaction differs".into());
                }
                command = AdbOperation::StartInstalledInstall;
                prepare_connection_bounded(app, serial, Some(&preparation)).await?;
                run_preparation_required(app, serial, &preparation, AdbOperation::VerifyEnforcing).await?;
            }
        } else {
            prepare_connection_bounded(app, serial, None).await?;
        }
        if command == AdbOperation::StartInstalledInstall {
            let current = adb::execute_operation(
                app.clone(),
                AdbOperation::InspectOperation,
                Some(serial.clone()),
            )
            .await?;
            if !current.success {
                return Err(admission_failure(&current));
            }
            crate::device_core::require_unchanged_install_retry(
                last_accepted_report
                    .as_deref()
                    .ok_or("missing install retry report")?,
                current.stdout.as_bytes(),
                transaction_id
                    .as_deref()
                    .ok_or("missing install retry transaction")?,
            )?;
        }
        let result = admission_with_progress(
            app,
            serial,
            command,
            &mut progress,
            transaction_id.as_deref(),
        )
        .await;
        if operation == DeviceOperation::Install {
            if let Ok(result) = &result {
                if matches!(result.exit_code, Some(126 | 127)) {
                    return Err(format!(
                        "The installation driver could not start: {}",
                        admission_failure(result)
                    ));
                }
            }
        }
        if operation == DeviceOperation::Uninstall {
            if let Ok(result) = &result {
                if !result.success {
                    return Err(admission_failure(result));
                }
                requested_authority =
                    crate::device_core::uninstall_requested_authority(result.stdout.as_bytes())
                        .map_err(removal_observation_rejected)?;
                if removal_transaction.is_none() {
                    *removal_transaction = requested_authority
                        .as_ref()
                        .map(|authority| authority.transaction_id.clone());
                }
                if let (Some(authority), Some(_)) =
                    (&requested_authority, observer.observer.transaction_id())
                {
                    let report = parse_device_report(
                        last_accepted_report
                            .as_deref()
                            .ok_or("uninstall report missing")?,
                    )?;
                    record_removal_transaction(&report, Some(authority), removal_transaction)?;
                }
                logger::log("INFO", "Uninstall request published; daemon service start requested; waiting for the device to accept removal");
            }
        }
        logger::log(
            "DEBUG",
            "device admission sent; waiting for the device to publish operation.json",
        );
        if !init_owned {
            if let Ok(result) = &result {
                if let Some(error) = definitive_admission_failure(result, operation) {
                    return Err(error);
                }
            }
            last_reason = match result {
                Ok(result) if result.success => {
                    "device admission returned before publishing operation.json".to_string()
                }
                Ok(result) => admission_failure(&result),
                Err(error) => error,
            };
            logger::log(
                "INFO",
                &format!(
                    "Device {} admission returned: {}; observing durable operation without replay",
                    operation_name(operation),
                    last_reason
                ),
            );
            admission_reason = Some(last_reason.clone());
            budget = crate::device_core::WaitBudget::operation();
            settling = true;
            // The first no-argument invocation only admits/bootstrap the
            // transaction. From this point through terminal state Android init
            // is the sole executor; desktop observes operation.json.
            init_owned = true;
            continue;
        }
    }
    let context = if settling {
        "device admission reconnect deadline expired"
    } else {
        "operation observation reconnect deadline expired"
    };
    Err(match admission_reason {
        Some(admission) if admission != last_reason => {
            format!("{context}: {last_reason}; initial admission: {admission}")
        }
        _ => format!("{context}: {last_reason}"),
    })
}

async fn observe_operation_with_budget(
    app: &AppHandle,
    serial: &DeviceSerial,
    budget: crate::device_core::WaitBudget,
    preparation: Option<&Preparation>,
) -> Result<adb::CommandResult, ObservationFailure> {
    prepare_connection_with_budget(app, serial, budget, preparation, 1)
        .await
        .map_err(ObservationFailure::Reconnect)?;
    let remaining = budget
        .remaining()
        .ok_or_else(|| ObservationFailure::Reconnect("reconnect deadline expired".to_string()))?;
    let result = adb::execute_operation_bounded(
        app.clone(),
        AdbOperation::InspectOperation,
        Some(serial.clone()),
        remaining,
    )
    .await
    .map_err(ObservationFailure::Read)?;
    if result.success {
        Ok(result)
    } else {
        let failure = observation_failure(AdbOperation::InspectOperation.id(), &result);
        Err(if operation_integrity_failure(&result) {
            ObservationFailure::Integrity(failure)
        } else {
            ObservationFailure::Read(failure)
        })
    }
}

async fn prepare_write_access(
    app: &AppHandle,
    serial: &DeviceSerial,
    preparation: &Preparation,
) -> Result<(), String> {
    install_preparation::write_access(
        preparation,
        serial,
        |operation, remaining| preparation_operation(app, serial, operation, remaining),
        tokio::time::sleep,
        install_preparation::log_receipt,
    )
    .await
}

async fn prepare_connection_bounded(
    app: &AppHandle,
    serial: &DeviceSerial,
    preparation: Option<&Preparation>,
) -> Result<(), String> {
    if let Some(preparation) = preparation {
        return install_preparation::connection(
            preparation,
            serial,
            &mut |operation, remaining| preparation_operation(app, serial, operation, remaining),
            &mut tokio::time::sleep,
            &mut install_preparation::log_receipt,
        )
        .await;
    }
    let budget = crate::device_core::WaitBudget::new();
    let mut last_reason = "selected device did not reconnect".to_string();
    for attempt in 0..30 {
        let mut failed = false;
        for operation in [
            AdbOperation::WaitForDevice,
            AdbOperation::Root,
            AdbOperation::WaitForDevice,
        ] {
            let Some(remaining) = budget.remaining() else {
                failed = true;
                last_reason = "reconnect deadline expired".to_string();
                break;
            };
            match adb::execute_operation_bounded(
                app.clone(),
                operation.clone(),
                Some(serial.clone()),
                remaining,
            )
            .await
            {
                Ok(result) if result.success => {}
                Ok(result) => {
                    last_reason = observation_failure(operation.id(), &result);
                    failed = true;
                    break;
                }
                Err(error) => {
                    last_reason = error;
                    failed = true;
                    break;
                }
            }
        }
        if !failed {
            return Ok(());
        }
        if attempt < 29 {
            if let Some(pause) = budget.pause() {
                tokio::time::sleep(pause).await;
            } else {
                break;
            }
        }
    }
    Err(format!(
        "The selected head unit did not reconnect. Reconnect its USB cable and rerun the same command to resume: {last_reason}"
    ))
}

async fn observe_operation_bounded(
    app: &AppHandle,
    serial: &DeviceSerial,
    preparation: Option<&Preparation>,
) -> Result<adb::CommandResult, ObservationFailure> {
    read_only_operation_bounded(app, serial, AdbOperation::InspectOperation, preparation).await
}

fn authorize_read_only_reconnect(operation: &AdbOperation) -> Result<(), ObservationFailure> {
    if !matches!(
        operation,
        AdbOperation::InspectOperation
            | AdbOperation::InspectUpdateProposal(_)
            | AdbOperation::InspectInstalled
            | AdbOperation::ReadBootId
            | AdbOperation::ObserveUninstallAbsence
            | AdbOperation::ObserveBootPolicyUninstallAbsence(_)
    ) {
        return Err(ObservationFailure::Reconnect(
            "operation is not authorized for read-only reconnect".to_string(),
        ));
    }
    Ok(())
}

async fn read_only_operation_bounded(
    app: &AppHandle,
    serial: &DeviceSerial,
    operation: AdbOperation,
    preparation: Option<&Preparation>,
) -> Result<adb::CommandResult, ObservationFailure> {
    authorize_read_only_reconnect(&operation)?;
    let budget = crate::device_core::WaitBudget::new();
    let mut last_reason = "operation observation did not run".to_string();
    let mut last_was_read = false;
    for attempt in 0..30 {
        if let Err(error) =
            prepare_connection_with_budget(app, serial, budget, preparation, attempt + 1).await
        {
            last_reason = error;
            last_was_read = false;
        } else if let Some(remaining) = budget.remaining() {
            match adb::execute_operation_bounded(
                app.clone(),
                operation.clone(),
                Some(serial.clone()),
                remaining,
            )
            .await
            {
                Ok(result) if result.success => return Ok(result),
                Ok(result) => {
                    let failure = observation_failure(operation.id(), &result);
                    if matches!(operation, AdbOperation::InspectOperation)
                        && operation_integrity_failure(&result)
                    {
                        return Err(ObservationFailure::Integrity(failure));
                    }
                    last_reason = failure;
                    last_was_read = true;
                }
                Err(error) => {
                    last_reason = error;
                    last_was_read = true;
                }
            }
        }
        if attempt < 29 {
            if let Some(pause) = budget.pause() {
                tokio::time::sleep(pause).await;
            } else {
                break;
            }
        }
    }
    if last_was_read {
        Err(ObservationFailure::Read(format!(
            "operation observation reconnect deadline expired: {last_reason}"
        )))
    } else {
        Err(ObservationFailure::Reconnect(format!(
            "operation observation reconnect deadline expired: {last_reason}"
        )))
    }
}

enum ObservationFailure {
    Reconnect(String),
    Read(String),
    Integrity(String),
}

impl ObservationFailure {
    fn message(self) -> String {
        match self {
            Self::Reconnect(message) | Self::Read(message) | Self::Integrity(message) => message,
        }
    }
}

async fn prepare_connection_with_budget(
    app: &AppHandle,
    serial: &DeviceSerial,
    budget: crate::device_core::WaitBudget,
    preparation: Option<&Preparation>,
    attempt: u32,
) -> Result<(), String> {
    for operation in [
        AdbOperation::WaitForDevice,
        AdbOperation::Root,
        AdbOperation::WaitForDevice,
    ] {
        let remaining = budget
            .remaining()
            .ok_or_else(|| "reconnect deadline expired".to_string())?;
        let future = adb::execute_operation_bounded(
            app.clone(),
            operation.clone(),
            Some(serial.clone()),
            remaining,
        );
        let result = if let Some(preparation) = preparation {
            install_preparation::execute(
                preparation,
                serial,
                &operation,
                attempt,
                future,
                &mut install_preparation::log_receipt,
            )
            .await
        } else {
            future.await
        }?;
        if !result.success {
            return Err(observation_failure(operation.id(), &result));
        }
    }
    Ok(())
}

fn operation_metadata_diagnostic(stderr: &str) -> bool {
    if stderr == "inspect-operation stage=metadata\n" {
        return true;
    }
    let Some(value) = stderr
        .strip_prefix("inspect-operation stage=metadata\nmetadata=")
        .and_then(|value| value.strip_suffix('\n'))
    else {
        return false;
    };
    let fields: Vec<_> = value.split(':').collect();
    fields.len() == 5
        && fields
            .iter()
            .all(|field| !field.is_empty() && field.len() <= 20)
        && fields[..4]
            .iter()
            .all(|field| field.bytes().all(|byte| byte.is_ascii_digit()))
        && fields[4].bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn operation_integrity_failure(result: &adb::CommandResult) -> bool {
    !result.success
        && result.exit_code == Some(73)
        && result.stdout.is_empty()
        && result.stderr.lines().nth(1).is_some()
        && operation_metadata_diagnostic(&result.stderr)
}

pub(super) fn observation_failure(operation_id: &str, result: &adb::CommandResult) -> String {
    if operation_id != "inspect-operation" {
        return format!(
            "ADB {operation_id} failed (exit {:?}): {}",
            result.exit_code,
            command_failure(result)
        );
    }
    let class = match result.stderr.trim() {
        "" if result.stdout.trim().is_empty() => "empty",
        "error: closed" => "transport-closed",
        "error: device offline" => "transport-offline",
        "error: no devices/emulators found" => "transport-absent",
        _ if operation_metadata_diagnostic(&result.stderr) => "operation-metadata",
        "inspect-operation stage=read" => "operation-read",
        _ => "unrecognized",
    };
    let metadata = if operation_metadata_diagnostic(&result.stderr) {
        result
            .stderr
            .lines()
            .nth(1)
            .unwrap_or("metadata=unavailable")
    } else {
        "metadata=unavailable"
    };
    format!(
        "ADB {operation_id} failed (exit {:?}): class={class} {metadata} stdout_bytes={} stdout_sha256={} stderr_bytes={} stderr_sha256={}",
        result.exit_code,
        result.stdout.len(),
        hex::encode(Sha256::digest(result.stdout.as_bytes())),
        result.stderr.len(),
        hex::encode(Sha256::digest(result.stderr.as_bytes())),
    )
}

/// Proves Voboost is already absent without any device mutation. Returns
/// `Some(already_absent)` when the installed inspection confirms absence
/// and all Android surface checks pass. Returns `None` when Voboost is still
/// installed (including degraded/unknown management), so the caller falls
/// through to the ordinary single-admission uninstall path.
async fn observe_already_absent_externally(
    app: &AppHandle,
    serial: &DeviceSerial,
) -> Result<Option<UninstallAlreadyAbsent>, String> {
    prepare_connection_bounded(app, serial, None).await?;
    let installed = adb::execute_operation(
        app.clone(),
        AdbOperation::InspectInstalled,
        Some(serial.clone()),
    )
    .await?;
    if !installed.success {
        return Err("installed inspection failed before already-absent proof".to_string());
    }
    match crate::device_core::installed_state(
        installed.stdout.as_bytes(),
        env!("VOBOOST_PRODUCT_VERSION"),
        None,
    )? {
        crate::device_core::InstalledState::Absent { .. } => {}
        crate::device_core::InstalledState::Management { .. }
        | crate::device_core::InstalledState::Unknown { .. } => return Ok(None),
    }
    let result =
        read_only_operation_bounded(app, serial, AdbOperation::ObserveUninstallAbsence, None)
            .await
            .map_err(ObservationFailure::message)?;
    let observation = parse_uninstall_absence(result.stdout.as_bytes())?;
    match absence_decision(&observation) {
        AbsenceDecision::Complete => Ok(Some(UninstallAlreadyAbsent::new(observation.boot_id))),
        // Diagnostics: the failing run must show exactly which checks fired
        // and with which live device identity, or platform races stay
        // invisible from the host evidence.
        AbsenceDecision::Failed(error) => Err(format!(
            "{error}; absence observation: {}",
            serde_json::to_string(&observation).unwrap_or_else(|_| "unserializable".to_string())
        )),
    }
}

fn verified_android_cleanup(
    observation: UninstallAbsenceObservation,
    transaction_id: String,
    prior_boot_id: &str,
) -> Result<UninstallOutcome, String> {
    let mut bytes = serde_json::to_vec(&observation).map_err(|error| error.to_string())?;
    bytes.push(b'\n');
    let boot = crate::device_core::android_cleanup_boot(&bytes, prior_boot_id)?;
    Ok(UninstallOutcome::AndroidClean(UninstallAndroidClean {
        state: "android-clean",
        transaction_id,
        boot_id: boot,
        checks: observation
            .checks
            .into_iter()
            .filter(|check| check.name != "root")
            .map(|check| check.name)
            .collect(),
    }))
}

async fn complete_device_owned_removal(
    app: &AppHandle,
    serial: &DeviceSerial,
    transaction_id: String,
    prior_boot_id: &str,
    boot_policy: Option<crate::policy_recovery::BootPolicy>,
) -> Result<UninstallOutcome, String> {
    let ready_boot = wait_for_new_boot_bounded(app, serial, prior_boot_id).await?;
    let operation = boot_policy
        .map(AdbOperation::ObserveBootPolicyUninstallAbsence)
        .unwrap_or(AdbOperation::ObserveUninstallAbsence);
    let result = read_only_operation_bounded(app, serial, operation, None)
        .await
        .map_err(ObservationFailure::message)?;
    let observation = parse_uninstall_absence(result.stdout.as_bytes())?;
    if observation.boot_id != ready_boot {
        return Err("Android cleanup crossed the confirmed boot".into());
    }
    if matches!(absence_decision(&observation), AbsenceDecision::Complete) {
        return verified_uninstall_receipt(
            observation,
            transaction_id,
            prior_boot_id,
            &result.stderr,
        )
        .map(UninstallOutcome::Receipt);
    }
    let cleaned = verified_android_cleanup(observation, transaction_id, prior_boot_id)?;
    // The fallback reader admits only an inert recovery tree and authenticates
    // its original request against the retained desktop pairing.
    let recovery = cluster_uninstall_export(app, serial).await?;
    if !recovery.success {
        return Err(observation_failure("retained-cluster-recovery", &recovery));
    }
    let authority = crate::cluster_uninstall::Export::parse(recovery.stdout.as_bytes())?;
    if authority.state != "pending" {
        return Err("retained QNX recovery is not pending".into());
    }
    Ok(cleaned
        .with_pending_cluster("signed recovery request retained while QNX is unavailable".into()))
}

async fn complete_uninstall_externally(
    app: &AppHandle,
    serial: &DeviceSerial,
    transaction_id: String,
    prior_boot_id: &str,
    boot_policy: Option<crate::policy_recovery::BootPolicy>,
) -> Result<UninstallReceipt, String> {
    let ready_boot = wait_for_new_boot_bounded(app, serial, prior_boot_id).await?;
    let operation = boot_policy
        .map(AdbOperation::ObserveBootPolicyUninstallAbsence)
        .unwrap_or(AdbOperation::ObserveUninstallAbsence);
    let result = read_only_operation_bounded(app, serial, operation, None)
        .await
        .map_err(ObservationFailure::message)?;
    let observation = parse_uninstall_absence(result.stdout.as_bytes())?;
    if observation.boot_id != ready_boot {
        return Err("uninstall absence crossed the confirmed Android boot".into());
    }
    verified_uninstall_receipt(observation, transaction_id, prior_boot_id, &result.stderr)
}

fn verified_uninstall_receipt(
    observation: UninstallAbsenceObservation,
    transaction_id: String,
    prior_boot_id: &str,
    policy_witness: &str,
) -> Result<UninstallReceipt, String> {
    if observation.boot_id == prior_boot_id {
        return Err("uninstall absence was observed before the device-owned reboot".to_string());
    }
    match absence_decision(&observation) {
        AbsenceDecision::Complete => Ok(UninstallReceipt {
            transaction_id,
            boot_id: observation.boot_id,
            checks: observation
                .checks
                .into_iter()
                .map(|check| check.name)
                .collect(),
        }),
        // Diagnostics: the failing run must show exactly which checks fired
        // and with which live device identity, or platform races stay
        // invisible from the host evidence.
        AbsenceDecision::Failed(error) => Err(format!(
            "{error}; absence observation: {}; policy witness: {}",
            serde_json::to_string(&observation).unwrap_or_else(|_| "unserializable".to_string()),
            policy_witness.chars().take(1024).collect::<String>()
        )),
    }
}

async fn wait_for_new_boot_bounded(
    app: &AppHandle,
    serial: &DeviceSerial,
    prior_boot_id: &str,
) -> Result<String, String> {
    let budget = crate::device_core::WaitBudget::operation();
    let mut last_reason = "device boot identity did not change".to_string();
    loop {
        if let Err(error) = prepare_connection_with_budget(app, serial, budget, None, 1).await {
            last_reason = error;
        } else if let Some(remaining) = budget.remaining() {
            match adb::execute_operation_bounded(
                app.clone(),
                AdbOperation::ReadBootId,
                Some(serial.clone()),
                remaining,
            )
            .await
            {
                Ok(result) if result.success => match canonical_boot_id(&result.stdout) {
                    Ok(boot_id) if boot_id != prior_boot_id => {
                        while let Some(remaining) = budget.remaining() {
                            if let Ok(result) = adb::execute_operation_bounded(
                                app.clone(),
                                AdbOperation::WaitBootCompleted,
                                Some(serial.clone()),
                                remaining,
                            )
                            .await
                            {
                                if confirm_ready_boot(&result, boot_id)? {
                                    return Ok(boot_id.to_string());
                                }
                            }
                            if let Some(pause) = budget.pause() {
                                tokio::time::sleep(pause).await;
                            } else {
                                break;
                            }
                        }
                        last_reason = "fresh boot did not confirm Android service readiness".into();
                    }
                    Ok(_) => last_reason = "device boot identity has not changed".to_string(),
                    Err(error) => return Err(error),
                },
                Ok(result) => {
                    last_reason = observation_failure(AdbOperation::ReadBootId.id(), &result)
                }
                Err(error) => last_reason = error,
            }
        }
        {
            if let Some(pause) = budget.pause() {
                tokio::time::sleep(pause).await;
            } else {
                break;
            }
        }
    }
    Err(format!("uninstall reboot was not confirmed: {last_reason}"))
}

fn confirm_ready_boot(result: &adb::CommandResult, expected_boot: &str) -> Result<bool, String> {
    if !result.success || !result.stderr.is_empty() {
        return Ok(false);
    }
    let Ok(boot) = canonical_boot_id(&result.stdout) else {
        return Ok(false);
    };
    if boot != expected_boot {
        return Err("Android boot changed while waiting for service readiness".into());
    }
    Ok(true)
}

fn canonical_boot_id(stdout: &str) -> Result<&str, String> {
    let value = stdout
        .strip_suffix('\n')
        .ok_or_else(|| "device boot ID lacks its final newline".to_string())?;
    if !is_boot_id(value) || value.len() + 1 != stdout.len() {
        return Err("device boot ID is not canonical".to_string());
    }
    Ok(value)
}

async fn run_required(
    app: &AppHandle,
    serial: &DeviceSerial,
    operation: AdbOperation,
) -> Result<(), String> {
    let result = adb::execute_operation(app.clone(), operation, Some(serial.clone())).await?;
    if result.success {
        Ok(())
    } else {
        Err(command_failure(&result))
    }
}

async fn preparation_operation(
    app: &AppHandle,
    serial: &DeviceSerial,
    operation: AdbOperation,
    remaining: Option<std::time::Duration>,
) -> Result<adb::CommandResult, String> {
    match remaining {
        Some(remaining) => {
            adb::execute_operation_bounded(app.clone(), operation, Some(serial.clone()), remaining)
                .await
        }
        None => adb::execute_operation(app.clone(), operation, Some(serial.clone())).await,
    }
}

async fn run_preparation_required(
    app: &AppHandle,
    serial: &DeviceSerial,
    preparation: &Preparation,
    operation: AdbOperation,
) -> Result<(), String> {
    install_preparation::required(
        preparation,
        serial,
        operation,
        &mut |operation, remaining| preparation_operation(app, serial, operation, remaining),
        &mut install_preparation::log_receipt,
    )
    .await
}

pub(super) fn command_failure(result: &adb::CommandResult) -> String {
    if !result.stderr.trim().is_empty() {
        result.stderr.trim().to_string()
    } else if !result.stdout.trim().is_empty() {
        result.stdout.trim().to_string()
    } else {
        "ADB device workflow operation failed".to_string()
    }
}

// Only a strict canonical direct report is definitive. A process exit or
// transport error alone cannot prove that Android did not admit a transaction.
fn definitive_admission_failure(
    result: &adb::CommandResult,
    operation: DeviceOperation,
) -> Option<String> {
    match parse_device_output(result.stdout.as_bytes()) {
        Ok(DeviceProgramOutput::PreTransactionFailure(failure))
            if failure.operation == operation =>
        {
            logger::log(
                "INFO",
                &format!(
                    "Device {} rejected admission before creating a transaction: {}",
                    operation_name(operation),
                    failure.error.message
                ),
            );
            logger::log(
                "DEBUG",
                &format!(
                    "Device admission failure: operation={} failureType={} code={} exitCode={:?}",
                    operation_name(operation),
                    failure.failure_type,
                    failure.error.code,
                    result.exit_code
                ),
            );
            Some(failure.error.message)
        }
        Ok(DeviceProgramOutput::PreTransactionFailure(_)) => {
            Some("pre-transaction failure operation differs from admission".into())
        }
        _ => None,
    }
}

fn admission_failure(result: &adb::CommandResult) -> String {
    match parse_device_output(result.stdout.as_bytes()) {
        Ok(DeviceProgramOutput::PreTransactionFailure(failure)) => failure.error.message,
        Ok(DeviceProgramOutput::Transaction(report)) if report.outcome == DeviceOutcome::Failed => {
            report
                .error
                .map(|error| error.message)
                .unwrap_or_else(|| command_failure(result))
        }
        _ => command_failure(result),
    }
}

fn is_transaction_id(value: &str) -> bool {
    is_sha256(value)
}

fn is_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn is_installed_apk_path(value: &str) -> bool {
    value.starts_with("/data/app/")
        && value.ends_with("/base.apk")
        && value.len() <= 512
        && !value.bytes().any(|byte| byte.is_ascii_control())
        && value
            .split('/')
            .skip(1)
            .all(|component| !component.is_empty() && component != "." && component != "..")
}

pub(crate) fn operation_name(operation: DeviceOperation) -> &'static str {
    match operation {
        DeviceOperation::Install => "install",
        DeviceOperation::Update => "update",
        DeviceOperation::Restore => "restore",
        DeviceOperation::Uninstall => "uninstall",
    }
}

fn outcome_name(outcome: DeviceOutcome) -> &'static str {
    match outcome {
        DeviceOutcome::Running => "running",
        DeviceOutcome::RebootRequired => "reboot-required",
        DeviceOutcome::Complete => "complete",
        DeviceOutcome::Failed => "failed",
    }
}

fn report_status(report: &DeviceReport) -> crate::operation_lifecycle::Status<'_> {
    crate::operation_lifecycle::Status {
        operation: operation_name(report.operation),
        transaction_id: &report.transaction_id,
        phase: &report.phase,
        outcome: outcome_name(report.outcome),
        reboot_count: report.reboot_count,
        boot_id: &report.boot_id,
        status_sequence: report.status_sequence,
    }
}

pub(crate) fn is_phase(operation: DeviceOperation, value: &str) -> bool {
    let canonical = !value.is_empty()
        && value.len() <= 96
        && value.as_bytes()[0].is_ascii_lowercase()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        && value.starts_with(operation_name(operation))
        && value.as_bytes().get(operation_name(operation).len()) == Some(&b'-');
    canonical
        && crate::operation_lifecycle::phase_number(operation_name(operation), value).is_some()
}

#[cfg(test)]
fn update_phase_number(phase: &str) -> Option<u64> {
    crate::operation_lifecycle::phase_number("update", phase)
}

#[cfg(test)]
fn restore_phase_number(phase: &str) -> Option<u64> {
    crate::operation_lifecycle::phase_number("restore", phase)
}

#[cfg(test)]
fn install_status_sequence(phase: &str, outcome: DeviceOutcome) -> Option<u64> {
    device_status_sequence(DeviceOperation::Install, phase, outcome)
}

#[cfg(test)]
fn device_status_sequence(
    operation: DeviceOperation,
    phase: &str,
    outcome: DeviceOutcome,
) -> Option<u64> {
    crate::operation_lifecycle::status_sequence(
        operation_name(operation),
        phase,
        outcome_name(outcome),
    )
}

#[cfg(test)]
fn install_phase_number(phase: &str) -> Option<u64> {
    crate::operation_lifecycle::phase_number("install", phase)
}

fn is_error_code(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value.as_bytes()[0].is_ascii_lowercase()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

#[cfg(test)]
mod tests {
    #[test]
    fn partial_removal_retains_pairing_and_carries_verified_android_receipt() {
        let boot = "11111111-1111-4111-8111-111111111111";
        let outcome = UninstallOutcome::AlreadyAbsent(UninstallAlreadyAbsent::new(boot.into()))
            .with_pending_cluster("unavailable".into());
        assert_eq!(outcome.boot_id(), boot);
        let json = serde_json::to_value(&outcome).unwrap();
        assert_eq!(json["state"], "partial");
        assert_eq!(json["android"]["state"], "already-absent");
        assert_eq!(json["pendingDomains"][0], "cluster: unavailable");
        let retired = std::cell::Cell::new(false);
        assert!(retire_after_verified_uninstall(outcome, || {
            retired.set(true);
            Ok(())
        })
        .is_err());
        assert!(!retired.get());
    }

    #[tokio::test]
    async fn unpaired_removal_cleans_android_before_unavailable_cluster_is_reported() {
        let calls = std::cell::RefCell::new(Vec::new());
        let result = super::cleanup_then_verify_unpaired(
            || async {
                calls.borrow_mut().push("android");
                Ok(UninstallOutcome::AlreadyAbsent(
                    UninstallAlreadyAbsent::new("11111111-1111-4111-8111-111111111111".into()),
                ))
            },
            || async {
                calls.borrow_mut().push("qnx");
                Err("offline".to_string())
            },
        )
        .await;
        assert_eq!(*calls.borrow(), ["android", "qnx"]);
        let (outcome, evidence) = result.unwrap();
        assert!(matches!(evidence, CleanInstallQnx::Pending));
        let json = serde_json::to_value(outcome).unwrap();
        assert_eq!(json["state"], "partial");
        assert_eq!(json["pendingDomains"][0], "cluster: offline");
    }

    #[tokio::test]
    async fn failed_android_removal_is_not_reported_as_cleaned() {
        let result = super::cleanup_then_verify_unpaired::<_, _, _, _>(
            || async { Err("Android cleanup pending".to_string()) },
            || async { panic!("Android absence was not proved") },
        )
        .await;
        assert_eq!(result.err().unwrap(), "Android cleanup pending");
    }

    #[tokio::test]
    async fn absent_uninstall_program_does_not_wait_for_android_to_reboot() {
        let calls = std::cell::Cell::new(0);
        let result = read_uninstall_protocol(
            || {
                calls.set(calls.get() + 1);
                std::future::ready(Ok(adb::CommandResult {
                    success: false,
                    exit_code: Some(127),
                    stdout: String::new(),
                    stderr: "sh: /data/voboost/voboost-inject: not found".into(),
                }))
            },
            || std::future::ready(Err("unexpected readiness wait".into())),
        )
        .await
        .unwrap();
        assert_eq!(result, None);
        assert_eq!(calls.get(), 1);
    }

    #[tokio::test]
    async fn uninstall_protocol_waits_for_a_lost_usb_connection_before_reading_again() {
        let calls = std::cell::Cell::new(0);
        let waits = std::cell::Cell::new(0);
        let result = read_uninstall_protocol(
            || {
                calls.set(calls.get() + 1);
                std::future::ready(if calls.get() == 1 {
                    Err("native ADB transport failed (status -8)".into())
                } else {
                    Ok(adb::CommandResult {
                        success: true,
                        exit_code: Some(0),
                        stdout: "device-owned-v1 android\n".into(),
                        stderr: String::new(),
                    })
                })
            },
            || {
                waits.set(waits.get() + 1);
                std::future::ready(Ok(()))
            },
        )
        .await
        .unwrap();
        assert_eq!(result, Some(DeviceUninstallProtocol::Android));
        assert_eq!((calls.get(), waits.get()), (2, 1));
    }

    #[test]
    fn uninstall_protocol_only_falls_back_for_an_unsupported_or_missing_installed_program() {
        let mut reply = adb::CommandResult {
            success: true,
            exit_code: Some(0),
            stdout: format!(
                "device-owned-v1 cluster {} {} {}\n",
                "1".repeat(64),
                "2".repeat(64),
                "3".repeat(64)
            ),
            stderr: String::new(),
        };
        assert_eq!(
            parse_uninstall_protocol(&reply).unwrap(),
            Some(DeviceUninstallProtocol::Cluster(
                crate::cluster_pairing::Identity {
                    pair_id: "1".repeat(64),
                    authority_epoch: "2".repeat(64),
                    qnx_public_key: "3".repeat(64),
                }
            ))
        );
        reply.stdout = "device-owned-v1 android\n".into();
        assert_eq!(
            parse_uninstall_protocol(&reply).unwrap(),
            Some(DeviceUninstallProtocol::Android)
        );
        reply.stdout = "device-owned-v1 cluster\n".into();
        assert!(parse_uninstall_protocol(&reply).is_err());
        reply.stdout = "device-owned-v2 cluster\n".into();
        assert!(parse_uninstall_protocol(&reply).is_err());
        reply.success = false;
        reply.stdout.clear();
        for code in [2, 127] {
            reply.exit_code = Some(code);
            assert_eq!(parse_uninstall_protocol(&reply).unwrap(), None);
        }
        reply.exit_code = Some(1);
        assert!(parse_uninstall_protocol(&reply).is_err());
        reply.exit_code = Some(126);
        reply.stderr = "sh: /data/voboost/voboost-inject: Permission denied".into();
        assert!(parse_uninstall_protocol(&reply).is_err());
    }

    #[tokio::test]
    async fn cluster_android_handoff_waits_after_disconnect_and_missing_helper() {
        let replies = std::cell::RefCell::new(std::collections::VecDeque::from([
            Err("native ADB transport failed (status -8)".into()),
            Ok(adb::CommandResult {
                success: false,
                exit_code: Some(127),
                stdout: String::new(),
                stderr: "sh: /data/voboost/voboost-inject: not found".into(),
            }),
            Ok(adb::CommandResult {
                success: true,
                exit_code: Some(0),
                stdout: "same signed operation".into(),
                stderr: String::new(),
            }),
        ]));
        let waits = std::cell::Cell::new(0);
        let result = retry_cluster_android_reply(
            || std::future::ready(replies.borrow_mut().pop_front().unwrap()),
            || {
                waits.set(waits.get() + 1);
                std::future::ready(Ok(()))
            },
        )
        .await
        .unwrap();
        assert_eq!(result.stdout, "same signed operation");
        assert_eq!(waits.get(), 2);
        assert!(!cluster_android_interrupted(&Err(
            "signed receipt rejected".into()
        )));
    }

    #[tokio::test]
    async fn cluster_receipt_lock_retries_only_empty_rejections() {
        let calls = std::cell::Cell::new(0);
        let result = retry_empty_cluster_reply(
            || {
                calls.set(calls.get() + 1);
                std::future::ready(Ok(if calls.get() == 1 {
                    None
                } else {
                    Some("verified")
                }))
            },
            Option::is_none,
        )
        .await
        .unwrap();
        assert_eq!(result, Some("verified"));
        assert_eq!(calls.get(), 2);

        let calls = std::cell::Cell::new(0);
        let result = retry_empty_cluster_reply(
            || {
                calls.set(calls.get() + 1);
                std::future::ready(Err::<Option<&str>, _>("transport unresolved".to_string()))
            },
            Option::is_none,
        )
        .await;
        assert_eq!(result.unwrap_err(), "transport unresolved");
        assert_eq!(calls.get(), 1);
    }

    #[tokio::test]
    async fn unpaired_removal_requires_verified_stock_and_never_treats_unknown_as_absent() {
        let calls = std::cell::Cell::new(0);
        let verified = super::unpaired_cluster_evidence(true, || async {
            calls.set(calls.get() + 1);
            Ok(())
        })
        .await;
        assert!(matches!(verified.unwrap(), CleanInstallQnx::StockStructure));
        assert_eq!(calls.get(), 1);
        for error in [
            "QNX still contains Voboost state",
            "QNX observation unavailable",
        ] {
            let denied =
                super::unpaired_cluster_evidence(true, || async { Err(error.into()) }).await;
            assert_eq!(denied.err().unwrap(), error);
        }
        let skipped = super::unpaired_cluster_evidence(false, || async {
            panic!("an inapplicable cluster must not be contacted")
        })
        .await;
        assert!(matches!(skipped.unwrap(), CleanInstallQnx::NotApplicable));
    }

    #[tokio::test]
    async fn normal_removal_error_never_dispatches_emergency_cleanup() {
        let calls = std::cell::Cell::new(0);
        let result =
            super::removal_fallback(super::Removal::Normal, "owner unavailable", || async {
                calls.set(calls.get() + 1);
                Err("emergency unavailable".into())
            })
            .await;
        assert_eq!(calls.get(), 0);
        assert_eq!(result.unwrap_err(), "owner unavailable");
    }

    #[tokio::test]
    async fn recovery_removal_preserves_normal_and_emergency_failures() {
        let calls = std::cell::Cell::new(0);
        let result = super::removal_fallback(super::Removal::Recovery, "normal failed", || async {
            calls.set(calls.get() + 1);
            Err("emergency failed".into())
        })
        .await;
        assert_eq!(calls.get(), 1);
        assert_eq!(
            result.unwrap_err(),
            "Normal removal: normal failed; emergency cleanup: emergency failed"
        );
    }

    use super::*;
    #[test]
    fn retained_cluster_continuation_precedes_actual_uninstall_admission() {
        let source = include_str!("device_workflow.rs");
        let route = source
            .split("pub(crate) async fn uninstall(")
            .nth(1)
            .unwrap()
            .split("async fn prior_cluster_removal_before_admission")
            .next()
            .unwrap();
        let continuation = route
            .find("resume_prior_cluster_before_admission(app, serial, &host_pairing).await?")
            .unwrap();
        let legacy_route = &route[continuation..];
        assert!(legacy_route
            .contains("inspect_device_workflow(app, serial, DeviceOperation::Uninstall)"));
        let device_route = &route[..continuation];
        assert!(device_route.contains("inspect_uninstall_protocol(app, serial).await?"));
        assert!(device_route.contains("removal_fallback(policy, &reason"));
        assert!(
            device_route
                .find("continue_cluster_uninstall(app, serial)")
                .unwrap()
                < device_route
                    .find("stop_failed_removal_writers(app, serial")
                    .unwrap()
        );
    }

    #[test]
    fn device_owned_recovery_requires_a_canonical_terminal_uninstall_failure() {
        assert!(terminal_removal_failure(DeviceWorkflowStart::New).is_err());
        for outcome in [
            DeviceOutcome::Running,
            DeviceOutcome::RebootRequired,
            DeviceOutcome::Complete,
        ] {
            let mut report = parse_device_report(&complete_install()).unwrap();
            report.operation = DeviceOperation::Uninstall;
            report.outcome = outcome;
            assert!(
                terminal_removal_failure(DeviceWorkflowStart::Existing(Box::new(report))).is_err()
            );
        }
        let mut report = parse_device_report(&complete_install()).unwrap();
        report.outcome = DeviceOutcome::Failed;
        assert!(
            terminal_removal_failure(DeviceWorkflowStart::Existing(Box::new(report.clone())))
                .is_err()
        );
        report.operation = DeviceOperation::Uninstall;
        assert!(terminal_removal_failure(DeviceWorkflowStart::Existing(Box::new(report))).is_ok());
        assert!(parse_operation_inspection(b"{\"outcome\":\"failed\"}\n").is_err());
    }

    #[test]
    fn host_pairing_retirement_requires_all_absence_checks() {
        let mut absent = UninstallAlreadyAbsent::new("00000000-0000-0000-0000-000000000001".into());
        absent.checks.pop();
        assert!(
            retire_after_verified_uninstall(UninstallOutcome::AlreadyAbsent(absent), || {
                panic!("incomplete absence must retain host pairing")
            })
            .is_err()
        );
        let removed = std::cell::Cell::new(false);
        let absent = UninstallAlreadyAbsent::new("00000000-0000-0000-0000-000000000001".into());
        retire_after_verified_uninstall(UninstallOutcome::AlreadyAbsent(absent), || {
            removed.set(true);
            Ok(())
        })
        .unwrap();
        assert!(removed.get());
    }

    fn run_ready<T>(future: impl std::future::Future<Output = T>) -> T {
        let mut future = std::pin::pin!(future);
        match future
            .as_mut()
            .poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
        {
            std::task::Poll::Ready(value) => value,
            std::task::Poll::Pending => panic!("ready-only fixture unexpectedly pending"),
        }
    }
    #[test]
    fn missing_pairing_does_not_read_device_or_wait() {
        run_ready(prior_cluster_removal_before_admission(
            false,
            || -> std::future::Ready<Result<String, String>> {
                panic!("normal uninstall must not inspect QNX")
            },
            || -> std::future::Ready<Result<bool, String>> {
                panic!("normal uninstall must not wait for QNX")
            },
        ))
        .unwrap();
    }
    #[test]
    fn pending_continuation_finishes_before_new_admission() {
        let events = std::cell::RefCell::new(Vec::new());
        for state in ["pending", "restored", "completed"] {
            events.borrow_mut().clear();
            run_ready(prior_cluster_removal_before_admission(
                true,
                || {
                    events.borrow_mut().push("export-existing");
                    std::future::ready(Ok(state.into()))
                },
                || {
                    events.borrow_mut().push("verified-removal");
                    std::future::ready(Ok(true))
                },
            ))
            .unwrap();
            events.borrow_mut().push("new-admission");
            assert_eq!(
                *events.borrow(),
                ["export-existing", "verified-removal", "new-admission"]
            );
        }
    }
    #[test]
    fn provision_without_removal_intent_allows_new_admission() {
        let events = std::cell::RefCell::new(Vec::new());
        run_ready(prior_cluster_removal_before_admission(
            true,
            || {
                events.borrow_mut().push("inspect-provision");
                std::future::ready(Ok("not-requested".into()))
            },
            || -> std::future::Ready<Result<bool, String>> {
                panic!("active provision has no removal to continue")
            },
        ))
        .unwrap();
        events.borrow_mut().push("new-admission");
        assert_eq!(*events.borrow(), ["inspect-provision", "new-admission"]);
    }
    #[test]
    fn unknown_or_partial_prior_state_blocks_new_admission() {
        for state in ["unknown", "active", "partial", "not-ready", ""] {
            assert!(
                run_ready(prior_cluster_removal_before_admission(
                    true,
                    || std::future::ready(Ok(state.into())),
                    || -> std::future::Ready<Result<bool, String>> {
                        panic!("unknown state must not continue removal")
                    },
                ))
                .is_err(),
                "{state}"
            );
        }
    }
    #[test]
    fn unverified_continuation_blocks_new_admission() {
        for result in [Ok(false), Err("signed proof rejected".into())] {
            assert!(run_ready(prior_cluster_removal_before_admission(
                true,
                || std::future::ready(Ok("pending".into())),
                || std::future::ready(result)
            ))
            .is_err());
        }
    }
    #[test]
    fn retained_pairing_without_matching_authority_blocks_admission() {
        assert!(run_ready(prior_cluster_removal_before_admission(
            true,
            || std::future::ready(Ok("absent".into())),
            || -> std::future::Ready<Result<bool, String>> { panic!("no previous authority") },
        ))
        .is_err());
        for error in [
            "read failed",
            "cluster uninstall export failed: native uninstall not prepared",
        ] {
            assert!(run_ready(prior_cluster_removal_before_admission(
                true,
                || std::future::ready(Err(error.into())),
                || -> std::future::Ready<Result<bool, String>> {
                    panic!("unreadable is not absent")
                }
            ))
            .is_err());
        }
    }

    fn gui_uninstall_authority() -> crate::device_core::UninstallRequestedAuthority {
        crate::device_core::uninstall_requested_authority(format!(
            "{{\"schemaVersion\":2,\"operation\":\"uninstall\",\"state\":\"requested\",\"transactionId\":\"{}\",\"bootId\":\"00000000-0000-0000-0000-000000000001\",\"requestNonce\":\"{}\",\"manifestSha256\":\"{}\"}}\n",
            "4".repeat(64), "5".repeat(64), "6".repeat(64)).as_bytes()).unwrap().unwrap()
    }

    #[test]
    fn first_failed_removal_report_cannot_replace_requested_transaction_or_original_boot() {
        let authority = gui_uninstall_authority();
        let mut report = parse_device_report(&complete_install()).unwrap();
        report.operation = DeviceOperation::Uninstall;
        report.outcome = DeviceOutcome::Failed;
        report.transaction_id = authority.transaction_id.clone();
        report.boot_id = authority.boot_id.clone();
        report.reboot_count = 0;
        for foreign_transaction in [false, true] {
            let mut foreign = report.clone();
            if foreign_transaction {
                foreign.transaction_id = "a".repeat(64);
            } else {
                foreign.boot_id = "00000000-0000-0000-0000-000000000002".into();
            }
            let mut recorded = Some(authority.transaction_id.clone());
            assert!(
                record_removal_transaction(&foreign, Some(&authority), &mut recorded)
                    .unwrap_err()
                    .starts_with(crate::device_core::ADMISSION_OBSERVATION_REJECTED)
            );
            assert_eq!(recorded.as_deref(), Some(authority.transaction_id.as_str()));
            let mut prior = None;
            record_removal_transaction(&foreign, None, &mut prior).unwrap();
            assert!(
                record_removal_transaction(&foreign, Some(&authority), &mut prior)
                    .unwrap_err()
                    .starts_with(crate::device_core::ADMISSION_OBSERVATION_REJECTED)
            );
            assert_eq!(prior.as_deref(), Some(foreign.transaction_id.as_str()));
        }
        let mut recorded = Some(authority.transaction_id.clone());
        record_removal_transaction(&report, Some(&authority), &mut recorded).unwrap();
        assert_eq!(recorded.as_deref(), Some(authority.transaction_id.as_str()));
    }

    #[tokio::test]
    async fn gui_uninstall_admission_transport_transition_preserves_correlation() {
        let authority = gui_uninstall_authority();
        for initial_error in [
            "adb: device offline",
            "sh: /data/voboost/voboost-daemon: not found",
        ] {
            let mut replies = std::collections::VecDeque::from([
                Err(initial_error.to_string()),
                Err("sh: /data/voboost/voboost-daemon: not found".into()),
                Err("adb: device offline".into()),
                Ok(b"{\"schemaVersion\":1,\"installed\":false}\n".to_vec()),
            ]);
            let mut operations = Vec::new();
            let mut pauses = 0;
            let outcome = observe_uninstall_admission(
                &authority,
                crate::device_core::WaitBudget::operation(),
                |operation, remaining| {
                    assert!(remaining <= std::time::Duration::from_secs(20));
                    operations.push(operation);
                    std::future::ready(replies.pop_front().unwrap())
                },
                |_| {
                    pauses += 1;
                    std::future::ready(())
                },
            )
            .await
            .unwrap();
            assert_eq!(outcome, UninstallAdmissionObservation::Removed);
            assert_eq!(
                operations,
                [
                    AdbOperation::InspectUninstallAdmission,
                    AdbOperation::InspectInstalled,
                    AdbOperation::InspectInstalled,
                    AdbOperation::InspectInstalled
                ]
            );
            assert_eq!(pauses, 2);
            assert!(replies.is_empty());
            // Both normal workflow and takeover retain this exact authority;
            // completion remains outside the observer and cannot be reported here.
            assert!(takeover_admission_start(
                UninstallAdmissionObservation::Pending,
                &authority,
                None
            )
            .is_none());
            let start = takeover_admission_start(outcome, &authority, None).unwrap();
            let DeviceWorkflowStart::UninstallAdmitted {
                authority: admitted,
                ..
            } = start
            else {
                unreachable!()
            };
            assert_eq!(admitted.transaction_id, authority.transaction_id);
            assert_eq!(admitted.boot_id, authority.boot_id);
        }
    }

    #[tokio::test]
    async fn gui_uninstall_admission_malformed_endpoint_never_falls_back() {
        let authority = gui_uninstall_authority();
        let mut reads = 0;
        let error = observe_uninstall_admission(
            &authority,
            crate::device_core::WaitBudget::operation(),
            |operation, _| {
                reads += 1;
                assert_eq!(operation, AdbOperation::InspectUninstallAdmission);
                std::future::ready(Ok(b"{}\n".to_vec()))
            },
            |_| async { panic!("malformed admission cannot wait") },
        )
        .await
        .unwrap_err();
        assert!(error.starts_with(crate::device_core::ADMISSION_OBSERVATION_REJECTED));
        assert_eq!(reads, 1);
    }

    #[tokio::test]
    async fn gui_uninstall_admission_absent_endpoint_result_remains_pending() {
        let authority = gui_uninstall_authority();
        let outcome = observe_uninstall_admission(
            &authority,
            crate::device_core::WaitBudget::operation(),
            |operation, _| {
                assert_eq!(operation, AdbOperation::InspectUninstallAdmission);
                std::future::ready(Ok(b"{\"schemaVersion\":1,\"state\":\"absent\"}\n".to_vec()))
            },
            |_| async { panic!("pending admission cannot wait") },
        )
        .await
        .unwrap();
        assert_eq!(outcome, UninstallAdmissionObservation::Pending);
    }

    #[tokio::test]
    async fn gui_uninstall_admission_rejects_malformed_installed_probe() {
        let authority = gui_uninstall_authority();
        let mut replies = std::collections::VecDeque::from([
            Err("adb: device offline".into()),
            Ok(b"{}\n".to_vec()),
        ]);
        let error = observe_uninstall_admission(
            &authority,
            crate::device_core::WaitBudget::operation(),
            |_, _| std::future::ready(replies.pop_front().unwrap()),
            |_| async { panic!("malformed inspection cannot wait") },
        )
        .await
        .unwrap_err();
        assert!(error.contains("GUI installed inspection rejected"));
    }

    #[tokio::test]
    async fn gui_uninstall_admission_expired_budget_never_reads_or_completes() {
        let error = observe_uninstall_admission(
            &gui_uninstall_authority(),
            crate::device_core::WaitBudget::expired_for_test(),
            |_, _| async { panic!("expired budget cannot read") },
            |_| async { panic!("expired budget cannot wait") },
        )
        .await
        .unwrap_err();
        assert!(error.contains("GUI admission observation deadline expired"));
    }

    #[tokio::test]
    async fn gui_uninstall_admission_correlated_rollback_is_definitive() {
        let authority = gui_uninstall_authority();
        let reply = serde_json::to_vec(&serde_json::json!({
            "schemaVersion": 1, "operation": "uninstall", "state": "prepare-rolled-back",
            "transactionId": authority.transaction_id, "bootId": authority.boot_id,
            "requestNonce": "5".repeat(64), "manifestSha256": "6".repeat(64),
            "reason": "foreign recovery entry rejected"
        }))
        .unwrap();
        let error = observe_uninstall_admission(
            &authority,
            crate::device_core::WaitBudget::operation(),
            |operation, _| {
                assert_eq!(operation, AdbOperation::InspectUninstallAdmission);
                std::future::ready(Ok(reply.clone()))
            },
            |_| async { panic!("rollback cannot wait") },
        )
        .await
        .unwrap_err();
        assert!(error.contains("foreign recovery entry rejected"));
    }

    #[tokio::test]
    async fn gui_uninstall_admission_rejects_still_installed_and_unknown() {
        for bytes in [
            include_bytes!("../../tests/fixtures/wire/installed-healthy.json").as_slice(),
            include_bytes!("../../tests/fixtures/wire/installed-unknown-no-version.json")
                .as_slice(),
        ] {
            let mut replies = std::collections::VecDeque::from([
                Err("adb: device offline".into()),
                Ok(bytes.to_vec()),
            ]);
            let error = observe_uninstall_admission(
                &gui_uninstall_authority(),
                crate::device_core::WaitBudget::operation(),
                |_, _| std::future::ready(replies.pop_front().unwrap()),
                |_| async { panic!("installed state cannot wait") },
            )
            .await
            .unwrap_err();
            assert!(error.contains("still reports an installation"), "{error}");
        }
    }

    #[test]
    fn offline_admission_rejection_is_definitive_but_transport_loss_keeps_observation() {
        let reply = |success, exit_code, stdout: String, stderr: &str| {
            Ok(adb::CommandResult {
                success,
                exit_code,
                stdout,
                stderr: stderr.into(),
            })
        };
        for admission in [
            "metadata-only-unavailable",
            "transaction-collision",
            "unsupported-activation-class",
            "activation-failed",
            "apk-identity-invalid",
        ] {
            let result = reply(true, Some(0), format!("{{\"schemaVersion\":1,\"operation\":\"offline-update\",\"admission\":\"{admission}\"}}\n"), "");
            assert_eq!(
                check_offline_admission(&result, false).unwrap_err(),
                format!("offline product admission rejected: {admission}")
            );
        }
        let rejected = reply(
            false,
            Some(5),
            String::new(),
            "offline product update rejected: signed inventory mismatch",
        );
        assert!(check_offline_admission(&rejected, false)
            .unwrap_err()
            .contains("signed inventory mismatch"));
        for admission in ["pending", "accepted", "install-apk", "reboot-required"] {
            let result = reply(true, Some(0), format!("{{\"schemaVersion\":1,\"operation\":\"offline-update\",\"admission\":\"{admission}\"}}\n"), "");
            assert!(check_offline_admission(&result, false).is_ok());
            assert!(check_offline_admission(&result, true).is_err());
        }
        assert!(
            check_offline_admission(&Err("USB disconnected after admission".into()), false).is_ok()
        );
        assert!(check_offline_admission(
            &reply(false, Some(1), String::new(), "device offline"),
            false
        )
        .is_ok());
        assert!(check_offline_admission(
            &reply(false, None, String::new(), "connection closed"),
            false
        )
        .is_ok());
        assert!(check_offline_admission(&reply(true, Some(0), "{}\n".into(), ""), false).is_err());
        assert_eq!(
            bounded_admission_text(&"ш".repeat(5000)).chars().count(),
            2048
        );
    }

    #[test]
    fn reinstall_installed_preflight_is_authorized_but_mutations_are_not() {
        // Reinstall calls this same gate before its installed-state read.
        assert!(authorize_read_only_reconnect(&AdbOperation::InspectInstalled).is_ok());
        assert!(authorize_read_only_reconnect(&AdbOperation::InspectOperation).is_ok());
        for operation in [
            AdbOperation::Root,
            AdbOperation::Reboot,
            AdbOperation::Remount,
            AdbOperation::DeviceWorkflow(DeviceProgram::Install),
            AdbOperation::DeviceWorkflow(DeviceProgram::Restore),
            AdbOperation::RequestDesktopUninstall,
            AdbOperation::ApplyOfflineProduct {
                expected_manifest: "a".repeat(64),
                transaction: "b".repeat(64),
            },
            AdbOperation::ReapplyOfflineProduct {
                expected_manifest: "a".repeat(64),
                transaction: "b".repeat(64),
            },
            AdbOperation::OfflineStage(crate::commands::operations::OfflineStage::Prepare {
                transaction: "b".repeat(64),
            }),
        ] {
            let Err(ObservationFailure::Reconnect(message)) =
                authorize_read_only_reconnect(&operation)
            else {
                panic!("mutation passed read-only reconnect gate: {operation:?}");
            };
            assert_eq!(
                message,
                "operation is not authorized for read-only reconnect"
            );
        }
    }

    #[test]
    fn gui_uninstall_admitted_continuation_preserves_expected_transaction_fence() {
        let authority = gui_uninstall_authority();
        assert!(validate_admitted_uninstall(DeviceOperation::Uninstall, &authority, None).is_ok());
        assert!(validate_admitted_uninstall(
            DeviceOperation::Uninstall,
            &authority,
            Some(&authority.transaction_id)
        )
        .is_ok());
        assert!(validate_admitted_uninstall(
            DeviceOperation::Uninstall,
            &authority,
            Some(&"7".repeat(64))
        )
        .unwrap_err()
        .contains("differs from the expected transaction"));
        for operation in [
            DeviceOperation::Install,
            DeviceOperation::Restore,
            DeviceOperation::Update,
        ] {
            assert!(validate_admitted_uninstall(operation, &authority, None).is_err());
        }
    }

    #[test]
    fn retained_android_cleanup_requires_new_boot_and_every_nonroot_check() {
        let old = "00000000-0000-0000-0000-000000000001";
        let new = "00000000-0000-0000-0000-000000000002";
        let transaction = "4".repeat(64);
        let observe =
            |boot, failed: &[&str]| parse_uninstall_absence(&absence_bytes(boot, failed)).unwrap();
        let cleaned =
            verified_android_cleanup(observe(new, &["root"]), transaction.clone(), old).unwrap();
        let UninstallOutcome::AndroidClean(proof) = &cleaned else {
            panic!("not Android cleanup")
        };
        assert_eq!(proof.checks.len(), ABSENCE_CHECKS.len() - 1);
        assert!(!proof.checks.iter().any(|name| name == "root"));
        assert!(
            verified_android_cleanup(observe(old, &["root"]), transaction.clone(), old).is_err()
        );
        assert!(verified_android_cleanup(observe(new, &[]), transaction.clone(), old).is_err());
        for name in &ABSENCE_CHECKS[1..] {
            assert!(
                verified_android_cleanup(observe(new, &["root", name]), transaction.clone(), old)
                    .is_err(),
                "{name}"
            );
        }
        let mut incomplete = observe(new, &["root"]);
        incomplete.checks.pop();
        assert!(verified_android_cleanup(incomplete, transaction, old).is_err());
        let retired = std::cell::Cell::new(false);
        assert!(retire_after_verified_uninstall(cleaned.clone(), || {
            retired.set(true);
            Ok(())
        })
        .is_err());
        assert!(retire_after_verified_uninstall(
            cleaned.with_pending_cluster("unavailable".into()),
            || {
                retired.set(true);
                Ok(())
            }
        )
        .is_err());
        assert!(!retired.get());
    }

    #[test]
    fn gui_uninstall_completion_requires_new_boot_and_each_external_check() {
        let old = "00000000-0000-0000-0000-000000000001";
        let new = "00000000-0000-0000-0000-000000000002";
        let tx = "4".repeat(64);
        let receipt = verified_uninstall_receipt(
            parse_uninstall_absence(&absence_bytes(new, &[])).unwrap(),
            tx.clone(),
            old,
            "",
        )
        .unwrap();
        assert_eq!(receipt.transaction_id, tx);
        assert_eq!(receipt.boot_id, new);
        assert_eq!(receipt.checks.len(), ABSENCE_CHECKS.len());
        assert!(verified_uninstall_receipt(
            parse_uninstall_absence(&absence_bytes(old, &[])).unwrap(),
            tx.clone(),
            old,
            ""
        )
        .is_err());
        for name in ABSENCE_CHECKS {
            let error = verified_uninstall_receipt(
                parse_uninstall_absence(&absence_bytes(new, &[name])).unwrap(),
                tx.clone(),
                old,
                "policy witness",
            )
            .unwrap_err();
            assert!(error.contains(name), "{name}: {error}");
        }
    }

    #[test]
    fn product_stage_is_exactly_sixty_nine_signed_files_plus_staging_control() {
        let signed = (0..67)
            .map(|index| format!("artifact-{index:02}"))
            .chain([
                crate::product_core::MANIFEST_NAME.to_string(),
                crate::product_core::MANIFEST_SIGNATURE_NAME.to_string(),
            ])
            .collect::<Vec<_>>();
        assert_eq!(signed.len(), 69);
        let plan = product_stage_plan(signed.clone()).unwrap();
        assert_eq!(plan.upload_order.len(), 70);
        assert_eq!(
            plan.upload_order.first().map(String::as_str),
            Some(crate::product_core::STAGING_DESCRIPTOR_NAME)
        );
        assert_eq!(plan.sealed_inventory.len(), 70);
        assert!(plan
            .sealed_inventory
            .contains(&crate::product_core::STAGING_DESCRIPTOR_NAME.to_string()));
        assert!(signed
            .iter()
            .all(|name| plan.sealed_inventory.contains(name)));

        let mut invalid = signed;
        invalid.push(crate::product_core::STAGING_DESCRIPTOR_NAME.to_string());
        assert!(product_stage_plan(invalid).is_err());
    }

    const BOOT: &str = "00000000-0000-0000-0000-000000000001";

    fn complete_install() -> Vec<u8> {
        format!(
            "{{\"schemaVersion\":1,\"operation\":\"install\",\"transactionId\":\"{0}\",\"journal\":\"recovery/{0}/install-journal.json\",\"phase\":\"install-complete\",\"outcome\":\"complete\",\"rebootCount\":2,\"bootId\":\"{4}\",\"statusSequence\":36,\"journalSha256\":\"{1}\",\"error\":null,\"installedApk\":{{\"certificateSha256\":\"{2}\",\"packageName\":\"ru.voboost\",\"path\":\"/data/app/~~random/ru.voboost-random/base.apk\",\"sha256\":\"{3}\",\"size\":7,\"versionCode\":1}}}}\n",
            "01".repeat(32),
            "03".repeat(32),
            "04".repeat(32),
            "02".repeat(32),
            BOOT
        )
        .into_bytes()
    }

    #[test]
    fn install_and_restore_paths_are_fixed_and_uninstall_uses_daemon_request() {
        assert_eq!(
            DeviceProgram::Install.executable(),
            "/data/voboost/voboost-install"
        );
        assert_eq!(
            DeviceProgram::Restore.executable(),
            "/data/voboost/voboost-restore"
        );
        let request = AdbOperation::RequestDesktopUninstall.adb_args();
        assert_eq!(
            request.last().unwrap(),
            "/data/voboost/voboost-inject --request-desktop-uninstall || exit $?; setprop ctl.start voboost-inject || { printf '%s\\n' 'Uninstall request retained, but the installed injection service could not be started; retry uninstall.' >&2; exit 75; }"
        );
    }

    #[test]
    fn completed_install_content_precedes_old_apk_evidence() {
        let mut status = parse_device_report(&complete_install()).unwrap();
        let apk = status.installed_apk.as_mut().unwrap();
        apk.size = 8;
        apk.sha256 = "03".repeat(32);
        let requested = "04".repeat(32);
        let verify = |current| {
            verify_installed_content(current, &requested)?;
            verify_installed_apk(&status, 7, &"02".repeat(32))
        };
        assert!(verify(Some("05".repeat(32)))
            .unwrap_err()
            .starts_with("different-product-content:"));
        assert!(verify(None)
            .unwrap_err()
            .starts_with("installed content identity is unavailable"));
        assert_eq!(
            verify(Some(requested.clone())).unwrap_err(),
            "installed APK differs from the verified product APK"
        );
    }

    #[test]
    fn complete_install_requires_bound_base_apk_evidence() {
        let status = parse_device_report(&complete_install()).unwrap();
        assert_eq!(host_action(&status).unwrap(), HostAction::Complete);
        assert!(verify_installed_apk(&status, 7, &"02".repeat(32)).is_ok());
        assert!(verify_installed_apk(&status, 8, &"02".repeat(32)).is_err());
    }

    #[test]
    fn desktop_workflow_consumes_the_product_wire_golden_bytes() {
        let operation = include_bytes!("../../tests/fixtures/wire/operation-install-complete.json");
        let report = parse_device_report(operation).unwrap();
        assert_eq!(report.operation, DeviceOperation::Install);
        assert_eq!(report.outcome, DeviceOutcome::Complete);
        assert_eq!(report.status_sequence, 36);
        assert_eq!(report.transaction_id, "55".repeat(32));
        assert_eq!(host_action(&report).unwrap(), HostAction::Complete);

        let absence = include_bytes!("../../tests/fixtures/wire/uninstall-absence.json");
        let observation = parse_uninstall_absence(absence).unwrap();
        assert_eq!(observation.checks.len(), ABSENCE_CHECKS.len());
        assert_eq!(absence_decision(&observation), AbsenceDecision::Complete);
    }

    #[test]
    fn operation_inspection_distinguishes_absence_from_a_canonical_existing_operation() {
        assert!(matches!(
            parse_operation_inspection(b"{\"schemaVersion\":1,\"state\":\"absent\"}\n").unwrap(),
            DeviceWorkflowStart::New
        ));
        assert!(matches!(
            parse_operation_inspection(&complete_install()).unwrap(),
            DeviceWorkflowStart::Existing(_)
        ));
        assert!(parse_operation_inspection(
            b"{\"schemaVersion\":1,\"state\":\"absent\",\"extra\":true}\n"
        )
        .is_err());
    }

    #[test]
    fn uninstall_takes_over_live_foreign_operations_and_rejects_terminal_failures() {
        let report = |operation: DeviceOperation, outcome: DeviceOutcome| DeviceReport {
            schema_version: 1,
            operation,
            transaction_id: "91".repeat(32),
            journal: format!(
                "recovery/{}/{}",
                "91".repeat(32),
                crate::operation_lifecycle::journal_basename(operation_name(operation)).unwrap()
            ),
            phase: "install-runtime-apply".to_string(),
            outcome,
            reboot_count: 0,
            boot_id: BOOT.to_string(),
            status_sequence: 4,
            journal_sha256: "92".repeat(32),
            error: None,
            installed_apk: None,
        };
        for operation in [
            DeviceOperation::Install,
            DeviceOperation::Update,
            DeviceOperation::Restore,
        ] {
            for outcome in [DeviceOutcome::Running, DeviceOutcome::RebootRequired] {
                assert_eq!(
                    uninstall_takes_over_foreign(
                        DeviceOperation::Uninstall,
                        &report(operation, outcome)
                    ),
                    Ok(true)
                );
            }
            assert_eq!(
                uninstall_takes_over_foreign(
                    DeviceOperation::Uninstall,
                    &report(operation, DeviceOutcome::Failed)
                ),
                Err(format!(
                    "retained failed {} operation requires emergency removal",
                    operation_name(operation)
                ))
            );
            assert_eq!(
                uninstall_takes_over_foreign(
                    DeviceOperation::Uninstall,
                    &report(operation, DeviceOutcome::Complete)
                ),
                Ok(false)
            );
        }
        // Same-operation retry must keep its native recovery path, including Failed.
        for outcome in [
            DeviceOutcome::Running,
            DeviceOutcome::RebootRequired,
            DeviceOutcome::Failed,
            DeviceOutcome::Complete,
        ] {
            assert_eq!(
                uninstall_takes_over_foreign(
                    DeviceOperation::Uninstall,
                    &report(DeviceOperation::Uninstall, outcome)
                ),
                Ok(false)
            );
            assert_eq!(
                uninstall_takes_over_foreign(
                    DeviceOperation::Restore,
                    &report(DeviceOperation::Install, outcome)
                ),
                Ok(false)
            );
        }
    }

    #[test]
    fn parses_terminal_update_reports_and_rejects_nonterminal_completion() {
        for phase in ["update-product-complete", "update-product-rolled-back"] {
            let report = DeviceReport {
                schema_version: 1,
                operation: DeviceOperation::Update,
                transaction_id: "91".repeat(32),
                journal: format!("recovery/{}/product-proposal.json", "91".repeat(32)),
                phase: phase.to_string(),
                outcome: DeviceOutcome::Complete,
                reboot_count: 0,
                boot_id: BOOT.to_string(),
                status_sequence: 78,
                journal_sha256: "92".repeat(32),
                error: None,
                installed_apk: None,
            };
            assert!(
                parse_device_report(&report_bytes(&report).unwrap()).is_ok(),
                "{phase}"
            );
            let mut invalid = report.clone();
            invalid.phase = "update-product-copying".to_string();
            invalid.status_sequence = 3;
            assert!(parse_device_report(&report_bytes(&invalid).unwrap()).is_err());
            invalid = report;
            invalid.status_sequence = 77;
            assert!(parse_device_report(&report_bytes(&invalid).unwrap()).is_err());
        }
    }

    // A terminal rollback is valid device history but fails the requested update,
    // whether it is observed live or is already present when the client reconnects.
    #[test]
    fn desktop_update_reports_retained_and_live_rollback_as_failure() {
        let rollback = DeviceReport {
            schema_version: 1,
            operation: DeviceOperation::Update,
            transaction_id: "91".repeat(32),
            journal: format!("recovery/{}/product-proposal.json", "91".repeat(32)),
            phase: "update-product-rolled-back".into(),
            outcome: DeviceOutcome::Complete,
            reboot_count: 0,
            boot_id: BOOT.into(),
            status_sequence: 78,
            journal_sha256: "92".repeat(32),
            error: None,
            installed_apk: None,
        };
        let bytes = report_bytes(&rollback).unwrap();
        assert_eq!(parse_device_report(&bytes).unwrap(), rollback);
        let running = DeviceReport {
            phase: "update-product-generation-switched".into(),
            outcome: DeviceOutcome::Running,
            status_sequence: device_status_sequence(
                DeviceOperation::Update,
                "update-product-generation-switched",
                DeviceOutcome::Running,
            )
            .unwrap(),
            ..rollback
        };
        for retained in [true, false] {
            let mut observer = DeviceWorkflowObserver::new(DeviceOperation::Update);
            if !retained {
                let (_, action) = observer.observe(&report_bytes(&running).unwrap()).unwrap();
                assert_eq!(action, HostAction::ObserveAgain);
            }
            assert_eq!(
                observer.observe(&bytes),
                Err("update operation rolled back".into())
            );
        }
    }

    // The device stops injection and owns update reboot dispatch. A client
    // observing the first or rollback request must wait for the next boot.
    #[test]
    fn desktop_update_waits_for_device_owned_reboot() {
        for (phase, reboot_count) in [
            ("update-product-native-reboot-required", 0),
            ("update-product-system-reboot-required", 0),
            ("update-product-late-rollback-reboot-required", 1),
        ] {
            let report = DeviceReport {
                schema_version: 1,
                operation: DeviceOperation::Update,
                transaction_id: "91".repeat(32),
                journal: format!("recovery/{}/product-proposal.json", "91".repeat(32)),
                phase: phase.into(),
                outcome: DeviceOutcome::RebootRequired,
                reboot_count,
                boot_id: BOOT.into(),
                status_sequence: device_status_sequence(
                    DeviceOperation::Update,
                    phase,
                    DeviceOutcome::RebootRequired,
                )
                .unwrap(),
                journal_sha256: "92".repeat(32),
                error: None,
                installed_apk: None,
            };
            let (report, action) = DeviceWorkflowObserver::new(DeviceOperation::Update)
                .observe(&report_bytes(&report).unwrap())
                .unwrap();
            assert_eq!(action, HostAction::ReconnectThenObserve, "{phase}");
            assert!(!host_reboot_relay(&report, false), "{phase}");
        }
    }

    #[test]
    fn completed_update_and_prior_boot_restore_admit_new_device_work() {
        let report =
            |operation: DeviceOperation, phase: &str, boot_id: &str, sequence: u64| DeviceReport {
                schema_version: 1,
                operation,
                transaction_id: "91".repeat(32),
                journal: format!(
                    "recovery/{}/{}",
                    "91".repeat(32),
                    crate::operation_lifecycle::journal_basename(operation_name(operation))
                        .unwrap()
                ),
                phase: phase.to_string(),
                outcome: DeviceOutcome::Complete,
                reboot_count: match operation {
                    DeviceOperation::Update => 1,
                    DeviceOperation::Restore => 2,
                    DeviceOperation::Install | DeviceOperation::Uninstall => 0,
                },
                boot_id: boot_id.to_string(),
                status_sequence: sequence,
                journal_sha256: "92".repeat(32),
                error: None,
                installed_apk: None,
            };
        assert!(matches!(
            classify_existing_operation(
                DeviceOperation::Restore,
                report(DeviceOperation::Update, "update-product-complete", BOOT, 78),
                Some(BOOT),
            )
            .unwrap(),
            DeviceWorkflowStart::New
        ));
        assert!(matches!(
            classify_existing_operation(
                DeviceOperation::Restore,
                report(DeviceOperation::Restore, "restore-complete", BOOT, 33),
                Some(BOOT),
            )
            .unwrap(),
            DeviceWorkflowStart::Existing(_)
        ));
        assert!(matches!(
            classify_existing_operation(
                DeviceOperation::Restore,
                report(DeviceOperation::Restore, "restore-complete", BOOT, 33),
                Some("00000000-0000-0000-0000-000000000002"),
            )
            .unwrap(),
            DeviceWorkflowStart::New
        ));
    }

    #[test]
    fn failed_install_adoption_can_only_advance_the_same_transaction() {
        let transaction = "ab".repeat(32);
        let failed = format!(
            "{{\"schemaVersion\":1,\"operation\":\"install\",\"transactionId\":\"{0}\",\"journal\":\"recovery/{0}/install-journal.json\",\"phase\":\"install-prepare\",\"outcome\":\"failed\",\"rebootCount\":0,\"bootId\":\"{2}\",\"statusSequence\":3,\"journalSha256\":\"{1}\",\"error\":{{\"code\":\"install-failed\",\"message\":\"policy apply failed\"}},\"installedApk\":null}}\n",
            transaction,
            "03".repeat(32),
            BOOT
        );
        let mut observer = DeviceWorkflowObserver::new(DeviceOperation::Install);
        observer.adopt_failed(failed.as_bytes()).unwrap();
        let resumed = format!(
            "{{\"schemaVersion\":1,\"operation\":\"install\",\"transactionId\":\"{0}\",\"journal\":\"recovery/{0}/install-journal.json\",\"phase\":\"install-policy-backup\",\"outcome\":\"running\",\"rebootCount\":0,\"bootId\":\"{2}\",\"statusSequence\":4,\"journalSha256\":\"{1}\",\"error\":null,\"installedApk\":null}}\n",
            transaction,
            "04".repeat(32),
            BOOT
        );
        assert_eq!(
            observer.observe(resumed.as_bytes()).unwrap().1,
            HostAction::ObserveAgain
        );
        let foreign = resumed.replace(&transaction, &"cd".repeat(32));
        assert!(observer.observe(foreign.as_bytes()).is_err());
    }

    #[test]
    fn reboot_required_may_repeat_but_progress_requires_a_new_boot() {
        let transaction = "ef".repeat(32);
        let report = |phase: &str,
                      outcome: DeviceOutcome,
                      reboot_count: u32,
                      boot_id: &str,
                      status_sequence: u64| {
            let report = DeviceReport {
                schema_version: 1,
                operation: DeviceOperation::Restore,
                transaction_id: transaction.clone(),
                journal: format!("recovery/{transaction}/restore-journal.json"),
                phase: phase.to_string(),
                outcome,
                reboot_count,
                boot_id: boot_id.to_string(),
                status_sequence,
                journal_sha256: "12".repeat(32),
                error: None,
                installed_apk: None,
            };
            report_bytes(&report).unwrap()
        };
        let reboot = report(
            "restore-reboot-first",
            DeviceOutcome::RebootRequired,
            1,
            BOOT,
            14,
        );
        let mut observer = DeviceWorkflowObserver::new(DeviceOperation::Restore);
        observer.observe(&reboot).unwrap();
        observer.observe(&reboot).unwrap();

        let same_boot_progress =
            report("restore-runtime-apply", DeviceOutcome::Running, 1, BOOT, 16);
        assert!(observer.observe(&same_boot_progress).is_err());
        let next_boot_progress = report(
            "restore-runtime-apply",
            DeviceOutcome::Running,
            1,
            "00000000-0000-0000-0000-000000000002",
            16,
        );
        assert_eq!(
            observer.observe(&next_boot_progress).unwrap().1,
            HostAction::ObserveAgain
        );
    }

    #[test]
    fn durable_observer_accepts_only_matrix_proven_boot_transitions() {
        let transaction = "19".repeat(32);
        let report = |phase: &str,
                      outcome: DeviceOutcome,
                      reboot_count: u32,
                      boot_id: &str,
                      status_sequence: u64| {
            report_bytes(&DeviceReport {
                schema_version: 1,
                operation: DeviceOperation::Restore,
                transaction_id: transaction.clone(),
                journal: format!("recovery/{transaction}/restore-journal.json"),
                phase: phase.to_string(),
                outcome,
                reboot_count,
                boot_id: boot_id.to_string(),
                status_sequence,
                journal_sha256: "23".repeat(32),
                error: None,
                installed_apk: None,
            })
            .unwrap()
        };
        let next_boot = "00000000-0000-0000-0000-000000000002";
        let final_boot = "00000000-0000-0000-0000-000000000003";
        let running = report("restore-policy-backup", DeviceOutcome::Running, 0, BOOT, 7);

        let spontaneous = report(
            "restore-policy-backup",
            DeviceOutcome::Running,
            0,
            final_boot,
            7,
        );
        let mut observer = DeviceWorkflowObserver::new(DeviceOperation::Restore);
        observer.observe(&running).unwrap();
        assert_eq!(
            observer.observe(&spontaneous).unwrap_err(),
            "device report changed without advancing status sequence"
        );

        let skipped_two = report(
            "restore-complete",
            DeviceOutcome::Complete,
            2,
            final_boot,
            33,
        );
        let mut observer = DeviceWorkflowObserver::new(DeviceOperation::Restore);
        observer.observe(&running).unwrap();
        assert_eq!(
            observer.observe(&skipped_two).unwrap().1,
            HostAction::Complete
        );

        let reboot_required = report(
            "restore-reboot-first",
            DeviceOutcome::RebootRequired,
            1,
            BOOT,
            14,
        );
        let resumed = report(
            "restore-runtime-apply",
            DeviceOutcome::Running,
            1,
            next_boot,
            16,
        );
        let complete = report(
            "restore-complete",
            DeviceOutcome::Complete,
            2,
            final_boot,
            33,
        );
        let mut observer = DeviceWorkflowObserver::new(DeviceOperation::Restore);
        observer.observe(&running).unwrap();
        observer.observe(&reboot_required).unwrap();
        observer.observe(&reboot_required).unwrap();
        assert_eq!(
            observer.observe(&resumed).unwrap().1,
            HostAction::ObserveAgain
        );
        assert_eq!(observer.observe(&complete).unwrap().1, HostAction::Complete);

        let install_transaction = "29".repeat(32);
        let install_report = |phase: &str,
                              outcome: DeviceOutcome,
                              reboot_count: u32,
                              boot_id: &str,
                              status_sequence: u64| {
            report_bytes(&DeviceReport {
                schema_version: 1,
                operation: DeviceOperation::Install,
                transaction_id: install_transaction.clone(),
                journal: format!("recovery/{install_transaction}/install-journal.json"),
                phase: phase.to_string(),
                outcome,
                reboot_count,
                boot_id: boot_id.to_string(),
                status_sequence,
                journal_sha256: "33".repeat(32),
                error: None,
                installed_apk: (outcome == DeviceOutcome::Complete).then(|| InstalledApk {
                    certificate_sha256: "44".repeat(32),
                    package_name: "ru.voboost".to_string(),
                    path: "/data/app/~~trace/ru.voboost-trace/base.apk".to_string(),
                    sha256: "55".repeat(32),
                    size: 7,
                    version_code: 1,
                }),
            })
            .unwrap()
        };
        let install_running =
            install_report("install-policy-backup", DeviceOutcome::Running, 0, BOOT, 4);
        let install_complete = install_report(
            "install-complete",
            DeviceOutcome::Complete,
            2,
            final_boot,
            36,
        );
        let mut install_observer = DeviceWorkflowObserver::new(DeviceOperation::Install);
        install_observer.observe(&install_running).unwrap();
        assert_eq!(
            install_observer.observe(&install_complete).unwrap().1,
            HostAction::Complete
        );

        let install_reboot_required = install_report(
            "install-reboot-first",
            DeviceOutcome::RebootRequired,
            1,
            BOOT,
            17,
        );
        let install_resumed =
            install_report("install-agents", DeviceOutcome::Running, 1, next_boot, 19);
        let mut install_observer = DeviceWorkflowObserver::new(DeviceOperation::Install);
        install_observer.observe(&install_running).unwrap();
        install_observer.observe(&install_reboot_required).unwrap();
        install_observer.observe(&install_reboot_required).unwrap();
        assert_eq!(
            install_observer.observe(&install_resumed).unwrap().1,
            HostAction::ObserveAgain
        );
        assert_eq!(
            install_observer.observe(&install_complete).unwrap().1,
            HostAction::Complete
        );
    }

    #[test]
    fn host_observer_only_reconnects_and_observes_after_admission() {
        for (outcome, expected) in [
            (DeviceOutcome::Running, HostAction::ObserveAgain),
            (
                DeviceOutcome::RebootRequired,
                HostAction::ReconnectThenObserve,
            ),
            (DeviceOutcome::Complete, HostAction::Complete),
        ] {
            let report = DeviceReport {
                schema_version: 1,
                operation: DeviceOperation::Restore,
                transaction_id: "01".repeat(32),
                journal: format!("recovery/{}/restore-journal.json", "01".repeat(32)),
                phase: "restore-runtime-apply".to_string(),
                outcome,
                reboot_count: 1,
                boot_id: BOOT.to_string(),
                status_sequence: 1,
                journal_sha256: "03".repeat(32),
                error: None,
                installed_apk: None,
            };
            assert_eq!(host_action(&report).unwrap(), expected);
        }
        let uninstall = DeviceReport {
            schema_version: 1,
            operation: DeviceOperation::Uninstall,
            transaction_id: "01".repeat(32),
            journal: format!("recovery/{}/uninstall-journal.json", "01".repeat(32)),
            phase: "uninstall-absence-verify".to_string(),
            outcome: DeviceOutcome::RebootRequired,
            reboot_count: 1,
            boot_id: BOOT.to_string(),
            status_sequence: 1,
            journal_sha256: "03".repeat(32),
            error: None,
            installed_apk: None,
        };
        assert_eq!(host_action(&uninstall).unwrap(), HostAction::ObserveAgain);
    }

    #[test]
    fn desktop_observation_reconnect_is_read_only_and_uninstall_absence_is_boot_bound() {
        let source = include_str!("device_workflow.rs");
        let observation = source
            .split("async fn observe_operation_bounded(")
            .nth(1)
            .and_then(|tail| tail.split("enum ObservationFailure").next())
            .expect("bounded observation helper");
        assert!(observation.contains("prepare_connection_with_budget"));
        assert!(observation.contains("AdbOperation::InspectOperation"));
        for mutation in [
            "AdbOperation::DeviceWorkflow",
            "AdbOperation::RequestDesktopUninstall",
            "AdbOperation::RequestStartupMode",
        ] {
            assert!(!observation.contains(mutation));
        }

        let workflow = source
            .split("pub(crate) async fn run_device_workflow(")
            .nth(1)
            .and_then(|tail| tail.split("async fn prepare_connection_bounded").next())
            .expect("desktop workflow");
        assert!(workflow.contains("parse_operation_inspection(result.stdout.as_bytes())"));
        assert!(workflow.contains("last_uninstall_boot_id"));
        assert!(workflow.contains("complete_uninstall_externally"));

        let terminal = source
            .split("async fn wait_for_new_boot_bounded(")
            .nth(1)
            .expect("bounded uninstall reboot confirmation");
        assert!(terminal.contains("boot_id != prior_boot_id"));
        let absence = source
            .split("async fn complete_uninstall_externally(")
            .nth(1)
            .and_then(|tail| tail.split("async fn wait_for_new_boot_bounded").next())
            .expect("external uninstall absence proof");
        assert!(absence.contains("AdbOperation::ObserveUninstallAbsence"));
    }

    #[test]
    fn metadata_integrity_rejection_is_distinct_from_retryable_transport() {
        let mut result = adb::CommandResult {
            success: false,
            exit_code: Some(73),
            stdout: String::new(),
            stderr: "inspect-operation stage=metadata\nmetadata=0:0:644:1:81a4\n".into(),
        };
        assert!(operation_integrity_failure(&result));
        assert!(
            observation_failure("inspect-operation", &result).contains("metadata=0:0:644:1:81a4")
        );
        for stderr in [
            "error: device offline\n",
            "inspect-operation stage=metadata\nmetadata=secret\n",
            "inspect-operation stage=metadata\nmetadata=0:0:644:1:81a4\nsecret",
        ] {
            result.stderr = stderr.into();
            assert!(!operation_integrity_failure(&result));
        }
        result.stderr = "inspect-operation stage=metadata\n".into();
        result.exit_code = Some(1);
        assert!(!operation_integrity_failure(&result));
        result.exit_code = Some(73);
        result.stdout = "private".into();
        assert!(!operation_integrity_failure(&result));
    }

    #[test]
    fn observation_failure_retains_safe_identity_without_private_output() {
        let result = adb::CommandResult {
            success: false,
            exit_code: Some(73),
            stdout: "attemptToken=private-secret".into(),
            stderr: "inspect-operation stage=metadata\n".into(),
        };
        let failure = observation_failure("inspect-operation", &result);
        assert!(failure.contains("class=operation-metadata"));
        assert!(failure.contains("stdout_sha256="));
        assert!(failure.contains("stderr_sha256="));
        assert!(!failure.contains("private-secret"));
        assert!(!failure.contains("attemptToken"));
        assert!(failure.len() < 400);
        let unknown = adb::CommandResult {
            stderr: "argv=/private/path capability=secret".into(),
            ..result
        };
        let failure = observation_failure("inspect-operation", &unknown);
        assert!(failure.contains("class=unrecognized"));
        assert!(!failure.contains("/private/path"));
        assert!(!failure.contains("capability"));
    }

    #[test]
    fn desktop_install_preparation_retains_results_and_available_identity() {
        let source = include_str!("device_workflow.rs");
        let staging = source
            .split("pub(crate) async fn stage_product(")
            .nth(1)
            .unwrap()
            .split("pub(crate) async fn inspect_device_workflow(")
            .next()
            .unwrap();
        assert!(staging.contains("Preparation::staging(transaction, &product.manifest_sha256()?)"));
        let preparation = source
            .split("async fn prepare_write_access(")
            .nth(1)
            .unwrap()
            .split("async fn prepare_connection_bounded(")
            .next()
            .unwrap();
        assert!(preparation.contains("install_preparation::write_access"));
        assert!(preparation.contains("install_preparation::log_receipt"));
    }

    #[test]
    fn status_rejects_unknown_fields_and_missing_install_evidence() {
        let unknown = complete_install()
            .splice(..1, b"{\"extra\":true,".iter().copied())
            .collect::<Vec<_>>();
        assert!(parse_device_report(&unknown).is_err());
        let missing = format!(
            "{{\"schemaVersion\":1,\"operation\":\"install\",\"transactionId\":\"{0}\",\"journal\":\"recovery/{0}/install-journal.json\",\"phase\":\"install-complete\",\"outcome\":\"complete\",\"rebootCount\":2,\"bootId\":\"{2}\",\"statusSequence\":36,\"journalSha256\":\"{1}\",\"error\":null,\"installedApk\":null}}\n",
            "01".repeat(32), "03".repeat(32), BOOT
        );
        assert!(parse_device_report(missing.as_bytes()).is_err());
    }

    #[test]
    fn admission_settling_is_read_only_and_transaction_bound() {
        let source = include_str!("device_workflow.rs");
        let settling = source
            .split("async fn observe_operation_with_budget(")
            .nth(1)
            .and_then(|tail| tail.split("async fn prepare_connection_bounded").next())
            .expect("admission settling helper");
        assert!(settling.contains("prepare_connection_with_budget"));
        assert!(settling.contains("AdbOperation::InspectOperation"));
        assert!(!settling.contains("AdbOperation::DeviceWorkflow"));
        assert!(!settling.contains("AdbOperation::RequestDesktopUninstall"));

        let mut observer = DeviceWorkflowObserver::new(DeviceOperation::Install);
        let accepted = complete_install();
        observer.observe(&accepted).unwrap();
        observer.observe(&accepted).unwrap();
        let foreign = String::from_utf8(accepted)
            .unwrap()
            .replace(&"01".repeat(32), &"02".repeat(32));
        assert!(observer.observe(foreign.as_bytes()).is_err());
        assert!(parse_operation_inspection(b"not-json\n").is_err());
    }

    #[test]
    fn restore_pretransaction_admission_is_definitive_without_observing_old_install() {
        let bytes = "{\"schemaVersion\":1,\"operation\":\"restore\",\"failureType\":\"pre-transaction\",\"error\":{\"code\":\"restore-pre-transaction-failed\",\"message\":\"committed inventory signature rejected\"}}\n";
        let mut result = adb::CommandResult {
            success: false,
            exit_code: Some(12),
            stdout: bytes.into(),
            stderr: String::new(),
        };
        assert_eq!(
            definitive_admission_failure(&result, DeviceOperation::Restore).as_deref(),
            Some("committed inventory signature rejected")
        );
        assert_eq!(
            admission_failure(&result),
            "committed inventory signature rejected"
        );
        assert_eq!(
            definitive_admission_failure(&result, DeviceOperation::Install).as_deref(),
            Some("pre-transaction failure operation differs from admission")
        );
        result.stdout.clear();
        assert_eq!(
            definitive_admission_failure(&result, DeviceOperation::Restore),
            None,
            "bare exit 12 must retain uncertain settling"
        );
        result.stderr = "adb: device offline".into();
        assert_eq!(
            definitive_admission_failure(&result, DeviceOperation::Restore),
            None
        );
    }

    #[test]
    fn restore_pretransaction_rejects_noncanonical_unsafe_and_foreign_reports() {
        let valid = "{\"schemaVersion\":1,\"operation\":\"restore\",\"failureType\":\"pre-transaction\",\"error\":{\"code\":\"restore-pre-transaction-failed\",\"message\":\"rejected\"}}\n";
        assert!(parse_device_output(valid.as_bytes()).is_ok());
        for bad in [
            valid.replace(
                "restore-pre-transaction-failed",
                "install-pre-transaction-failed",
            ),
            valid.replace("\"restore\"", "\"uninstall\""),
            valid.replace("rejected", &"x".repeat(513)),
            valid.replace("rejected", "bad\\nmessage"),
            valid.replace("rejected", ""),
            valid.replace("{\"schemaVersion", "{ \"schemaVersion"),
            valid.replace("\"failureType\"", "\"transactionId\":\"\",\"failureType\""),
        ] {
            assert!(
                parse_device_output(bad.as_bytes()).is_err(),
                "accepted unsafe report: {bad}"
            );
        }
    }
    #[test]
    fn strict_pre_transaction_failure_preserves_the_original_message_without_an_empty_id() {
        let bytes = b"{\"schemaVersion\":1,\"operation\":\"install\",\"failureType\":\"pre-transaction\",\"error\":{\"code\":\"install-pre-transaction-failed\",\"message\":\"product manifest signature is invalid\"}}\n";
        match parse_device_output(bytes).unwrap() {
            DeviceProgramOutput::PreTransactionFailure(failure) => {
                assert_eq!(
                    failure.error.message,
                    "product manifest signature is invalid"
                );
            }
            DeviceProgramOutput::Transaction(_) => panic!("failure acquired a transaction"),
        }
        assert!(!std::str::from_utf8(bytes)
            .unwrap()
            .contains("transactionId"));
        let mut noncanonical = bytes.to_vec();
        noncanonical.insert(1, b' ');
        assert!(parse_device_output(&noncanonical).is_err());
        let result = adb::CommandResult {
            success: false,
            exit_code: Some(1),
            stdout: String::from_utf8(bytes.to_vec()).unwrap(),
            stderr: String::new(),
        };
        assert_eq!(
            admission_failure(&result),
            "product manifest signature is invalid"
        );
    }

    #[test]
    fn authenticated_install_failure_requires_and_preserves_a_canonical_transaction() {
        let bytes = format!(
            "{{\"schemaVersion\":1,\"operation\":\"install\",\"transactionId\":\"{0}\",\"journal\":\"recovery/{0}/install-journal.json\",\"phase\":\"install-prepare\",\"outcome\":\"failed\",\"rebootCount\":0,\"bootId\":\"{2}\",\"statusSequence\":3,\"journalSha256\":\"{1}\",\"error\":{{\"code\":\"install-failed\",\"message\":\"policy apply failed\"}},\"installedApk\":null}}\n",
            "ab".repeat(32), "03".repeat(32), BOOT
        );
        let report = parse_device_report(bytes.as_bytes()).unwrap();
        assert_eq!(report.transaction_id, "ab".repeat(32));
        assert_eq!(report.error.unwrap().message, "policy apply failed");
    }

    #[test]
    fn observer_binds_one_device_transaction() {
        let mut observer = DeviceWorkflowObserver::new(DeviceOperation::Install);
        observer.observe(&complete_install()).unwrap();
        let changed = String::from_utf8(complete_install())
            .unwrap()
            .replace(&"01".repeat(32), &"03".repeat(32));
        assert!(observer.observe(changed.as_bytes()).is_err());
    }

    #[test]
    fn observer_accepts_only_byte_identical_repeats_at_one_sequence() {
        let bytes = complete_install();
        let mut observer = DeviceWorkflowObserver::new(DeviceOperation::Install);
        observer.observe(&bytes).unwrap();
        observer.observe(&bytes).unwrap();

        let changed = String::from_utf8(bytes)
            .unwrap()
            .replace(&"03".repeat(32), &"04".repeat(32));
        assert!(observer.observe(changed.as_bytes()).is_err());
    }

    #[test]
    fn installed_apk_path_is_dynamic_but_canonical_and_bounded() {
        assert!(is_installed_apk_path(
            "/data/app/~~token/ru.voboost-token/base.apk"
        ));
        assert!(!is_installed_apk_path("/data/app/ru.voboost/../base.apk"));
        assert!(!is_installed_apk_path("/system/app/ru.voboost/base.apk"));
    }

    #[test]
    fn install_application_phase_uses_the_canonical_short_name() {
        assert!(is_phase(DeviceOperation::Install, "install-app"));
        assert!(!is_phase(DeviceOperation::Install, "install-app-apply"));
        assert_eq!(install_phase_number("install-runtime-apply"), Some(3));
        assert_eq!(install_phase_number("install-app"), Some(4));
        assert_eq!(install_phase_number("install-agents"), Some(7));
    }

    #[test]
    fn restore_and_uninstall_phase_vocabularies_are_closed() {
        assert_eq!(update_phase_number("update-product-complete"), Some(26));
        assert_eq!(
            update_phase_number("update-product-late-rollback-reboot-required"),
            Some(25)
        );
        assert_eq!(update_phase_number("update-complete"), None);
        assert_eq!(restore_phase_number("restore-reboot-second"), Some(7));
        assert!(is_phase(
            DeviceOperation::Uninstall,
            "uninstall-terminal-cleanup"
        ));
        assert!(!is_phase(DeviceOperation::Restore, "restore-anything"));
        assert!(!is_phase(DeviceOperation::Uninstall, "uninstall-reboot"));
        assert!(!is_phase(DeviceOperation::Uninstall, "uninstall-complete"));
    }

    #[test]
    fn install_status_sequence_matches_device_emitter() {
        for (phase, number) in [
            ("install-prepare", 1_u64),
            ("install-app", 4),
            ("install-reboot-first", 6),
            ("install-complete", 12),
        ] {
            assert_eq!(
                install_status_sequence(phase, DeviceOutcome::Running),
                Some(number * 3 - 2)
            );
            for outcome in [
                DeviceOutcome::RebootRequired,
                DeviceOutcome::Complete,
                DeviceOutcome::Failed,
            ] {
                let expected = if outcome == DeviceOutcome::RebootRequired {
                    number * 3 - 1
                } else {
                    number * 3
                };
                assert_eq!(install_status_sequence(phase, outcome), Some(expected));
            }
        }
        assert_eq!(
            device_status_sequence(
                DeviceOperation::Restore,
                "restore-reboot-first",
                DeviceOutcome::RebootRequired,
            ),
            Some(14)
        );
        assert_eq!(
            device_status_sequence(
                DeviceOperation::Uninstall,
                "uninstall-absence-verify",
                DeviceOutcome::RebootRequired,
            ),
            Some(20)
        );
    }

    #[test]
    fn only_the_first_install_reboot_can_be_relayed_by_desktop() {
        let raw = include_bytes!("../../tests/fixtures/wire/operation-install-complete.json");
        let mut report = parse_device_report(raw).unwrap();
        report.outcome = DeviceOutcome::RebootRequired;
        report.phase = "install-reboot-first".into();
        assert!(host_reboot_relay(&report, false));
        report.phase = "install-reboot-second".into();
        assert_eq!(host_action(&report), Ok(HostAction::ReconnectThenObserve));
        assert!(!host_reboot_relay(&report, false));
        report.phase = "install-reboot-first".into();
        report.outcome = DeviceOutcome::Running;
        assert!(!host_reboot_relay(&report, false));
    }

    #[test]
    fn device_local_uninstall_complete_is_rejected() {
        let report = DeviceReport {
            schema_version: 1,
            operation: DeviceOperation::Uninstall,
            transaction_id: "01".repeat(32),
            journal: format!("recovery/{}/uninstall-journal.json", "01".repeat(32)),
            phase: "uninstall-complete".to_string(),
            outcome: DeviceOutcome::Complete,
            reboot_count: 1,
            boot_id: BOOT.to_string(),
            status_sequence: 1,
            journal_sha256: "03".repeat(32),
            error: None,
            installed_apk: None,
        };
        assert!(host_action(&report).is_err());
        let bytes = [serde_json::to_vec(&report).unwrap(), b"\n".to_vec()].concat();
        assert!(parse_device_report(&bytes).is_err());
    }

    fn absence_bytes(boot_id: &str, failed: &[&str]) -> Vec<u8> {
        let observation = UninstallAbsenceObservation {
            schema_version: 1,
            boot_id: boot_id.to_string(),
            checks: ABSENCE_CHECKS
                .iter()
                .map(|name| AbsenceCheck {
                    name: (*name).to_string(),
                    absent: !failed.contains(name),
                })
                .collect(),
        };
        [serde_json::to_vec(&observation).unwrap(), b"\n".to_vec()].concat()
    }

    #[test]
    fn ready_boot_requires_positive_same_boot_output() {
        let expected = "01234567-89ab-cdef-0123-456789abcdef";
        let mut response = adb::CommandResult {
            success: true,
            exit_code: Some(0),
            stdout: String::new(),
            stderr: String::new(),
        };
        assert!(!confirm_ready_boot(&response, expected).unwrap());
        response.stdout = format!("{expected}\n");
        assert!(confirm_ready_boot(&response, expected).unwrap());
        response.stderr = "Can't find service: package".into();
        assert!(!confirm_ready_boot(&response, expected).unwrap());
        response.stderr.clear();
        assert!(confirm_ready_boot(&response, "11234567-89ab-cdef-0123-456789abcdef").is_err());
    }

    #[test]
    fn uninstall_receipt_requires_external_complete_absence_after_root_removal() {
        let bytes = absence_bytes("01234567-89ab-cdef-0123-456789abcdef", &[]);
        let observation = parse_uninstall_absence(&bytes).unwrap();
        assert_eq!(absence_decision(&observation), AbsenceDecision::Complete);
        assert_eq!(observation.checks.len(), ABSENCE_CHECKS.len());

        let incomplete = parse_uninstall_absence(&absence_bytes(
            "01234567-89ab-cdef-0123-456789abcdef",
            &["processes", "policy"],
        ))
        .unwrap();
        assert_eq!(
            absence_decision(&incomplete),
            AbsenceDecision::Failed(
                "external uninstall absence predicate failed: processes,policy".into()
            )
        );
    }

    #[test]
    fn desktop_observer_never_owns_uninstall_reboot() {
        let source = include_str!("operations.rs");
        assert!(!source.contains("RebootForUninstall"));
        assert!(!source.contains("sys.powerctl"));
        let incomplete = parse_uninstall_absence(&absence_bytes(
            "01234567-89ab-cdef-0123-456789abcdef",
            &["init-services"],
        ))
        .unwrap();
        assert!(matches!(
            absence_decision(&incomplete),
            AbsenceDecision::Failed(_)
        ));
    }

    #[test]
    fn uninstall_absence_parser_requires_exact_canonical_check_set() {
        let mut observation =
            parse_uninstall_absence(&absence_bytes("01234567-89ab-cdef-0123-456789abcdef", &[]))
                .unwrap();
        observation.checks.pop();
        let bytes = [serde_json::to_vec(&observation).unwrap(), b"\n".to_vec()].concat();
        assert!(parse_uninstall_absence(&bytes).is_err());
    }

    fn foreign_report(operation: DeviceOperation, outcome: DeviceOutcome) -> DeviceReport {
        DeviceReport {
            schema_version: 1,
            operation,
            transaction_id: "91".repeat(32),
            journal: format!(
                "recovery/{}/{}",
                "91".repeat(32),
                crate::operation_lifecycle::journal_basename(operation_name(operation)).unwrap()
            ),
            phase: format!("{}-complete", operation_name(operation)),
            outcome,
            reboot_count: 0,
            boot_id: BOOT.to_string(),
            status_sequence: 1,
            journal_sha256: "92".repeat(32),
            error: None,
            installed_apk: None,
        }
    }

    #[test]
    fn uninstall_checks_admission_while_the_completed_install_report_is_retained() {
        let install_complete = foreign_report(DeviceOperation::Install, DeviceOutcome::Complete);
        let retained = DeviceWorkflowStart::Existing(Box::new(install_complete));
        assert!(observation_precedes_admission(DeviceOperation::Uninstall, &retained));
        assert!(!observation_precedes_admission(DeviceOperation::Install, &retained));

        let uninstalled = foreign_report(DeviceOperation::Uninstall, DeviceOutcome::Complete);
        assert!(!observation_precedes_admission(
            DeviceOperation::Uninstall,
            &DeviceWorkflowStart::Existing(Box::new(uninstalled)),
        ));

        let install_running = foreign_report(DeviceOperation::Install, DeviceOutcome::Running);
        assert!(!observation_precedes_admission(
            DeviceOperation::Uninstall,
            &DeviceWorkflowStart::Existing(Box::new(install_running)),
        ));
        assert!(observation_precedes_admission(
            DeviceOperation::Uninstall,
            &DeviceWorkflowStart::New,
        ));
    }

    #[test]
    fn stale_complete_foreign_operation_waits_for_uninstall_overwrite() {
        let install_complete = foreign_report(DeviceOperation::Install, DeviceOutcome::Complete);
        assert!(matches!(
            classify_foreign_observed_operation(DeviceOperation::Uninstall, &install_complete),
            ForeignOperation::StaleComplete { .. }
        ));

        let restore_complete = foreign_report(DeviceOperation::Restore, DeviceOutcome::Complete);
        assert!(matches!(
            classify_foreign_observed_operation(DeviceOperation::Uninstall, &restore_complete),
            ForeignOperation::StaleComplete { .. }
        ));
    }

    #[test]
    fn active_foreign_operation_fails_closed() {
        let install_running = foreign_report(DeviceOperation::Install, DeviceOutcome::Running);
        assert_eq!(
            classify_foreign_observed_operation(DeviceOperation::Uninstall, &install_running),
            ForeignOperation::Active
        );

        let restore_reboot =
            foreign_report(DeviceOperation::Restore, DeviceOutcome::RebootRequired);
        assert_eq!(
            classify_foreign_observed_operation(DeviceOperation::Uninstall, &restore_reboot),
            ForeignOperation::Active
        );
    }

    #[test]
    fn unfinished_reapply_resumes_the_retained_package_without_a_new_transaction() {
        let manifest = "ab".repeat(32);
        assert!(
            authorize_read_only_reconnect(&AdbOperation::InspectUpdateProposal("ab".repeat(32)))
                .is_ok()
        );
        let rejected = AdbOperation::InspectUpdateProposal("../foreign".into()).adb_args();
        assert_eq!(rejected.last().map(String::as_str), Some("exit 75"));
        let mut report = foreign_report(DeviceOperation::Update, DeviceOutcome::Running);
        report.journal = format!("recovery/{}/product-proposal.json", report.transaction_id);
        let proposal = serde_json::json!({"schemaVersion":1,"operation":"product-update-proposal","candidate":{"transactionId":report.transaction_id,"manifestSha256":manifest}});
        let bytes = serde_json::to_vec(&proposal).unwrap();
        for outcome in [
            DeviceOutcome::Running,
            DeviceOutcome::RebootRequired,
            DeviceOutcome::Failed,
        ] {
            report.outcome = outcome;
            assert_eq!(
                retained_update_transaction(&report, &bytes, &manifest).unwrap(),
                report.transaction_id
            );
        }
        assert!(retained_update_transaction(&report, &bytes, &"cd".repeat(32)).is_err());
        let mut other = proposal.clone();
        other["candidate"]["transactionId"] = serde_json::json!("ef".repeat(32));
        assert!(retained_update_transaction(
            &report,
            &serde_json::to_vec(&other).unwrap(),
            &manifest
        )
        .is_err());
        report.journal = "recovery/foreign/product-proposal.json".into();
        assert!(retained_update_transaction(&report, &bytes, &manifest).is_err());
        report.journal = format!("recovery/{}/product-proposal.json", report.transaction_id);
        report.operation = DeviceOperation::Install;
        assert!(retained_update_transaction(&report, &bytes, &manifest).is_err());
        report.operation = DeviceOperation::Update;
        report.outcome = DeviceOutcome::Complete;
        assert!(retained_update_transaction(&report, &bytes, &manifest).is_err());
        report.outcome = DeviceOutcome::Running;
        assert!(retained_update_transaction(&report, b"{", &manifest).is_err());
        assert!(retained_update_transaction(
            &report,
            b"{\"schemaVersion\":1,\"schemaVersion\":1}",
            &manifest
        )
        .is_err());
    }

    #[test]
    fn production_reinstall_prepares_write_access_and_restores_enforcing() {
        let source = include_str!("device_workflow.rs");
        let route = source
            .split("pub(crate) async fn apply_existing_product(")
            .nth(1)
            .unwrap()
            .split("pub(crate) async fn stage_product(")
            .next()
            .unwrap();
        let validation = route.find("validate_reinstall_admission(").unwrap();
        let preparation = route
            .find("prepare_write_access(app, serial, &preparation).await?")
            .unwrap();
        let staging = route.find("OfflineStage::Prepare {").unwrap();
        let admission = route
            .find("let admission = adb::execute_operation")
            .unwrap();
        let observation = route.find("check_offline_admission(").unwrap();
        assert!(validation < preparation && preparation < staging && staging < admission);
        assert!(!route[admission..observation].contains("AdbOperation::EnforceSelinux"));
        assert!(route.contains(
            "let enforced = run_required(app, serial, AdbOperation::EnforceSelinux).await"
        ));
        assert_eq!(
            route
                .matches("let admission = adb::execute_operation")
                .count(),
            1
        );
    }

    #[test]
    fn install_inspection_does_not_mutate_selinux() {
        let source = include_str!("device_workflow.rs");
        let inspection = source
            .split("pub(crate) async fn inspect_device_workflow(")
            .nth(1)
            .unwrap()
            .split("let result = observe_operation_bounded")
            .next()
            .unwrap();
        assert!(!inspection.contains("AdbOperation::EnforceSelinux"));
        assert!(!inspection.contains("AdbOperation::RelaxFirstPhase"));
    }
}

fn cluster_pairing_profile(powertrain: Option<String>) -> crate::cluster_pairing::PairingProfile {
    crate::cluster_pairing::PairingProfile::free_a9(powertrain)
}

async fn cluster_install_selected(
    app: &AppHandle,
    serial: &DeviceSerial,
    product: &PackagedProduct,
) -> Result<bool, String> {
    if !product.verified().manifest.artifacts.iter()
        .any(|entry| entry.role == crate::product_core::ArtifactRole::QnxDaemon)
    {
        return Ok(false);
    }
    let candidate = super::device_compatibility::inspect_device_compatibility(
        app.clone(), serial.as_str().to_string(),
    ).await?;
    candidate.cluster_applicability()
}

#[cfg(target_os = "macos")]
async fn stage_cluster_install(
    app: &AppHandle,
    serial: &DeviceSerial,
    transaction: &str,
    manifest: &str,
) -> Result<(), String> {
    let temporary = app.path().app_data_dir()
        .map_err(|_| "cannot resolve protected Cluster staging")?
        .join("cluster-install-staging");
    private_cluster_directory(&temporary)?;
    let transaction_to_prepare = transaction.to_owned();
    let manifest = manifest.to_owned();
    let bytes = tokio::task::spawn_blocking(move || {
        crate::cluster_pairing::install_setup(&temporary, &transaction_to_prepare, &manifest)
    }).await.map_err(|_| "Cluster setup generation failed")??;
    adb::stage_cluster_install(app, serial, transaction, bytes).await
}

#[cfg(not(target_os = "macos"))]
async fn stage_cluster_install(
    _app: &AppHandle,
    _serial: &DeviceSerial,
    _transaction: &str,
    _manifest: &str,
) -> Result<(), String> {
    Err("Cluster install provisioning requires macOS system LibreSSL".into())
}

/// The head unit owns the immutable install after admission. The desktop only
/// observes the protected completion and the current authenticated QNX status.
pub(crate) async fn wait_for_cluster_install(
    app: &AppHandle,
    serial: &DeviceSerial,
    product: &PackagedProduct,
) -> Result<(), String> {
    if !cluster_install_selected(app, serial, product).await? {
        return Ok(());
    }
    let budget = crate::device_core::WaitBudget::new();
    logger::log(
        "INFO",
        "Waiting for the head unit to finish setting up the instrument cluster",
    );
    let mut status = ClusterInstallStatus::Disconnected;
    while let Some(remaining) = budget.remaining() {
        status = inspect_cluster_install(app, serial, product, remaining).await?;
        if status == ClusterInstallStatus::Ready {
            logger::log("INFO", "Instrument cluster installation confirmed");
            return Ok(());
        }
        if let Some(pause) = budget.pause() {
            tokio::time::sleep(pause).await;
        }
    }
    if status == ClusterInstallStatus::Pending {
        Err("The head unit is still installing the instrument cluster. Rerun Install to check its progress.".into())
    } else {
        Err("Connect the USB cable and rerun Install to check instrument cluster progress. The head unit continues the accepted installation.".into())
    }
}

#[derive(PartialEq)]
enum ClusterInstallStatus {
    Ready,
    Pending,
    Disconnected,
}

const CLUSTER_INSTALL_PROBE_BUDGET: std::time::Duration = std::time::Duration::from_secs(30);

/// Checks the already accepted install once without staging files or waiting for completion.
pub(crate) async fn cluster_install_ready(
    app: &AppHandle,
    serial: &DeviceSerial,
    product: &PackagedProduct,
) -> Result<bool, String> {
    if !cluster_install_selected(app, serial, product).await? {
        return Ok(true);
    }
    Ok(
        inspect_cluster_install(app, serial, product, CLUSTER_INSTALL_PROBE_BUDGET).await?
            == ClusterInstallStatus::Ready,
    )
}

async fn inspect_cluster_install(
    app: &AppHandle,
    serial: &DeviceSerial,
    product: &PackagedProduct,
    remaining: std::time::Duration,
) -> Result<ClusterInstallStatus, String> {
    use voboost_contract_core::qnx_pairing::InstallCompletion;
    use ClusterInstallStatus::{Disconnected, Pending, Ready};

    let deadline = tokio::time::Instant::now() + remaining.min(CLUSTER_INSTALL_PROBE_BUDGET);
    let read = |operation: AdbOperation| async move {
        let remaining = deadline.checked_duration_since(tokio::time::Instant::now())?;
        let timeout = remaining.min(operation.deadline());
        adb::execute_operation_bounded(app.clone(), operation, Some(serial.clone()), timeout)
            .await
            .ok()
    };
    let transaction = crate::commands::product::install_transaction_id(product)?;
    let manifest = product.manifest_sha256()?;
    let (_, catalog) = product.identity("agents.json")?;
    let Some(reply) = read(AdbOperation::InspectClusterInstall(transaction.clone())).await else {
        return Ok(Disconnected);
    };
    if !reply.success && matches!(reply.exit_code, Some(41 | 42)) {
        return Err("The head unit returned invalid Cluster installation evidence".into());
    }
    if !reply.success || !reply.stderr.is_empty() {
        return Ok(Disconnected);
    }
    if reply.stdout == "pending\n" {
        return Ok(Pending);
    }
    let completed = InstallCompletion::parse(reply.stdout.as_bytes(), &transaction, &manifest)?;

    let Some(reply) = read(AdbOperation::Observe).await else {
        return Ok(Disconnected);
    };
    if !reply.success || !reply.stderr.is_empty() {
        return Ok(Pending);
    }
    let observation = crate::observe_core::parse(&reply.stdout)?;
    let Some(snapshot) = cluster_install_snapshot(&observation, &catalog) else {
        return Ok(Pending);
    };
    let Some(reply) = read(AdbOperation::InspectInstalled).await else {
        return Ok(Disconnected);
    };
    if !reply.success || !reply.stderr.is_empty() {
        return Ok(Pending);
    }
    verify_installed_content(
        crate::device_core::installed_content_identity(reply.stdout.as_bytes())?,
        &manifest,
    )?;
    let Some(reply) = read(AdbOperation::InspectUninstallProtocol).await else {
        return Ok(Disconnected);
    };
    if !reply.success || !reply.stderr.is_empty() {
        return Ok(Pending);
    }
    let pairing = cluster_install_pairing(&completed, parse_uninstall_protocol(&reply)?)?;
    // The receipt proves historical completion. The selected endpoint's
    // current signed QNX observation and live service establish readiness.
    if confirm_cluster_install(app, serial, product, pairing, snapshot, deadline).await? {
        Ok(Ready)
    } else {
        Ok(Pending)
    }
}

fn cluster_install_pairing(
    completed: &voboost_contract_core::qnx_pairing::InstallCompletion,
    protocol: Option<DeviceUninstallProtocol>,
) -> Result<crate::cluster_pairing::Identity, String> {
    match protocol {
        Some(DeviceUninstallProtocol::Cluster(pairing)) if pairing.pair_id == completed.pair_id => {
            Ok(pairing)
        }
        _ => Err("Cluster installation evidence differs from the current pairing".into()),
    }
}

fn cluster_install_snapshot(
    observation: &serde_json::Value,
    expected_catalog: &str,
) -> Option<voboost_contract_core::cluster::ClusterSnapshot> {
    use voboost_contract_core::cluster::{ClusterSnapshot, DeliveryState};

    let runtime = &observation["data"]["files"]["runtime"];
    if runtime["current"].as_bool() != Some(true) {
        return None;
    }
    let snapshot =
        serde_json::from_value::<ClusterSnapshot>(runtime["data"]["cluster"].clone()).ok()?;
    (snapshot.validate().is_ok()
        && matches!(snapshot.delivery_state, DeliveryState::Idle)
        && snapshot.catalog_sha256 == expected_catalog
        && snapshot.generation_id.is_some()
        && snapshot
            .boot_id
            .as_deref()
            .is_some_and(voboost_contract_core::digest)
        && snapshot
            .daemon_epoch
            .as_deref()
            .is_some_and(voboost_contract_core::digest)
        && snapshot.observation_revision > 0)
        .then_some(snapshot)
}

#[cfg(all(target_os = "macos", voboost_native_adb))]
async fn confirm_cluster_install(
    app: &AppHandle,
    serial: &DeviceSerial,
    product: &PackagedProduct,
    pairing: crate::cluster_pairing::Identity,
    snapshot: voboost_contract_core::cluster::ClusterSnapshot,
    deadline: tokio::time::Instant,
) -> Result<bool, String> {
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };
    struct Cancellation(Arc<AtomicBool>);
    impl Drop for Cancellation {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Release);
        }
    }
    if deadline <= tokio::time::Instant::now() {
        return Ok(false);
    }
    let keys = app
        .path()
        .home_dir()
        .map_err(|_| "cannot resolve native ADB keys")?
        .join(".android");
    let serial = serial.clone();
    let manifest = product.verified().manifest_bytes().to_vec();
    let public_key = *product.verified().public_key();
    let cancel = Arc::new(AtomicBool::new(false));
    let _cancel_on_exit = Cancellation(Arc::clone(&cancel));
    let supervision = super::device_lock::retain_serial_supervision(serial.as_str());
    let worker = tokio::task::spawn_blocking(move || {
        let _supervision = supervision;
        let mut transport = crate::cluster_bootstrap::NativeTransport::new(&keys, &serial, cancel);
        cluster_active(&mut transport, &pairing, &snapshot, &manifest, &public_key)
    });
    match tokio::time::timeout_at(deadline, worker).await {
        Ok(Ok(Ok(ready))) => Ok(ready),
        Ok(Ok(Err(_))) | Err(_) => Ok(false),
        Ok(Err(_)) => Err("QNX readiness observation worker failed".into()),
    }
}

#[cfg(not(all(target_os = "macos", voboost_native_adb)))]
async fn confirm_cluster_install(
    _app: &AppHandle,
    _serial: &DeviceSerial,
    _product: &PackagedProduct,
    _pairing: crate::cluster_pairing::Identity,
    _snapshot: voboost_contract_core::cluster::ClusterSnapshot,
    _deadline: tokio::time::Instant,
) -> Result<bool, String> {
    Err("QNX installation verification requires the native macOS installer transport".into())
}

#[cfg(any(test, all(target_os = "macos", voboost_native_adb)))]
#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct ClusterActiveGeneration {
    schema_version: u32,
    pair_id: String,
    authority_epoch: String,
    generation: Option<String>,
}

#[cfg(any(test, all(target_os = "macos", voboost_native_adb)))]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClusterActiveService {
    schema_version: u32,
    running: bool,
    boot_id: String,
    daemon_epoch: String,
    generation_id: String,
    desired_revision: u64,
    desired_sha256: String,
}

#[cfg(any(test, all(target_os = "macos", voboost_native_adb)))]
fn cluster_active(
    transport: &mut impl voboost_qconn::bootstrap::Transport,
    pairing: &crate::cluster_pairing::Identity,
    snapshot: &voboost_contract_core::cluster::ClusterSnapshot,
    expected_manifest: &[u8],
    public_key: &[u8; 32],
) -> Result<bool, String> {
    use voboost_contract_core::{
        digest,
        install_layout::{CURRENT, GENERATIONS},
        release::{verify_manifest_signature, MANIFEST_NAME, MANIFEST_SIGNATURE_NAME},
    };

    let (Some(boot), Some(epoch), Some(generation)) = (
        snapshot.boot_id.as_deref(),
        snapshot.daemon_epoch.as_deref(),
        snapshot.generation_id.as_deref(),
    ) else {
        return Ok(false);
    };
    let generations = format!("/var/voboost/{GENERATIONS}");
    let read_active = |transport: &mut _| -> Result<ClusterActiveGeneration, String> {
        let bytes = voboost_qconn::bootstrap::Transport::read(
            transport,
            &format!("{generations}/{CURRENT}"),
            65536,
        )?;
        serde_json::from_slice(&bytes).map_err(|_| "invalid QNX active generation evidence".into())
    };
    let active = read_active(transport)?;
    let Some(storage) = active.generation.as_deref().filter(|id| digest(id)) else {
        return Ok(false);
    };
    if active.schema_version != 1
        || active.pair_id != pairing.pair_id
        || active.authority_epoch != pairing.authority_epoch
    {
        return Ok(false);
    }
    let bytes = transport.read(
        &format!("/var/voboost/bin/{MANIFEST_NAME}"),
        expected_manifest.len(),
    )?;
    let signature = transport.read(&format!("/var/voboost/bin/{MANIFEST_SIGNATURE_NAME}"), 64)?;
    if bytes != expected_manifest
        || verify_manifest_signature(&bytes, &signature, public_key).is_err()
        || transport.read(
            &format!("{generations}/{storage}/{MANIFEST_NAME}"),
            expected_manifest.len(),
        )? != expected_manifest
    {
        return Ok(false);
    }
    let service: ClusterActiveService =
        serde_json::from_slice(&transport.read("/var/voboost/service.json", 2048)?)
            .map_err(|_| "invalid QNX active service evidence")?;
    Ok(service.schema_version == 1
        && service.running
        && service.boot_id == boot
        && service.daemon_epoch == epoch
        && service.generation_id == generation
        && service.desired_revision == snapshot.desired_revision
        && service.desired_sha256 == snapshot.desired_sha256
        && read_active(transport)? == active
        && voboost_qconn::bootstrap::confirm_installed_service(
            transport,
            &pairing.pair_id,
            boot,
            epoch,
        )?)
}

#[cfg(test)]
mod cluster_install_readiness_tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};
    use serde_json::json;
    use std::collections::BTreeMap;
    use voboost_contract_core::{
        cluster::ClusterSnapshot, qnx_pairing::InstallCompletion, release::Manifest,
    };
    use voboost_qconn::bootstrap::Transport;

    const MANIFEST: &[u8] =
        include_bytes!("../../../../voboost/release/fixtures/voboost/valid/minimal.json");
    const ACTIVE: &str = "/var/voboost/generations/current";
    const SERVICE: &str = "/var/voboost/service.json";
    const INSTALLED_MANIFEST: &str = "/var/voboost/bin/voboost.json";
    const INSTALLED_SIGNATURE: &str = "/var/voboost/bin/voboost.json.sig";

    struct Readback {
        files: BTreeMap<String, Vec<u8>>,
        process: Vec<u8>,
    }

    impl Transport for Readback {
        fn read(&mut self, path: &str, maximum: usize) -> Result<Vec<u8>, String> {
            let bytes = &self.files[path];
            assert!(bytes.len() <= maximum, "{path} exceeds fixture bound");
            Ok(bytes.clone())
        }

        fn upload(&mut self, _: &str, _: &[u8], _: u32) -> Result<(), String> {
            panic!("install readiness must only observe");
        }

        fn rename(&mut self, _: &str, _: &str) -> Result<(), String> {
            panic!("install readiness must only observe");
        }

        fn launch(&mut self, _: &str, _: &[&str]) -> Result<(), String> {
            panic!("install readiness must only observe");
        }

        fn launch_receipt(&mut self, executable: &str, argv: &[&str]) -> Result<Vec<u8>, String> {
            assert_eq!(executable, "/bin/pidin");
            assert_eq!(argv, ["/bin/pidin", "-p", "891", "ar"]);
            Ok(self.process.clone())
        }
    }

    fn pairing() -> crate::cluster_pairing::Identity {
        crate::cluster_pairing::Identity {
            pair_id: "3".repeat(64),
            authority_epoch: "4".repeat(64),
            qnx_public_key: "5".repeat(64),
        }
    }

    fn published_manifest() -> Manifest {
        Manifest::parse(MANIFEST).unwrap()
    }

    fn packaged_catalog() -> String {
        published_manifest()
            .agent_catalog_sha256()
            .unwrap()
            .to_owned()
    }

    fn completion(boot: &str) -> InstallCompletion {
        InstallCompletion {
            schema_version: 1,
            android_transaction_id: "1".repeat(64),
            cluster_transaction_id: "2".repeat(64),
            release_manifest_sha256: published_manifest().digest().unwrap(),
            pair_id: pairing().pair_id,
            boot_id: boot.into(),
        }
    }

    fn observation(catalog: &str, boot: &str) -> serde_json::Value {
        let desired = voboost_contract_core::cluster::desired_digest(&[]).unwrap();
        json!({"data":{"files":{"runtime":{"current":true,"data":{"cluster":{
            "schemaVersion": 1,
            "domain": "cluster",
            "snapshotRevision": 7,
            "catalogSha256": catalog,
            "generationId": "6".repeat(64),
            "desiredRevision": 2,
            "desiredSha256": desired,
            "observationRevision": 5,
            "bootId": boot,
            "daemonEpoch": "7".repeat(64),
            "deliveryState": "idle",
            "agents": []
        }}}}}})
    }

    fn fixture(snapshot: &ClusterSnapshot, sign: &SigningKey) -> Readback {
        let pair = pairing();
        let storage = "8".repeat(64);
        let boot = snapshot.boot_id.as_deref().unwrap();
        Readback {
            files: BTreeMap::from([
                (
                    ACTIVE.into(),
                    serde_json::to_vec(&json!({
                        "schemaVersion": 1,
                        "pairId": pair.pair_id,
                        "authorityEpoch": pair.authority_epoch,
                        "generation": storage,
                        "observationRevision": 5,
                    }))
                    .unwrap(),
                ),
                (INSTALLED_MANIFEST.into(), MANIFEST.to_vec()),
                (
                    INSTALLED_SIGNATURE.into(),
                    sign.sign(MANIFEST).to_bytes().to_vec(),
                ),
                (
                    format!("/var/voboost/generations/{storage}/voboost.json"),
                    MANIFEST.to_vec(),
                ),
                (
                    SERVICE.into(),
                    serde_json::to_vec(&json!({
                        "schemaVersion": 1,
                        "pid": 891,
                        "running": true,
                        "bootId": boot,
                        "daemonEpoch": snapshot.daemon_epoch,
                        "generationId": snapshot.generation_id,
                        "desiredRevision": snapshot.desired_revision,
                        "desiredSha256": snapshot.desired_sha256,
                    }))
                    .unwrap(),
                ),
                (
                    format!("/dev/shmem/voboost-boot-{}", pair.pair_id),
                    format!("{boot}\n").into_bytes(),
                ),
                (
                    "/var/voboost/supervisor.delivery".into(),
                    format!("VBCSUP1\n{boot}\n").into_bytes(),
                ),
            ]),
            process: b"891 /var/voboost/bin/voboost-cluster-daemon daemon /var/voboost/boot.json\n"
                .to_vec(),
        }
    }

    // The protected completion belongs to the original install transaction and
    // the current pairing. A later boot can supply new independent live proof.
    #[test]
    fn confirmed_cluster_install_survives_an_ordinary_qnx_restart() {
        let catalog = packaged_catalog();
        let installed_boot = "b".repeat(64);
        let current_boot = "c".repeat(64);
        let installed = completion(&installed_boot);
        let bytes = voboost_contract_core::ascii_json(&installed).unwrap();
        let receipt = InstallCompletion::parse(
            &bytes,
            &installed.android_transaction_id,
            &installed.release_manifest_sha256,
        )
        .unwrap();
        let pair =
            cluster_install_pairing(&receipt, Some(DeviceUninstallProtocol::Cluster(pairing())))
                .unwrap();
        let sign = SigningKey::from_bytes(&[37; 32]);
        for boot in [&installed_boot, &current_boot] {
            let snapshot =
                cluster_install_snapshot(&observation(&catalog, boot), &catalog).unwrap();
            assert!(cluster_active(
                &mut fixture(&snapshot, &sign),
                &pair,
                &snapshot,
                MANIFEST,
                sign.verifying_key().as_bytes(),
            )
            .unwrap());
        }
    }

    #[test]
    fn retained_install_requires_exact_transaction_release_and_pair() {
        let installed = completion(&"b".repeat(64));
        let bytes = voboost_contract_core::ascii_json(&installed).unwrap();
        assert!(InstallCompletion::parse(
            &bytes,
            &"9".repeat(64),
            &installed.release_manifest_sha256,
        )
        .is_err());
        assert!(InstallCompletion::parse(
            &bytes,
            &installed.android_transaction_id,
            &"9".repeat(64),
        )
        .is_err());
        assert!(InstallCompletion::parse(
            &bytes[..bytes.len() - 1],
            &installed.android_transaction_id,
            &installed.release_manifest_sha256,
        )
        .is_err());
        let mut other = pairing();
        other.pair_id = "9".repeat(64);
        assert!(
            cluster_install_pairing(&installed, Some(DeviceUninstallProtocol::Cluster(other)))
                .is_err()
        );
        assert!(
            cluster_install_pairing(&installed, Some(DeviceUninstallProtocol::Android)).is_err()
        );
    }

    #[test]
    fn public_snapshot_requires_current_catalog_and_complete_qnx_observation() {
        let catalog = packaged_catalog();
        let original = observation(&catalog, &"c".repeat(64));
        for (field, value) in [
            ("catalogSha256", json!("9".repeat(64))),
            ("deliveryState", json!("pending")),
            ("generationId", json!(null)),
            ("bootId", json!("malformed")),
            ("daemonEpoch", json!(null)),
            ("observationRevision", json!(0)),
        ] {
            let mut invalid = original.clone();
            invalid["data"]["files"]["runtime"]["data"]["cluster"][field] = value;
            assert!(
                cluster_install_snapshot(&invalid, &catalog).is_none(),
                "{field}"
            );
        }
        let mut historical = original;
        historical["data"]["files"]["runtime"]["current"] = json!(false);
        assert!(cluster_install_snapshot(&historical, &catalog).is_none());
    }

    #[test]
    fn qnx_readback_requires_exact_active_product_pair_and_live_service() {
        let catalog = packaged_catalog();
        let boot = "c".repeat(64);
        let snapshot = cluster_install_snapshot(&observation(&catalog, &boot), &catalog).unwrap();
        let sign = SigningKey::from_bytes(&[37; 32]);
        let check = |readback: &mut Readback| {
            cluster_active(
                readback,
                &pairing(),
                &snapshot,
                MANIFEST,
                sign.verifying_key().as_bytes(),
            )
        };
        for (path, field, value) in [
            (ACTIVE, "authorityEpoch", json!("9".repeat(64))),
            (ACTIVE, "generation", json!("../other")),
            (ACTIVE, "pairId", json!("9".repeat(64))),
            (SERVICE, "daemonEpoch", json!("9".repeat(64))),
            (SERVICE, "generationId", json!("9".repeat(64))),
            (SERVICE, "desiredRevision", json!(3)),
            (SERVICE, "running", json!(false)),
        ] {
            let mut readback = fixture(&snapshot, &sign);
            let mut document: serde_json::Value =
                serde_json::from_slice(&readback.files[path]).unwrap();
            document[field] = value;
            readback
                .files
                .insert(path.into(), serde_json::to_vec(&document).unwrap());
            assert!(!check(&mut readback).unwrap(), "{path} {field}");
        }
        let mut old = published_manifest();
        old.release_identity = "1.0.0".into();
        assert_eq!(old.agent_catalog_sha256().unwrap(), catalog);
        let old = old.canonical_bytes().unwrap();
        assert_ne!(old, MANIFEST);
        let mut readback = fixture(&snapshot, &sign);
        readback.files.insert(
            INSTALLED_SIGNATURE.into(),
            sign.sign(&old).to_bytes().to_vec(),
        );
        readback
            .files
            .insert(INSTALLED_MANIFEST.into(), old.clone());
        assert!(!check(&mut readback).unwrap());

        let mut readback = fixture(&snapshot, &sign);
        readback.files.insert(
            format!("/var/voboost/generations/{}/voboost.json", "8".repeat(64)),
            old,
        );
        assert!(!check(&mut readback).unwrap());

        let mut readback = fixture(&snapshot, &sign);
        readback.files.get_mut(INSTALLED_SIGNATURE).unwrap()[0] ^= 1;
        assert!(!check(&mut readback).unwrap());

        let mut readback = fixture(&snapshot, &sign);
        readback.files.insert(
            format!("/dev/shmem/voboost-boot-{}", pairing().pair_id),
            format!("{}\n", "b".repeat(64)).into_bytes(),
        );
        assert!(!check(&mut readback).unwrap());

        let mut readback = fixture(&snapshot, &sign);
        readback.process.clear();
        assert!(!check(&mut readback).unwrap());
    }
}

#[cfg(target_os = "macos")]
fn private_cluster_directory(path: &std::path::Path) -> Result<(), String> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    match std::fs::DirBuilder::new().mode(0o700).create(path) {
        Ok(()) => (),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => (),
        Err(_) => return Err("cannot create protected Cluster state directory".into()),
    }
    let metadata =
        std::fs::symlink_metadata(path).map_err(|_| "cannot inspect Cluster state directory")?;
    if !metadata.is_dir()
        || metadata.uid() != unsafe { libc::geteuid() }
        || metadata.permissions().mode() & 0o777 != 0o700
    {
        return Err("Cluster state directory is not private".into());
    }
    Ok(())
}

#[cfg(target_os = "macos")]
#[cfg(all(target_os = "macos", voboost_native_adb))]
async fn provision_or_retain_android_cluster(
    app: &AppHandle,
    serial: &DeviceSerial,
    pairing: &crate::cluster_pairing::PreparedPairing,
    authority: &crate::cluster_uninstall::Export,
) -> Result<(), String> {
    let recovery = adb::execute_operation(
        app.clone(),
        AdbOperation::ClusterRecoveryExport,
        Some(serial.clone()),
    )
    .await?;
    if recovery.success {
        let retained = UninstallHostPairing::capture(app, serial)?;
        let saved = crate::cluster_uninstall::Export::parse_recovery(
            recovery.stdout.as_bytes(),
            retained
                .identity
                .as_ref()
                .ok_or("retained QNX recovery identity absent")?,
            &pairing.android_public_key()?,
        )?;
        return crate::cluster_bootstrap::same_recovery_authority(&saved, authority);
    }
    if recovery.exit_code != Some(71) {
        return Err(observation_failure("retained-cluster-provision", &recovery));
    }
    provision_android_cluster(app, serial, pairing).await
}

async fn provision_android_cluster(
    app: &AppHandle,
    serial: &DeviceSerial,
    pairing: &crate::cluster_pairing::PreparedPairing,
) -> Result<(), String> {
    let mut nonce = [0; 32];
    getrandom::fill(&mut nonce)
        .map_err(|_| "cannot allocate Android Cluster provision transaction")?;
    let transaction = hex::encode(nonce);
    run_required(
        app,
        serial,
        AdbOperation::OfflineStage(super::operations::OfflineStage::Prepare {
            transaction: transaction.clone(),
        }),
    )
    .await?;
    for (name, path) in [
        ("provision.json", &pairing.android_provision),
        ("device-signing.seed", &pairing.android_signing_seed),
        ("transport.p12", &pairing.android_transport),
    ] {
        let mut bytes =
            std::fs::read(path).map_err(|_| "cannot read protected Android pairing material")?;
        if bytes.is_empty() || bytes.len() > 1024 * 1024 {
            bytes.fill(0);
            return Err("Android Cluster provisioning input exceeds bound".into());
        }
        let size = bytes.len() as u64;
        let sha256 = hex::encode(Sha256::digest(&bytes));
        run_required(
            app,
            serial,
            AdbOperation::OfflineStage(super::operations::OfflineStage::PrepareFile {
                transaction: transaction.clone(),
                file: name.into(),
            }),
        )
        .await?;
        let stream = adb::execute_stream_operation(
            app.clone(),
            AdbOperation::OfflineStage(super::operations::OfflineStage::StreamFile {
                transaction: transaction.clone(),
                file: name.into(),
            }),
            serial.clone(),
            Box::new(std::io::Cursor::new(bytes)),
            size,
            &sha256,
        )
        .await?;
        if !stream.success {
            return Err(command_failure(&stream));
        }
        run_required(
            app,
            serial,
            AdbOperation::OfflineStage(super::operations::OfflineStage::CommitFile {
                transaction: transaction.clone(),
                file: name.into(),
                size,
                sha256,
            }),
        )
        .await?;
    }
    provision_cluster_with_retry(|| {
        adb::execute_operation(
            app.clone(),
            AdbOperation::ClusterProvision {
                transaction: transaction.clone(),
            },
            Some(serial.clone()),
        )
    })
    .await?;
    Ok(())
}

fn cluster_provision_busy(result: &adb::CommandResult) -> bool {
    !result.success
        && result.exit_code == Some(voboost_contract_core::wire::PROVISION_BUSY_EXIT)
        && result.stdout.is_empty()
        && result.stderr.is_empty()
}

pub(super) async fn provision_cluster_with_retry<F, Fut>(mut execute: F) -> Result<(), String>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<adb::CommandResult, String>>,
{
    let mut delays = [100, 200, 400, 800, 1600].into_iter();
    loop {
        let result = execute().await?;
        if result.success {
            return Ok(());
        }
        if !cluster_provision_busy(&result) {
            return Err(command_failure(&result));
        }
        let Some(delay) = delays.next() else {
            return Err("Cluster provisioning stayed busy".into());
        };
        if delay == 100 {
            logger::log("DEBUG", "Waiting for the Cluster pairing writer");
        }
        tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
    }
}

#[cfg(test)]
mod cluster_provision_tests {
    use super::*;
    use std::cell::Cell;

    fn failure(exit: i32, stderr: &str) -> adb::CommandResult {
        adb::CommandResult {
            success: false,
            exit_code: Some(exit),
            stdout: String::new(),
            stderr: stderr.into(),
        }
    }

    #[cfg(unix)]
    #[test]
    fn cluster_profile_uses_installed_hardware_cache_without_property_fallback() {
        let cached = r#"{"schemaVersion":1,"facts":{"chip":{"value":"8155"},"vehicle":{"value":"free"},"android":{"value":9},"powertrain":{"value":"hybrid"},"market":{"value":"china"}}}"#;
        let profile =
            cluster_pairing_profile(crate::installed_profile::powertrain(cached).unwrap());
        assert_eq!(profile.profile.powertrain.as_deref(), Some("hybrid"));
        assert!(crate::installed_profile::powertrain("hybrid\n").is_err());
    }

    #[tokio::test]
    async fn cluster_provision_retries_busy_then_accepts_once() {
        let count = Cell::new(0);
        provision_cluster_with_retry(|| {
            count.set(count.get() + 1);
            std::future::ready(Ok(if count.get() < 3 {
                failure(voboost_contract_core::wire::PROVISION_BUSY_EXIT, "")
            } else {
                adb::CommandResult {
                    success: true,
                    exit_code: Some(0),
                    stdout: "cluster provisioning accepted".into(),
                    stderr: String::new(),
                }
            }))
        })
        .await
        .unwrap();
        assert_eq!(count.get(), 3);
    }

    #[tokio::test]
    async fn cluster_provision_caps_busy_and_never_retries_other_failures() {
        let busy = voboost_contract_core::wire::PROVISION_BUSY_EXIT;
        for (exit, stderr, expected) in [(busy, "", 6), (busy, "unexpected", 1), (1, "", 1)] {
            let count = Cell::new(0);
            assert!(provision_cluster_with_retry(|| {
                count.set(count.get() + 1);
                std::future::ready(Ok(failure(exit, stderr)))
            })
            .await
            .is_err());
            assert_eq!(count.get(), expected);
        }
        let count = Cell::new(0);
        assert!(provision_cluster_with_retry(|| {
            count.set(count.get() + 1);
            std::future::ready(Err("transport disconnected".into()))
        })
        .await
        .is_err());
        assert_eq!(count.get(), 1);
    }

    #[test]
    fn cluster_provision_busy_requires_the_dedicated_status_without_output() {
        let mut result = failure(voboost_contract_core::wire::PROVISION_BUSY_EXIT, "");
        assert!(cluster_provision_busy(&result));
        result.stdout = "unexpected".into();
        assert!(!cluster_provision_busy(&result));
        result.stdout.clear();
        result.stderr = "unexpected".into();
        assert!(!cluster_provision_busy(&result));
        result.stderr.clear();
        result.exit_code = Some(41);
        assert!(!cluster_provision_busy(&result));
        result.exit_code = None;
        assert!(!cluster_provision_busy(&result));
    }
}
