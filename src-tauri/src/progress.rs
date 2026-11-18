//! User-visible progress shared by desktop and standalone workflows.
use serde::Deserialize;
use std::collections::HashSet;

pub(crate) const READ_INSTALL_PROGRESS: &str = "p=/data/voboost/logs/install-progress.jsonl; if test ! -e \"$p\" && test ! -L \"$p\"; then exit 0; fi; test -d /data/voboost && test ! -L /data/voboost && test \"$(stat -c '%u:%g:%a' /data/voboost)\" = '0:0:755' || exit 75; test -d /data/voboost/logs && test ! -L /data/voboost/logs && test \"$(stat -c '%u:%g:%a' /data/voboost/logs)\" = '0:0:700' || exit 75; test -f \"$p\" && test ! -L \"$p\" && test \"$(stat -c '%u:%g:%a:%h' \"$p\")\" = '0:0:600:1' && test \"$(stat -c %s \"$p\")\" -le 65536 || exit 75; exec cat \"$p\"";

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Milestone {
    Prepare,
    Transfer,
    Apply,
    Restart,
    Verify,
    Cleanup,
}

fn milestone(phase: &str, outcome: &str) -> Option<Milestone> {
    if outcome == "reboot-required" {
        return Some(Milestone::Restart);
    }
    Some(match phase {
        "install-prepare" | "restore-prepare" | "restore-firmware-verify" | "uninstall-prepare" => {
            Milestone::Prepare
        }
        "install-reboot-first"
        | "install-reboot-second"
        | "restore-reboot-first"
        | "restore-reboot-second" => Milestone::Restart,
        "install-runtime-verify"
        | "restore-runtime-verify"
        | "uninstall-absence-verify"
        | "install-complete"
        | "restore-complete" => Milestone::Verify,
        "install-cleanup" | "restore-cleanup" | "uninstall-terminal-cleanup" => Milestone::Cleanup,
        "install-policy-backup"
        | "install-runtime-apply"
        | "install-app"
        | "install-policy-apply"
        | "install-agents"
        | "install-inventory-commit"
        | "restore-policy-backup"
        | "restore-policy-apply"
        | "restore-runtime-apply"
        | "restore-inventory-commit"
        | "uninstall-agents-stop"
        | "uninstall-policy-restore-prepare"
        | "uninstall-app-remove"
        | "uninstall-runtime-remove" => Milestone::Apply,
        _ => return None,
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Event {
    schema_version: u8,
    transaction_id: String,
    phase: String,
    outcome: String,
    reboot_count: u32,
    boot_id: String,
    status_sequence: u64,
    message: Option<String>,
}

#[derive(Default)]
pub struct Progress {
    pub(crate) milestone: Option<Milestone>,
    seen: HashSet<(String, String, String, String)>,
    waiting: Option<String>,
}

impl Progress {
    pub(crate) fn history(
        &mut self,
        bytes: &[u8],
        transaction: &str,
    ) -> Result<Vec<String>, String> {
        if bytes.len() > 65536 {
            return Err("Install progress exceeds its byte bound".into());
        }
        let end = bytes
            .iter()
            .rposition(|byte| *byte == b'\n')
            .map_or(0, |index| index + 1);
        let events: Vec<Event> = bytes[..end]
            .split(|byte| *byte == b'\n')
            .filter(|line| !line.is_empty())
            .map(|line| {
                serde_json::from_slice(line)
                    .map_err(|_| "Invalid install progress record".to_string())
            })
            .collect::<Result<_, _>>()?;
        for event in &events {
            if event.schema_version != 1
                || event.transaction_id.len() != 64
                || !event
                    .transaction_id
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
                || crate::operation_lifecycle::status_sequence(
                    "install",
                    &event.phase,
                    &event.outcome,
                ) != Some(event.status_sequence)
                || !valid_boot_id(&event.boot_id)
                || event.reboot_count > 2
                || event
                    .message
                    .as_ref()
                    .is_some_and(|text| text.len() > 1536 || text.chars().any(char::is_control))
            {
                return Err("Invalid install progress identity".into());
            }
        }
        // A previous install's retained log is not this transaction's progress.
        if events
            .iter()
            .any(|event| event.transaction_id != transaction)
        {
            return Ok(Vec::new());
        }
        Ok(events
            .into_iter()
            .filter_map(|event| {
                self.stage(
                    &event.transaction_id,
                    "install",
                    &event.phase,
                    &event.outcome,
                    event.reboot_count,
                    &event.boot_id,
                    event.message.as_deref(),
                )
            })
            .collect())
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn stage(
        &mut self,
        transaction: &str,
        operation: &str,
        phase: &str,
        outcome: &str,
        reboot_count: u32,
        boot_id: &str,
        error: Option<&str>,
    ) -> Option<String> {
        if !self.seen.insert((
            transaction.into(),
            phase.into(),
            outcome.into(),
            boot_id.into(),
        )) {
            return None;
        }
        self.waiting = None;
        self.milestone = milestone(phase, outcome);
        let label = phase_label(phase);
        Some(match outcome {
            "failed" => format!("{label} failed: {}", error.unwrap_or("The device did not provide a reason")),
            "reboot-required" => format!("Restarting the head unit (reboot {reboot_count}). Waiting for reconnection; {operation} will continue automatically."),
            _ => label.to_string(),
        })
    }

    pub(crate) fn wait(&mut self, reason: &str) -> Option<String> {
        if self.waiting.as_deref() == Some(reason) {
            None
        } else {
            self.waiting = Some(reason.into());
            Some(reason.into())
        }
    }

    pub(crate) fn recovered(&mut self) {
        self.waiting = None;
    }
}

fn valid_boot_id(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(index, byte)| {
            if [8, 13, 18, 23].contains(&index) {
                byte == b'-'
            } else {
                byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)
            }
        })
}

pub(crate) fn phase_label(phase: &str) -> &'static str {
    match phase {
        "install-prepare" => "Preparing installation on the head unit",
        "install-policy-backup" => "Saving the original SELinux policy for recovery",
        "install-runtime-apply" => "Installing Voboost services and startup files",
        "install-app" => "Installing the Voboost application",
        "install-policy-apply" => "Applying Voboost SELinux permissions",
        "install-reboot-first" => "Completing the first installation restart",
        "install-agents" => "Preparing the application and connecting Voboost to vehicle settings",
        "install-reboot-second" => "Completing the second installation restart",
        "install-runtime-verify" => "Checking Voboost services after restart",
        "install-inventory-commit" => "Saving the verified installation and recovery inventory",
        "install-cleanup" => "Removing temporary installation files",
        "install-complete" => "Device installation finished; verifying the installed product",
        "restore-prepare" => "Preparing Voboost recovery",
        "restore-firmware-verify" => "Checking the head unit firmware",
        "restore-policy-backup" => "Saving the firmware SELinux policy",
        "restore-policy-apply" => "Restoring Voboost SELinux permissions",
        "restore-reboot-first" => "Completing the first recovery restart",
        "restore-runtime-apply" => "Restoring Voboost services",
        "restore-reboot-second" => "Completing the second recovery restart",
        "restore-runtime-verify" => "Checking recovered Voboost services",
        "restore-inventory-commit" => "Saving the recovered installation inventory",
        "restore-cleanup" => "Removing temporary recovery files",
        "restore-complete" => "Recovery finished; checking application readiness",
        "uninstall-prepare" => "Preparing to remove Voboost",
        "uninstall-agents-stop" => "Stopping Voboost in vehicle applications",
        "uninstall-policy-restore-prepare" => "Preparing to restore the original SELinux policy",
        "uninstall-app-remove" => "Removing the Voboost application and its permissions",
        "uninstall-runtime-remove" => "Removing Voboost services and startup files",
        "uninstall-terminal-cleanup" => {
            "Removing remaining Voboost files; waiting for the final restart"
        }
        "uninstall-absence-verify" => "Checking that Voboost has been completely removed",
        "update-product-copying" => "Copying the verified Voboost update",
        "update-product-pending" => "Preparing the update on the head unit",
        "update-product-reconstructing" => "Preparing the complete updated product",
        "update-product-reconstructed" => "Updated product files are ready",
        "update-product-apk-install-requested" => "Installing the updated Voboost application",
        "update-product-apk-observed" => "Verifying the updated application",
        "update-product-generation-prepared" => "Preparing updated vehicle integrations",
        "update-product-recovery-prepared" => "Preparing update recovery",
        "update-product-restore-switched" => "Activating updated recovery files",
        "update-product-generation-switched" => "Activating updated vehicle integrations",
        "update-product-native-prepared" => "Preparing updated Voboost services",
        "update-product-native-reboot-required" => "Restarting to activate updated services",
        "update-product-native-post-reboot" => "Checking updated services after restart",
        "update-product-native-rollback-reboot-required" => {
            "Restarting to recover the previous services"
        }
        "update-product-system-prepared" => {
            "Preparing updated startup files and SELinux permissions"
        }
        "update-product-system-helper-requested" => "Applying the verified system update",
        "update-product-system-switched" => "Updated system files are active",
        "update-product-system-reboot-required" => {
            "Restarting to activate updated system permissions"
        }
        "update-product-system-post-reboot" => "Checking system permissions after restart",
        "update-product-system-rollback-reboot-required" => {
            "Restarting to recover the previous system files"
        }
        "update-product-system-rollback-post-reboot" => {
            "Checking recovered system files after restart"
        }
        "update-product-inventory-published" => "Saving the updated installation inventory",
        "update-product-manifest-published" => "Saving the verified updated product identity",
        "update-product-product-verified" => "Verifying the complete installed update",
        "update-product-late-rollback-reboot-required" => "Restarting to finish update recovery",
        "update-product-complete" => "Voboost update completed",
        "update-product-rolled-back" => "Previous Voboost version restored",
        _ => "The device is processing Voboost",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn history_replays_missed_boot_stages_once_and_recovers_partial_append() {
        let tx = "ab".repeat(32);
        let event = |phase: &str, sequence: u64, boot: &str| {
            format!("{{\"schemaVersion\":1,\"transactionId\":\"{tx}\",\"phase\":\"{phase}\",\"outcome\":\"running\",\"rebootCount\":1,\"bootId\":\"{boot}\",\"statusSequence\":{sequence},\"message\":null}}\n")
        };
        let a = "01234567-89ab-cdef-0123-456789abcdef";
        let b = "11234567-89ab-cdef-0123-456789abcdef";
        let first = event("install-app", 10, a);
        let second = event("install-agents", 19, b);
        let mut progress = Progress::default();
        assert_eq!(
            progress.history(first.as_bytes(), &tx).unwrap(),
            [phase_label("install-app")]
        );
        let truncated = format!("{first}{}", &second[..second.len() / 2]);
        assert!(progress
            .history(truncated.as_bytes(), &tx)
            .unwrap()
            .is_empty());
        let full = format!("{first}{second}");
        assert_eq!(
            progress.history(full.as_bytes(), &tx).unwrap(),
            [phase_label("install-agents")]
        );
        assert!(progress.history(full.as_bytes(), &tx).unwrap().is_empty());
        assert!(progress
            .stage(&tx, "install", "install-agents", "running", 1, b, None)
            .is_none());
        assert!(Progress::default()
            .history(full.as_bytes(), &"cd".repeat(32))
            .unwrap()
            .is_empty());
    }
    #[test]
    fn repeated_wait_is_quiet_and_changed_wait_is_visible() {
        let mut progress = Progress::default();
        assert!(progress
            .wait("Waiting for the head unit to reconnect")
            .is_some());
        assert!(progress
            .wait("Waiting for the head unit to reconnect")
            .is_none());
        assert!(progress.wait("Waiting for application readiness").is_some());
    }
    #[test]
    fn same_wait_does_not_repeat_after_thirty_seconds() {
        let mut progress = Progress::default();
        progress.waiting = Some("same reason".into());
        assert!(progress.wait("same reason").is_none());
        progress.recovered();
        assert!(progress.wait("same reason").is_some());
        assert!(Progress::default().wait("same reason").is_some());
    }
}

#[cfg(test)]
mod milestone_tests {
    use super::*;
    #[test]
    fn milestones_follow_real_workflow_phases_without_guessing_unknown_phases() {
        assert_eq!(milestone("install-app", "running"), Some(Milestone::Apply));
        assert_eq!(
            milestone("restore-runtime-verify", "running"),
            Some(Milestone::Verify)
        );
        assert_eq!(
            milestone("uninstall-app-remove", "running"),
            Some(Milestone::Apply)
        );
        assert_eq!(
            milestone("uninstall-terminal-cleanup", "reboot-required"),
            Some(Milestone::Restart)
        );
        assert_eq!(milestone("future-phase", "running"), None);
        assert_eq!(
            serde_json::to_string(&Milestone::Transfer).unwrap(),
            "\"transfer\""
        );
    }
}
