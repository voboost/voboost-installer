use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde::Serialize;
use sha2::{Digest, Sha256};

use super::adb::CommandResult;
use super::device_workflow::{command_failure, observation_failure, DeviceReport};
use super::operations::{AdbOperation, DeviceSerial};

const ERROR_LIMIT: usize = 1024;
static SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum Context {
    Preflight,
    Staging,
    Admission,
    Retry,
    Observation,
    PostReboot,
    Completion,
    FailureRecovery,
}

#[derive(Clone, Debug)]
pub(super) struct Preparation {
    context: Context,
    transaction_id: Option<String>,
    manifest_sha256: Option<String>,
    report: Option<DeviceReport>,
}

impl Preparation {
    pub(super) fn preflight() -> Self {
        Self::correlated(Context::Preflight, None, None)
    }

    pub(super) fn staging(transaction: &str, manifest_sha256: &str) -> Self {
        Self {
            context: Context::Staging,
            transaction_id: Some(transaction.to_string()),
            manifest_sha256: Some(manifest_sha256.to_string()),
            report: None,
        }
    }

    pub(super) fn correlated(
        context: Context,
        transaction: Option<&str>,
        report: Option<&DeviceReport>,
    ) -> Self {
        Self {
            context,
            transaction_id: report
                .map(|value| value.transaction_id.clone())
                .or_else(|| transaction.map(str::to_string)),
            manifest_sha256: None,
            report: report.cloned(),
        }
    }

