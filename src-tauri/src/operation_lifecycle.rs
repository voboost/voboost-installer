use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InstalledApk {
    pub(crate) certificate_sha256: String,
    pub(crate) package_name: String,
    pub(crate) path: String,
    pub(crate) sha256: String,
    pub(crate) size: u64,
    pub(crate) version_code: u64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DeviceError {
    pub(crate) code: String,
    pub(crate) message: String,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct OperationReport {
    pub(crate) schema_version: u32,
    pub(crate) operation: String,
    pub(crate) transaction_id: String,
    pub(crate) journal: String,
    pub(crate) phase: String,
    pub(crate) outcome: String,
    pub(crate) reboot_count: u32,
    pub(crate) boot_id: String,
    pub(crate) status_sequence: u64,
    pub(crate) journal_sha256: String,
    pub(crate) error: Option<DeviceError>,
    pub(crate) installed_apk: Option<InstalledApk>,
}

pub(crate) fn operation_report(bytes: &[u8]) -> Result<OperationReport, String> {
    if bytes.is_empty() || bytes.len() > 16 * 1024 || bytes.last() != Some(&b'\n') {
        return Err("operation.json byte envelope is invalid".to_string());
    }
    let report: OperationReport =
        serde_json::from_slice(bytes).map_err(|_| "operation.json shape is invalid".to_string())?;
    let mut canonical = serde_json::to_vec(&report)
        .map_err(|_| "operation.json cannot be canonicalized".to_string())?;
    canonical.push(b'\n');
    let reboot_valid = match report.operation.as_str() {
        "install" | "restore" => report.reboot_count <= 2,
        "update" => report.reboot_count <= 2,
        "uninstall" => true,
        _ => false,
    };
    if canonical != bytes
        || report.schema_version != 1
        || !lower_hash(&report.transaction_id)
        || journal_basename(&report.operation).is_none_or(|basename| {
            report.journal != format!("recovery/{}/{basename}", report.transaction_id)
        })
        || !reboot_valid
        || !boot_id(&report.boot_id)
        || !lower_hash(&report.journal_sha256)
        || status_sequence(&report.operation, &report.phase, &report.outcome)
            != Some(report.status_sequence)
    {
        return Err("operation.json identity is invalid".to_string());
    }
    validate_status(operation_status(&report))?;
    match report.outcome.as_str() {
        "failed" if report.error.as_ref().is_some_and(valid_device_error) => {}
        "failed" => return Err("failed operation.json requires a valid error".to_string()),
        _ if report.error.is_some() => {
            return Err("non-failed operation.json cannot contain an error".to_string())
        }
        _ => {}
    }
    if let Some(installed) = &report.installed_apk {
        if report.operation != "install"
            || report.outcome != "complete"
            || !valid_installed_apk(installed)
        {
            return Err("operation.json installed APK is invalid".to_string());
        }
    } else if report.operation == "install" && report.outcome == "complete" {
        return Err("complete install operation lacks installed APK evidence".to_string());
    }
    let terminal_complete_phase = match report.operation.as_str() {
        // Update completion is published by the product activation lifecycle
        // with its own terminal phases; a rolled-back update is also final.
        "update" => {
            report.phase == "update-product-complete"
                || report.phase == "update-product-rolled-back"
        }
        other => report.phase == format!("{other}-complete"),
    };
    if report.outcome == "complete" && !terminal_complete_phase {
        return Err("complete operation.json has a nonterminal phase".to_string());
    }
    Ok(report)
}

pub(crate) fn operation_status(report: &OperationReport) -> Status<'_> {
    Status {
        operation: &report.operation,
        transaction_id: &report.transaction_id,
        phase: &report.phase,
        outcome: &report.outcome,
        reboot_count: report.reboot_count,
        boot_id: &report.boot_id,
        status_sequence: report.status_sequence,
    }
}

pub(crate) fn boot_id(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)
            }
        })
}

pub(crate) fn valid_device_error(value: &DeviceError) -> bool {
    !value.code.is_empty()
        && value.code.len() <= 64
        && value
            .code
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        && !value.message.is_empty()
        && value.message.len() <= 512
        && !value.message.bytes().any(|byte| byte.is_ascii_control())
}

pub(crate) fn valid_installed_apk(value: &InstalledApk) -> bool {
    value.package_name == "ru.voboost"
        && value.version_code > 0
        && lower_hash(&value.certificate_sha256)
        && value.path.starts_with("/data/app/")
        && value.path.ends_with("/base.apk")
        && value.path.len() <= 512
        && value
            .path
            .split('/')
            .skip(1)
            .all(|part| !part.is_empty() && part != "." && part != "..")
        && value.size > 0
        && lower_hash(&value.sha256)
}

pub(crate) fn lower_hash(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Status<'a> {
    pub(crate) operation: &'a str,
    pub(crate) transaction_id: &'a str,
    pub(crate) phase: &'a str,
    pub(crate) outcome: &'a str,
    pub(crate) reboot_count: u32,
    pub(crate) boot_id: &'a str,
    pub(crate) status_sequence: u64,
}

pub(crate) fn phase_number(operation: &str, phase: &str) -> Option<u64> {
    let phases: &[&str] = match operation {
        "install" => &[
            "install-prepare",
            "install-policy-backup",
            "install-runtime-apply",
            "install-app",
            "install-policy-apply",
            "install-reboot-first",
            "install-agents",
            "install-reboot-second",
            "install-runtime-verify",
            "install-inventory-commit",
            "install-cleanup",
            "install-complete",
        ],
        "restore" => &[
            "restore-prepare",
            "restore-firmware-verify",
            "restore-policy-backup",
            "restore-policy-apply",
            "restore-reboot-first",
            "restore-runtime-apply",
            "restore-reboot-second",
            "restore-runtime-verify",
            "restore-inventory-commit",
            "restore-cleanup",
            "restore-complete",
        ],
        "uninstall" => &[
            "uninstall-prepare",
            "uninstall-agents-stop",
            "uninstall-policy-restore-prepare",
            "uninstall-app-remove",
            "uninstall-runtime-remove",
            "uninstall-terminal-cleanup",
            "uninstall-absence-verify",
        ],
        "update" => &[
            "update-product-copying",
            "update-product-pending",
            "update-product-reconstructing",
            "update-product-reconstructed",
            "update-product-apk-install-requested",
            "update-product-apk-observed",
            "update-product-generation-prepared",
            "update-product-recovery-prepared",
            "update-product-restore-switched",
            "update-product-generation-switched",
            "update-product-native-prepared",
            "update-product-native-reboot-required",
            "update-product-native-post-reboot",
            "update-product-native-rollback-reboot-required",
            "update-product-system-prepared",
            "update-product-system-helper-requested",
            "update-product-system-switched",
            "update-product-system-reboot-required",
            "update-product-system-post-reboot",
            "update-product-system-rollback-reboot-required",
            "update-product-system-rollback-post-reboot",
            "update-product-inventory-published",
            "update-product-manifest-published",
            "update-product-product-verified",
            "update-product-late-rollback-reboot-required",
            "update-product-complete",
            "update-product-rolled-back",
        ],
        _ => return None,
    };
    phases
        .iter()
        .position(|candidate| *candidate == phase)
        .map(|index| {
            if operation == "update" && phase == "update-product-rolled-back" {
                26
            } else {
                index as u64 + 1
            }
        })
}

pub(crate) fn status_sequence(operation: &str, phase: &str, outcome: &str) -> Option<u64> {
    let phase = phase_number(operation, phase)?;
    let offset = match outcome {
        "running" => 1,
        "reboot-required" => 2,
        "complete" | "failed" => 3,
        _ => return None,
    };
    Some((phase - 1) * 3 + offset)
}

pub(crate) fn journal_basename(operation: &str) -> Option<&'static str> {
    Some(match operation {
        "install" => "install-journal.json",
        "restore" => "restore-journal.json",
        "uninstall" => "uninstall-journal.json",
        "update" => "product-proposal.json",
        _ => return None,
    })
}

pub(crate) fn requested_reboot_count(operation: &str, phase: &str) -> Option<u32> {
    let number = phase_number(operation, phase)?;
    Some(match operation {
        "install" => u32::from(number >= 6) + u32::from(number >= 8),
        "restore" => u32::from(number >= 5) + u32::from(number >= 7),
        "uninstall" if number >= 4 => return None,
        "uninstall" => 0,
        // Update reports completed reboots, not pending requests. Its exact value is
        // path-dependent and is checked against the prior completed epoch below.
        "update" => return None,
        _ => return None,
    })
}

pub(crate) fn completed_reboot_epoch(status: Status<'_>) -> Option<u32> {
    let number = phase_number(status.operation, status.phase)?;
    Some(match status.operation {
        "install" => u32::from(number >= 7) + u32::from(number >= 9),
        "restore" => u32::from(number >= 6) + u32::from(number >= 8),
        "uninstall" => 0,
        "update" => status.reboot_count,
        _ => return None,
    })
}