    fn recovery(&self) -> Self {
        Self {
            context: Context::FailureRecovery,
            ..self.clone()
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
enum Step {
    WaitDevice,
    Root,
    Remount,
    RelaxFirstPhase,
    VerifyWriteAccess,
    EnforceSelinux,
    VerifyEnforcing,
}

impl Step {
    fn from_operation(operation: &AdbOperation) -> Option<Self> {
        match operation {
            AdbOperation::WaitForDevice => Some(Self::WaitDevice),
            AdbOperation::Root => Some(Self::Root),
            AdbOperation::Remount => Some(Self::Remount),
            AdbOperation::RelaxFirstPhase => Some(Self::RelaxFirstPhase),
            AdbOperation::VerifyWriteAccess => Some(Self::VerifyWriteAccess),
            AdbOperation::EnforceSelinux => Some(Self::EnforceSelinux),
            AdbOperation::VerifyEnforcing => Some(Self::VerifyEnforcing),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
enum ResultKind {
    Success,
    Failed,
    TransportFailed,
}

/// Correlation is the already accepted report, never a fresh boot observation.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Receipt {
    schema_version: u32,
    device_serial: String,
    sequence: u64,
    context: Context,
    step: Step,
    attempt: u32,
    transaction_id: Option<String>,
    manifest_sha256: Option<String>,
    journal: Option<String>,
    boot_id: Option<String>,
    phase: Option<String>,
    reboot_count: Option<u32>,
    status_sequence: Option<u64>,
    journal_sha256: Option<String>,
    result: ResultKind,
    exit_code: Option<i32>,
    error: Option<String>,
    error_truncated: bool,
    stdout_sha256: Option<String>,
    stdout_bytes: Option<usize>,
    stderr_sha256: Option<String>,
    stderr_bytes: Option<usize>,
}

fn bounded_error(value: &str) -> (String, bool) {
    let mut end = value.len().min(ERROR_LIMIT);
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    (value[..end].to_string(), end < value.len())
}

fn receipt(
    preparation: &Preparation,
    serial: &DeviceSerial,
    operation: &AdbOperation,
    attempt: u32,
    result: &Result<CommandResult, String>,
) -> Option<Receipt> {
    let step = Step::from_operation(operation)?;
    let (kind, exit_code, error, output) = match result {
        Ok(output) if output.success => (ResultKind::Success, output.exit_code, None, Some(output)),
        Ok(output) => (
            ResultKind::Failed,
            output.exit_code,
            Some(command_failure(output)),
            Some(output),
        ),
        Err(error) => (ResultKind::TransportFailed, None, Some(error.clone()), None),
    };
    let (error, error_truncated) = match error {
        Some(value) => {
            let (bounded, truncated) = bounded_error(&value);
            (Some(bounded), truncated)
        }
        None => (None, false),
    };
    let report = preparation.report.as_ref();
    Some(Receipt {
        schema_version: 1,
        device_serial: serial.as_str().to_string(),
        sequence: SEQUENCE.fetch_add(1, Ordering::Relaxed) + 1,
        context: preparation.context,
        step,
        attempt,
        transaction_id: preparation.transaction_id.clone(),
        manifest_sha256: preparation.manifest_sha256.clone(),
        journal: report.map(|value| value.journal.clone()),
        boot_id: report.map(|value| value.boot_id.clone()),
        phase: report.map(|value| value.phase.clone()),
        reboot_count: report.map(|value| value.reboot_count),
        status_sequence: report.map(|value| value.status_sequence),
        journal_sha256: report.map(|value| value.journal_sha256.clone()),
        result: kind,
        exit_code,
        error,
        error_truncated,
        stdout_sha256: output.map(|value| hex::encode(Sha256::digest(value.stdout.as_bytes()))),
        stdout_bytes: output.map(|value| value.stdout.len()),
        stderr_sha256: output.map(|value| hex::encode(Sha256::digest(value.stderr.as_bytes()))),
        stderr_bytes: output.map(|value| value.stderr.len()),
    })
}

pub(super) fn log_receipt(receipt: Receipt) {
    // Every field is serializable; no remote bytes are interpolated into the marker.
    let json = serde_json::to_string(&receipt).expect("preparation receipt fields serialize");
    crate::utils::logger::log("DEBUG", &format!("Install preparation receipt: {json}"));
}

pub(super) async fn execute<F, Emit>(
    preparation: &Preparation,
    serial: &DeviceSerial,
    operation: &AdbOperation,
    attempt: u32,
    future: F,
    emit: &mut Emit,
) -> Result<CommandResult, String>
where
    F: Future<Output = Result<CommandResult, String>>,
    Emit: FnMut(Receipt),
{
    let result = future.await;
    if let Some(receipt) = receipt(preparation, serial, operation, attempt, &result) {
        emit(receipt);
    }
    result
}

pub(super) async fn connection<Run, RunFuture, Pause, PauseFuture, Emit>(
    preparation: &Preparation,
    serial: &DeviceSerial,
    run: &mut Run,
    pause: &mut Pause,
    emit: &mut Emit,
) -> Result<(), String>
where
    Run: FnMut(AdbOperation, Option<Duration>) -> RunFuture,
    RunFuture: Future<Output = Result<CommandResult, String>>,
    Pause: FnMut(Duration) -> PauseFuture,
    PauseFuture: Future<Output = ()>,
    Emit: FnMut(Receipt),
{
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
            let future = run(operation.clone(), Some(remaining));
            match execute(preparation, serial, &operation, attempt + 1, future, emit).await {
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
            if let Some(duration) = budget.pause() {
                pause(duration).await;
            } else {
                break;
            }
        }
    }
    Err(format!(
        "selected-device reconnect deadline expired: {last_reason}"
    ))
}

pub(super) async fn write_access<Run, RunFuture, Pause, PauseFuture, Emit>(
    preparation: &Preparation,
    serial: &DeviceSerial,
    mut run: Run,
    mut pause: Pause,
    mut emit: Emit,
) -> Result<(), String>
where
    Run: FnMut(AdbOperation, Option<Duration>) -> RunFuture,
    RunFuture: Future<Output = Result<CommandResult, String>>,
    Pause: FnMut(Duration) -> PauseFuture,
    PauseFuture: Future<Output = ()>,
    Emit: FnMut(Receipt),
{
    connection(preparation, serial, &mut run, &mut pause, &mut emit).await?;
    let result = async {
        for operation in [
            AdbOperation::Remount,
            AdbOperation::RelaxFirstPhase,
            AdbOperation::VerifyWriteAccess,
        ] {
            required(preparation, serial, operation, &mut run, &mut emit).await?;
        }
        Ok(())
    }
    .await;
    if let Err(error) = result {
        return match required(
            &preparation.recovery(),
            serial,
            AdbOperation::EnforceSelinux,
            &mut run,
            &mut emit,
        )
        .await
        {
            Ok(()) => Err(error),
            Err(enforce) => Err(format!("{error}; restoring Enforcing failed: {enforce}")),
        };
    }
    Ok(())
}

pub(super) async fn required<Run, RunFuture, Emit>(
    preparation: &Preparation,
    serial: &DeviceSerial,
    operation: AdbOperation,
    run: &mut Run,
    emit: &mut Emit,
) -> Result<(), String>
where
    Run: FnMut(AdbOperation, Option<Duration>) -> RunFuture,
    RunFuture: Future<Output = Result<CommandResult, String>>,
    Emit: FnMut(Receipt),
{
    let future = run(operation.clone(), None);
    let result = execute(preparation, serial, &operation, 1, future, emit).await?;
    if result.success {
        Ok(())
    } else {
        Err(command_failure(&result))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn success() -> Result<CommandResult, String> {
        Ok(CommandResult {
            success: true,
            exit_code: Some(0),
            stdout: "fixed action result\n".to_string(),
            stderr: String::new(),
        })
    }

    #[tokio::test]
    async fn successful_preparation_receipts_follow_the_production_sequence() {
        let serial = DeviceSerial::parse("emulator-5554".to_string()).unwrap();
        let transaction = "01".repeat(32);
        let manifest = "02".repeat(32);
        let preparation = Preparation::staging(&transaction, &manifest);
        let mut operations = Vec::new();
        let mut receipts = Vec::new();
        write_access(
            &preparation,
            &serial,
            |operation, remaining| {
                assert_eq!(remaining.is_some(), operations.len() < 3);
                operations.push(operation);
                std::future::ready(success())
            },
            |_| std::future::ready(()),
            |receipt| receipts.push(receipt),
        )
        .await
        .unwrap();
        assert_eq!(
            operations,
            [
                AdbOperation::WaitForDevice,
                AdbOperation::Root,
                AdbOperation::WaitForDevice,
                AdbOperation::Remount,
                AdbOperation::RelaxFirstPhase,
                AdbOperation::VerifyWriteAccess,
            ]
        );
        assert_eq!(receipts.len(), operations.len());
        assert!(receipts
            .windows(2)
            .all(|pair| pair[0].sequence < pair[1].sequence));
        for (receipt, operation) in receipts.iter().zip(&operations) {
            assert_eq!(receipt.step, Step::from_operation(operation).unwrap());
            assert_eq!(receipt.context, Context::Staging);
            assert_eq!(receipt.result, ResultKind::Success);
            assert_eq!(receipt.exit_code, Some(0));
            assert_eq!(receipt.attempt, 1);
            assert_eq!(receipt.device_serial, serial.as_str());
            assert_eq!(
                receipt.transaction_id.as_deref(),
                Some(transaction.as_str())
            );
            assert_eq!(receipt.manifest_sha256.as_deref(), Some(manifest.as_str()));
            let json = serde_json::to_value(receipt).unwrap();
            let keys: std::collections::BTreeSet<_> = json
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect();
            assert_eq!(
                keys,
                [
                    "schemaVersion",
                    "deviceSerial",
                    "sequence",
                    "context",
                    "step",
                    "attempt",
                    "transactionId",
                    "manifestSha256",
                    "journal",
                    "bootId",
                    "phase",
                    "rebootCount",
                    "statusSequence",
                    "journalSha256",
                    "result",
                    "exitCode",
                    "error",
                    "errorTruncated",
                    "stdoutSha256",
                    "stdoutBytes",
                    "stderrSha256",
                    "stderrBytes"
                ]
                .into_iter()
                .collect()
            );
            for field in [
                "journal",
                "bootId",
                "phase",
                "rebootCount",
                "statusSequence",
                "journalSha256",
                "error",
            ] {
                assert!(json[field].is_null(), "{field}");
            }
            assert!(!json.as_object().unwrap().contains_key("stdout"));
            assert!(!json.as_object().unwrap().contains_key("stderr"));
            assert_eq!(json["schemaVersion"], 1);
            assert_eq!(json["result"], "success");
            assert_eq!(json["stderrBytes"], 0);
            assert_eq!(json["stderrSha256"], hex::encode(Sha256::digest(b"")));
            assert_eq!(json["errorTruncated"], false);
            assert_eq!(json["stdoutBytes"], "fixed action result\n".len());
            assert_eq!(
                json["stdoutSha256"],
                hex::encode(Sha256::digest(b"fixed action result\n"))
            );
        }
    }

    #[tokio::test]
    async fn failed_preparation_receipts_preserve_exit_transport_and_recovery_results() {
        let serial = DeviceSerial::parse("emulator-5554".to_string()).unwrap();
        let preparation = Preparation::staging(&"01".repeat(32), &"02".repeat(32));
        let steps = [
            AdbOperation::WaitForDevice,
            AdbOperation::Root,
            AdbOperation::WaitForDevice,
            AdbOperation::Remount,
            AdbOperation::RelaxFirstPhase,
            AdbOperation::VerifyWriteAccess,
        ];
        for (failed_index, failed_step) in steps.iter().enumerate() {
            for transport_failure in [false, true] {
                for recovery_failure in [false, true] {
                    let mut operations = Vec::new();
                    let mut receipts = Vec::new();
                    let result = write_access(
                        &preparation,
                        &serial,
                        |operation, _| {
                            let failed = if failed_index < 3 {
                                operations.len() % (failed_index + 1) == failed_index
                            } else {
                                operations.len() == failed_index
                            } || (recovery_failure
                                && operation == AdbOperation::EnforceSelinux);
                            operations.push(operation);
                            std::future::ready(if !failed {
                                success()
                            } else if transport_failure {
                                Err("fixed transport failure".to_string())
                            } else {
                                Ok(CommandResult {
                                    success: false,
                                    exit_code: Some(71),
                                    stdout: String::new(),
                                    stderr: "fixed action failure".to_string(),
                                })
                            })
                        },
                        |_| std::future::ready(()),
                        |receipt| receipts.push(receipt),
                    )
                    .await;
                    let error = result.unwrap_err();
                    assert!(error.contains(if transport_failure {
                        "fixed transport failure"
                    } else {
                        "fixed action failure"
                    }));
                    let connection_failure = failed_index < 3;
                    if connection_failure {
                        assert!(!operations.contains(&AdbOperation::Remount));
                        assert!(!operations.contains(&AdbOperation::EnforceSelinux));
                        assert_eq!(receipts.last().unwrap().attempt, 30);
                        assert_eq!(operations.len(), 30 * (failed_index + 1));
                        for (attempt, group) in operations.chunks(failed_index + 1).enumerate() {
                            assert_eq!(group, &steps[..=failed_index]);
                            let receipts =
                                &receipts[attempt * group.len()..(attempt + 1) * group.len()];
                            assert!(receipts
                                .iter()
                                .all(|receipt| receipt.attempt == attempt as u32 + 1));
                            assert_eq!(
                                receipts.last().unwrap().result,
                                if transport_failure {
                                    ResultKind::TransportFailed
                                } else {
                                    ResultKind::Failed
                                }
                            );
                        }
                    } else {
                        assert_eq!(operations.last(), Some(&AdbOperation::EnforceSelinux));
                        let recovery = receipts.last().unwrap();
                        assert_eq!(recovery.context, Context::FailureRecovery);
                        assert_eq!(
                            recovery.result,
                            if recovery_failure {
                                if transport_failure {
                                    ResultKind::TransportFailed
                                } else {
                                    ResultKind::Failed
                                }
                            } else {
                                ResultKind::Success
                            }
                        );
                        assert_eq!(
                            error.contains("restoring Enforcing failed"),
                            recovery_failure
                        );
                        assert_eq!(operations.len(), failed_index + 2);
                        assert_eq!(&operations[..=failed_index], &steps[..=failed_index]);
                    }
                    for receipt in receipts.iter().filter(|receipt| {
                        receipt.result != ResultKind::Success
                            && receipt.step == Step::from_operation(failed_step).unwrap()
                    }) {
                        assert_eq!(
                            receipt.result,
                            if transport_failure {
                                ResultKind::TransportFailed
                            } else {
                                ResultKind::Failed
                            }
                        );
                        assert_eq!(
                            receipt.exit_code,
                            if transport_failure { None } else { Some(71) }
                        );
                        assert!(receipt.error.is_some());
                    }
                    assert_eq!(receipts.len(), operations.len());
                }
            }
        }
    }

    #[tokio::test]
    async fn accepted_report_correlation_and_bounded_diagnostics_are_passive() {
        let serial = DeviceSerial::parse("emulator-5554".to_string()).unwrap();
        let transaction = "01".repeat(32);
        let bytes = format!("{{\"schemaVersion\":1,\"operation\":\"install\",\"transactionId\":\"{transaction}\",\"journal\":\"recovery/{transaction}/install-journal.json\",\"phase\":\"install-policy-apply\",\"outcome\":\"running\",\"rebootCount\":0,\"bootId\":\"01234567-89ab-cdef-0123-456789abcdef\",\"statusSequence\":13,\"journalSha256\":\"{}\",\"error\":null,\"installedApk\":null}}\n", "03".repeat(32));
        let report = super::super::device_workflow::parse_device_report(bytes.as_bytes()).unwrap();
        for context in [Context::Retry, Context::PostReboot, Context::Completion] {
            let preparation = Preparation::correlated(context, None, Some(&report));
            let mut receipts = Vec::new();
            for result in [
                success(),
                Ok(CommandResult {
                    success: false,
                    exit_code: Some(72),
                    stdout: String::new(),
                    stderr: "fixed enforcing failure".to_string(),
                }),
                Err("fixed enforcing transport failure".to_string()),
            ] {
                let expected = match &result {
                    Ok(output) if output.success => Ok(()),
                    Ok(output) => Err(command_failure(output)),
                    Err(error) => Err(error.clone()),
                };
                let kind = match &result {
                    Ok(output) if output.success => ResultKind::Success,
                    Ok(_) => ResultKind::Failed,
                    Err(_) => ResultKind::TransportFailed,
                };
                let exit_code = result.as_ref().ok().and_then(|output| output.exit_code);
                let has_output = result.is_ok();
                let mut result = Some(result);
                let actual = required(
                    &preparation,
                    &serial,
                    AdbOperation::EnforceSelinux,
                    &mut |operation, remaining| {
                        assert_eq!(operation, AdbOperation::EnforceSelinux);
                        assert!(remaining.is_none());
                        std::future::ready(result.take().expect("one Enforcing command"))
                    },
                    &mut |receipt| receipts.push(receipt),
                )
                .await;
                assert_eq!(actual, expected);
                let receipt = receipts.last().unwrap();
                assert_eq!(receipt.context, context);
                assert_eq!(receipt.step, Step::EnforceSelinux);
                assert_eq!(receipt.result, kind);
                assert_eq!(receipt.exit_code, exit_code);
                assert_eq!(receipt.error.as_ref(), expected.as_ref().err());
                assert_eq!(receipt.stdout_sha256.is_some(), has_output);
            }
            assert_eq!(receipts.len(), 3);
            for receipt in receipts {
                assert_eq!(
                    receipt.transaction_id.as_deref(),
                    Some(transaction.as_str())
                );
                assert_eq!(receipt.journal.as_deref(), Some(report.journal.as_str()));
                assert_eq!(receipt.boot_id.as_deref(), Some(report.boot_id.as_str()));
                assert_eq!(receipt.phase.as_deref(), Some(report.phase.as_str()));
                assert_eq!(receipt.reboot_count, Some(report.reboot_count));
                assert_eq!(receipt.status_sequence, Some(report.status_sequence));
                assert_eq!(
                    receipt.journal_sha256.as_deref(),
                    Some(report.journal_sha256.as_str())
                );
                assert!(receipt.manifest_sha256.is_none());
            }
        }
        let preparation = Preparation::preflight();
        let result = Err("é".repeat(ERROR_LIMIT));
        let failed = receipt(&preparation, &serial, &AdbOperation::Root, 1, &result).unwrap();
        assert_eq!(failed.error.as_ref().unwrap().len(), ERROR_LIMIT);
        assert!(failed.error_truncated);
        assert!(failed.transaction_id.is_none());
        assert!(failed.stdout_sha256.is_none());
        assert!(receipt(&preparation, &serial, &AdbOperation::Reboot, 1, &success()).is_none());
        assert!(receipt(
            &preparation,
            &serial,
            &AdbOperation::ReadBootId,
            1,
            &success()
        )
        .is_none());
    }
}