pub(crate) fn validate_status(status: Status<'_>) -> Result<(), String> {
    if status_sequence(status.operation, status.phase, status.outcome)
        != Some(status.status_sequence)
    {
        return Err("device report phase, outcome, and status sequence differ".to_string());
    }
    let normal_outcome = match (status.operation, status.phase) {
        ("install", "install-complete") | ("restore", "restore-complete") => "complete",
        ("install", "install-reboot-first" | "install-reboot-second")
        | ("restore", "restore-reboot-first" | "restore-reboot-second")
        | (
            "update",
            "update-product-native-reboot-required"
            | "update-product-native-rollback-reboot-required"
            | "update-product-late-rollback-reboot-required"
            | "update-product-system-reboot-required"
            | "update-product-system-rollback-reboot-required",
        ) => "reboot-required",
        ("uninstall", "uninstall-app-remove" | "uninstall-absence-verify") => {
            if matches!(status.outcome, "running" | "reboot-required" | "failed") {
                status.outcome
            } else {
                "invalid"
            }
        }
        ("update", "update-product-complete" | "update-product-rolled-back") => "complete",
        _ => "running",
    };
    if status.outcome != "failed" && status.outcome != normal_outcome {
        return Err("device report outcome differs from its phase".to_string());
    }
    if let Some(exact) = requested_reboot_count(status.operation, status.phase) {
        if status.reboot_count != exact {
            return Err("device report reboot count differs from its phase".to_string());
        }
    } else if status.operation == "uninstall" {
        // The resource reboot and terminal reboot each publish their own
        // phase. Both use the historical single requested-reboot marker.
        let allowed = if status.outcome == "reboot-required" {
            status.reboot_count == 1
        } else {
            matches!(status.reboot_count, 0 | 1)
                && (status.phase != "uninstall-app-remove"
                    || status.outcome == "failed"
                    || status.reboot_count == 0)
        };
        if !allowed {
            return Err("device report reboot count differs from its phase".to_string());
        }
    } else if status.operation == "update" {
        let allowed = match status.phase {
            "update-product-copying"
            | "update-product-pending"
            | "update-product-reconstructing"
            | "update-product-reconstructed"
            | "update-product-apk-install-requested"
            | "update-product-apk-observed"
            | "update-product-generation-prepared"
            | "update-product-recovery-prepared"
            | "update-product-restore-switched"
            | "update-product-generation-switched"
            | "update-product-native-prepared"
            | "update-product-native-reboot-required"
            | "update-product-system-prepared"
            | "update-product-system-helper-requested"
            | "update-product-system-switched"
            | "update-product-system-reboot-required" => status.reboot_count == 0,
            "update-product-native-post-reboot"
            | "update-product-native-rollback-reboot-required"
            | "update-product-system-post-reboot"
            | "update-product-system-rollback-reboot-required"
            | "update-product-late-rollback-reboot-required" => status.reboot_count == 1,
            "update-product-system-rollback-post-reboot" => status.reboot_count == 2,
            "update-product-inventory-published"
            | "update-product-manifest-published"
            | "update-product-product-verified"
            | "update-product-complete" => matches!(status.reboot_count, 0 | 1),
            "update-product-rolled-back" => matches!(status.reboot_count, 0 | 2),
            _ => false,
        };
        if !allowed {
            return Err("device report reboot count differs from its phase".to_string());
        }
    }
    Ok(())
}

pub(crate) fn validate_transition(previous: Status<'_>, next: Status<'_>) -> Result<(), String> {
    if previous.operation != next.operation || previous.transaction_id != next.transaction_id {
        return Err("device operation correlation changed".to_string());
    }
    if next.status_sequence <= previous.status_sequence {
        return Err("device operation status regressed".to_string());
    }
    if previous.phase != next.phase
        && !phase_reachable(previous.operation, previous.phase, next.phase)
    {
        return Err("device operation phase is not reachable".to_string());
    }
    if previous.outcome == "complete" || previous.outcome == "failed" {
        return Err("device operation advanced after terminal status".to_string());
    }
    if previous.operation == "uninstall" {
        return validate_uninstall_transition(previous, next);
    }
    let previous_epoch = completed_reboot_epoch(previous).unwrap();
    let next_epoch = completed_reboot_epoch(next).unwrap();
    if next_epoch < previous_epoch || next_epoch > previous_epoch + 2 {
        return Err("device operation reboot epoch is not reachable".to_string());
    }
    if (next_epoch == previous_epoch) != (next.boot_id == previous.boot_id) {
        // A reboot-requesting phase is re-published after the device reboot it
        // asked for: same phase, same epoch, fresh boot ID. That is the
        // expected one-boot crossing, not an epoch-internal boot change.
        let previous_phase_crossed_reboot = previous.outcome == "reboot-required"
            && matches!(
                previous.phase,
                "install-reboot-first"
                    | "install-reboot-second"
                    | "restore-reboot-first"
                    | "restore-reboot-second"
            );
        if next_epoch == previous_epoch && previous_phase_crossed_reboot {
            return Ok(());
        }
        let reason = if next_epoch == previous_epoch {
            "device boot changed within one completed reboot epoch"
        } else {
            "device crossed a reboot epoch without changing boot ID"
        };
        return Err(format!(
            "{reason}: operation={}, previous={{phase={}, outcome={}, boot={}, rebootCount={}, sequence={}, epoch={}}}, next={{phase={}, outcome={}, boot={}, rebootCount={}, sequence={}, epoch={}}}",
            previous.operation,
            previous.phase,
            previous.outcome,
            previous.boot_id,
            previous.reboot_count,
            previous.status_sequence,
            previous_epoch,
            next.phase,
            next.outcome,
            next.boot_id,
            next.reboot_count,
            next.status_sequence,
            next_epoch,
        ));
    }
    Ok(())
}

fn validate_uninstall_transition(previous: Status<'_>, next: Status<'_>) -> Result<(), String> {
    let awaiting_resource_boot =
        previous.phase == "uninstall-app-remove" && previous.outcome == "reboot-required";
    let beyond_resource_boot = phase_number(next.operation, next.phase) > Some(4);
    let resource_boot_completed = beyond_resource_boot && next.reboot_count == 1;
    let resource_boot_already_observed =
        phase_number(previous.operation, previous.phase) > Some(4) && previous.reboot_count == 1;
    let boot_changed = next.boot_id != previous.boot_id;

    if next.reboot_count < previous.reboot_count
        || (boot_changed && (!resource_boot_completed || resource_boot_already_observed))
        || (awaiting_resource_boot && beyond_resource_boot && !boot_changed)
    {
        return Err("uninstall operation crossed an unexpected resource reboot boundary".into());
    }
    // A terminal reboot request can reuse count 1 on the original boot.
    // Running cleanup can reach count 1 only after the resource reboot.
    if resource_boot_completed
        && !resource_boot_already_observed
        && !boot_changed
        && next.phase != "uninstall-absence-verify"
    {
        return Err("uninstall operation advanced before the resource reboot".into());
    }
    Ok(())
}

fn phase_reachable(operation: &str, from: &str, to: &str) -> bool {
    if operation != "update" {
        return phase_number(operation, from) < phase_number(operation, to);
    }
    let next = |phase: &str| -> &'static [&'static str] {
        match phase {
            "update-product-copying" => &["update-product-pending"],
            "update-product-pending" => &["update-product-reconstructing"],
            "update-product-reconstructing" => &["update-product-reconstructed"],
            "update-product-reconstructed" => &[
                "update-product-apk-install-requested",
                "update-product-generation-prepared",
                "update-product-native-prepared",
                "update-product-system-prepared",
            ],
            "update-product-apk-install-requested" => &["update-product-apk-observed"],
            "update-product-apk-observed" => &[
                "update-product-recovery-prepared",
                "update-product-native-prepared",
                "update-product-system-prepared",
            ],
            "update-product-generation-prepared" => &[
                "update-product-recovery-prepared",
                "update-product-rolled-back",
            ],
            "update-product-recovery-prepared" => &[
                "update-product-restore-switched",
                "update-product-rolled-back",
            ],
            "update-product-restore-switched" => &[
                "update-product-generation-switched",
                "update-product-inventory-published",
                "update-product-rolled-back",
            ],
            "update-product-generation-switched" => &[
                "update-product-inventory-published",
                "update-product-rolled-back",
            ],
            "update-product-native-prepared" => &[
                "update-product-native-reboot-required",
                "update-product-rolled-back",
            ],
            "update-product-native-reboot-required" => &[
                "update-product-native-post-reboot",
                "update-product-rolled-back",
            ],
            "update-product-native-post-reboot" => &[
                "update-product-native-rollback-reboot-required",
                "update-product-inventory-published",
            ],
            "update-product-native-rollback-reboot-required" => &["update-product-rolled-back"],
            "update-product-system-prepared" => &[
                "update-product-system-helper-requested",
                "update-product-rolled-back",
            ],
            "update-product-system-helper-requested" => &[
                "update-product-system-switched",
                "update-product-rolled-back",
            ],
            "update-product-system-switched" => &[
                "update-product-system-reboot-required",
                "update-product-rolled-back",
            ],
            "update-product-system-reboot-required" => &[
                "update-product-system-post-reboot",
                "update-product-rolled-back",
            ],
            "update-product-system-post-reboot" => &[
                "update-product-system-rollback-reboot-required",
                "update-product-inventory-published",
            ],
            "update-product-system-rollback-reboot-required" => {
                &["update-product-system-rollback-post-reboot"]
            }
            "update-product-system-rollback-post-reboot" => &["update-product-rolled-back"],
            "update-product-inventory-published" => &[
                "update-product-manifest-published",
                "update-product-late-rollback-reboot-required",
            ],
            "update-product-manifest-published" => &[
                "update-product-product-verified",
                "update-product-late-rollback-reboot-required",
            ],
            "update-product-product-verified" => &[
                "update-product-complete",
                "update-product-late-rollback-reboot-required",
            ],
            "update-product-late-rollback-reboot-required" => &["update-product-rolled-back"],
            _ => &[],
        }
    };
    let mut pending = vec![from];
    let mut visited = Vec::new();
    while let Some(phase) = pending.pop() {
        for candidate in next(phase) {
            if *candidate == to {
                return true;
            }
            if !visited.contains(candidate) {
                visited.push(candidate);
                pending.push(candidate);
            }
        }
    }
    false
}

#[derive(Debug, Default)]
pub(crate) struct Observer {
    last: Option<OwnedStatus>,
    bytes: Vec<u8>,
    retry_failed: bool,
}

#[derive(Debug)]
struct OwnedStatus {
    operation: String,
    transaction_id: String,
    phase: String,
    outcome: String,
    reboot_count: u32,
    boot_id: String,
    status_sequence: u64,
}

impl OwnedStatus {
    fn as_status(&self) -> Status<'_> {
        Status {
            operation: &self.operation,
            transaction_id: &self.transaction_id,
            phase: &self.phase,
            outcome: &self.outcome,
            reboot_count: self.reboot_count,
            boot_id: &self.boot_id,
            status_sequence: self.status_sequence,
        }
    }
}

impl Observer {
    pub(crate) fn is_empty(&self) -> bool {
        self.last.is_none()
    }

    pub(crate) fn transaction_id(&self) -> Option<&str> {
        self.last
            .as_ref()
            .map(|status| status.transaction_id.as_str())
    }

    pub(crate) fn permit_failed_retry(&mut self) -> Result<(), String> {
        if self
            .last
            .as_ref()
            .is_none_or(|status| status.outcome != "failed")
        {
            return Err("retry adoption requires a failed operation".to_string());
        }
        self.retry_failed = true;
        Ok(())
    }

    pub(crate) fn observe(&mut self, status: Status<'_>, bytes: &[u8]) -> Result<(), String> {
        validate_status(status)?;
        if let Some(previous) = &self.last {
            if status.status_sequence == previous.status_sequence {
                if self.bytes == bytes {
                    return Ok(());
                }
                return Err("device report changed without advancing status sequence".to_string());
            }
            if self.retry_failed && previous.outcome == "failed" {
                let mut retryable = previous.as_status();
                retryable.outcome = "running";
                retryable.status_sequence =
                    status_sequence(retryable.operation, retryable.phase, "running").unwrap();
                validate_transition(retryable, status)?;
                self.retry_failed = false;
            } else {
                validate_transition(previous.as_status(), status)?;
            }
        }
        self.last = Some(OwnedStatus {
            operation: status.operation.to_string(),
            transaction_id: status.transaction_id.to_string(),
            phase: status.phase.to_string(),
            outcome: status.outcome.to_string(),
            reboot_count: status.reboot_count,
            boot_id: status.boot_id.to_string(),
            status_sequence: status.status_sequence,
        });
        self.bytes = bytes.to_vec();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TX: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const BOOT_0: &str = "00000000-0000-0000-0000-000000000001";
    const BOOT_1: &str = "00000000-0000-0000-0000-000000000002";
    const BOOT_2: &str = "00000000-0000-0000-0000-000000000003";

    fn status<'a>(
        operation: &'a str,
        phase: &'a str,
        outcome: &'a str,
        reboot_count: u32,
        boot_id: &'a str,
    ) -> Status<'a> {
        Status {
            operation,
            transaction_id: TX,
            phase,
            outcome,
            reboot_count,
            boot_id,
            status_sequence: status_sequence(operation, phase, outcome).unwrap(),
        }
    }

    fn observe(observer: &mut Observer, status: Status<'_>) -> Result<(), String> {
        let bytes = format!(
            "{}:{}:{}:{}:{}",
            status.operation, status.phase, status.outcome, status.reboot_count, status.boot_id
        );
        observer.observe(status, bytes.as_bytes())
    }

    #[test]
    fn rejected_boot_transition_reports_both_observations() {
        let previous = status("restore", "restore-prepare", "running", 0, BOOT_0);
        let next = status("restore", "restore-policy-backup", "running", 0, BOOT_1);
        let error = validate_transition(previous, next).unwrap_err();
        assert!(error.starts_with("device boot changed within one completed reboot epoch"));
        for (label, observation) in [("previous", previous), ("next", next)] {
            let expected = format!(
                "{label}={{phase={}, outcome={}, boot={}, rebootCount={}, sequence={}, epoch={}}}",
                observation.phase,
                observation.outcome,
                observation.boot_id,
                observation.reboot_count,
                observation.status_sequence,
                completed_reboot_epoch(observation).unwrap(),
            );
            assert!(
                error.contains(&expected),
                "missing {label} observation: {error}"
            );
        }
        assert!(error.contains("operation=restore"));
    }

    #[test]
    fn producer_vocabulary_and_exact_reboot_counts_are_shared() {
        assert_eq!(journal_basename("update"), Some("product-proposal.json"));
        assert_eq!(phase_number("install", "install-complete"), Some(12));
        assert_eq!(phase_number("restore", "restore-complete"), Some(11));
        assert_eq!(
            phase_number("uninstall", "uninstall-absence-verify"),
            Some(7)
        );
        assert_eq!(phase_number("update", "update-product-complete"), Some(26));
        assert_eq!(
            phase_number("update", "update-product-rolled-back"),
            Some(26)
        );
        assert_eq!(
            phase_number("update", "update-product-late-rollback-reboot-required"),
            Some(25)
        );
        assert_eq!(
            status_sequence("update", "update-product-rolled-back", "complete"),
            Some(78)
        );
        assert_eq!(phase_number("update", "update-complete"), None);
        assert!(validate_status(status(
            "install",
            "install-reboot-first",
            "reboot-required",
            1,
            BOOT_0
        ))
        .is_ok());
        for impossible in [
            status("install", "install-prepare", "reboot-required", 0, BOOT_0),
            status("install", "install-reboot-first", "running", 1, BOOT_0),
            status("install", "install-complete", "running", 2, BOOT_2),
            status(
                "uninstall",
                "uninstall-absence-verify",
                "complete",
                1,
                BOOT_0,
            ),
            status("update", "update-product-copying", "running", 2, BOOT_0),
            status(
                "update",
                "update-product-native-post-reboot",
                "running",
                0,
                BOOT_1,
            ),
            status(
                "update",
                "update-product-system-rollback-post-reboot",
                "running",
                1,
                BOOT_2,
            ),
        ] {
            assert!(validate_status(impossible).is_err());
        }
        assert!(validate_status(status(
            "restore",
            "restore-reboot-second",
            "reboot-required",
            2,
            BOOT_1
        ))
        .is_ok());
        assert!(validate_status(status(
            "uninstall",
            "uninstall-absence-verify",
            "reboot-required",
            1,
            BOOT_0
        ))
        .is_ok());
        assert!(validate_status(status(
            "update",
            "update-product-rolled-back",
            "complete",
            2,
            BOOT_2
        ))
        .is_ok());
        assert!(validate_status(status(
            "update",
            "update-product-late-rollback-reboot-required",
            "reboot-required",
            1,
            BOOT_1
        ))
        .is_ok());
        assert!(validate_status(status(
            "update",
            "update-product-late-rollback-reboot-required",
            "reboot-required",
            2,
            BOOT_1
        ))
        .is_err());
    }

    #[test]
    fn forward_traces_accept_missed_one_or_two_reboot_reports() {
        let mut install = Observer::default();
        observe(
            &mut install,
            status("install", "install-policy-apply", "running", 0, BOOT_0),
        )
        .unwrap();
        observe(
            &mut install,
            status("install", "install-agents", "running", 1, BOOT_1),
        )
        .unwrap();
        observe(
            &mut install,
            status("install", "install-complete", "complete", 2, BOOT_2),
        )
        .unwrap();

        let mut restore = Observer::default();
        observe(
            &mut restore,
            status("restore", "restore-policy-apply", "running", 0, BOOT_0),
        )
        .unwrap();
        observe(
            &mut restore,
            status("restore", "restore-complete", "complete", 2, BOOT_2),
        )
        .unwrap();

        let mut uninstall = Observer::default();
        observe(
            &mut uninstall,
            status("uninstall", "uninstall-prepare", "running", 0, BOOT_0),
        )
        .unwrap();
        observe(
            &mut uninstall,
            status(
                "uninstall",
                "uninstall-absence-verify",
                "reboot-required",
                1,
                BOOT_0,
            ),
        )
        .unwrap();
    }

    #[test]
    fn update_forward_and_rollback_traces_use_completed_epochs() {
        let mut no_reboot = Observer::default();
        for report in [
            status("update", "update-product-copying", "running", 0, BOOT_0),
            status(
                "update",
                "update-product-generation-prepared",
                "running",
                0,
                BOOT_0,
            ),
            status(
                "update",
                "update-product-inventory-published",
                "running",
                0,
                BOOT_0,
            ),
            status("update", "update-product-complete", "complete", 0, BOOT_0),
        ] {
            observe(&mut no_reboot, report).unwrap();
        }

        let mut forward = Observer::default();
        observe(
            &mut forward,
            status("update", "update-product-copying", "running", 0, BOOT_0),
        )
        .unwrap();
        observe(
            &mut forward,
            status(
                "update",
                "update-product-native-reboot-required",
                "reboot-required",
                0,
                BOOT_0,
            ),
        )
        .unwrap();
        observe(
            &mut forward,
            status(
                "update",
                "update-product-native-post-reboot",
                "running",
                1,
                BOOT_1,
            ),
        )
        .unwrap();
        observe(
            &mut forward,
            status("update", "update-product-complete", "complete", 1, BOOT_1),
        )
        .unwrap();

        let mut rollback = Observer::default();
        observe(
            &mut rollback,
            status(
                "update",
                "update-product-native-post-reboot",
                "running",
                1,
                BOOT_1,
            ),
        )
        .unwrap();

        let mut system_rollback = Observer::default();
        for report in [
            status(
                "update",
                "update-product-system-prepared",
                "running",
                0,
                BOOT_0,
            ),
            status(
                "update",
                "update-product-system-reboot-required",
                "reboot-required",
                0,
                BOOT_0,
            ),
            status(
                "update",
                "update-product-system-post-reboot",
                "running",
                1,
                BOOT_1,
            ),
            status(
                "update",
                "update-product-system-rollback-reboot-required",
                "reboot-required",
                1,
                BOOT_1,
            ),
            status(
                "update",
                "update-product-system-rollback-post-reboot",
                "running",
                2,
                BOOT_2,
            ),
            status(
                "update",
                "update-product-rolled-back",
                "complete",
                2,
                BOOT_2,
            ),
        ] {
            observe(&mut system_rollback, report).unwrap();
        }

        let mut crossing = Observer::default();
        observe(
            &mut crossing,
            status(
                "update",
                "update-product-native-prepared",
                "running",
                0,
                BOOT_0,
            ),
        )
        .unwrap();
        assert!(observe(
            &mut crossing,
            status(
                "update",
                "update-product-system-reboot-required",
                "reboot-required",
                0,
                BOOT_0
            )
        )
        .is_err());

        // Late rollback: the candidate was durably published (seq64+) and its
        // commit verification failed. The rollback publishes forward at the
        // monotone late-rollback slot; the operation still converges terminal.
        let mut late = Observer::default();
        for report in [
            status(
                "update",
                "update-product-native-post-reboot",
                "running",
                1,
                BOOT_1,
            ),
            status(
                "update",
                "update-product-manifest-published",
                "running",
                1,
                BOOT_1,
            ),
            status(
                "update",
                "update-product-late-rollback-reboot-required",
                "reboot-required",
                1,
                BOOT_1,
            ),
            status(
                "update",
                "update-product-rolled-back",
                "complete",
                2,
                BOOT_2,
            ),
        ] {
            observe(&mut late, report).unwrap();
        }

        let mut invalid = Observer::default();
        observe(
            &mut invalid,
            status(
                "update",
                "update-product-native-rollback-reboot-required",
                "reboot-required",
                1,
                BOOT_1,
            ),
        )
        .unwrap();
        assert!(observe(
            &mut invalid,
            status(
                "update",
                "update-product-inventory-published",
                "running",
                1,
                BOOT_1,
            ),
        )
        .is_err());
        observe(
            &mut rollback,
            status(
                "update",
                "update-product-native-rollback-reboot-required",
                "reboot-required",
                1,
                BOOT_1,
            ),
        )
        .unwrap();
        observe(
            &mut rollback,
            status(
                "update",
                "update-product-rolled-back",
                "complete",
                2,
                BOOT_2,
            ),
        )
        .unwrap();
    }

    #[test]
    fn failed_reboot_spontaneous_boot_and_equal_sequence_mutation_fail_closed() {
        let mut failed = Observer::default();
        observe(
            &mut failed,
            status(
                "install",
                "install-reboot-first",
                "reboot-required",
                1,
                BOOT_0,
            ),
        )
        .unwrap();
        observe(
            &mut failed,
            status("install", "install-reboot-first", "failed", 1, BOOT_0),
        )
        .unwrap();

        let mut spontaneous = Observer::default();
        observe(
            &mut spontaneous,
            status("restore", "restore-prepare", "running", 0, BOOT_0),
        )
        .unwrap();
        assert!(observe(
            &mut spontaneous,
            status("restore", "restore-policy-backup", "running", 0, BOOT_1)
        )
        .is_err());

        let mut repeat = Observer::default();
        let same = status("install", "install-prepare", "running", 0, BOOT_0);
        repeat.observe(same, b"canonical-a").unwrap();
        assert!(repeat.observe(same, b"canonical-b").is_err());

        // The reboot a reboot-requesting phase asked for lands in the next
        // boot of the same epoch; only that exact crossing is accepted.
        let mut crossed = Observer::default();
        observe(
            &mut crossed,
            status(
                "restore",
                "restore-reboot-first",
                "reboot-required",
                1,
                BOOT_0,
            ),
        )
        .unwrap();
        observe(
            &mut crossed,
            status("restore", "restore-runtime-apply", "running", 1, BOOT_1),
        )
        .unwrap();
        // A boot change without a reboot-requesting predecessor still fails.
        let mut spontaneous_same_phase = Observer::default();
        observe(
            &mut spontaneous_same_phase,
            status("restore", "restore-cleanup", "running", 2, BOOT_0),
        )
        .unwrap();
        assert!(observe(
            &mut spontaneous_same_phase,
            status("restore", "restore-inventory-commit", "running", 2, BOOT_1)
        )
        .is_err());
    }

    #[test]
    fn uninstall_observes_the_resource_boot_before_terminal_cleanup() {
        let early = status(
            "uninstall",
            "uninstall-policy-restore-prepare",
            "running",
            0,
            BOOT_0,
        );
        let pending = status(
            "uninstall",
            "uninstall-app-remove",
            "reboot-required",
            1,
            BOOT_0,
        );
        let runtime = status(
            "uninstall",
            "uninstall-runtime-remove",
            "running",
            1,
            BOOT_1,
        );
        let terminal = status(
            "uninstall",
            "uninstall-absence-verify",
            "reboot-required",
            1,
            BOOT_1,
        );

        let mut observer = Observer::default();
        for report in [early, pending, runtime, terminal] {
            observe(&mut observer, report).unwrap();
        }
        assert!(validate_transition(early, runtime).is_ok());
        assert!(validate_transition(pending, terminal).is_ok());
        assert!(validate_transition(
            pending,
            Status {
                boot_id: BOOT_0,
                ..runtime
            }
        )
        .is_err());
        assert!(validate_transition(
            runtime,
            Status {
                boot_id: BOOT_2,
                ..terminal
            }
        )
        .is_err());
        assert!(validate_status(Status {
            reboot_count: 0,
            ..pending
        })
        .is_err());
        assert!(validate_status(Status {
            reboot_count: 2,
            ..runtime
        })
        .is_err());
    }

    #[test]
    fn uninstall_terminal_failure_cuts_retry_to_the_armed_reboot() {
        for reboot_count in [0, 1] {
            let mut observer = Observer::default();
            observe(
                &mut observer,
                status(
                    "uninstall",
                    "uninstall-absence-verify",
                    "failed",
                    reboot_count,
                    BOOT_0,
                ),
            )
            .unwrap();
            observer.permit_failed_retry().unwrap();
            observe(
                &mut observer,
                status(
                    "uninstall",
                    "uninstall-absence-verify",
                    "reboot-required",
                    1,
                    BOOT_0,
                ),
            )
            .unwrap();
        }
        assert_eq!(
            completed_reboot_epoch(status(
                "uninstall",
                "uninstall-absence-verify",
                "failed",
                1,
                BOOT_0,
            )),
            Some(0)
        );
    }
}
