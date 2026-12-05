//! Tauri-independent device transport primitives shared by standalone clients.
#![allow(dead_code)]

#[path = "qnx_absence_profile.rs"]
pub(crate) mod qnx_absence_profile;
pub(crate) const INSPECT_UNINSTALL_ADMISSION: &str =
    include_str!("commands/uninstall-admission-read.sh");

pub(crate) fn emergency_uninstall_script() -> String {
    format!(
        "{}\n{}\n{}\n{}",
        RECOVERY_PREREQUISITES,
        include_str!("commands/recovery-writers.sh"),
        include_str!("commands/icon-cache-recovery-common.sh"),
        include_str!("commands/emergency-uninstall.sh")
    )
}
pub(crate) fn stop_recovery_writers_script() -> String {
    format!(
        "set -eu\ntest \"$(id -u)\" = 0 || exit 74\n{}\nrecovery_stop_writers || exit 74\nprintf '%s\\n' recovery-writers-stopped",
        include_str!("commands/recovery-writers.sh"),
    )
}
pub(crate) fn icon_cache_recovery_prepare_script() -> String {
    format!(
        "{}\nrecovery_prerequisites || exit 74\n{}\n{}",
        RECOVERY_PREREQUISITES,
        include_str!("commands/icon-cache-recovery-common.sh"),
        include_str!("commands/icon-cache-recovery-prepare.sh")
    )
}
pub(crate) fn clean_install_absence_script() -> String {
    format!(
        "clean_install_policy_read=true; allow_policy_read_window=true;\n{}",
        UNINSTALL_ABSENCE_OBSERVER,
    )
}
pub(crate) fn clean_install_absence(
    bytes: &[u8],
) -> Result<Option<UninstallAlreadyAbsent>, String> {
    if let Ok(receipt) = already_absent_receipt(bytes) {
        return Ok(Some(receipt));
    }
    if already_absent_only_policy_unproven(bytes)? {
        return Ok(None);
    }
    Err("Clean install absence changed during policy verification".into())
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct IconCacheRecoveryAdmission {
    schema_version: u32,
    needs_reboot: bool,
}
pub(crate) fn icon_cache_recovery_needs_reboot(bytes: &[u8]) -> Result<bool, String> {
    let admission: IconCacheRecoveryAdmission =
        serde_json::from_slice(bytes).map_err(|e| format!("cache recovery admission: {e}"))?;
    if admission.schema_version != 1 {
        return Err("cache recovery admission schema differs".to_string());
    }
    Ok(admission.needs_reboot)
}

/// Publish the verified initial executable with its inherited stock execution
/// label. Recreating it inside /data/voboost would yield system_data_file,
/// which bounded OEM su cannot execute before the product policy is installed.
pub(crate) fn bootstrap_publish_script(
    root: &str,
    owner: &str,
    size: u64,
    sha256: &str,
    temporary_parent: &str,
) -> String {
    format!(
        "root='{root}'; owner='{owner}'; stock='{temporary_parent}'; live=$root/voboost-install; test -d \"$stock\" && test ! -L \"$stock\" && test ! -e \"$live\" && test ! -L \"$live\" || exit 63; umask 077; scratch=$(mktemp -d \"$stock/voboost-bootstrap.XXXXXXXX\") || exit 64; tmp=$scratch/.voboost-install.upload; trap 'rm -f \"$tmp\"; rmdir \"$scratch\"' EXIT; trap 'exit 74' HUP INT TERM; test -d \"$scratch\" && test ! -L \"$scratch\" && test \"$(stat -c '%u:%g:%a' -- \"$scratch\")\" = \"$owner:700\" && test \"$(stat -c %d -- \"$scratch\")\" = \"$(stat -c %d -- \"$root\")\" || exit 64; (set -C; cat \"$stage/voboost-install\" > \"$tmp\") || exit 65; test -f \"$tmp\" && test ! -L \"$tmp\" && test \"$(stat -c '%u:%g:%a:%h' -- \"$tmp\")\" = \"$owner:600:1\" && test \"$(stat -c %s -- \"$tmp\")\" = \"{size}\" && test \"$(sha256sum \"$tmp\" | cut -d ' ' -f 1)\" = \"{sha256}\" || exit 66; context=$(ls -Zd \"$tmp\") || exit 66; case \"$context\" in 'u:object_r:shell_data_file:s0 '*) ;; *) echo 'Initial executable has no stock shell execution label.' >&2; exit 66;; esac; chmod 700 \"$tmp\" && sync \"$tmp\" && test ! -e \"$live\" && test ! -L \"$live\" && mv \"$tmp\" \"$live\" && sync \"$root\" || exit 67"
    )
}
use std::ffi::{OsStr, OsString};
use std::io::{Read, Write};
#[cfg(any(target_os = "linux", test))]
use std::path::Path;
use std::path::PathBuf;
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Developer detail uses the same owned canonical sink in both entrypoints.
pub fn cli_action(message: &str) {
    #[cfg(feature = "desktop")]
    crate::utils::logger::log("DEBUG", message);
    #[cfg(not(feature = "desktop"))]
    crate::runtime_log::emit("debug", message);
}

pub(crate) fn cli_info(message: &str) {
    #[cfg(feature = "cli")]
    crate::runtime_log::emit("info", message);
    #[cfg(not(feature = "cli"))]
    let _ = message;
}

const MAX_PATH_BYTES: usize = 8192;
pub(crate) const MAX_PRODUCT_STAGE_ENTRIES: usize = crate::product_core::MAX_ARTIFACTS + 3;
pub(crate) const VERIFY_WRITE_ACCESS_SCRIPT: &str = "set -eu; test \"$(id -u)\" = 0; p=$(mktemp /system/etc/init/.voboost-write.XXXXXX); trap 'rm -f -- \"$p\"' EXIT; test -f \"$p\"; rm -- \"$p\"; trap - EXIT";

pub(crate) fn emulator_serial(value: &str) -> bool {
    value
        .strip_prefix("emulator-")
        .and_then(|port| port.parse::<u16>().ok())
        .is_some_and(|port| port >= 1024 && port % 2 == 0 && value == format!("emulator-{port}"))
}

// Installed continuation executes in the existing init-owned install domain.
// A successful request only starts observation; it never accepts installation.
pub(crate) const START_INSTALLED_INSTALL: &str =
    "test \"$(id -u)\" = 0 && test \"$(getenforce)\" = Enforcing && setprop ctl.start voboost-install";

pub(crate) fn installed_install_retry(phase: &str) -> Result<bool, String> {
    if crate::operation_lifecycle::phase_number("install", phase).is_none() {
        return Err("unknown install retry phase".into());
    }
    Ok(!install_bootstrap_phase(phase))
}

pub(crate) fn require_unchanged_install_retry(
    expected: &[u8],
    current: &[u8],
    transaction: &str,
) -> Result<(), String> {
    let report = operation_report(current)?;
    if expected != current
        || report.operation != "install"
        || report.transaction_id != transaction
        || report.outcome != "failed"
        || !installed_install_retry(&report.phase)?
    {
        return Err("installed install retry authority changed".into());
    }
    Ok(())
}

pub(crate) fn install_bootstrap_phase(phase: &str) -> bool {
    matches!(
        phase,
        "install-prepare"
            | "install-policy-backup"
            | "install-runtime-apply"
            | "install-app"
            | "install-policy-apply"
            | "install-reboot-first"
    )
}

pub(crate) const UNINSTALL_FAILURE_DIAGNOSTICS: &str =
    concat!(
        include_str!("commands/uninstall-policy-diagnostics.sh"),
        "printf 'observer-uid=%s\\n' \"$(id -u)\"; printf 'operation-metadata:\\n'; p=/data/voboost/operation.json; if test -e \"$p\" || test -L \"$p\"; then stat -c 'uid=%u gid=%g mode=%a links=%h type=%f' -- \"$p\"; else printf 'absent\\n'; fi; ",
        "printf 'native-helper-diagnostics:\\n'; p=/data/voboost/logs/helper-error.log; ",
        "test ! -L /data/voboost && test ! -L /data/voboost/logs && test ! -L \"$p\" || exit 72; ",
        "if test -f \"$p\"; then test \"$(stat -c '%u:%h' \"$p\")\" = '0:1' || exit 72; tail -c 8192 \"$p\"; else printf 'absent\\n'; fi; ",
        "printf 'resident-inject-argv:\\n'; f=/data/voboost/run/inject.pid; ",
        "if test -f \"$f\" && test ! -L \"$f\" && test \"$(stat -c '%u:%a:%h' \"$f\")\" = '0:600:1'; then ",
        "pid=$(head -c 16 \"$f\"); case \"$pid\" in ''|*[!0-9]*) exit 72;; esac; ",
        "test \"$pid\" -gt 1 || exit 72; head -c 256 \"/proc/$pid/cmdline\" | od -An -tx1; fi; ",
        "printf 'state-directory-access:\\n'; ls -ldZ /data/voboost/state 2>&1; ls -laZ /data/voboost/state 2>&1; ",
        "printf 'native-pipe-stage:\\n'; printf 'retention=latest-24576-bytes; partial-prefix=possible\\n'; f=/data/voboost/logs/injector-dbg.log; test ! -L \"$f\" || exit 72; ",
        "if test -f \"$f\"; then test \"$(stat -c '%u:%h' \"$f\")\" = '0:1' || exit 72; tail -c 24576 \"$f\"; fi; ",
        "printf 'vehicle-agent-state:\\n'; test ! -L /data/voboost/state || exit 72; ",
        "for f in /data/voboost/state/vehicle-drive-forced-ev_forced-ev-armed.json /data/voboost/state/vehicle-drive-pedestrian-warning_pedestrian-warning-armed.json; do ",
        "if ! ls -A /data/voboost/state >/dev/null 2>&1; then printf '%s=unavailable\\n' \"$f\"; continue; fi; ",
        "printf '%s=' \"$f\"; test ! -L \"$f\" || exit 72; if test -f \"$f\"; then test \"$(stat -c '%u:%a:%h' \"$f\")\" = '0:600:1' || exit 72; head -c 4096 \"$f\"; else printf 'absent\\n'; fi; done; ",
        "printf 'persistent-vehicle-state-snapshot:\\n'; printf 'source=daemon-secure-root-store-read; freshness=compare-boot-id-and-observedAtBootMs; unavailable-is-not-false\\n'; ",
        "snapshot='unavailable: missing or untrusted public status'; f=/data/voboost/status.json; if test ! -L /data/voboost && test ! -L \"$f\" && test -f \"$f\" && test \"$(stat -c '%u:%a:%h' \"$f\")\" = '0:644:1'; then ",
        "n=$(stat -c '%s' \"$f\"); case \"$n\" in ''|*[!0-9]*) snapshot='unavailable: invalid status size';; *) if test \"$n\" -le 1048576; then snapshot=$(head -c 1048577 \"$f\") || snapshot='unavailable: status read failed'; else snapshot='unavailable: oversized status'; fi;; esac; fi; ",
        "printf 'current-boot-id='; cat /proc/sys/kernel/random/boot_id 2>&1; printf 'current-boot-uptime='; cat /proc/uptime 2>&1; printf '%s\\n' \"$snapshot\"; ",
        "printf 'block-protection:\\n'; ",
        "awk '$5 == \"/\" || $5 == \"/vendor\" { print $3 }' /proc/self/mountinfo | ",
        "while read dev; do case \"$dev\" in *[!0-9:]*|\"\") continue;; esac; ",
        "printf '%s=' \"$dev\"; cat \"/sys/dev/block/$dev/ro\" 2>&1; done; ",
        "awk '$5 == \"/\" || $5 == \"/vendor\" { for (i=7; i<=NF; i++) if ($i == \"-\") print $(i+2) }' /proc/self/mountinfo | ",
        "while read dev; do case \"$dev\" in /dev/root|/dev/block/*) ls -lLZ \"$dev\" 2>&1;; esac; done; ",
        "printf 'native-remount-diagnostics:\\n'; tail -8 /data/voboost/logs/remount-dbg.log 2>&1; ",
        "printf 'kernel-remount-diagnostics:\\n'; ",
        "dmesg 2>&1 | grep -E 'avc:|SELinux|remount|re-mounted|type=140[01]|denied|Permission denied' | tail -32; ",
        "printf 'settings-native-stack:\\n'; pid=$(pidof com.qinggan.app.setting); ",
        "case \"$pid\" in ''|*[!0-9]*) printf 'unavailable: no single Settings pid\\n';; *) ",
        "if test \"$(head -c 128 /proc/\"$pid\"/cmdline | tr '\\000' '\\n')\" = 'com.qinggan.app.setting' && test \"$(awk '/^Uid:/ {print $2}' /proc/\"$pid\"/status)\" = 1000; then ",
        "timeout 5 /system/bin/debuggerd -b \"$pid\" 2>&1 | head -c 24576; else printf 'unavailable: Settings identity differs\\n'; fi;; esac; ",
        "exit 0",
    );
const MAX_PATH_DIRECTORIES: usize = 32;
// Readiness/reconnect waiting is bounded by an overall time budget, not by
// device speed: the head unit settles in seconds, while a software-rendered
// AVD may need minutes to finish package optimization after the final boot.
// A ready observation always returns immediately; only the worst-case wait
// is enlarged.
pub(crate) const DEVICE_WAIT_BUDGET: Duration = Duration::from_secs(300);
pub(crate) const OPERATION_WAIT_BUDGET: Duration = Duration::from_secs(900);
pub(crate) const ENFORCE_SELINUX: &str =
    "test \"$(getenforce)\" = Enforcing || setenforce 1; test \"$(getenforce)\" = Enforcing";
pub(crate) const DEVICE_WAIT_INTERVAL: Duration = Duration::from_secs(2);
// Attempt headroom so the time budget, not the iteration cap, bounds waiting.
pub(crate) const DEVICE_WAIT_ATTEMPTS: usize =
    (DEVICE_WAIT_BUDGET.as_secs() / DEVICE_WAIT_INTERVAL.as_secs()) as usize + 1;

#[derive(Clone, Copy, Debug)]
pub(crate) struct WaitBudget {
    deadline: Instant,
}

impl WaitBudget {
    #[cfg(test)]
    pub(crate) fn expired_for_test() -> Self {
        Self {
            deadline: Instant::now() - Duration::from_secs(1),
        }
    }

    pub(crate) fn new() -> Self {
        Self {
            deadline: Instant::now() + DEVICE_WAIT_BUDGET,
        }
    }

    pub(crate) fn operation() -> Self {
        Self {
            deadline: Instant::now() + OPERATION_WAIT_BUDGET,
        }
    }

    pub(crate) fn remaining(self) -> Option<Duration> {
        self.deadline
            .checked_duration_since(Instant::now())
            .filter(|remaining| !remaining.is_zero())
    }

    pub(crate) fn pause(self) -> Option<Duration> {
        self.remaining()
            .map(|remaining| remaining.min(DEVICE_WAIT_INTERVAL))
    }
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct DeviceSerial(String);

impl DeviceSerial {
    pub fn parse(value: String) -> Result<Self, String> {
        if value.is_empty()
            || value.len() > 128
            || !value.bytes().all(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b':')
            })
        {
            return Err("invalid device serial".to_string());
        }
        if value.starts_with("emulator-") && !emulator_serial(&value) {
            return Err("invalid emulator console port".into());
        }
        #[cfg(feature = "gui-test")]
        validate_gui_test_serial(
            &value,
            std::env::var("VOBOOST_GUI_TEST_SERIAL").ok().as_deref(),
        )?;
        Ok(Self(value))
    }

    pub fn emulator_console_port(&self) -> Option<u16> {
        self.0
            .strip_prefix("emulator-")
            .and_then(|port| port.parse().ok())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[cfg(feature = "gui-test")]
pub(crate) fn gui_test_serial() -> Result<String, String> {
    let expected = std::env::var("VOBOOST_GUI_TEST_SERIAL")
        .map_err(|_| "gui-test requires VOBOOST_GUI_TEST_SERIAL".to_string())?;
    validate_gui_test_serial(&expected, Some(&expected))?;
    Ok(expected)
}

#[cfg(feature = "gui-test")]
fn validate_gui_test_serial(value: &str, expected: Option<&str>) -> Result<(), String> {
    let expected = expected.ok_or("gui-test requires VOBOOST_GUI_TEST_SERIAL")?;
    #[cfg(target_os = "macos")]
    let valid = expected
        .strip_prefix("emulator-")
        .and_then(|suffix| {
            suffix.parse::<u16>().ok().filter(|port| {
                *port >= 1024
                    && port % 2 == 0
                    && port.to_string() == suffix
                    && port.checked_add(1).is_some()
            })
        })
        .is_some();
    #[cfg(not(target_os = "macos"))]
    let valid = {
        let port = expected
            .strip_prefix("emulator-")
            .and_then(|value| value.parse::<u16>().ok())
            .filter(|port| *port > 0);
        let alias = expected
            .strip_prefix("127.0.0.1:")
            .filter(|value| {
                !value.starts_with('0') && value.bytes().all(|byte| byte.is_ascii_digit())
            })
            .and_then(|value| value.parse::<u16>().ok())
            .filter(|port| (5555..=5683).contains(port) && port % 2 == 1);
        port.is_some() || alias.is_some()
    };
    if !valid || value != expected {
        return Err("gui-test target must match the configured emulator serial".to_string());
    }
    Ok(())
}

#[cfg(all(test, feature = "gui-test"))]
mod gui_target_tests {
    use super::validate_gui_test_serial;

    #[cfg(target_os = "macos")]
    #[test]
    fn native_gui_target_is_canonical_and_has_no_raw_socket_alias() {
        for target in ["emulator-1024", "emulator-5588", "emulator-65534"] {
            assert!(validate_gui_test_serial(target, Some(target)).is_ok());
        }
        for target in [
            "emulator-1022",
            "emulator-5589",
            "emulator-05588",
            "emulator-+5588",
            "emulator-65535",
            "127.0.0.1:5589",
        ] {
            assert!(
                validate_gui_test_serial(target, Some(target)).is_err(),
                "{target}"
            );
        }
    }

    #[test]
    fn gui_target_is_required_and_cannot_select_a_vehicle() {
        assert!(validate_gui_test_serial("emulator-5582", None).is_err());
        assert!(validate_gui_test_serial("1234567", Some("1234567")).is_err());
        assert!(validate_gui_test_serial("emulator-5584", Some("emulator-5582")).is_err());
        assert!(validate_gui_test_serial("emulator-no", Some("emulator-no")).is_err());
        assert!(validate_gui_test_serial("emulator-5582", Some("emulator-5582")).is_ok());
        for target in ["127.0.0.1:5555", "127.0.0.1:5583", "127.0.0.1:5683"] {
            #[cfg(target_os = "macos")]
            assert!(validate_gui_test_serial(target, Some(target)).is_err());
            #[cfg(not(target_os = "macos"))]
            assert!(validate_gui_test_serial(target, Some(target)).is_ok());
        }
        for target in [
            "localhost:5583",
            "192.168.1.1:5583",
            "127.0.0.2:5583",
            "127.0.0.1:5554",
            "127.0.0.1:5685",
            "127.0.0.1:05583",
            "127.0.0.1:65536",
        ] {
            assert!(validate_gui_test_serial(target, Some(target)).is_err());
        }
    }
}

#[derive(Debug)]
pub struct ProcessOutput {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum StartupMode {
    Interface,
    Hidden,
    None,
}

impl StartupMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Interface => "interface",
            Self::Hidden => "hidden",
            Self::None => "none",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Health {
    Healthy,
    /// The product is sound; an operator hold closes new injection admissions.
    Paused,
    Degraded,
    Unknown,
    Unrecoverable,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DaemonStatus {
    Running,
    Stopped,
    Unavailable,
    Unknown,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum RecoveryStatus {
    Managed,
    Recoverable,
    Unrecoverable,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum VersionRelation {
    Older,
    Equal,
    Newer,
    Unknown,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LastOperation {
    pub operation: String,
    pub outcome: String,
    pub phase: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InstalledProbe {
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

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagementActions {
    pub startup_mode: bool,
    pub restore: bool,
    pub logs: bool,
    pub uninstall: bool,
    pub upgrade: bool,
    /// A healthy product may be paused and a paused product may be resumed.
    pub injection_admission: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "state"
)]
pub enum InstalledState {
    Absent {
        installer_version: String,
    },
    Management {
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
        installer_version: String,
        diagnostic: String,
        logs_available: bool,
    },
}

/// Relation between the content identity of the installed product and the
/// identity the host intends to apply. Version equality (or superiority)
/// never implies `Same`: only exact verified manifest bytes do.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ContentRelation {
    Same,
    Different,
    Unknown,
}

pub fn content_relation(
    installed_manifest_sha256: Option<&str>,
    requested_manifest_sha256: Option<&str>,
) -> ContentRelation {
    match (installed_manifest_sha256, requested_manifest_sha256) {
        (Some(installed), Some(requested)) if installed == requested => ContentRelation::Same,
        (Some(_), Some(_)) => ContentRelation::Different,
        _ => ContentRelation::Unknown,
    }
}

/// A held product is installed and running: the operator ended new injection
/// work on purpose, so a completed operation still reaches a ready state.
pub(crate) fn installed_ready(
    installed_version: &str,
    health: Health,
    daemon_status: DaemonStatus,
    diagnostic: Option<&str>,
    expected_version: Option<&str>,
) -> bool {
    matches!(health, Health::Healthy | Health::Paused)
        && daemon_status == DaemonStatus::Running
        && diagnostic.is_none()
        && expected_version.is_none_or(|expected| installed_version == expected)
}

pub(crate) fn readiness_reason(
    installed_version: &str,
    health: Health,
    daemon_status: DaemonStatus,
    diagnostic: Option<&str>,
    expected_version: Option<&str>,
) -> String {
    if let Some(diagnostic) = diagnostic {
        return diagnostic.to_string();
    }
    if let Some(expected) = expected_version {
        if installed_version != expected {
            return format!(
                "installed version {installed_version} does not match packaged release {expected}"
            );
        }
    }
    if !matches!(health, Health::Healthy | Health::Paused) {
        return format!("installed health is {health:?}").to_lowercase();
    }
    if daemon_status != DaemonStatus::Running {
        return format!("daemon status is {daemon_status:?}").to_lowercase();
    }
    "installed state is not ready".to_string()
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", tag = "state")]
pub enum DeviceStatus {
    ActiveOperation { operation: ActiveOperation },
    Installed { inspection: InstalledState },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveOperation {
    pub operation: String,
    pub transaction_id: String,
    pub boot_id: String,
    pub reboot_count: u32,
    pub status_sequence: u64,
    pub phase: String,
    pub outcome: String,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub retry_available: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AbsenceCheck {
    name: String,
    absent: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UninstallAbsence {
    schema_version: u8,
    boot_id: String,
    checks: Vec<AbsenceCheck>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UninstallReceipt {
    pub transaction_id: String,
    pub boot_id: String,
    pub checks: Vec<String>,
}

/// Successful current request authority; distinct from a durable operation report.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct UninstallRequestedAuthority {
    schema_version: u32,
    operation: String,
    state: String,
    pub(crate) transaction_id: String,
    pub(crate) boot_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    request_nonce: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    manifest_sha256: Option<String>,
}

pub(crate) fn uninstall_requested_authority(
    bytes: &[u8],
) -> Result<Option<UninstallRequestedAuthority>, String> {
    if bytes.is_empty() {
        return Ok(None);
    } // Old/degraded producer.
    if bytes.len() > 1024 || bytes.last() != Some(&b'\n') {
        return Err("uninstall request acknowledgement envelope is invalid".into());
    }
    let value: UninstallRequestedAuthority = serde_json::from_slice(bytes)
        .map_err(|_| "uninstall request acknowledgement schema is invalid")?;
    let mut canonical =
        serde_json::to_vec(&value).map_err(|_| "cannot encode uninstall acknowledgement")?;
    canonical.push(b'\n');
    if canonical != bytes
        || !matches!(value.schema_version, 1 | 2)
        || value.operation != "uninstall"
        || value.state != "requested"
        || validate_transaction(&value.transaction_id).is_err()
        || !boot_id(&value.boot_id)
    {
        return Err("uninstall request acknowledgement identity is invalid".into());
    }
    if value.schema_version == 1
        && (value.request_nonce.is_some() || value.manifest_sha256.is_some())
    {
        return Err("legacy uninstall acknowledgement has unexpected correlation".into());
    }
    if value.schema_version == 2
        && (value
            .request_nonce
            .as_deref()
            .is_none_or(|v| validate_transaction(v).is_err())
            || value
                .manifest_sha256
                .as_deref()
                .is_none_or(|v| validate_transaction(v).is_err()))
    {
        return Err("uninstall request acknowledgement correlation is invalid".into());
    }
    Ok(Some(value))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UninstallPreparationFailure {
    schema_version: u32,
    operation: String,
    state: String,
    transaction_id: String,
    boot_id: String,
    request_nonce: String,
    manifest_sha256: String,
    reason: String,
}

pub(crate) const ADMISSION_OBSERVATION_REJECTED: &str = "uninstall admission observation rejected:";

pub(crate) fn uninstall_preparation_failure(
    bytes: &[u8],
    authority: &UninstallRequestedAuthority,
) -> Result<Option<String>, String> {
    let rejected = || format!("{ADMISSION_OBSERVATION_REJECTED} invalid trusted endpoint envelope");
    if authority.schema_version != 2 {
        return Ok(None);
    }
    if bytes.len() > 4096 {
        return Err(rejected());
    }
    if bytes == b"{\"schemaVersion\":1,\"state\":\"absent\"}\n" {
        return Ok(None);
    }
    let result: UninstallPreparationFailure =
        serde_json::from_slice(bytes).map_err(|_| rejected())?;
    if result.schema_version != 1
        || result.operation != "uninstall"
        || !matches!(
            result.state.as_str(),
            "prepare-rolled-back" | "prepare-failed"
        )
        || result.reason.chars().count() > 256
        || validate_transaction(&result.transaction_id).is_err()
        || validate_transaction(&result.request_nonce).is_err()
        || validate_transaction(&result.manifest_sha256).is_err()
        || !boot_id(&result.boot_id)
    {
        return Err(rejected());
    }
    // A previous trusted result is not this request; never adopt it as a failure.
    if authority.transaction_id != result.transaction_id
        || authority.boot_id != result.boot_id
        || authority.request_nonce.as_deref() != Some(&result.request_nonce)
        || authority.manifest_sha256.as_deref() != Some(&result.manifest_sha256)
    {
        return Ok(None);
    }
    let outcome = if result.state == "prepare-failed" {
        "failed"
    } else {
        "rolled back"
    };
    Ok(Some(format!(
        "uninstall preparation {outcome} before admission: {}",
        result.reason
    )))
}

impl UninstallRequestedAuthority {
    pub(crate) fn has_correlated_result(&self) -> bool {
        self.schema_version == 2
    }
    pub(crate) fn check_report(
        &self,
        transaction: &str,
        boot: &str,
        reboot_count: u32,
    ) -> Result<(), String> {
        if self.transaction_id != transaction || (reboot_count == 0 && self.boot_id != boot) {
            return Err("uninstall operation differs from requested authority".into());
        }
        Ok(())
    }
}

/// Idempotent Uninstall result when Voboost is already absent. The CLI proves
/// absence through the fixed absence predicate without any device mutation,
/// reboot, or invented transaction. Serialized as strict JSON with a `state`
/// field so callers can distinguish it from a correlated `UninstallReceipt`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UninstallAlreadyAbsent {
    state: &'static str,
    pub boot_id: String,
    pub checks: Vec<String>,
}

impl UninstallAlreadyAbsent {
    pub fn new(boot_id: String) -> Self {
        Self {
            state: "already-absent",
            boot_id,
            checks: ABSENCE_CHECKS.into_iter().map(str::to_string).collect(),
        }
    }
}

/// Combined Uninstall result: a correlated receipt after a device-owned
/// uninstall, or an idempotent already-absent outcome when Voboost was not
/// installed. CLI and desktop workflow return this union; standalone and
/// desktop exit surfaces serialize either branch to its exact JSON.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(untagged)]
pub enum UninstallOutcome {
    Receipt(UninstallReceipt),
    AlreadyAbsent(UninstallAlreadyAbsent),
    EmergencyRemoval(UninstallAlreadyAbsent),
}

impl UninstallOutcome {
    fn boot_id(&self) -> &str {
        match self {
            Self::Receipt(outcome) => &outcome.boot_id,
            Self::AlreadyAbsent(outcome) | Self::EmergencyRemoval(outcome) => &outcome.boot_id,
        }
    }
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum CleanInstallQnx {
    Pending,
    Verified,
    StockStructure,
    NotApplicable,
}

pub(crate) fn clean_install_observation(boot_id: &str, qnx_evidence: CleanInstallQnx) -> String {
    format!(
        "clean-install-verified {}",
        serde_json::json!({
            "schemaVersion": 1,
            "bootId": boot_id,
            "android": "absent",
            "qnx": qnx_evidence,
        })
    )
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StartupModeReceipt {
    schema_version: u8,
    operation: String,
    requested: StartupMode,
    confirmed: StartupMode,
    installed_version: String,
}

/// Names the resulting admission of new injection workers, not the request verb.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum InjectionAdmission {
    Open,
    Paused,
}

impl InjectionAdmission {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Paused => "paused",
        }
    }
}

impl From<bool> for InjectionAdmission {
    fn from(paused: bool) -> Self {
        if paused {
            Self::Paused
        } else {
            Self::Open
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct InjectionAdmissionReceipt {
    schema_version: u8,
    operation: String,
    requested: InjectionAdmission,
    confirmed: InjectionAdmission,
    installed_version: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TransportOperation {
    Observe,
    ObserveNativeCan(u64),
    WaitForNativeCan,
    Root,
    Reboot,
    Remount,
    VerifyWriteAccess,
    InspectOperation,
    InspectPendingInstallStage(String),
    InspectUninstallAdmission,
    InspectInstalled,
    ReadUpdateManifest,
    InspectQnxApplicability,
    ReadBootId,
    EmulatorInstallAdmission,
    WaitBootCompleted,
    RelaxSelinux,
    EnforceSelinux,
    PrepareIconCacheRecovery,
    EmergencyUninstall,
    UninstallFailureDiagnostics,
    ReadPolicySidecarBackup,
    ReadBootPolicyInputs,
    ReadCurrentBootPolicyInputs,
    EmergencyPolicyUninstall(crate::policy_recovery::Plan),
    ReadInstallProgress,
    RequestStartupMode(StartupMode),
    /// `true` holds new injection and rebind admissions, `false` releases them.
    RequestInjectionAdmission(bool),
    ApplyOfflineUpdate {
        expected_active_manifest_sha256: String,
        staged_transaction_id: String,
    },
    ReapplyOfflineProduct {
        expected_active_manifest_sha256: String,
        staged_transaction_id: String,
    },
    StartInstall,
    StartInstalledInstall,
    StartRestore,
    RequestUninstall,
    DiagnosticRead(crate::log_core::DiagnosticSource),
    #[cfg(test)]
    DownloadLogs,
    #[cfg(test)]
    DiagnosticBundle,
    #[cfg(test)]
    PrivilegedDiagnosticBundle,
    ObserveUninstallAbsence,
    ObserveCleanInstallAbsence,
    ObserveBootPolicyUninstallAbsence(crate::policy_recovery::BootPolicy),
    ObserveEmergencyUninstallAbsence,
    WaitForDevice,
    WaitForDisconnect,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case", tag = "action", content = "detail")]
pub enum InstallAction {
    New,
    Observe(String),
    Reconnect(String),
    RetrySame(String),
    Complete(String, InstalledApk),
}

/// Typed admission failures for `DeviceCore::install`. A completed install
/// transaction is only success for the exact requested product content;
/// anything else is reported explicitly instead of being absorbed into the
/// old transaction's result.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum InstallError {
    Message(String),
    DifferentProductContent {
        current_manifest_sha256: Option<String>,
        requested_manifest_sha256: String,
    },
    ContentIdentityUnavailable {
        requested_manifest_sha256: String,
        reason: String,
    },
}

impl std::fmt::Display for InstallError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Message(message) => formatter.write_str(message),
            Self::DifferentProductContent {
                current_manifest_sha256,
                requested_manifest_sha256,
            } => write!(
                formatter,
                "different-product-content: the completed install transaction contains different \
                 product content (current manifest sha256 {}, requested {}); the requested kit \
                 was not applied",
                current_manifest_sha256.as_deref().unwrap_or("unknown"),
                requested_manifest_sha256,
            ),
            Self::ContentIdentityUnavailable {
                requested_manifest_sha256,
                reason,
            } => write!(
                formatter,
                "installed content identity is unavailable: {reason}; the requested kit \
                 (manifest sha256 {requested_manifest_sha256}) cannot be confirmed as applied",
            ),
        }
    }
}

impl From<String> for InstallError {
    fn from(message: String) -> Self {
        Self::Message(message)
    }
}

pub use crate::operation_lifecycle::InstalledApk;
use crate::operation_lifecycle::{
    boot_id, lower_hash, operation_report, operation_status, valid_device_error,
    valid_installed_apk,
};

pub fn install_action(bytes: &[u8]) -> Result<InstallAction, String> {
    if bytes == b"{\"schemaVersion\":1,\"state\":\"absent\"}\n" {
        return Ok(InstallAction::New);
    }
    let report = operation_report(bytes)?;
    if report.operation != "install" {
        return Err(format!(
            "device is busy with an active {} operation",
            report.operation
        ));
    }
    Ok(match report.outcome.as_str() {
        "running" if report.error.is_none() && report.installed_apk.is_none() => {
            InstallAction::Observe(report.transaction_id)
        }
        "reboot-required"
            if report.reboot_count > 0
                && report.error.is_none()
                && report.installed_apk.is_none() =>
        {
            InstallAction::Reconnect(report.transaction_id)
        }
        "failed"
            if report.error.as_ref().is_some_and(valid_device_error)
                && report.installed_apk.is_none() =>
        {
            InstallAction::RetrySame(report.transaction_id)
        }
        "complete" if report.error.is_none() => InstallAction::Complete(
            report.transaction_id,
            report
                .installed_apk
                .filter(valid_installed_apk)
                .ok_or_else(|| "operation.json installed APK is invalid".to_string())?,
        ),
        _ => return Err("operation.json outcome is invalid".to_string()),
    })
}

pub fn active_operation(bytes: &[u8]) -> Result<Option<ActiveOperation>, String> {
    if bytes == b"{\"schemaVersion\":1,\"state\":\"absent\"}\n" {
        return Ok(None);
    }
    let report = operation_report(bytes)?;
    Ok(Some(ActiveOperation {
        operation: report.operation.clone(),
        transaction_id: report.transaction_id,
        boot_id: report.boot_id,
        reboot_count: report.reboot_count,
        status_sequence: report.status_sequence,
        phase: report.phase,
        outcome: report.outcome.clone(),
        error_code: report.error.as_ref().map(|error| error.code.clone()),
        error_message: report.error.map(|error| error.message),
        retry_available: report.outcome == "failed" && report.operation != "update",
    }))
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

fn uninstall_receipt(
    bytes: &[u8],
    transaction_id: String,
    previous_boot_id: &str,
) -> Result<UninstallReceipt, String> {
    if bytes.is_empty() || bytes.len() > 4096 || bytes.last() != Some(&b'\n') {
        return Err("uninstall absence observation byte envelope is invalid".to_string());
    }
    let observation: UninstallAbsence = serde_json::from_slice(bytes)
        .map_err(|_| "uninstall absence observation is not strict schema-1 JSON".to_string())?;
    let mut canonical = serde_json::to_vec(&observation)
        .map_err(|_| "uninstall absence observation cannot be canonicalized".to_string())?;
    canonical.push(b'\n');
    let names = observation
        .checks
        .iter()
        .map(|check| check.name.as_str())
        .collect::<Vec<_>>();
    if canonical != bytes
        || observation.schema_version != 1
        || !boot_id(&observation.boot_id)
        || observation.boot_id == previous_boot_id
        || names != ABSENCE_CHECKS
    {
        return Err("uninstall external absence receipt is invalid".to_string());
    }
    require_absent_surfaces(&observation)?;
    Ok(UninstallReceipt {
        transaction_id,
        boot_id: observation.boot_id,
        checks: ABSENCE_CHECKS.into_iter().map(str::to_string).collect(),
    })
}

/// Read-only acceptance of a UI-owned removal after an observed new boot.
#[cfg(feature = "desktop")]
pub(crate) fn uninstall_absence_after_boot(
    bytes: &[u8],
    previous_boot_id: &str,
) -> Result<UninstallAlreadyAbsent, String> {
    let receipt = already_absent_receipt(bytes)?;
    if !boot_id(previous_boot_id) || receipt.boot_id == previous_boot_id {
        return Err("Settings uninstall did not establish a new boot".into());
    }
    Ok(receipt)
}

/// Validates a fixed absence absence observation for the idempotent
/// already-absent path. Unlike `uninstall_receipt`, no prior boot id is
/// compared because there was no device-owned uninstall or reboot in this
/// process. The observation must still carry a valid current boot id and all
/// checks must report absence.
fn parse_absence_observation(bytes: &[u8]) -> Result<UninstallAbsence, String> {
    if bytes.is_empty() || bytes.len() > 4096 || bytes.last() != Some(&b'\n') {
        return Err("uninstall absence observation byte envelope is invalid".to_string());
    }
    let observation: UninstallAbsence = serde_json::from_slice(bytes)
        .map_err(|_| "uninstall absence observation is not strict schema-1 JSON".to_string())?;
    let mut canonical = serde_json::to_vec(&observation)
        .map_err(|_| "uninstall absence observation cannot be canonicalized".to_string())?;
    canonical.push(b'\n');
    let names = observation
        .checks
        .iter()
        .map(|check| check.name.as_str())
        .collect::<Vec<_>>();
    if canonical != bytes
        || observation.schema_version != 1
        || !boot_id(&observation.boot_id)
        || names != ABSENCE_CHECKS
    {
        return Err("uninstall already-absent observation is invalid".to_string());
    }
    Ok(observation)
}

fn already_absent_receipt(bytes: &[u8]) -> Result<UninstallAlreadyAbsent, String> {
    let observation = parse_absence_observation(bytes)?;
    require_absent_surfaces(&observation)?;
    Ok(UninstallAlreadyAbsent::new(observation.boot_id))
}

pub(crate) fn android_cleanup_boot(bytes: &[u8], prior_boot: &str) -> Result<String, String> {
    let observation = parse_absence_observation(bytes)?;
    if observation.boot_id == prior_boot {
        return Err("Android cleanup was observed before its required reboot".into());
    }
    if observation.checks[0].absent || observation.checks[1..].iter().any(|check| !check.absent) {
        return Err("Android cleanup has active or unverified product surfaces".into());
    }
    Ok(observation.boot_id)
}

fn require_absent_surfaces(observation: &UninstallAbsence) -> Result<(), String> {
    let missing = observation
        .checks
        .iter()
        .filter(|check| !check.absent)
        .map(|check| check.name.as_str())
        .collect::<Vec<_>>();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "uninstall absence predicate failed: {}",
            missing.join(",")
        ))
    }
}

/// Strictly identify the sole unproved policy surface. This authorizes only
/// capture + an ordinary reboot, never absence acceptance or policy mutation.
pub(crate) fn already_absent_only_policy_unproven(bytes: &[u8]) -> Result<bool, String> {
    if bytes.is_empty() || bytes.len() > 4096 || bytes.last() != Some(&b'\n') {
        return Err("uninstall absence observation byte envelope is invalid".into());
    }
    let v: UninstallAbsence = serde_json::from_slice(bytes)
        .map_err(|_| "uninstall absence observation is not strict schema-1 JSON")?;
    let mut canonical = serde_json::to_vec(&v).map_err(|_| "cannot canonicalize absence")?;
    canonical.push(b'\n');
    if canonical != bytes
        || v.schema_version != 1
        || !boot_id(&v.boot_id)
        || v.checks.iter().map(|c| c.name.as_str()).collect::<Vec<_>>() != ABSENCE_CHECKS
    {
        return Err("uninstall absence identity differs".into());
    }
    Ok(v.checks.iter().all(|c| c.absent == (c.name != "policy")))
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum OperationAction {
    New,
    Observe(String),
    Reconnect(String),
    RetrySame(String),
    Complete(String, String),
}

fn operation_action(bytes: &[u8], requested: &str) -> Result<OperationAction, String> {
    if bytes == b"{\"schemaVersion\":1,\"state\":\"absent\"}\n" {
        return Ok(OperationAction::New);
    }
    let report = operation_report(bytes)?;
    if report.operation != requested {
        if report.outcome == "complete" {
            return Ok(OperationAction::New);
        }
        return Err(format!(
            "device is busy with an active {} operation",
            report.operation
        ));
    }
    Ok(match report.outcome.as_str() {
        "running" => OperationAction::Observe(report.transaction_id),
        // The lifecycle validates the count for each phase. Update counts
        // completed reboots, so its first request starts at zero.
        "reboot-required" => OperationAction::Reconnect(report.transaction_id),
        "failed" => OperationAction::RetrySame(report.transaction_id),
        "complete" => OperationAction::Complete(report.transaction_id, report.boot_id),
        _ => return Err("operation.json outcome is invalid".to_string()),
    })
}

#[derive(Default)]
struct OperationObserver {
    operation: String,
    observer: crate::operation_lifecycle::Observer,
}

impl OperationObserver {
    fn new(operation: &str) -> Self {
        Self {
            operation: operation.to_string(),
            observer: crate::operation_lifecycle::Observer::default(),
        }
    }

    fn observe(&mut self, bytes: &[u8]) -> Result<OperationAction, String> {
        let action = operation_action(bytes, &self.operation)?;
        if matches!(action, OperationAction::New) {
            if !self.observer.is_empty() {
                return Err("device operation disappeared during observation".to_string());
            }
            return Ok(action);
        }
        let report = operation_report(bytes)?;
        self.observer.observe(operation_status(&report), bytes)?;
        Ok(action)
    }

    fn transaction_id(&self) -> Option<&str> {
        self.observer.transaction_id()
    }

    fn adopt_failed(&mut self, bytes: &[u8]) -> Result<OperationAction, String> {
        let action = self.observe(bytes)?;
        if !matches!(action, OperationAction::RetrySame(_)) {
            return Err("retry adoption requires a failed operation".to_string());
        }
        self.observer.permit_failed_retry()?;
        Ok(action)
    }
}

fn install_status_sequence(phase: &str, outcome: &str) -> Option<u64> {
    operation_status_sequence("install", phase, outcome)
}

fn operation_status_sequence(operation: &str, phase: &str, outcome: &str) -> Option<u64> {
    crate::operation_lifecycle::status_sequence(operation, phase, outcome)
}

fn canonical_boot_id_bytes(bytes: &[u8]) -> Result<&str, String> {
    let value = std::str::from_utf8(bytes)
        .ok()
        .and_then(|value| value.strip_suffix('\n'))
        .ok_or_else(|| "device boot ID is not canonical".to_string())?;
    if value.len() + 1 != bytes.len() || !boot_id(value) {
        return Err("device boot ID is not canonical".to_string());
    }
    Ok(value)
}

pub fn installed_state(
    bytes: &[u8],
    installer_version: &str,
    expected_manifest_sha256: Option<&str>,
) -> Result<InstalledState, String> {
    if bytes.is_empty() || bytes.len() > 64 * 1024 || bytes.last() != Some(&b'\n') {
        return Err("installed inspection byte envelope is invalid".to_string());
    }
    let probe: InstalledProbe = serde_json::from_slice(bytes)
        .map_err(|_| "installed inspection is not strict schema-1 JSON".to_string())?;
    if probe.schema_version != 1 {
        return Err("installed inspection schema is unsupported".to_string());
    }
    let mut canonical = serde_json::to_vec(&probe)
        .map_err(|_| "installed inspection cannot be canonicalized".to_string())?;
    canonical.push(b'\n');
    if canonical != bytes {
        return Err("installed inspection is not canonical".to_string());
    }
    let installer = semver::Version::parse(installer_version)
        .map_err(|_| "installer release identity is invalid".to_string())?;
    if installer.to_string() != installer_version {
        return Err("installer release identity is not canonical".to_string());
    }
    if !probe.installed {
        if probe
            != (InstalledProbe {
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
            })
        {
            return Err("absent installation inspection contains extra state".to_string());
        }
        return Ok(InstalledState::Absent {
            installer_version: installer_version.to_string(),
        });
    }
    let health = probe
        .health
        .ok_or_else(|| "installed inspection lacks health".to_string())?;
    let installed = probe
        .installed_version
        .as_deref()
        .map(semver::Version::parse)
        .transpose()
        .map_err(|_| "installed inspection release identity is invalid".to_string())?;
    if installed
        .as_ref()
        .zip(probe.installed_version.as_deref())
        .is_some_and(|(version, raw)| version.to_string() != raw)
        || (installed.is_none() && health != Health::Unknown)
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
        || probe
            .manifest_sha256
            .as_deref()
            .is_some_and(|value| !lower_hash(value))
        || probe
            .diagnostic
            .as_deref()
            .is_some_and(|value| !valid_text(value, 512))
        || probe.last_operation.as_ref().is_some_and(|operation| {
            !matches!(operation.outcome.as_str(), "complete" | "failed")
                || !operation_phase(&operation.operation, &operation.phase)
        })
    {
        return Err("installed inspection fields are invalid".to_string());
    }
    if health == Health::Unknown {
        return Ok(InstalledState::Unknown {
            installer_version: installer_version.to_string(),
            diagnostic: probe
                .diagnostic
                .unwrap_or_else(|| "installed health could not be observed".to_string()),
            logs_available: probe.logs_available.unwrap_or(false),
        });
    }
    let installed_version = probe
        .installed_version
        .ok_or_else(|| "installed inspection lacks release identity".to_string())?;
    let installed =
        installed.ok_or_else(|| "installed inspection lacks release identity".to_string())?;
    let version_relation = match installer.cmp(&installed) {
        std::cmp::Ordering::Less => VersionRelation::Older,
        std::cmp::Ordering::Equal => VersionRelation::Equal,
        std::cmp::Ordering::Greater => VersionRelation::Newer,
    };
    let content_relation =
        content_relation(probe.manifest_sha256.as_deref(), expected_manifest_sha256);
    let recovery = probe.recovery_status.unwrap();
    let recoverable = matches!(
        recovery,
        RecoveryStatus::Managed | RecoveryStatus::Recoverable
    );
    // A hold is not a fault: startup control, Restore, Uninstall and the
    // in-place update of the same product stay available as they are for a
    // healthy installation. Only the update to other content waits for a resume.
    let actions = ManagementActions {
        startup_mode: probe.startup_control_available.unwrap_or(false)
            && matches!(health, Health::Healthy | Health::Degraded | Health::Paused),
        restore: recoverable
            && matches!(health, Health::Healthy | Health::Degraded | Health::Paused),
        logs: health != Health::Unrecoverable && probe.logs_available.unwrap_or(false),
        uninstall: recoverable
            && matches!(health, Health::Healthy | Health::Degraded | Health::Paused),
        upgrade: health == Health::Healthy
            && recoverable
            && matches!(
                version_relation,
                VersionRelation::Equal | VersionRelation::Newer
            )
            && content_relation == ContentRelation::Different
            && probe.upgrade_compatible.unwrap_or(false),
        injection_admission: probe.startup_control_available.unwrap_or(false)
            && recoverable
            && probe.daemon_status == Some(DaemonStatus::Running)
            && matches!(health, Health::Healthy | Health::Paused),
    };
    Ok(InstalledState::Management {
        installer_version: installer_version.to_string(),
        installed_version,
        version_relation,
        content_relation,
        health,
        startup_mode: probe.startup_mode.unwrap(),
        daemon_status: probe.daemon_status.unwrap(),
        active_generation: probe.active_generation,
        last_operation: probe.last_operation,
        actions,
        diagnostic: probe.diagnostic,
    })
}

/// Admit a known installed product before staging an offline update.
pub fn validate_update_admission(bytes: &[u8], installer_version: &str) -> Result<(), String> {
    match installed_state(bytes, installer_version, None)? {
        InstalledState::Absent { .. } => return Err("Voboost is absent. Use Install.".into()),
        InstalledState::Unknown { .. } => {
            return Err(
                "The installed Voboost could not be verified. Check device status before updating."
                    .into(),
            );
        }
        InstalledState::Management {
            version_relation: VersionRelation::Older,
            ..
        } => {
            return Err(
                "This package is older than the installed Voboost. Use a current installer.".into(),
            )
        }
        // A held product stays sound: a forced reinstall or an update of it is
        // admitted, and the hold then survives until an explicit resume.
        InstalledState::Management {
            health: Health::Healthy | Health::Degraded | Health::Paused,
            ..
        } => (),
        InstalledState::Management { .. } => {
            return Err("The installed Voboost cannot be updated in place. Restore or remove it before installing.".into());
        }
    }
    let probe: InstalledProbe =
        serde_json::from_slice(bytes).map_err(|_| "invalid installed inspection")?;
    if probe.upgrade_compatible != Some(true)
        || !matches!(
            probe.recovery_status,
            Some(RecoveryStatus::Managed | RecoveryStatus::Recoverable)
        )
    {
        return Err("The installed Voboost does not support this update workflow. Use a clean installation.".into());
    }
    if probe.manifest_sha256.is_none() {
        return Err("The installed package identity could not be verified. Check device status before updating.".into());
    }
    Ok(())
}

pub fn validate_reinstall_admission(bytes: &[u8], installer_version: &str) -> Result<(), String> {
    validate_update_admission(bytes, installer_version)
        .map_err(|_| "installed product does not authorize compatible reinstall".into())
}

const UPDATE_SIGNATURE_BYTES: usize = 64;
pub(crate) const UPDATE_MANIFEST_LIMIT: usize =
    voboost_contract_core::release::MAX_MANIFEST_BYTES + UPDATE_SIGNATURE_BYTES;

pub(crate) fn update_manifest_script() -> String {
    let limit = voboost_contract_core::release::MAX_MANIFEST_BYTES;
    let read_limit = limit + 1;
    format!(
        r#"root=/data/voboost
test -d "$root" && test ! -L "$root" || exit 73
manifest="$root/voboost.json"
signature="$manifest.sig"
for file in "$signature" "$manifest"; do
    test -f "$file" && test ! -L "$file" &&
        test "$(stat -c '%u:%g:%a:%h' -- "$file")" = '0:0:600:1' || exit 73
done
test "$(stat -c '%s' -- "$signature")" = {UPDATE_SIGNATURE_BYTES} &&
    test "$(stat -c '%s' -- "$manifest")" -le {limit} || exit 73
head -c {UPDATE_SIGNATURE_BYTES} "$signature" && exec head -c {read_limit} "$manifest""#
    )
}

pub(crate) fn verify_offline_update_plan(
    installed: &[u8],
    expected_active: &str,
    candidate: &[u8],
    key: &[u8; 32],
    reapply: bool,
) -> Result<(), String> {
    use voboost_contract_core::{product_update, release};

    let (signature, manifest) = installed
        .split_at_checked(UPDATE_SIGNATURE_BYTES)
        .ok_or("installed update manifest is truncated")?;
    let active = release::verify_manifest_signature(manifest, signature, key)?;
    if active.digest()? != expected_active {
        return Err(
            "The installed product changed during inspection. Run the update again.".into(),
        );
    }
    // The candidate is the exact manifest already authenticated by VerifiedProduct.
    let candidate = release::Manifest::parse(candidate)?;
    product_update::verify_transition(&active.release_identity, &candidate.release_identity, true)?;
    let changes = product_update::offline_changes(
        &active.artifacts,
        &candidate.artifacts,
        reapply,
        |artifact| (&artifact.file, artifact.size, &artifact.sha256),
    )?;
    let files: Vec<_> = changes
        .iter()
        .map(|artifact| artifact.file.as_str())
        .collect();
    product_update::verify_offline_plan(&files)
}

/// Return the verified installed content identity reported by the device.
/// A missing identity cannot be used to stage an update.
pub fn installed_content_identity(bytes: &[u8]) -> Result<Option<String>, String> {
    if bytes.is_empty() || bytes.len() > 64 * 1024 || bytes.last() != Some(&b'\n') {
        return Err("installed inspection byte envelope is invalid".to_string());
    }
    let probe: InstalledProbe = serde_json::from_slice(bytes)
        .map_err(|_| "installed inspection is not strict schema-1 JSON".to_string())?;
    if probe.schema_version != 1 {
        return Err("installed inspection schema is unsupported".to_string());
    }
    let mut canonical = serde_json::to_vec(&probe)
        .map_err(|_| "installed inspection cannot be canonicalized".to_string())?;
    canonical.push(b'\n');
    if canonical != bytes {
        return Err("installed inspection is not canonical".to_string());
    }
    if !probe.installed {
        return Err("installed inspection reports an absent product".to_string());
    }
    match probe.manifest_sha256 {
        Some(value) if lower_hash(&value) => Ok(Some(value)),
        Some(_) => Err("installed content identity is invalid".to_string()),
        None => Ok(None),
    }
}

fn valid_text(value: &str, maximum: usize) -> bool {
    !value.is_empty() && value.chars().count() <= maximum && !value.chars().any(char::is_control)
}

fn operation_phase(operation: &str, phase: &str) -> bool {
    operation_phase_number(operation, phase).is_some()
}

fn operation_phase_number(operation: &str, phase: &str) -> Option<u64> {
    crate::operation_lifecycle::phase_number(operation, phase)
}

#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub enum InstallAdmissionFailure {
    Uncertain(String),
    NotExecutable(String),
}

pub trait DeviceTransport {
    fn execute(
        &mut self,
        serial: &DeviceSerial,
        operation: TransportOperation,
        input: Option<&mut (dyn Read + Send)>,
    ) -> Result<Vec<u8>, String>;

    fn execute_bounded(
        &mut self,
        serial: &DeviceSerial,
        operation: TransportOperation,
        input: Option<&mut (dyn Read + Send)>,
        _remaining: Duration,
    ) -> Result<Vec<u8>, String> {
        self.execute(serial, operation, input)
    }

    fn admit_install(
        &mut self,
        serial: &DeviceSerial,
        _transaction: &str,
        _progress: &mut crate::progress::Progress,
    ) -> Result<Vec<u8>, InstallAdmissionFailure> {
        self.execute(serial, TransportOperation::StartInstall, None)
            .map_err(InstallAdmissionFailure::Uncertain)
    }

    fn pause(&mut self) {
        std::thread::sleep(Duration::from_secs(1));
    }

    fn pause_for(&mut self, duration: Duration) {
        std::thread::sleep(duration);
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdbDevice {
    pub serial: DeviceSerial,
    pub state: String,
}

pub(crate) fn select_device_attempt(
    requested: Option<&DeviceSerial>,
    devices: &[(&str, &str)],
    final_attempt: bool,
) -> Result<Option<DeviceSerial>, String> {
    if let Some(selected) = requested {
        if devices
            .iter()
            .any(|(serial, state)| *serial == selected.as_str() && *state == "device")
        {
            return Ok(Some(selected.clone()));
        }
        return if final_attempt {
            Err("selected device is not connected and authorized".to_string())
        } else {
            Ok(None)
        };
    }

    let mut ready = devices
        .iter()
        .filter(|(_, state)| *state == "device")
        .map(|(serial, _)| *serial);
    match (ready.next(), ready.next()) {
        (Some(serial), None) => DeviceSerial::parse(serial.to_string()).map(Some),
        (None, None) if final_attempt => Err("no authorized device became available".to_string()),
        (None, None) => Ok(None),
        _ => Err("multiple devices are connected; select one device".to_string()),
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StageFile {
    pub transaction_id: String,
    pub name: String,
    pub size: u64,
    pub sha256: String,
}

pub trait InstallTransport: DeviceTransport {
    fn start_server_bounded(&mut self, _remaining: Duration) -> Result<(), String> {
        Ok(())
    }

    fn list_devices(&mut self) -> Result<Vec<AdbDevice>, String>;

    fn list_devices_bounded(&mut self, _remaining: Duration) -> Result<Vec<AdbDevice>, String> {
        self.list_devices()
    }

    fn prepare_stage(&mut self, serial: &DeviceSerial, transaction_id: &str) -> Result<(), String>;

    fn upload(
        &mut self,
        serial: &DeviceSerial,
        file: &StageFile,
        reader: &mut (dyn Read + Send),
    ) -> Result<(), String>;

    fn prepare_offline_stage(
        &mut self,
        serial: &DeviceSerial,
        transaction_id: &str,
    ) -> Result<(), String> {
        self.prepare_stage(serial, transaction_id)
    }

    fn upload_offline(
        &mut self,
        serial: &DeviceSerial,
        file: &StageFile,
        reader: &mut (dyn Read + Send),
    ) -> Result<(), String> {
        self.upload(serial, file, reader)
    }

    fn seal_stage(
        &mut self,
        serial: &DeviceSerial,
        transaction_id: &str,
        files: &[String],
        bootstrap_size: u64,
        bootstrap_sha256: &str,
    ) -> Result<(), String>;
}

pub struct DeviceCore<T: DeviceTransport> {
    transport: T,
    cache_recovery_acceptance: bool,
}

fn reconnect_context(settling: bool) -> &'static str {
    if settling {
        "device admission reconnect deadline expired"
    } else {
        "operation observation reconnect deadline expired"
    }
}

fn reconnect_failure(settling: bool, reason: &str) -> String {
    format!("{}: {reason}", reconnect_context(settling))
}

#[derive(Debug, Eq, PartialEq)]
pub struct ProductStagePlan {
    pub upload_order: Vec<String>,
    pub sealed_inventory: Vec<String>,
}

pub fn product_stage_plan(mut signed_closure: Vec<String>) -> Result<ProductStagePlan, String> {
    if signed_closure.is_empty() || signed_closure.len() >= MAX_PRODUCT_STAGE_ENTRIES {
        return Err("signed product closure exceeds staging bounds".to_string());
    }
    signed_closure.sort();
    if signed_closure.windows(2).any(|pair| pair[0] == pair[1])
        || signed_closure
            .iter()
            .any(|name| name == crate::product_core::STAGING_DESCRIPTOR_NAME)
    {
        return Err("signed product closure inventory is invalid".to_string());
    }
    let mut upload_order = Vec::with_capacity(signed_closure.len() + 1);
    upload_order.push(crate::product_core::STAGING_DESCRIPTOR_NAME.to_string());
    upload_order.extend(signed_closure);
    let mut sealed_inventory = upload_order.clone();
    sealed_inventory.sort();
    Ok(ProductStagePlan {
        upload_order,
        sealed_inventory,
    })
}

impl<T: DeviceTransport> DeviceCore<T> {
    pub fn new(transport: T) -> Self {
        Self {
            transport,
            cache_recovery_acceptance: false,
        }
    }

    pub fn arm_cache_recovery_acceptance(&mut self, serial: &DeviceSerial) -> Result<(), String> {
        if !emulator_serial(serial.as_str()) {
            return Err("cache recovery acceptance requires emulator serial".into());
        }
        self.prepare_connection_bounded(serial)?;
        self.transport
            .execute(serial, TransportOperation::EmulatorInstallAdmission, None)?;
        self.cache_recovery_acceptance = true;
        Ok(())
    }

    pub fn inspect(&mut self, serial: &DeviceSerial) -> Result<Vec<u8>, String> {
        self.transport
            .execute(serial, TransportOperation::WaitForDevice, None)?;
        self.transport
            .execute(serial, TransportOperation::Root, None)?;
        self.transport
            .execute(serial, TransportOperation::WaitForDevice, None)?;
        let operation =
            self.transport
                .execute(serial, TransportOperation::InspectOperation, None)?;
        if operation == b"{\"schemaVersion\":1,\"state\":\"absent\"}\n" {
            self.transport
                .execute(serial, TransportOperation::InspectInstalled, None)
        } else {
            Ok(operation)
        }
    }

    fn prepare_write_access(&mut self, serial: &DeviceSerial) -> Result<(), String> {
        self.prepare_connection_bounded(serial)?;
        self.transport
            .execute(serial, TransportOperation::EnforceSelinux, None)?;
        self.transport
            .execute(serial, TransportOperation::Remount, None)?;
        self.transport
            .execute(serial, TransportOperation::VerifyWriteAccess, None)
            .map_err(|reason| format!("system write readiness failed before install: {reason}"))?;
        Ok(())
    }

    fn prepare_install_write_access(&mut self, serial: &DeviceSerial) -> Result<(), String> {
        self.prepare_connection_bounded(serial)?;
        let result = (|| {
            self.transport
                .execute(serial, TransportOperation::Remount, None)?;
            self.transport
                .execute(serial, TransportOperation::RelaxSelinux, None)?;
            self.transport
                .execute(serial, TransportOperation::VerifyWriteAccess, None)
        })();
        if let Err(error) = result {
            return match self
                .transport
                .execute(serial, TransportOperation::EnforceSelinux, None)
            {
                Ok(_) => Err(error),
                Err(enforce) => Err(format!("{error}; restoring Enforcing failed: {enforce}")),
            };
        }
        Ok(())
    }

    fn prepare_connection_bounded(&mut self, serial: &DeviceSerial) -> Result<(), String> {
        let budget = WaitBudget::new();
        let mut last_reason = "selected device did not reconnect".to_string();
        for attempt in 0..DEVICE_WAIT_ATTEMPTS {
            let mut failed = false;
            for operation in [
                TransportOperation::WaitForDevice,
                TransportOperation::Root,
                TransportOperation::WaitForDevice,
            ] {
                let Some(remaining) = budget.remaining() else {
                    failed = true;
                    last_reason = "reconnect deadline expired".to_string();
                    break;
                };
                if let Err(error) = self
                    .transport
                    .execute_bounded(serial, operation, None, remaining)
                {
                    last_reason = error;
                    failed = true;
                    break;
                }
            }
            if !failed {
                return Ok(());
            }
            if attempt + 1 < DEVICE_WAIT_ATTEMPTS {
                if let Some(pause) = budget.pause() {
                    self.transport.pause_for(pause);
                } else {
                    break;
                }
            }
        }
        Err(format!(
            "selected-device reconnect deadline expired: {last_reason}"
        ))
    }

    fn observe_operation_bounded(&mut self, serial: &DeviceSerial) -> Result<Vec<u8>, String> {
        self.read_only_operation_bounded(serial, TransportOperation::InspectOperation)
    }

    fn observe_operation_with_budget(
        &mut self,
        serial: &DeviceSerial,
        budget: WaitBudget,
    ) -> Result<Vec<u8>, String> {
        self.read_only_operation_with_budget(serial, TransportOperation::InspectOperation, budget)
    }

    fn read_only_operation_bounded(
        &mut self,
        serial: &DeviceSerial,
        operation: TransportOperation,
    ) -> Result<Vec<u8>, String> {
        if !matches!(
            operation,
            TransportOperation::InspectOperation
                | TransportOperation::InspectUninstallAdmission
                | TransportOperation::ReadBootId
                | TransportOperation::ObserveUninstallAbsence
                | TransportOperation::ObserveBootPolicyUninstallAbsence(_)
        ) {
            return Err("operation is not authorized for read-only reconnect".to_string());
        }
        self.read_only_operation_with_budget(serial, operation, WaitBudget::new())
    }

    fn read_only_operation_with_budget(
        &mut self,
        serial: &DeviceSerial,
        operation: TransportOperation,
        budget: WaitBudget,
    ) -> Result<Vec<u8>, String> {
        let mut last_reason = "operation observation did not run".to_string();
        for attempt in 0..DEVICE_WAIT_ATTEMPTS {
            let connected = [
                TransportOperation::WaitForDevice,
                TransportOperation::Root,
                TransportOperation::WaitForDevice,
            ]
            .into_iter()
            .try_for_each(|operation| {
                let remaining = budget
                    .remaining()
                    .ok_or_else(|| "reconnect deadline expired".to_string())?;
                self.transport
                    .execute_bounded(serial, operation, None, remaining)
                    .map(|_| ())
            });
            match connected {
                Ok(()) => {
                    if let Some(remaining) = budget.remaining() {
                        match self.transport.execute_bounded(
                            serial,
                            operation.clone(),
                            None,
                            remaining,
                        ) {
                            Ok(bytes) => return Ok(bytes),
                            Err(error) => last_reason = error,
                        }
                    }
                }
                Err(error) => last_reason = error,
            }
            if attempt + 1 < DEVICE_WAIT_ATTEMPTS {
                if let Some(pause) = budget.pause() {
                    self.transport.pause_for(pause);
                } else {
                    break;
                }
            }
        }
        Err(format!(
            "operation observation reconnect deadline expired: {last_reason}"
        ))
    }

    pub fn request_startup_mode(
        &mut self,
        serial: &DeviceSerial,
        mode: StartupMode,
    ) -> Result<Vec<u8>, String> {
        self.transport
            .execute(serial, TransportOperation::RequestStartupMode(mode), None)
    }

    pub fn request_injection_admission(
        &mut self,
        serial: &DeviceSerial,
        paused: bool,
    ) -> Result<Vec<u8>, String> {
        self.transport.execute(
            serial,
            TransportOperation::RequestInjectionAdmission(paused),
            None,
        )
    }

    pub fn request_restore(&mut self, serial: &DeviceSerial) -> Result<Vec<u8>, String> {
        self.transport
            .execute(serial, TransportOperation::StartRestore, None)
    }

    pub fn request_uninstall(&mut self, serial: &DeviceSerial) -> Result<Vec<u8>, String> {
        self.transport
            .execute(serial, TransportOperation::RequestUninstall, None)
    }

    pub fn collect_diagnostics(
        &mut self,
        serial: &DeviceSerial,
        session: serde_json::Value,
    ) -> crate::log_core::DiagnosticCollection {
        use crate::log_core::DiagnosticRequest;
        crate::log_core::collect(Some(serial.as_str()), session, None, |request, deadline| {
            let operation = match request {
                DiagnosticRequest::Read(source) => TransportOperation::DiagnosticRead(source),
                DiagnosticRequest::Wait => TransportOperation::WaitForDevice,
                DiagnosticRequest::Root => TransportOperation::Root,
            };
            self.transport
                .execute_bounded(serial, operation, None, deadline)
        })
    }

    #[cfg(test)]
    pub fn download_logs(&mut self, serial: &DeviceSerial) -> Result<Vec<u8>, String> {
        self.prepare_log_download(serial)?;
        self.download_log_stream(serial)
    }

    #[cfg(test)]
    pub fn prepare_log_download(&mut self, serial: &DeviceSerial) -> Result<(), String> {
        // The fixed exporter requires the rooted-adbd management channel.
        // A UID-only su wrapper can retain the shell SELinux domain on OEM A9.
        self.transport
            .execute(serial, TransportOperation::WaitForDevice, None)?;
        self.transport
            .execute(serial, TransportOperation::Root, None)?;
        self.transport
            .execute(serial, TransportOperation::WaitForDevice, None)?;
        Ok(())
    }

    #[cfg(test)]
    pub fn download_log_stream(&mut self, serial: &DeviceSerial) -> Result<Vec<u8>, String> {
        self.transport
            .execute(serial, TransportOperation::DownloadLogs, None)
    }

    #[cfg(test)]
    pub fn diagnostic_bundle(
        &mut self,
        serial: &DeviceSerial,
        prepared: bool,
    ) -> Result<Vec<u8>, String> {
        self.transport.execute_bounded(
            serial,
            if prepared {
                TransportOperation::PrivilegedDiagnosticBundle
            } else {
                TransportOperation::DiagnosticBundle
            },
            None,
            Duration::from_secs(180),
        )
    }

    pub fn status(
        &mut self,
        serial: &DeviceSerial,
        installer_version: &str,
        expected_manifest_sha256: Option<&str>,
    ) -> Result<DeviceStatus, String> {
        self.transport
            .execute(serial, TransportOperation::WaitForDevice, None)?;
        self.transport
            .execute(serial, TransportOperation::Root, None)?;
        self.transport
            .execute(serial, TransportOperation::WaitForDevice, None)?;
        let operation =
            self.transport
                .execute(serial, TransportOperation::InspectOperation, None)?;
        if let Some(active) = active_operation(&operation)? {
            if active.outcome != "complete" {
                return Ok(DeviceStatus::ActiveOperation { operation: active });
            }
        }
        let installed =
            self.transport
                .execute(serial, TransportOperation::InspectInstalled, None)?;
        Ok(DeviceStatus::Installed {
            inspection: installed_state(&installed, installer_version, expected_manifest_sha256)?,
        })
    }

    pub fn wait_until_ready(
        &mut self,
        serial: &DeviceSerial,
        expected_version: Option<&str>,
        installer_version: &str,
    ) -> Result<String, String> {
        let budget = WaitBudget::new();
        let mut progress = crate::progress::Progress::default();
        let mut last_reason = "installed state was not observed".to_string();
        cli_info("Waiting for the application to start and become ready");
        cli_action(&format!(
            "Waiting for application readiness on {} (budget {} s)",
            serial.as_str(),
            DEVICE_WAIT_BUDGET.as_secs()
        ));
        for attempt in 0..DEVICE_WAIT_ATTEMPTS {
            let Some(remaining) = budget.remaining() else {
                break;
            };
            let status = self.status_bounded(serial, installer_version, None, remaining);
            if let Ok(DeviceStatus::Installed {
                inspection:
                    InstalledState::Management {
                        ref installed_version,
                        health,
                        daemon_status,
                        ref diagnostic,
                        ..
                    },
            }) = status
            {
                if installed_ready(
                    installed_version,
                    health,
                    daemon_status,
                    diagnostic.as_deref(),
                    expected_version,
                ) {
                    progress.recovered();
                    cli_info(&format!("Voboost is ready: {installed_version}"));
                    return Ok(installed_version.clone());
                }
                last_reason = readiness_reason(
                    installed_version,
                    health,
                    daemon_status,
                    diagnostic.as_deref(),
                    expected_version,
                );
            } else if let Err(error) = status {
                last_reason = error;
            } else {
                last_reason = "inspector did not report installed management".to_string();
            }
            if let Some(message) =
                progress.wait(&format!("Waiting for application readiness: {last_reason}"))
            {
                cli_action(&message);
            }
            if attempt + 1 < DEVICE_WAIT_ATTEMPTS {
                if let Some(pause) = budget.pause() {
                    if pause.is_zero() {
                        break;
                    }
                    self.transport.pause_for(pause);
                }
            }
        }
        Err(format!(
            "device operation completed, but readiness was not confirmed: {last_reason}"
        ))
    }

    fn status_bounded(
        &mut self,
        serial: &DeviceSerial,
        installer_version: &str,
        expected_manifest_sha256: Option<&str>,
        remaining: Duration,
    ) -> Result<DeviceStatus, String> {
        let deadline = Instant::now() + remaining;
        self.transport.execute_bounded(
            serial,
            TransportOperation::WaitForDevice,
            None,
            remaining,
        )?;
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .ok_or("readiness deadline expired")?;
        self.transport
            .execute_bounded(serial, TransportOperation::Root, None, remaining)?;
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .ok_or("readiness deadline expired")?;
        self.transport.execute_bounded(
            serial,
            TransportOperation::WaitForDevice,
            None,
            remaining,
        )?;
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .ok_or("readiness deadline expired")?;
        let operation = self.transport.execute_bounded(
            serial,
            TransportOperation::InspectOperation,
            None,
            remaining,
        )?;
        if let Some(active) = active_operation(&operation)? {
            if active.outcome != "complete" {
                return Ok(DeviceStatus::ActiveOperation { operation: active });
            }
        }
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .ok_or("readiness deadline expired")?;
        let installed = self.transport.execute_bounded(
            serial,
            TransportOperation::InspectInstalled,
            None,
            remaining,
        )?;
        Ok(DeviceStatus::Installed {
            inspection: installed_state(&installed, installer_version, expected_manifest_sha256)?,
        })
    }

    fn report_progress(
        &mut self,
        serial: &DeviceSerial,
        bytes: &[u8],
        progress: &mut crate::progress::Progress,
    ) {
        if let Ok(report) = operation_report(bytes) {
            if report.operation == "install" {
                if let Ok(history) = self.transport.execute_bounded(
                    serial,
                    TransportOperation::ReadInstallProgress,
                    None,
                    Duration::from_secs(20),
                ) {
                    match progress.history(&history, &report.transaction_id) {
                        Ok(messages) => {
                            for message in messages {
                                cli_info(&message);
                            }
                        }
                        Err(reason) => cli_action(&reason),
                    }
                }
            }
            if let Some(message) = progress.stage(
                &report.transaction_id,
                &report.operation,
                &report.phase,
                &report.outcome,
                report.reboot_count,
                &report.boot_id,
                report.error.as_ref().map(|error| error.message.as_str()),
            ) {
                cli_info(&message);
            }
        }
    }

    pub fn set_mode(
        &mut self,
        serial: &DeviceSerial,
        mode: StartupMode,
        installer_version: &str,
    ) -> Result<String, String> {
        let DeviceStatus::Installed {
            inspection: InstalledState::Management { actions, .. },
        } = self.status(serial, installer_version, None)?
        else {
            return Err("startup mode is unavailable outside installed management".to_string());
        };
        if !actions.startup_mode {
            return Err("installed health does not authorize startup-mode changes".to_string());
        }
        let bytes =
            self.transport
                .execute(serial, TransportOperation::RequestStartupMode(mode), None)?;
        let receipt: StartupModeReceipt = serde_json::from_slice(&bytes)
            .map_err(|_| "startup-mode receipt is not strict schema-1 JSON".to_string())?;
        let mut canonical = serde_json::to_vec(&receipt)
            .map_err(|_| "startup-mode receipt cannot be canonicalized".to_string())?;
        canonical.push(b'\n');
        if canonical != bytes
            || receipt.schema_version != 1
            || receipt.operation != "startup-mode"
            || receipt.requested != mode
            || receipt.confirmed != mode
            || semver::Version::parse(&receipt.installed_version)
                .ok()
                .is_none_or(|version| version.to_string() != receipt.installed_version)
        {
            return Err("startup-mode receipt fields are invalid".to_string());
        }
        Ok(receipt.installed_version)
    }

    /// Pause or resume the admission of new injection workers. The device
    /// confirms the resulting admission and the installed release.
    pub fn set_injection_admission(
        &mut self,
        serial: &DeviceSerial,
        paused: bool,
        installer_version: &str,
    ) -> Result<String, String> {
        let DeviceStatus::Installed {
            inspection: InstalledState::Management { actions, .. },
        } = self.status(serial, installer_version, None)?
        else {
            return Err(
                "injection admission is unavailable outside installed management".to_string(),
            );
        };
        if !actions.injection_admission {
            return Err(
                "installed health does not authorize injection-admission changes".to_string(),
            );
        }
        let bytes = self.transport.execute(
            serial,
            TransportOperation::RequestInjectionAdmission(paused),
            None,
        )?;
        let receipt: InjectionAdmissionReceipt = serde_json::from_slice(&bytes)
            .map_err(|_| "injection-admission receipt is not strict schema-1 JSON".to_string())?;
        let mut canonical = serde_json::to_vec(&receipt)
            .map_err(|_| "injection-admission receipt cannot be canonicalized".to_string())?;
        canonical.push(b'\n');
        if canonical != bytes
            || receipt.schema_version != 1
            || receipt.operation != "injection-admission"
            || receipt.requested != InjectionAdmission::from(paused)
            || receipt.confirmed != InjectionAdmission::from(paused)
            || semver::Version::parse(&receipt.installed_version)
                .ok()
                .is_none_or(|version| version.to_string() != receipt.installed_version)
        {
            return Err("injection-admission receipt fields are invalid".to_string());
        }
        Ok(receipt.installed_version)
    }

    pub fn restore(&mut self, serial: &DeviceSerial) -> Result<String, String> {
        let bytes = self.observe_operation_bounded(serial)?;
        let mut action = operation_action(&bytes, "restore")?;
        if let OperationAction::Complete(transaction_id, report_boot_id) = &action {
            if self.read_boot_id(serial)? == *report_boot_id {
                return Ok(transaction_id.clone());
            }
            action = OperationAction::New;
        }
        let mut progress = crate::progress::Progress::default();
        let mut observer = OperationObserver::new("restore");
        if matches!(action, OperationAction::RetrySame(_)) {
            observer.adopt_failed(&bytes)?;
        } else if !matches!(action, OperationAction::New) {
            observer.observe(&bytes)?;
        }
        let mut start_required =
            matches!(action, OperationAction::New | OperationAction::RetrySame(_));
        let mut pending_retry_report =
            matches!(action, OperationAction::RetrySame(_)).then(|| bytes.clone());
        let mut last_accepted_report =
            (!matches!(action, OperationAction::New)).then(|| bytes.clone());
        let mut last_reason = "restore admission did not publish operation.json".to_string();
        let mut admission_reason = None;
        let mut settle_budget = WaitBudget::operation();
        let mut settling = false;
        loop {
            if start_required {
                self.prepare_write_access(serial)?;
                let admission =
                    self.transport
                        .execute(serial, TransportOperation::StartRestore, None);
                admission_reason = Some(match admission {
                    Ok(_) => {
                        "restore admission returned before publishing operation.json".to_string()
                    }
                    Err(error) => error,
                });
                last_reason = admission_reason.clone().expect("admission reason");
                start_required = false;
                settle_budget = WaitBudget::operation();
                settling = true;
            }
            let bytes = match self.observe_operation_with_budget(serial, settle_budget) {
                Ok(bytes) => bytes,
                Err(error) => {
                    last_reason = error;
                    if let Some(message) = progress.wait("Waiting for the head unit to reconnect; the operation will continue automatically") { cli_info(&message); }
                    if let Some(pause) = settle_budget.pause() {
                        self.transport.pause_for(pause);
                        continue;
                    }
                    return Err(reconnect_failure(settling, &last_reason));
                }
            };
            if matches!(operation_action(&bytes, "restore")?, OperationAction::New) {
                if !settling || admission_reason.is_none() {
                    last_reason = "typed operation absence was observed".to_string();
                }
                if let Some(pause) = settle_budget.pause() {
                    if let Some(message) = progress
                        .wait("Waiting for the device to publish its next operation stage; keeping the connection open")
                    {
                        cli_info(&message);
                    }
                    self.transport.pause_for(pause);
                    continue;
                }
                return Err(reconnect_failure(settling, &last_reason));
            }
            let duplicate = last_accepted_report.as_deref() == Some(bytes.as_slice());
            let observed = observer.observe(&bytes)?;
            self.report_progress(serial, &bytes, &mut progress);
            match observed {
                OperationAction::Complete(transaction_id, _) => return Ok(transaction_id),
                OperationAction::RetrySame(_) => {
                    if pending_retry_report.as_deref() == Some(bytes.as_slice()) {
                        self.transport.pause();
                        continue;
                    }
                    let report = operation_report(&bytes)?;
                    return Err(report
                        .error
                        .map(|error| error.message)
                        .unwrap_or_else(|| "restore operation failed".to_string()));
                }
                OperationAction::Observe(_) | OperationAction::Reconnect(_) => {
                    pending_retry_report = None;
                    if !duplicate {
                        last_accepted_report = Some(bytes.clone());
                        settling = false;
                        admission_reason = None;
                        settle_budget = WaitBudget::operation();
                    }
                    if let Some(message) =
                        progress.wait("Waiting for the next device operation stage")
                    {
                        cli_info(&message);
                    }
                    if let Some(pause) = settle_budget.pause() {
                        self.transport.pause_for(pause);
                    } else {
                        return Err(reconnect_failure(settling, &last_reason));
                    }
                }
                OperationAction::New => unreachable!("handled before observation"),
            }
        }
    }

    pub fn uninstall_verified(
        &mut self,
        serial: &DeviceSerial,
        installer_version: &str,
    ) -> Result<UninstallOutcome, String> {
        let profile = self.transport.execute_bounded(
            serial,
            TransportOperation::InspectQnxApplicability,
            None,
            Duration::from_secs(20),
        )?;
        let profile = std::str::from_utf8(&profile).map_err(|_| "QNX OEM profile is not UTF-8")?;
        if qnx_absence_profile::inspect(serial.as_str().into(), profile)?.cluster_applicability()? {
            return Err("QNX absence unknown: signed QNX removal requires the supported desktop native transport".into());
        }
        self.uninstall(serial, installer_version)
    }

    pub fn uninstall(
        &mut self,
        serial: &DeviceSerial,
        installer_version: &str,
    ) -> Result<UninstallOutcome, String> {
        self.prepare_connection_bounded(serial)?;
        if let Some(outcome) =
            self.retry_absent_policy_with_stock_boot(serial, installer_version)?
        {
            return Ok(outcome);
        }
        match self.uninstall_normal(serial, installer_version) {
            Ok(outcome) => Ok(outcome),
            Err(reason) if reason.starts_with(ADMISSION_OBSERVATION_REJECTED) => Err(reason),
            Err(reason) => {
                cli_action(&format!("Normal removal diagnostic: {reason}"));
                if let Ok(bytes) = self.transport.execute(
                    serial,
                    TransportOperation::UninstallFailureDiagnostics,
                    None,
                ) {
                    let diagnostic = String::from_utf8_lossy(&bytes);
                    if !diagnostic.trim().is_empty() {
                        cli_info(&format!(
                            "Uninstall SELinux diagnostic: {}",
                            diagnostic.chars().take(8192).collect::<String>()
                        ));
                    }
                }
                cli_info("Normal removal did not finish. Starting emergency cleanup to restore the original policy and remove remaining Voboost files.");
                self.uninstall_emergency(serial).map_err(|error| {
                    format!("Normal removal: {reason}; emergency cleanup: {error}")
                })
            }
        }
    }

    /// A fresh stock boot can prove loaded policy when a pristine device's
    /// stock SELinux domain cannot read the current kernel policy.
    fn retry_absent_policy_with_stock_boot(
        &mut self,
        serial: &DeviceSerial,
        installer_version: &str,
    ) -> Result<Option<UninstallOutcome>, String> {
        // Select this additional read-only repair only from proven absence.
        // Other outcomes retain the original partial-product recovery path.
        let installed =
            match self
                .transport
                .execute(serial, TransportOperation::InspectInstalled, None)
            {
                Ok(value) => value,
                Err(_) => return Ok(None),
            };
        if !matches!(
            installed_state(&installed, installer_version, None),
            Ok(InstalledState::Absent { .. })
        ) {
            return Ok(None);
        }
        let bytes =
            self.read_only_operation_bounded(serial, TransportOperation::ObserveUninstallAbsence)?;
        if let Ok(receipt) = already_absent_receipt(&bytes) {
            return Ok(Some(UninstallOutcome::AlreadyAbsent(receipt)));
        }
        if !already_absent_only_policy_unproven(&bytes)? {
            return Ok(None);
        }
        // The same short policy-read window is used by the desktop workflow.
        // It restores Enforcing before returning and precedes any stock reboot.
        let direct =
            self.transport
                .execute(serial, TransportOperation::ObserveCleanInstallAbsence, None)?;
        if let Some(receipt) = clean_install_absence(&direct)? {
            cli_info("Stock system verified without restarting Android");
            return Ok(Some(UninstallOutcome::AlreadyAbsent(receipt)));
        }
        cli_info("Only policy remains unproved; capturing stock policy inputs");
        let metadata = self.transport.execute(
            serial,
            TransportOperation::ReadCurrentBootPolicyInputs,
            None,
        )?;
        let mut policy = crate::policy_recovery::BootPolicy::capture_current(&metadata)?;
        let cil = self
            .transport
            .execute(serial, TransportOperation::ReadBootPolicyInputs, None)?;
        policy.capture_cil(&cil)?;
        let prior = self.read_boot_id(serial)?;
        // No remount, permissive window, cleanup or stock-domain grants.
        cli_info("Stock policy inputs verified; restarting to prove the original policy");
        self.transport
            .execute(serial, TransportOperation::Reboot, None)?;
        self.wait_for_new_boot_bounded(serial, &prior)?;
        let bytes = self.read_only_operation_bounded(
            serial,
            TransportOperation::ObserveBootPolicyUninstallAbsence(policy),
        )?;
        let receipt = already_absent_receipt(&bytes)?;
        if receipt.boot_id == prior {
            return Err("already-absent policy proof did not cross a boot boundary".into());
        }
        cli_info("Fresh stock boot verified; all absence checks passed");
        Ok(Some(UninstallOutcome::AlreadyAbsent(receipt)))
    }

    fn uninstall_emergency(&mut self, serial: &DeviceSerial) -> Result<UninstallOutcome, String> {
        self.prepare_connection_bounded(serial)?;
        let mut prior = self.read_boot_id(serial)?;
        cli_info("Preparing writable system partitions for emergency removal");
        let remount = self
            .transport
            .execute(serial, TransportOperation::Remount, None);
        let cleaned = (|| {
            self.transport
                .execute(serial, TransportOperation::RelaxSelinux, None)?;
            if remount.is_err() {
                self.transport
                    .execute(serial, TransportOperation::Remount, None)?;
            }
            let admission = self.transport.execute(
                serial,
                TransportOperation::PrepareIconCacheRecovery,
                None,
            )?;
            if icon_cache_recovery_needs_reboot(&admission)? {
                let _ = self
                    .transport
                    .execute(serial, TransportOperation::Reboot, None);
                self.wait_for_new_boot_bounded(serial, &prior)?;
                self.prepare_connection_bounded(serial)?;
                #[cfg(any(test, feature = "emulator-driver"))]
                if self.cache_recovery_acceptance {
                    if !emulator_serial(serial.as_str()) {
                        return Err("cache recovery acceptance requires emulator serial".into());
                    }
                    self.transport.execute(
                        serial,
                        TransportOperation::EmulatorInstallAdmission,
                        None,
                    )?;
                    let boot = self.read_boot_id(serial)?;
                    let identity = crate::cache_recovery_acceptance::Identity::new(&prior, &boot)?;
                    crate::cache_recovery_acceptance::hold(&identity)?;
                    self.transport.execute(
                        serial,
                        TransportOperation::EmulatorInstallAdmission,
                        None,
                    )?;
                    if self.read_boot_id(serial)? != boot {
                        return Err("cache recovery acceptance crossed boot identity".into());
                    }
                }
                self.transport
                    .execute(serial, TransportOperation::RelaxSelinux, None)?;
                self.transport
                    .execute(serial, TransportOperation::Remount, None)?;
                prior = self.read_boot_id(serial)?;
                let ready = self.transport.execute(
                    serial,
                    TransportOperation::PrepareIconCacheRecovery,
                    None,
                )?;
                if icon_cache_recovery_needs_reboot(&ready)? {
                    return Err(
                        "cache recovery reboot did not establish writer quiescence".to_string()
                    );
                }
            }
            cli_info("Stopping Voboost, restoring the original SELinux policy and removing product files");
            let bytes = self.transport.execute(
                serial,
                TransportOperation::ReadPolicySidecarBackup,
                None,
            )?;
            let operation = match crate::policy_recovery::parse(&bytes)? {
                Some(plan) => TransportOperation::EmergencyPolicyUninstall(plan),
                None => TransportOperation::EmergencyUninstall,
            };
            self.transport.execute(serial, operation, None)
        })();
        if let Err(error) = cleaned {
            return match self
                .transport
                .execute(serial, TransportOperation::EnforceSelinux, None)
            {
                Ok(_) => Err(error),
                Err(enforce) => Err(format!(
                    "{error}; restoring Enforcing also failed: {enforce}"
                )),
            };
        }
        cli_info(
            "Emergency cleanup finished. Restarting the head unit to load its original policy",
        );
        let _ = self
            .transport
            .execute(serial, TransportOperation::Reboot, None);
        if let Err(error) = self.wait_for_new_boot_bounded(serial, &prior) {
            let _ = self
                .transport
                .execute(serial, TransportOperation::EnforceSelinux, None);
            return Err(error);
        }
        self.transport
            .execute(serial, TransportOperation::EnforceSelinux, None)?;
        let bytes = self.transport.execute_bounded(
            serial,
            TransportOperation::ObserveEmergencyUninstallAbsence,
            None,
            Duration::from_secs(300),
        )?;
        let absent = already_absent_receipt(&bytes)?;
        if absent.boot_id == prior {
            return Err("Emergency removal did not cross a boot boundary".into());
        }
        cli_info("Emergency removal verified: original policy active, Enforcing enabled and no Voboost remains");
        let mut absent = absent;
        absent.state = "emergency-removed";
        Ok(UninstallOutcome::EmergencyRemoval(absent))
    }

    fn uninstall_normal(
        &mut self,
        serial: &DeviceSerial,
        installer_version: &str,
    ) -> Result<UninstallOutcome, String> {
        let bytes = self.observe_operation_bounded(serial)?;
        let action = operation_action(&bytes, "uninstall")?;
        let mut last_boot_id = operation_report(&bytes).ok().map(|report| report.boot_id);
        let mut progress = crate::progress::Progress::default();
        let mut observer = OperationObserver::new("uninstall");
        if matches!(action, OperationAction::RetrySame(_)) {
            observer.adopt_failed(&bytes)?;
        } else if !matches!(action, OperationAction::New) {
            observer.observe(&bytes)?;
        }
        // Idempotent already-absent path: when no operation is active and this
        // process never observed a prior uninstall transaction, prove absence
        // through the installed inspection and fixed absence predicate
        // without any device mutation. If Voboost is still installed, fall
        // through to the ordinary single-admission uninstall path.
        if matches!(action, OperationAction::New) && observer.transaction_id().is_none() {
            if let Some(already_absent) = self.observe_already_absent(serial, installer_version)? {
                return Ok(UninstallOutcome::AlreadyAbsent(already_absent));
            }
        }
        let authority =
            self.transport
                .execute(serial, TransportOperation::ReadPolicySidecarBackup, None)?;
        let mut boot_policy =
            crate::policy_recovery::parse(&authority)?.and_then(|plan| plan.boot_policy());
        if let Some(proof) = &mut boot_policy {
            let inventory =
                self.transport
                    .execute(serial, TransportOperation::ReadBootPolicyInputs, None)?;
            proof.capture_cil(&inventory)?;
        }
        let mut requested_authority: Option<UninstallRequestedAuthority> = None;
        let mut request_required =
            matches!(action, OperationAction::New | OperationAction::RetrySame(_));
        let mut pending_retry_report =
            matches!(action, OperationAction::RetrySame(_)).then(|| bytes.clone());
        let mut last_accepted_report =
            (!matches!(action, OperationAction::New)).then(|| bytes.clone());
        let mut last_reason = "uninstall admission did not publish operation.json".to_string();
        let mut admission_reason = None;
        let mut settle_budget = WaitBudget::operation();
        let mut settling = false;
        loop {
            if request_required {
                self.prepare_connection_bounded(serial)?;
                let admission =
                    self.transport
                        .execute(serial, TransportOperation::RequestUninstall, None);
                admission_reason = Some(match admission {
                    Ok(bytes) => {
                        requested_authority = uninstall_requested_authority(&bytes)?;
                        if let (Some(authority), Some(transaction)) =
                            (&requested_authority, observer.transaction_id())
                        {
                            authority.check_report(
                                transaction,
                                last_boot_id
                                    .as_deref()
                                    .ok_or("uninstall prior boot missing")?,
                                operation_report(
                                    last_accepted_report
                                        .as_deref()
                                        .ok_or("uninstall report missing")?,
                                )?
                                .reboot_count,
                            )?;
                        }
                        "uninstall admission returned before publishing operation.json".to_string()
                    }
                    Err(error) => return Err(error),
                });
                last_reason = admission_reason.clone().expect("admission reason");
                request_required = false;
                settle_budget = WaitBudget::operation();
                settling = true;
            }
            let bytes = match self.observe_operation_with_budget(serial, settle_budget) {
                Ok(bytes) => bytes,
                Err(error) => {
                    last_reason = error;
                    if let Some(message) = progress.wait("Waiting for the head unit to reconnect; the operation will continue automatically") { cli_info(&message); }
                    if let Some(pause) = settle_budget.pause() {
                        self.transport.pause_for(pause);
                        continue;
                    }
                    return Err(reconnect_failure(settling, &last_reason));
                }
            };
            let action = operation_action(&bytes, "uninstall")?;
            if matches!(action, OperationAction::New) {
                if let Some(authority) = requested_authority
                    .as_ref()
                    .filter(|a| a.schema_version == 2 && observer.transaction_id().is_none())
                {
                    let remaining = settle_budget.remaining().ok_or_else(|| {
                        format!("{ADMISSION_OBSERVATION_REJECTED} deadline expired")
                    })?;
                    let reply = self.transport.execute_bounded(
                        serial,
                        TransportOperation::InspectUninstallAdmission,
                        None,
                        remaining.min(Duration::from_secs(20)),
                    );
                    let reply = match reply {
                        Ok(reply) => reply,
                        Err(error) => {
                            // Successful removal may erase this endpoint before the
                            // host sees the first durable operation report. A missing
                            // endpoint alone is never success: require canonical
                            // installed absence, then the ordinary fresh-boot,
                            // enforcing and full surface-verification receipt.
                            cli_info(&format!("Uninstall admission endpoint unavailable: {error}; checking removal progress without replay"));
                            self.wait_for_removed_installation(
                                serial,
                                installer_version,
                                settle_budget,
                            )?;
                            return self
                                .complete_uninstall(
                                    serial,
                                    authority.transaction_id.clone(),
                                    &authority.boot_id,
                                    boot_policy.clone(),
                                )
                                .map(UninstallOutcome::Receipt);
                        }
                    };
                    if let Some(reason) = uninstall_preparation_failure(&reply, authority)? {
                        return Err(reason);
                    }
                }
            }
            if matches!(action, OperationAction::New) {
                if observer.transaction_id().is_none() {
                    if let Some(authority) = &requested_authority {
                        return self
                            .complete_uninstall(
                                serial,
                                authority.transaction_id.clone(),
                                &authority.boot_id,
                                boot_policy.clone(),
                            )
                            .map(UninstallOutcome::Receipt);
                    }
                }
                if let (Some(transaction_id), Some(prior_boot_id)) =
                    (observer.transaction_id(), last_boot_id.as_deref())
                {
                    return self
                        .complete_uninstall(
                            serial,
                            transaction_id.to_string(),
                            prior_boot_id,
                            boot_policy.clone(),
                        )
                        .map(UninstallOutcome::Receipt);
                }
                if let Some(pause) = settle_budget.pause() {
                    if !settling || admission_reason.is_none() {
                        last_reason = "typed operation absence was observed".to_string();
                    }
                    if let Some(message) = progress
                        .wait("Waiting for the device to publish its next operation stage; keeping the connection open")
                    {
                        cli_info(&message);
                    }
                    self.transport.pause_for(pause);
                    continue;
                }
                return Err(reconnect_failure(settling, &last_reason));
            }
            if let Some(authority) = &requested_authority {
                let report = operation_report(&bytes)?;
                authority.check_report(
                    &report.transaction_id,
                    &report.boot_id,
                    report.reboot_count,
                )?;
            }
            let duplicate = last_accepted_report.as_deref() == Some(bytes.as_slice());
            last_boot_id = operation_report(&bytes).ok().map(|report| report.boot_id);
            let observed = observer.observe(&bytes)?;
            self.report_progress(serial, &bytes, &mut progress);
            match observed {
                OperationAction::Reconnect(transaction_id) => {
                    let prior = operation_report(&bytes)?.boot_id;
                    return self
                        .complete_uninstall(serial, transaction_id, &prior, boot_policy.clone())
                        .map(UninstallOutcome::Receipt);
                }
                OperationAction::RetrySame(_) => {
                    if pending_retry_report.as_deref() == Some(bytes.as_slice()) {
                        self.transport.pause();
                        continue;
                    }
                    let report = operation_report(&bytes)?;
                    return Err(report
                        .error
                        .map(|error| error.message)
                        .unwrap_or_else(|| "uninstall operation failed".to_string()));
                }
                OperationAction::Observe(_) => {
                    pending_retry_report = None;
                    if !duplicate {
                        last_accepted_report = Some(bytes.clone());
                        settling = false;
                        admission_reason = None;
                        settle_budget = WaitBudget::operation();
                    }
                    if let Some(message) =
                        progress.wait("Waiting for the next device operation stage")
                    {
                        cli_info(&message);
                    }
                    if let Some(pause) = settle_budget.pause() {
                        self.transport.pause_for(pause);
                    } else {
                        return Err(reconnect_failure(settling, &last_reason));
                    }
                }
                OperationAction::Complete(_, _) => {
                    return Err("device-local uninstall completion is forbidden".to_string())
                }
                OperationAction::New => unreachable!("handled before durable observation"),
            }
        }
    }

    /// Proves Voboost is already absent without any device mutation. Returns
    /// `Some(already_absent)` when the installed inspection confirms absence
    /// and all Android surface checks pass. Returns `None` when Voboost is still
    /// installed (including degraded/unknown management), so the caller
    /// falls through to the ordinary single-admission uninstall path. Any
    /// partial, malformed, or foreign observation fails closed.
    fn observe_already_absent(
        &mut self,
        serial: &DeviceSerial,
        installer_version: &str,
    ) -> Result<Option<UninstallAlreadyAbsent>, String> {
        let installed =
            self.transport
                .execute(serial, TransportOperation::InspectInstalled, None)?;
        match installed_state(&installed, installer_version, None)? {
            InstalledState::Absent { .. } => {}
            InstalledState::Management { .. } | InstalledState::Unknown { .. } => return Ok(None),
        }
        let bytes =
            self.read_only_operation_bounded(serial, TransportOperation::ObserveUninstallAbsence)?;
        already_absent_receipt(&bytes).map(Some)
    }

    fn wait_for_removed_installation(
        &mut self,
        serial: &DeviceSerial,
        installer_version: &str,
        budget: WaitBudget,
    ) -> Result<(), String> {
        let mut last_reason = String::new();
        loop {
            let remaining = budget.remaining().ok_or_else(|| {
                format!("{ADMISSION_OBSERVATION_REJECTED} installed inspection deadline expired: {last_reason}")
            })?;
            match self.transport.execute_bounded(
                serial, TransportOperation::InspectInstalled, None,
                remaining.min(Duration::from_secs(20)),
            ) {
                Ok(bytes) => match installed_state(&bytes, installer_version, None) {
                    Ok(InstalledState::Absent { .. }) => {
                        cli_info("Uninstall removal inspection confirms canonical absence; verifying fresh boot and all removal surfaces");
                        return Ok(());
                    }
                    Ok(_) => return Err(format!("{ADMISSION_OBSERVATION_REJECTED} installed inspection still reports an installation")),
                    Err(error) => return Err(format!("{ADMISSION_OBSERVATION_REJECTED} installed inspection rejected: {error}")),
                },
                Err(error) => {
                    if error != last_reason {
                        cli_info(&format!("Uninstall removal inspection temporarily unavailable: {error}; waiting without replay"));
                        last_reason = error;
                    }
                    if let Some(pause) = budget.pause() {
                        self.transport.pause_for(pause);
                    } else {
                        return Err(format!("{ADMISSION_OBSERVATION_REJECTED} installed inspection deadline expired: {last_reason}"));
                    }
                }
            }
        }
    }

    fn complete_uninstall(
        &mut self,
        serial: &DeviceSerial,
        transaction_id: String,
        prior_boot_id: &str,
        boot_policy: Option<crate::policy_recovery::BootPolicy>,
    ) -> Result<UninstallReceipt, String> {
        self.wait_for_new_boot_bounded(serial, prior_boot_id)?;
        self.transport
            .execute(serial, TransportOperation::EnforceSelinux, None)?;
        let bytes = self.read_only_operation_bounded(
            serial,
            boot_policy
                .map(TransportOperation::ObserveBootPolicyUninstallAbsence)
                .unwrap_or(TransportOperation::ObserveUninstallAbsence),
        )?;
        uninstall_receipt(&bytes, transaction_id, prior_boot_id)
    }

    fn wait_for_new_boot_bounded(
        &mut self,
        serial: &DeviceSerial,
        prior_boot_id: &str,
    ) -> Result<(), String> {
        let budget = WaitBudget::operation();
        let mut last_reason: String;
        loop {
            match self.prepare_connection_with_budget(serial, budget) {
                Ok(()) => {
                    let remaining = budget
                        .remaining()
                        .ok_or_else(|| "reconnect deadline expired".to_string())?;
                    match self.transport.execute_bounded(
                        serial,
                        TransportOperation::ReadBootId,
                        None,
                        remaining,
                    ) {
                        Ok(bytes) => match canonical_boot_id_bytes(&bytes) {
                            Ok(boot_id) if boot_id != prior_boot_id => {
                                if self
                                    .transport
                                    .execute_bounded(
                                        serial,
                                        TransportOperation::WaitBootCompleted,
                                        None,
                                        remaining,
                                    )
                                    .is_ok()
                                {
                                    return Ok(());
                                }
                                last_reason = "Fresh boot did not reach boot-completed".into();
                            }
                            Ok(_) => {
                                last_reason = "device boot identity has not changed".to_string()
                            }
                            Err(error) => return Err(error),
                        },
                        Err(error) => last_reason = error,
                    }
                }
                Err(error) => last_reason = error,
            }
            if let Some(pause) = budget.pause() {
                self.transport.pause_for(pause);
            } else {
                break;
            }
        }
        Err(format!("uninstall reboot was not confirmed: {last_reason}"))
    }

    fn prepare_connection_with_budget(
        &mut self,
        serial: &DeviceSerial,
        budget: WaitBudget,
    ) -> Result<(), String> {
        for operation in [
            TransportOperation::WaitForDevice,
            TransportOperation::Root,
            TransportOperation::WaitForDevice,
        ] {
            let remaining = budget
                .remaining()
                .ok_or_else(|| "reconnect deadline expired".to_string())?;
            self.transport
                .execute_bounded(serial, operation, None, remaining)?;
        }
        Ok(())
    }

    fn read_boot_id(&mut self, serial: &DeviceSerial) -> Result<String, String> {
        let bytes = self.read_only_operation_bounded(serial, TransportOperation::ReadBootId)?;
        let value = std::str::from_utf8(&bytes)
            .ok()
            .and_then(|value| value.strip_suffix('\n'))
            .ok_or_else(|| "device boot ID is not canonical".to_string())?;
        if value.len() + 1 != bytes.len() || !boot_id(value) {
            return Err("device boot ID is not canonical".to_string());
        }
        Ok(value.to_string())
    }
}

impl<T: InstallTransport> DeviceCore<T> {
    pub fn select_device(&mut self, requested: Option<String>) -> Result<DeviceSerial, String> {
        let requested = requested.map(DeviceSerial::parse).transpose()?;
        let budget = WaitBudget::new();
        let mut last_reason = "no device snapshot was returned".to_string();
        for attempt in 0..DEVICE_WAIT_ATTEMPTS {
            let Some(remaining) = budget.remaining() else {
                break;
            };
            if let Err(error) = self.transport.start_server_bounded(remaining) {
                last_reason = error;
                if attempt + 1 < DEVICE_WAIT_ATTEMPTS {
                    if let Some(pause) = budget.pause() {
                        self.transport.pause_for(pause);
                    }
                }
                continue;
            }
            let Some(remaining) = budget.remaining() else {
                break;
            };
            let (devices, snapshot_failed) = match self.transport.list_devices_bounded(remaining) {
                Ok(devices) => (devices, false),
                Err(error) => {
                    last_reason = error;
                    (Vec::new(), true)
                }
            };
            let snapshot = devices
                .iter()
                .map(|device| (device.serial.as_str(), device.state.as_str()))
                .collect::<Vec<_>>();
            match select_device_attempt(requested.as_ref(), &snapshot, false)? {
                Some(selected) => return Ok(selected),
                None => {
                    if !snapshot_failed {
                        last_reason = if requested.is_some() {
                            "selected device is not connected and authorized".to_string()
                        } else {
                            "no authorized device became available".to_string()
                        };
                    }
                    if attempt + 1 < DEVICE_WAIT_ATTEMPTS {
                        if let Some(pause) = budget.pause() {
                            if !pause.is_zero() {
                                self.transport.pause_for(pause);
                            }
                        }
                    }
                }
            }
        }
        Err(last_reason)
    }

    /// Before the standalone CLI can stage a clean install, prove absence through
    /// the same recovery route as explicit uninstall. Resume only the signed
    /// package's existing transaction.
    pub fn prepare_clean_install(
        &mut self,
        serial: &DeviceSerial,
        packaged_transaction: &str,
        installer_version: &str,
        emulator_acceptance: bool,
        authorize: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        validate_transaction(packaged_transaction)?;
        self.prepare_connection_bounded(serial)?;
        let operation = active_operation(&self.observe_operation_bounded(serial)?)?;
        if emulator_acceptance && operation.is_some() {
            return Err(
                "emulator acceptance resume requires the original armed observer identity".into(),
            );
        }
        if operation.as_ref().is_some_and(|report| {
            report.operation == "install" && report.transaction_id == packaged_transaction
        }) {
            return Ok(());
        }
        if operation.is_none() {
            let pending = self.transport.execute_bounded(
                serial,
                TransportOperation::InspectPendingInstallStage(packaged_transaction.to_owned()),
                None,
                Duration::from_secs(20),
            )?;
            require_no_pending_install_stage(&pending, packaged_transaction)?;
        }
        authorize()?;
        let outcome = self.uninstall_verified(serial, installer_version)?;
        if self.read_boot_id(serial)? != outcome.boot_id() {
            return Err("Android boot changed after the clean install absence observation".into());
        }
        cli_info("Clean install preflight passed; Android absence verified before staging");
        cli_info(&clean_install_observation(
            outcome.boot_id(),
            CleanInstallQnx::NotApplicable,
        ));
        Ok(())
    }

    pub fn install<S: crate::product_core::ArtifactSource>(
        &mut self,
        serial: &DeviceSerial,
        product: &crate::product_core::VerifiedProduct<S>,
        new_transaction_id: &str,
    ) -> Result<String, InstallError> {
        self.install_with_acceptance(serial, product, new_transaction_id, None)
    }

    pub fn install_with_acceptance<S: crate::product_core::ArtifactSource>(
        &mut self,
        serial: &DeviceSerial,
        product: &crate::product_core::VerifiedProduct<S>,
        new_transaction_id: &str,
        attempt_token: Option<&str>,
    ) -> Result<String, InstallError> {
        let result =
            self.install_with_acceptance_inner(serial, product, new_transaction_id, attempt_token);
        if let Err(error) = result {
            return match self
                .transport
                .execute(serial, TransportOperation::EnforceSelinux, None)
            {
                Ok(_) => Err(error),
                Err(enforce) => {
                    Err(format!("{error}; restoring Enforcing failed: {enforce}").into())
                }
            };
        }
        result
    }

    fn install_with_acceptance_inner<S: crate::product_core::ArtifactSource>(
        &mut self,
        serial: &DeviceSerial,
        product: &crate::product_core::VerifiedProduct<S>,
        new_transaction_id: &str,
        attempt_token: Option<&str>,
    ) -> Result<String, InstallError> {
        if let Some(token) = attempt_token {
            if !lower_hash(token) || !emulator_serial(serial.as_str()) {
                return Err("invalid emulator install admission".to_string().into());
            }
            self.transport
                .execute(serial, TransportOperation::EmulatorInstallAdmission, None)?;
        }
        if !lower_hash(new_transaction_id) {
            return Err("install transaction id is invalid".to_string().into());
        }
        self.prepare_connection_bounded(serial)?;
        let bytes = self.observe_operation_bounded(serial)?;
        let mut action = install_action(&bytes)?;
        if attempt_token.is_some() && !matches!(action, InstallAction::New) {
            return Err(
                "emulator acceptance resume requires the original armed observer identity"
                    .to_string()
                    .into(),
            );
        }

        let mut progress = crate::progress::Progress::default();
        let mut observer = OperationObserver::new("install");
        if matches!(action, InstallAction::RetrySame(_)) {
            observer.adopt_failed(&bytes)?;
        } else if !matches!(action, InstallAction::New) {
            observer.observe(&bytes)?;
        }
        if let InstallAction::Complete(transaction, installed) = &action {
            self.transport
                .execute(serial, TransportOperation::EnforceSelinux, None)?;
            self.verify_complete_content(serial, product)?;
            verify_installed_apk(product, installed)?;
            return Ok(transaction.clone());
        }
        let transaction_id = match &action {
            InstallAction::New => new_transaction_id.to_string(),
            InstallAction::Observe(value)
            | InstallAction::Reconnect(value)
            | InstallAction::RetrySame(value)
            | InstallAction::Complete(value, _) => value.clone(),
        };
        if matches!(action, InstallAction::New) {
            self.stage(serial, product, &transaction_id, attempt_token)?;
        }
        let mut start_required = matches!(action, InstallAction::New | InstallAction::RetrySame(_));
        let mut pending_retry_report =
            matches!(action, InstallAction::RetrySame(_)).then(|| bytes.clone());
        let mut last_accepted_report =
            (!matches!(action, InstallAction::New)).then(|| bytes.clone());
        let mut last_reason = "install admission did not publish operation.json".to_string();
        let mut admission_reason = None;
        let mut host_reboot_sequence: Option<u64> = None;
        let mut settle_budget = WaitBudget::operation();
        let mut settling = false;
        loop {
            if start_required {
                if let Some(report) = pending_retry_report.as_deref() {
                    if install_bootstrap_phase(&operation_report(report)?.phase) {
                        self.prepare_install_write_access(serial)?;
                    } else {
                        self.prepare_connection_bounded(serial)?;
                        self.transport
                            .execute(serial, TransportOperation::EnforceSelinux, None)?;
                    }
                } else {
                    self.prepare_connection_bounded(serial)?;
                }
                let installed_retry = pending_retry_report
                    .as_deref()
                    .map(operation_report)
                    .transpose()?
                    .map(|report| {
                        if report.operation != "install" || report.transaction_id != transaction_id
                        {
                            return Err("install retry transaction differs".to_string());
                        }
                        installed_install_retry(&report.phase)
                    })
                    .transpose()?
                    .unwrap_or(false);
                let admission = if installed_retry {
                    let current = self.transport.execute(
                        serial,
                        TransportOperation::InspectOperation,
                        None,
                    )?;
                    require_unchanged_install_retry(
                        pending_retry_report
                            .as_deref()
                            .ok_or_else(|| "missing install retry report".to_string())?,
                        &current,
                        &transaction_id,
                    )?;
                    self.transport
                        .execute(serial, TransportOperation::StartInstalledInstall, None)
                        .map_err(InstallAdmissionFailure::Uncertain)
                } else {
                    self.transport
                        .admit_install(serial, &transaction_id, &mut progress)
                };
                admission_reason = Some(match admission {
                    Ok(_) => {
                        "install admission returned before publishing operation.json".to_string()
                    }
                    Err(InstallAdmissionFailure::Uncertain(error)) => error,
                    Err(InstallAdmissionFailure::NotExecutable(error)) => {
                        return Err(error.into());
                    }
                });
                last_reason = admission_reason.clone().expect("admission reason");
                start_required = false;
                settle_budget = WaitBudget::operation();
                settling = true;
            }
            let bytes = match self.observe_operation_with_budget(serial, settle_budget) {
                Ok(bytes) => bytes,
                Err(error) => {
                    last_reason = error;
                    if let Some(message) = progress.wait("Waiting for the head unit to reconnect; the operation will continue automatically") { cli_info(&message); }
                    if let Some(pause) = settle_budget.pause() {
                        self.transport.pause_for(pause);
                        continue;
                    }
                    return Err(reconnect_failure(settling, &last_reason).into());
                }
            };
            action = install_action(&bytes)?;
            if matches!(action, InstallAction::New) {
                if !settling || admission_reason.is_none() {
                    last_reason = "typed operation absence was observed".to_string();
                }
                if let Some(pause) = settle_budget.pause() {
                    if let Some(message) = progress
                        .wait("Waiting for the device to publish its next operation stage; keeping the connection open")
                    {
                        cli_info(&message);
                    }
                    self.transport.pause_for(pause);
                    continue;
                }
                return Err(reconnect_failure(settling, &last_reason).into());
            }
            let duplicate = last_accepted_report.as_deref() == Some(bytes.as_slice());
            if !duplicate {
                if let Ok(report) = operation_report(&bytes) {
                    cli_action(&format!(
                        "install: phase '{}' outcome {} (reboot #{}, sequence {})",
                        report.phase, report.outcome, report.reboot_count, report.status_sequence
                    ));
                }
            }
            observer.observe(&bytes)?;
            self.report_progress(serial, &bytes, &mut progress);
            let observed = match &action {
                InstallAction::New => unreachable!("handled before observation"),
                InstallAction::Observe(value)
                | InstallAction::Reconnect(value)
                | InstallAction::RetrySame(value)
                | InstallAction::Complete(value, _) => value,
            };
            if observed != &transaction_id {
                return Err("install operation transaction changed during observation"
                    .to_string()
                    .into());
            }
            match action {
                InstallAction::Complete(_, installed) => {
                    self.transport
                        .execute(serial, TransportOperation::EnforceSelinux, None)?;
                    self.verify_complete_content(serial, product)?;
                    verify_installed_apk(product, &installed)?;
                    return Ok(transaction_id);
                }
                InstallAction::RetrySame(_) => {
                    if pending_retry_report.as_deref() == Some(bytes.as_slice()) {
                        self.transport.pause();
                        continue;
                    }
                    let report = operation_report(&bytes)?;
                    return Err(report
                        .error
                        .map(|error| error.message)
                        .unwrap_or_else(|| "install operation failed".to_string())
                        .into());
                }
                InstallAction::Observe(_) | InstallAction::Reconnect(_) => {
                    pending_retry_report = None;
                    if !duplicate {
                        last_accepted_report = Some(bytes.clone());
                        settling = false;
                        admission_reason = None;
                        settle_budget = WaitBudget::operation();
                    }
                    // A fresh install's first reboot is requested by the
                    // device-side driver while the kernel still runs the
                    // pristine (unpatched) base policy, which denies the
                    // su domain the sys.powerctl set (proven against the OEM
                    // precompiled_sepolicy: su denied, shell allowed). The
                    // host-side adb reboot travels the shell/adbd path and is
                    // permitted there, so issue it once per published
                    // statusSequence; a device that already rebooted itself
                    // simply fails this call while going down.
                    if matches!(action, InstallAction::Reconnect(_)) {
                        let report = operation_report(&bytes)?;
                        if host_reboot_sequence != Some(report.status_sequence) {
                            self.transport.execute(
                                serial,
                                TransportOperation::EnforceSelinux,
                                None,
                            )?;
                            host_reboot_sequence = Some(report.status_sequence);
                            let _ =
                                self.transport
                                    .execute(serial, TransportOperation::Reboot, None);
                        }
                    }
                    if let Some(message) =
                        progress.wait("Waiting for the next device operation stage")
                    {
                        cli_info(&message);
                    }
                    if let Some(pause) = settle_budget.pause() {
                        self.transport.pause_for(pause);
                    } else {
                        return Err(reconnect_failure(settling, &last_reason).into());
                    }
                }
                InstallAction::New => unreachable!(),
            }
        }
    }

    /// A completed install transaction only proves the product that that
    /// transaction installed. Admission of the requested kit additionally
    /// requires the installed product's verified content identity to equal
    /// the requested kit's exact manifest bytes; a missing identity is a
    /// failure, not an implicit match.
    fn verify_complete_content<S: crate::product_core::ArtifactSource>(
        &mut self,
        serial: &DeviceSerial,
        product: &crate::product_core::VerifiedProduct<S>,
    ) -> Result<(), InstallError> {
        let (_, requested_manifest_sha256) = product
            .identity(crate::product_core::MANIFEST_NAME)
            .map_err(InstallError::from)?;
        let bytes = self
            .transport
            .execute(serial, TransportOperation::InspectInstalled, None)
            .map_err(|reason| InstallError::ContentIdentityUnavailable {
                requested_manifest_sha256: requested_manifest_sha256.clone(),
                reason,
            })?;
        let identity = installed_content_identity(&bytes).map_err(|reason| {
            InstallError::ContentIdentityUnavailable {
                requested_manifest_sha256: requested_manifest_sha256.clone(),
                reason,
            }
        })?;
        match content_relation(identity.as_deref(), Some(&requested_manifest_sha256)) {
            ContentRelation::Same => Ok(()),
            ContentRelation::Different => Err(InstallError::DifferentProductContent {
                current_manifest_sha256: identity,
                requested_manifest_sha256,
            }),
            ContentRelation::Unknown => Err(InstallError::ContentIdentityUnavailable {
                requested_manifest_sha256,
                reason: "the installed inspection did not report a verified content identity"
                    .to_string(),
            }),
        }
    }

    /// Content identity currently reported by the installed inspection, or
    /// an error when the probe cannot be read or parsed.
    pub fn installed_content_identity(
        &mut self,
        serial: &DeviceSerial,
    ) -> Result<Option<String>, String> {
        let bytes = self
            .transport
            .execute(serial, TransportOperation::InspectInstalled, None)?;
        installed_content_identity(&bytes)
    }

    /// Stages the complete verified product closure for an explicit offline
    /// update: exact manifest bytes, signature, and every signed artifact.
    /// Unlike install staging this carries no bootstrap semantics; the
    /// durable transaction is admitted by the daemon's offline apply entry.
    fn stage_offline_update<S: crate::product_core::ArtifactSource>(
        &mut self,
        serial: &DeviceSerial,
        product: &crate::product_core::VerifiedProduct<S>,
        transaction_id: &str,
    ) -> Result<(), String> {
        self.transport
            .prepare_offline_stage(serial, transaction_id)?;
        let mut names = product.list()?;
        names.sort();
        for name in names {
            let (size, sha256) = product.identity(&name)?;
            let file = StageFile {
                transaction_id: transaction_id.to_string(),
                name,
                size,
                sha256,
            };
            self.transport.upload_offline(
                serial,
                &file,
                product.open_reader(&file.name)?.as_mut(),
            )?;
        }
        Ok(())
    }

    /// Explicit offline product update. Applies the verified packaged kit to
    /// an installed product without wipe or uninstall: an exact repeat is an
    /// idempotent no-op, a drifted active product is a conflict, and a
    /// timeout only ever observes the durable operation — the admission is
    /// never sent twice with mutating intent.
    pub fn update<S: crate::product_core::ArtifactSource>(
        &mut self,
        serial: &DeviceSerial,
        product: &crate::product_core::VerifiedProduct<S>,
    ) -> Result<String, InstallError> {
        self.update_with_force(serial, product, false)
    }

    pub fn update_with_force<S: crate::product_core::ArtifactSource>(
        &mut self,
        serial: &DeviceSerial,
        product: &crate::product_core::VerifiedProduct<S>,
        force: bool,
    ) -> Result<String, InstallError> {
        let (_, requested_manifest_sha256) = product
            .identity(crate::product_core::MANIFEST_NAME)
            .map_err(InstallError::from)?;
        let mut transaction_id = if force {
            let mut nonce = [0u8; 32];
            getrandom::fill(&mut nonce)
                .map_err(|_| InstallError::Message("cannot allocate reinstall identity".into()))?;
            hex::encode(nonce)
        } else {
            offline_update_transaction_id(&requested_manifest_sha256)
        };
        let bytes = self
            .observe_operation_bounded(serial)
            .map_err(InstallError::from)?;
        let previous_terminal_report = if bytes == b"{\"schemaVersion\":1,\"state\":\"absent\"}\n" {
            None
        } else {
            let action = operation_action(&bytes, "update").map_err(InstallError::from)?;
            if force
                && !matches!(
                    action,
                    OperationAction::New | OperationAction::Complete(_, _)
                )
            {
                return Err(InstallError::Message(
                    "an active or failed operation prevents reinstall".into(),
                ));
            }
            match action {
                OperationAction::Observe(transaction) | OperationAction::Reconnect(transaction) => {
                    // A durable update transaction already owns the device;
                    // observe it to completion instead of applying twice.
                    return self.observe_update_to_completion(
                        serial,
                        &requested_manifest_sha256,
                        &transaction,
                        None,
                        Some(bytes),
                    );
                }
                OperationAction::RetrySame(_) => {
                    return Err(InstallError::Message(
                        "the previous update failed; inspect the device before applying again"
                            .to_string(),
                    ));
                }
                OperationAction::Complete(transaction, _)
                    if !force && transaction == transaction_id =>
                {
                    return self.observe_update_to_completion(
                        serial,
                        &requested_manifest_sha256,
                        &transaction_id,
                        None,
                        Some(bytes),
                    );
                }
                OperationAction::New | OperationAction::Complete(_, _) => Some(bytes.as_slice()),
            }
        };
        // After absence or an unrelated terminal operation, an identical
        // installed content identity is an idempotent no-op.
        // Bind reinstall admission and its expected active identity to the
        // same inspection. A second observation may describe another product.
        let inspection = self
            .transport
            .execute(serial, TransportOperation::InspectInstalled, None)
            .map_err(|reason| InstallError::ContentIdentityUnavailable {
                requested_manifest_sha256: requested_manifest_sha256.clone(),
                reason,
            })?;
        let installed = installed_content_identity(&inspection).map_err(|reason| {
            InstallError::ContentIdentityUnavailable {
                requested_manifest_sha256: requested_manifest_sha256.clone(),
                reason,
            }
        })?;
        if force {
            validate_reinstall_admission(&inspection, &product.manifest.release_identity)
                .map_err(InstallError::from)?;
        }
        match installed.as_deref() {
            Some(current) if current == requested_manifest_sha256 && !force => {
                return Ok(transaction_id);
            }
            Some(_) => {}
            None => {
                return Err(InstallError::ContentIdentityUnavailable {
                    requested_manifest_sha256,
                    reason: "the installed inspection did not report a verified content identity"
                        .to_string(),
                });
            }
        }
        if !force {
            validate_update_admission(&inspection, &product.manifest.release_identity)
                .map_err(InstallError::from)?;
        }
        let expected_active = installed.expect("checked above");
        let same_content = expected_active == requested_manifest_sha256;
        if !force && !same_content {
            transaction_id = offline_update_transaction_id(&requested_manifest_sha256);
        }
        let installed_manifest = self
            .transport
            .execute(serial, TransportOperation::ReadUpdateManifest, None)
            .map_err(InstallError::from)?;
        verify_offline_update_plan(
            &installed_manifest,
            &expected_active,
            product.manifest_bytes(),
            product.public_key(),
            force,
        )
        .map_err(InstallError::from)?;

        // Explicit desktop reinstallation has the same first-phase write
        // preparation as a fresh install. /data is nosuid on OEM firmware,
        // so a CLI exec cannot rely on transitioning out of the su domain.
        self.prepare_install_write_access(serial)?;
        let staged = self.stage_offline_update(serial, product, &transaction_id);
        if let Err(error) = staged {
            return match self
                .transport
                .execute(serial, TransportOperation::EnforceSelinux, None)
            {
                Ok(_) => Err(InstallError::Message(error)),
                Err(enforce) => Err(InstallError::Message(format!(
                    "{error}; restoring Enforcing failed: {enforce}"
                ))),
            };
        }
        let operation = if force {
            TransportOperation::ReapplyOfflineProduct {
                expected_active_manifest_sha256: expected_active,
                staged_transaction_id: transaction_id.clone(),
            }
        } else {
            TransportOperation::ApplyOfflineUpdate {
                expected_active_manifest_sha256: expected_active,
                staged_transaction_id: transaction_id.clone(),
            }
        };
        let admission = self.transport.execute(serial, operation, None);
        let enforced = self
            .transport
            .execute(serial, TransportOperation::EnforceSelinux, None);
        let admission = match (admission, enforced) {
            (Err(admission), Err(enforce)) => Err(format!(
                "{admission}; restoring Enforcing failed: {enforce}"
            )),
            (admission, Err(error)) => {
                // Admission may already have initiated a reboot. Completion
                // reconnects and requires Enforcing before reporting success.
                cli_info(&format!(
                    "Restoring Enforcing requires reconnection: {error}"
                ));
                admission
            }
            (admission, Ok(_)) => admission,
        };
        let first_report = if let Err(error) = admission {
            // The command may still have been admitted before the transport
            // failed; observe the durable state before failing.
            let observed = self.observe_operation_bounded(serial).ok();
            if observed.as_deref()
                == Some(b"{\"schemaVersion\":1,\"state\":\"absent\"}\n".as_slice())
            {
                return Err(InstallError::Message(error));
            }
            observed
        } else {
            None
        };
        self.observe_update_to_completion(
            serial,
            &requested_manifest_sha256,
            &transaction_id,
            previous_terminal_report,
            first_report,
        )
    }

    fn observe_update_to_completion(
        &mut self,
        serial: &DeviceSerial,
        requested_manifest_sha256: &str,
        expected_transaction: &str,
        previous_terminal_report: Option<&[u8]>,
        mut first_report: Option<Vec<u8>>,
    ) -> Result<String, InstallError> {
        let mut observer = OperationObserver::new("update");
        let mut last_accepted_report: Option<Vec<u8>> = None;
        let mut budget = WaitBudget::operation();
        let mut last_reason = "typed operation absence was observed".to_string();
        loop {
            let report = first_report
                .take()
                .map_or_else(|| self.observe_operation_with_budget(serial, budget), Ok);
            let bytes = match report {
                Ok(bytes) => bytes,
                Err(error) => {
                    last_reason = error;
                    if let Some(pause) = budget.pause() {
                        self.transport.pause_for(pause);
                        continue;
                    }
                    return Err(InstallError::Message(format!(
                        "operation observation reconnect deadline expired: {last_reason}"
                    )));
                }
            };
            if bytes == b"{\"schemaVersion\":1,\"state\":\"absent\"}\n" {
                if let Some(pause) = budget.pause() {
                    self.transport.pause_for(pause);
                    continue;
                }
                return Err(InstallError::Message(format!(
                    "update admission reconnect deadline expired: {last_reason}"
                )));
            }
            // Admission can leave the exact previous completion visible until
            // the new transaction publishes its first valid report.
            if observer.transaction_id().is_none()
                && previous_terminal_report == Some(bytes.as_slice())
            {
                if let Some(pause) = budget.pause() {
                    self.transport.pause_for(pause);
                    continue;
                }
                return Err(InstallError::Message(
                    "update admission was not observed".into(),
                ));
            }
            let report = operation_report(&bytes).map_err(InstallError::from)?;
            if report.operation != "update" || report.transaction_id != expected_transaction {
                return Err(InstallError::Message(
                    "update transaction changed during observation".into(),
                ));
            }
            let action = operation_action(&bytes, "update").map_err(InstallError::from)?;
            let duplicate = last_accepted_report.as_deref() == Some(bytes.as_slice());
            if !duplicate {
                observer.observe(&bytes).map_err(InstallError::from)?;
                last_accepted_report = Some(bytes.clone());
                budget = WaitBudget::operation();
            }
            match action {
                OperationAction::New => unreachable!("absence handled above"),
                OperationAction::Complete(transaction, _) => {
                    self.prepare_connection_bounded(serial)?;
                    self.transport
                        .execute(serial, TransportOperation::EnforceSelinux, None)?;
                    if report.phase == "update-product-rolled-back" {
                        return Err(InstallError::Message("update operation rolled back".into()));
                    }
                    let installed = self.installed_content_identity(serial).map_err(|reason| {
                        InstallError::ContentIdentityUnavailable {
                            requested_manifest_sha256: requested_manifest_sha256.to_string(),
                            reason,
                        }
                    })?;
                    return match installed.as_deref() {
                        Some(current) if current == requested_manifest_sha256 => Ok(transaction),
                        Some(current) => Err(InstallError::DifferentProductContent {
                            current_manifest_sha256: Some(current.to_string()),
                            requested_manifest_sha256: requested_manifest_sha256.to_string(),
                        }),
                        None => Err(InstallError::ContentIdentityUnavailable {
                            requested_manifest_sha256: requested_manifest_sha256.to_string(),
                            reason: "the installed inspection did not report a verified content                                      identity"
                                .to_string(),
                        }),
                    };
                }
                OperationAction::RetrySame(_) => {
                    return Err(InstallError::Message(
                        report
                            .error
                            .map(|error| error.message)
                            .unwrap_or_else(|| "update operation failed".to_string()),
                    ));
                }
                OperationAction::Observe(_) | OperationAction::Reconnect(_) => {
                    self.transport.pause();
                }
            }
        }
    }

    fn stage<S: crate::product_core::ArtifactSource>(
        &mut self,
        serial: &DeviceSerial,
        product: &crate::product_core::VerifiedProduct<S>,
        transaction_id: &str,
        attempt_token: Option<&str>,
    ) -> Result<(), String> {
        let plan = product_stage_plan(product.list()?)?;
        cli_info(&format!(
            "Transferring {} verified installation files to the head unit",
            plan.upload_order.len()
        ));
        self.prepare_install_write_access(serial)?;
        self.transport.prepare_stage(serial, transaction_id)?;
        let (_, manifest_sha256) = product.identity(crate::product_core::MANIFEST_NAME)?;
        let mut staging = crate::product_core::StagingDescriptor::new(
            transaction_id.to_string(),
            product.manifest.release_identity.clone(),
            manifest_sha256,
        )?;
        staging.emulator_acceptance =
            attempt_token.map(|token| crate::product_core::EmulatorAcceptance {
                attempt_token: token.to_string(),
            });
        let staging = staging.canonical_bytes()?;
        let staging_file = StageFile {
            transaction_id: transaction_id.to_string(),
            name: crate::product_core::STAGING_DESCRIPTOR_NAME.to_string(),
            size: staging.len() as u64,
            sha256: hex::encode(Sha256::digest(&staging)),
        };
        cli_info(&format!(
            "Transferring installation files: 1/{} (installation descriptor)",
            plan.upload_order.len()
        ));
        self.transport
            .upload(serial, &staging_file, &mut std::io::Cursor::new(staging))?;
        let upload_total = plan.upload_order.len();
        for (upload_index, name) in plan.upload_order.iter().enumerate().skip(1) {
            let (size, sha256) = product.identity(name)?;
            cli_info(&format!(
                "Transferring installation files: {}/{} — {name} ({size} bytes)",
                upload_index + 1,
                upload_total
            ));
            let file = StageFile {
                transaction_id: transaction_id.to_string(),
                name: name.clone(),
                size,
                sha256,
            };
            self.transport
                .upload(serial, &file, product.open_reader(name)?.as_mut())?;
        }
        let (bootstrap_size, bootstrap_sha256) = product.identity("voboost-install")?;
        cli_action("staging: sealing the product stage");
        self.transport.seal_stage(
            serial,
            transaction_id,
            &plan.sealed_inventory,
            bootstrap_size,
            &bootstrap_sha256,
        )
    }
}

/// Selects preparation before any mutation: empty staging uses the legacy
/// strict creator; retained stages require the daemon's verified consumed-stage gate.
pub(crate) fn inspect_pending_install_stage_script(transaction: &str) -> Result<String, String> {
    validate_transaction(transaction)?;
    Ok(format!(
        r#"set -eu
root=/data/voboost
install=$root/install
for dir in /data "$root" "$install"; do
  test ! -L "$dir" || exit 75
  if test -e "$dir"; then test -d "$dir" && test -r "$dir" && test -x "$dir" || exit 75; fi
done
stage=$install/{transaction}
if test -e "$stage" || test -L "$stage"; then
  printf '%s\n' retained
elif test -d "$install"; then
  found=$(find "$install" -mindepth 1 -maxdepth 1 -name '{transaction}' -print) || exit 75
  if test -n "$found"; then printf '%s\n' retained; else printf '%s\n' absent; fi
else
  printf '%s\n' absent
fi
"#
    ))
}

pub(crate) fn require_no_pending_install_stage(
    bytes: &[u8],
    transaction: &str,
) -> Result<(), String> {
    match bytes {
        b"absent\n" => Ok(()),
        b"retained\n" => Err(format!(
            "Install stage /data/voboost/install/{transaction} is retained without an operation report; previous clean-install proof unavailable"
        )),
        _ => Err("Pending install stage observation is invalid".into()),
    }
}

pub(crate) fn offline_stage_prepare_guard(
    root: &str,
    owner: &str,
    transaction: &str,
) -> Result<String, String> {
    if !lower_hash(transaction) {
        return Err("offline stage transaction must be 64 lowercase hex characters".into());
    }
    Ok(format!(
        "root='{root}'; offline=$root/install-offline; if test -e \"$offline\" || test -L \"$offline\"; then test -d \"$root\" && test ! -L \"$root\" && test \"$(stat -c '%u:%g:%a' -- \"$root\")\" = '{owner}:755' || exit 42; test -d \"$offline\" && test ! -L \"$offline\" && test \"$(stat -c '%u:%g:%a' -- \"$offline\")\" = '{owner}:700' || exit 43; for entry in \"$offline\"/* \"$offline\"/.[!.]* \"$offline\"/..?*; do if test -e \"$entry\" || test -L \"$entry\"; then test \"$entry\" = \"$offline/{transaction}\" || exec \"$root/voboost-inject\" --prepare-offline-stage {transaction}; fi; done; fi; "
    ))
}

/// Deterministic durable transaction identity for an explicit offline
/// product update, identical to the daemon's derivation: bound to the exact
/// candidate manifest content so repeats re-enter one transaction.
pub fn offline_update_transaction_id(manifest_sha256: &str) -> String {
    hex::encode(Sha256::digest(
        format!("voboost-offline-update-v1:{manifest_sha256}").as_bytes(),
    ))
}

fn verify_installed_apk<S: crate::product_core::ArtifactSource>(
    product: &crate::product_core::VerifiedProduct<S>,
    installed: &InstalledApk,
) -> Result<(), String> {
    let artifact = product.manifest.artifact("voboost-app.apk")?;
    if installed.package_name != artifact.package_name.as_deref().unwrap_or_default()
        || installed.version_code != artifact.version_code.unwrap_or_default()
        || installed.certificate_sha256
            != artifact.certificate_sha256.as_deref().unwrap_or_default()
        || installed.size != artifact.size
        || installed.sha256 != artifact.sha256
    {
        return Err("installed APK evidence differs from the verified product".to_string());
    }
    Ok(())
}

fn read_limited(mut reader: impl Read, maximum: usize) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    reader
        .by_ref()
        .take(maximum.saturating_add(1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| "cannot read supervised process output".to_string())?;
    if bytes.len() > maximum {
        return Err("supervised process output exceeds its bound".to_string());
    }
    Ok(bytes)
}

fn stream_input(reader: &mut (dyn Read + Send), mut stdin: impl Write) -> Result<(), String> {
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let count = reader
            .read(&mut buffer)
            .map_err(|_| "cannot read supervised process input".to_string())?;
        if count == 0 {
            return Ok(());
        }
        stdin
            .write_all(&buffer[..count])
            .map_err(|_| "cannot write supervised process input".to_string())?;
    }
}

/// Receive one supervised pipe reader's capture, but never later than the
/// supervisor deadline. A late reader (a descendant still holds the pipe) is
/// surfaced as a bounded error instead of blocking the join indefinitely.
fn receive_bounded_reader(
    receiver: std::sync::mpsc::Receiver<Result<Vec<u8>, String>>,
    expires: Instant,
    pipe: &str,
) -> Result<Vec<u8>, String> {
    let remaining = expires
        .checked_duration_since(Instant::now())
        .ok_or_else(|| format!("supervised {pipe} reader did not finish by the deadline"))?;
    match receiver.recv_timeout(remaining) {
        Ok(result) => result,
        // The reader thread finished: its outbound channel end is dropped
        // before/after sending, so a disconnect without a payload can only
        // happen after a real result was received or... it cannot: the
        // sender sends before dropping, and recv drms the queued message.
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) if receiver.try_recv().is_err() => {
            // The sender dropped without sending — e.g. read_limited's
            // channel send was skipped because the thread panicked first.
            Err(format!(
                "supervised {pipe} reader did not produce its capture"
            ))
        }
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            unreachable!("disconnect only happens after send or a panic before send")
        }
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Err(format!(
            "supervised {pipe} reader did not finish by the deadline"
        )),
    }
}

pub fn run_bounded(
    program: &OsStr,
    arguments: &[OsString],
    input: Option<&mut (dyn Read + Send)>,
    deadline: Duration,
    maximum_output: usize,
) -> Result<ProcessOutput, String> {
    run_bounded_with_stderr_limit(
        program,
        arguments,
        input,
        deadline,
        maximum_output,
        maximum_output,
    )
}

fn run_bounded_with_stderr_limit(
    program: &OsStr,
    arguments: &[OsString],
    input: Option<&mut (dyn Read + Send)>,
    deadline: Duration,
    maximum_output: usize,
    maximum_stderr: usize,
) -> Result<ProcessOutput, String> {
    let mut command = Command::new(program);
    command
        .args(arguments)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() < 0 {
                    Err(std::io::Error::last_os_error())
                } else {
                    Ok(())
                }
            });
        }
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("cannot start supervised process: {error}"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or("supervised stdout is unavailable")?;
    let stderr = child
        .stderr
        .take()
        .ok_or("supervised stderr is unavailable")?;
    let expires = Instant::now() + deadline;
    // Bounded pipe readers: instead of an unblocking join after the fact, the
    // readers stream their capture into a rendezvous and the join below is
    // deadline-bounded. A descendant that inherited the pipe cannot hold the
    // supervisor past the configured deadline.
    let (stdout_sender, stdout_receiver) = std::sync::mpsc::channel();
    let (stderr_sender, stderr_receiver) = std::sync::mpsc::channel();
    let stdout_reader = std::thread::spawn(move || {
        let _ = stdout_sender.send(read_limited(stdout, maximum_output));
    });
    let stderr_reader = std::thread::spawn(move || {
        let _ = stderr_sender.send(read_limited(stderr, maximum_stderr));
    });
    let stdin = child.stdin.take();
    let process = std::thread::scope(|scope| {
        let writer = match (input, stdin) {
            (Some(reader), Some(stdin)) => Some(scope.spawn(move || stream_input(reader, stdin))),
            (Some(_), None) => return Err("supervised stdin is unavailable".to_string()),
            (None, _) => None,
        };
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) if Instant::now() < expires => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Ok(None) => {
                    #[cfg(unix)]
                    unsafe {
                        libc::kill(-(child.id() as i32), libc::SIGKILL);
                    }
                    let _ = child.kill();
                    let _ = child.wait();
                    break Err("supervised process timed out and was reaped".to_string());
                }
                Err(_) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break Err("cannot observe supervised process".to_string());
                }
            }
        };
        let written = writer
            .map(|task| {
                task.join()
                    .map_err(|_| "supervised stdin writer panicked".to_string())?
            })
            .transpose();
        status.and_then(|status| {
            written?;
            Ok(status)
        })
    });
    // Deadline-bounded reader joins: mpsc receivers time out at the deadline,
    // so a blocked reader and its live descendant are abandoned on the host
    // side while the captured bytes are kept when they arrive in time. The
    // direct-child outcome carries authority: when the supervisor already
    // failed (timeout/kill), that error is surfaced even if the bounded
    // reader joins fired their own deadline errors.
    let stdout = receive_bounded_reader(stdout_receiver, expires, "stdout");
    let stderr = receive_bounded_reader(stderr_receiver, expires, "stderr");
    let status = match process {
        Err(reason) => return Err(reason),
        ok => ok.unwrap(),
    };
    let stdout = stdout?;
    let stderr = stderr?;
    // Dropping the receivers closes the channels; the reader threads finish
    // their blocking read whenever the OS closes the inherited pipe and exit.
    let _ = stdout_reader.join();
    let _ = stderr_reader.join();
    Ok(ProcessOutput {
        status,
        stdout,
        stderr,
    })
}

pub fn adb_path_candidates(path: Option<&OsStr>) -> Result<Vec<PathBuf>, String> {
    let mut candidates = Vec::new();
    if let Some(value) = path {
        let value = value
            .to_str()
            .ok_or_else(|| "ADB PATH is not UTF-8".to_string())?;
        if value.len() > MAX_PATH_BYTES {
            return Err("ADB PATH exceeds its bound".to_string());
        }
        for directory in std::env::split_paths(value) {
            if candidates.len() >= MAX_PATH_DIRECTORIES {
                return Err("ADB PATH has too many directories".to_string());
            }
            if !directory.is_absolute()
                || directory
                    .components()
                    .any(|component| matches!(component, std::path::Component::ParentDir))
            {
                return Err("ADB PATH contains an unsafe directory".to_string());
            }
            candidates.push(directory.join("adb"));
        }
    }
    for fixed in [
        "/usr/bin/adb",
        "/usr/local/bin/adb",
        "/opt/android-platform-tools/adb",
    ] {
        let fixed = PathBuf::from(fixed);
        if !candidates.contains(&fixed) {
            candidates.push(fixed);
        }
    }
    Ok(candidates)
}

#[cfg(any(target_os = "linux", test))]
pub struct LinuxAdbAuthority {
    source: PathBuf,
    execution: PathBuf,
    prefix: Vec<OsString>,
    _parent: std::fs::File,
    _file: std::fs::File,
}

#[cfg(any(target_os = "linux", test))]
impl LinuxAdbAuthority {
    pub fn discover(path: Option<&OsStr>) -> Result<Self, String> {
        use std::os::fd::AsRawFd;
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};

        for candidate in adb_path_candidates(path)? {
            let Some(parent) = candidate.parent() else {
                continue;
            };
            let Ok(parent_metadata) = std::fs::symlink_metadata(parent) else {
                continue;
            };
            if !parent_metadata.is_dir()
                || parent_metadata.file_type().is_symlink()
                || parent_metadata.uid() != 0
                || parent_metadata.permissions().mode() & 0o022 != 0
            {
                continue;
            }
            let Ok(parent_file) = std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_CLOEXEC | libc::O_DIRECTORY | libc::O_NOFOLLOW)
                .open(parent)
            else {
                continue;
            };
            let Ok(opened_parent) = parent_file.metadata() else {
                continue;
            };
            if opened_parent.dev() != parent_metadata.dev()
                || opened_parent.ino() != parent_metadata.ino()
            {
                continue;
            }
            let Ok(file) = std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW)
                .open(&candidate)
            else {
                continue;
            };
            let metadata = file
                .metadata()
                .map_err(|_| "cannot inspect retained ADB descriptor".to_string())?;
            let mode = metadata.permissions().mode();
            if metadata.is_file()
                && metadata.uid() == 0
                && metadata.nlink() == 1
                && mode & 0o022 == 0
                && mode & 0o111 != 0
            {
                let execution = PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()));
                return Ok(Self {
                    source: candidate,
                    execution,
                    prefix: Vec::new(),
                    _parent: parent_file,
                    _file: file,
                });
            }
        }
        Err("ADB was not found at a protected PATH or standard location; install android-tools-adb (Debian/Ubuntu), android-tools (Fedora/Arch), or place a root-owned non-writable adb in /usr/local/bin".to_string())
    }

    #[cfg(test)]
    fn test_shell(script: PathBuf) -> Result<Self, String> {
        use std::os::unix::fs::OpenOptionsExt;

        let parent = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_CLOEXEC | libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open("/bin")
            .map_err(|_| "cannot retain test shell directory".to_string())?;
        let file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW)
            .open("/bin/sh")
            .map_err(|_| "cannot retain test shell".to_string())?;
        Ok(Self {
            source: PathBuf::from("/bin/sh"),
            execution: PathBuf::from("/bin/sh"),
            prefix: vec![script.into_os_string()],
            _parent: parent,
            _file: file,
        })
    }

    pub fn source_path(&self) -> &Path {
        &self.source
    }

    pub fn run(
        &self,
        serial: Option<&DeviceSerial>,
        arguments: &[String],
        input: Option<&mut (dyn Read + Send)>,
        deadline: Duration,
        maximum_output: usize,
    ) -> Result<ProcessOutput, String> {
        self.run_with_stderr_limit(
            serial,
            arguments,
            input,
            deadline,
            maximum_output,
            maximum_output,
        )
    }

    fn run_with_stderr_limit(
        &self,
        serial: Option<&DeviceSerial>,
        arguments: &[String],
        input: Option<&mut (dyn Read + Send)>,
        deadline: Duration,
        maximum_output: usize,
        maximum_stderr: usize,
    ) -> Result<ProcessOutput, String> {
        let mut fixed = Vec::<OsString>::new();
        fixed.extend(self.prefix.iter().cloned());
        if let Some(serial) = serial {
            fixed.extend([OsString::from("-s"), OsString::from(serial.as_str())]);
        }
        let mut index = 0;
        while index < arguments.len() {
            fixed.push(OsString::from(&arguments[index]));
            if arguments[index] == "-c" && index + 1 < arguments.len() {
                fixed.push(OsString::from(shell_quote(&arguments[index + 1])));
                index += 2;
            } else {
                index += 1;
            }
        }
        run_bounded_with_stderr_limit(
            self.execution.as_os_str(),
            &fixed,
            input,
            deadline,
            maximum_output,
            maximum_stderr,
        )
    }
}

pub(crate) const UNINSTALL_ABSENCE_OBSERVER: &str = concat!(
    include_str!("commands/overlay-absence.sh"),
    include_str!("commands/uninstall-absence-observer.sh"),
);
const RECOVERY_PREREQUISITES: &str = concat!(
    include_str!("commands/overlay-absence.sh"),
    include_str!("commands/recovery-prerequisites.sh"),
);

pub(crate) fn emergency_absence_script() -> String {
    format!("allow_policy_read_window=true;\n{UNINSTALL_ABSENCE_OBSERVER}")
}

#[cfg(any(target_os = "linux", test))]
impl DeviceTransport for LinuxAdbAuthority {
    fn admit_install(
        &mut self,
        serial: &DeviceSerial,
        transaction: &str,
        progress: &mut crate::progress::Progress,
    ) -> Result<Vec<u8>, InstallAdmissionFailure> {
        let authority = &*self;
        let result = std::thread::scope(|scope| {
            let child = scope.spawn(|| {
                authority.run(
                    Some(serial),
                    &root_script("exec /data/voboost/voboost-install".into()),
                    None,
                    Duration::from_secs(600),
                    65536,
                )
            });
            loop {
                if let Ok(output) = authority.run(
                    Some(serial),
                    &root_script(crate::progress::READ_INSTALL_PROGRESS.into()),
                    None,
                    Duration::from_secs(20),
                    65536,
                ) {
                    if output.status.success() {
                        if let Ok(messages) = progress.history(&output.stdout, transaction) {
                            for message in messages {
                                cli_info(&message);
                            }
                        }
                    }
                }
                if child.is_finished() {
                    break;
                }
                std::thread::sleep(DEVICE_WAIT_INTERVAL);
            }
            child
                .join()
                .map_err(|_| "Install admission worker failed".to_string())?
        })
        .map_err(InstallAdmissionFailure::Uncertain)?;
        if !result.status.success() {
            let error = command_error(&result);
            return Err(if matches!(result.status.code(), Some(126 | 127)) {
                InstallAdmissionFailure::NotExecutable(format!(
                    "The installation driver could not start: {error}"
                ))
            } else {
                InstallAdmissionFailure::Uncertain(error)
            });
        }
        Ok(result.stdout)
    }

    fn execute(
        &mut self,
        serial: &DeviceSerial,
        operation: TransportOperation,
        input: Option<&mut (dyn Read + Send)>,
    ) -> Result<Vec<u8>, String> {
        let deadline = transport_deadline(&operation);
        self.execute_bounded(serial, operation, input, deadline)
    }

    fn execute_bounded(
        &mut self,
        serial: &DeviceSerial,
        operation: TransportOperation,
        input: Option<&mut (dyn Read + Send)>,
        remaining: Duration,
    ) -> Result<Vec<u8>, String> {
        if input.is_some() {
            return Err("this fixed operation does not accept input".to_string());
        }
        let arguments = match operation {
            TransportOperation::Observe => strings(&["shell", "-T", "sh", "-c", crate::observe_core::SCRIPT]),
            TransportOperation::ObserveNativeCan(cursor) => strings(&["shell", "-T", "sh", "-c", &crate::native_can_observation::script(cursor)]),
            TransportOperation::EmulatorInstallAdmission => root_script("test \"$(getprop ro.kernel.qemu)\" = 1 && test \"$(getenforce)\" = Enforcing && test \"$(id -u)\" = 0".into()),
            TransportOperation::WaitBootCompleted => root_script("test \"$(getprop sys.boot_completed)\" = 1".into()),
            TransportOperation::RelaxSelinux => root_script("setenforce 0 && test \"$(getenforce)\" = Permissive".into()),
            TransportOperation::EnforceSelinux => root_script(ENFORCE_SELINUX.into()),
            TransportOperation::PrepareIconCacheRecovery => root_script(icon_cache_recovery_prepare_script()),
            TransportOperation::EmergencyUninstall => root_script(emergency_uninstall_script()),
            TransportOperation::UninstallFailureDiagnostics => root_script(UNINSTALL_FAILURE_DIAGNOSTICS.into()),
            TransportOperation::ObserveCleanInstallAbsence => root_script(clean_install_absence_script()),
            TransportOperation::ObserveBootPolicyUninstallAbsence(ref proof) => root_script(proof.absence_script()),
            TransportOperation::ReadBootPolicyInputs => root_script(crate::policy_recovery::READ_CIL.into()),
            TransportOperation::ReadCurrentBootPolicyInputs => root_script(crate::policy_recovery::READ_CURRENT.into()),
            TransportOperation::ReadPolicySidecarBackup => root_script(crate::policy_recovery::READ.into()),
            TransportOperation::EmergencyPolicyUninstall(ref plan) => root_script(plan.script()),
            TransportOperation::ReadInstallProgress => root_script(crate::progress::READ_INSTALL_PROGRESS.into()),
            TransportOperation::WaitForDevice | TransportOperation::WaitForNativeCan => strings(&["wait-for-device"]),
            TransportOperation::WaitForDisconnect => strings(&["wait-for-disconnect"]),
            TransportOperation::Root => strings(&["root"]),
            TransportOperation::Reboot => strings(&["reboot"]),
            TransportOperation::Remount => strings(&["remount"]),
            TransportOperation::VerifyWriteAccess => root_script(VERIFY_WRITE_ACCESS_SCRIPT.to_string()),
            TransportOperation::InspectPendingInstallStage(ref transaction) => {
                root_script(inspect_pending_install_stage_script(transaction)?)
            }
            TransportOperation::InspectUninstallAdmission => root_script(
                INSPECT_UNINSTALL_ADMISSION.into()
            ),
            TransportOperation::InspectOperation => strings(&[
                "shell",
                "sh",
                "-c",
                "operation=/data/voboost/operation.json; if test ! -e \"$operation\" && test ! -L \"$operation\"; then printf '%s\\n' '{\"schemaVersion\":1,\"state\":\"absent\"}'; else test -f \"$operation\" && test ! -L \"$operation\" && exec cat \"$operation\"; fi",
            ]),
            TransportOperation::InspectInstalled => strings(&[
                "shell",
                "sh",
                "-c",
                "root=/data/voboost; package=$(pm path ru.voboost 2>/dev/null); if test ! -e \"$root\" && test ! -L \"$root\" && test -z \"$package\"; then printf '%s\\n' '{\"schemaVersion\":1,\"installed\":false}'; else exec /data/voboost/voboost-inject --inspect-installed; fi",
            ]),
            TransportOperation::ReadUpdateManifest => strings(&[
                "shell", "-T", "sh", "-c", &update_manifest_script(),
            ]),
            TransportOperation::InspectQnxApplicability => {
                strings(&["shell", "-T", "sh", "-c", qnx_absence_profile::READ_PROPERTIES])
            }
            TransportOperation::ReadBootId => {
                strings(&["shell", "sh", "-c", "exec cat /proc/sys/kernel/random/boot_id"])
            }
            TransportOperation::ApplyOfflineUpdate {
                ref expected_active_manifest_sha256,
                ref staged_transaction_id,
            } => vec![
                "shell".to_string(),
                "sh".to_string(),
                "-c".to_string(),
                format!(
                    "exec /data/voboost/voboost-inject --apply-offline-product {expected_active_manifest_sha256} {staged_transaction_id}"
                ),
            ],
            TransportOperation::ReapplyOfflineProduct {
                ref expected_active_manifest_sha256,
                ref staged_transaction_id,
            } => vec![
                "shell".to_string(),
                "sh".to_string(),
                "-c".to_string(),
                format!(
                    "exec /data/voboost/voboost-inject --reapply-offline-product {expected_active_manifest_sha256} {staged_transaction_id}"
                ),
            ],
            TransportOperation::RequestStartupMode(value) => {
                let mode = match value {
                    StartupMode::Interface => "interface",
                    StartupMode::Hidden => "hidden",
                    StartupMode::None => "none",
                };
                strings(&[
                    "shell",
                    "sh",
                    "-c",
                    match mode {
                        "interface" => "exec /data/voboost/voboost-daemon --request-startup-mode interface",
                        "hidden" => "exec /data/voboost/voboost-daemon --request-startup-mode hidden",
                        _ => "exec /data/voboost/voboost-daemon --request-startup-mode none",
                    },
                ])
            }
            TransportOperation::RequestInjectionAdmission(paused) => {
                let request = if paused {
                    "--request-injection-pause"
                } else {
                    "--request-injection-resume"
                };
                strings(&[
                    "shell",
                    "sh",
                    "-c",
                    &format!("exec /data/voboost/voboost-daemon {request}"),
                ])
            }
            TransportOperation::StartInstalledInstall => root_script(START_INSTALLED_INSTALL.into()),
            TransportOperation::StartInstall => strings(&[
                "shell",
                "sh",
                "-c",
                "exec /data/voboost/voboost-install",
            ]),
            TransportOperation::StartRestore => strings(&[
                "shell",
                "sh",
                "-c",
                "exec /data/voboost/voboost-restore",
            ]),
            TransportOperation::RequestUninstall => strings(&[
                "shell",
                "sh",
                "-c",
                "exec /data/voboost/voboost-inject --request-desktop-uninstall",
            ]),
            TransportOperation::DiagnosticRead(source) => source.adb_args(),
            #[cfg(test)]
            TransportOperation::DownloadLogs => strings(&[
                "shell",
                "-T",
                "sh",
                "-c",
                "exec /data/voboost/voboost-daemon --logs",
            ]),
            #[cfg(test)]
            TransportOperation::DiagnosticBundle => strings(&["shell", "-T", "sh", "-c", concat!("privileged=no;\n", include_str!("diagnostic-bundle.sh"))]),
            #[cfg(test)]
            TransportOperation::PrivilegedDiagnosticBundle => strings(&["shell", "-T", "sh", "-c", concat!("privileged=yes;\n", include_str!("diagnostic-bundle.sh"))]),
            TransportOperation::ObserveUninstallAbsence => {
                root_script(UNINSTALL_ABSENCE_OBSERVER.to_string())
            }
            TransportOperation::ObserveEmergencyUninstallAbsence => {
                root_script(emergency_absence_script())
            }
        };
        let maximum = match &operation {
            TransportOperation::DiagnosticRead(source) => source.maximum(),
            #[cfg(test)]
            TransportOperation::DownloadLogs => crate::log_core::MAX_STREAM_BYTES,
            #[cfg(test)]
            TransportOperation::DiagnosticBundle
            | TransportOperation::PrivilegedDiagnosticBundle => 48 * 1024 * 1024,
            TransportOperation::ObserveNativeCan(_) => crate::native_can_observation::MAX_OUTPUT,
            TransportOperation::Observe => crate::observe_core::MAX_WIRE_BYTES,
            TransportOperation::ReadUpdateManifest => UPDATE_MANIFEST_LIMIT,
            _ => 64 * 1024,
        };
        let deadline = transport_deadline(&operation).min(remaining);
        let stderr_maximum = if matches!(
            operation,
            TransportOperation::Observe | TransportOperation::DiagnosticRead(_)
        ) {
            64 * 1024
        } else {
            maximum
        };
        let output = self.run_with_stderr_limit(
            Some(serial),
            &arguments,
            None,
            deadline,
            maximum,
            stderr_maximum,
        )?;
        if matches!(operation, TransportOperation::DiagnosticRead(_)) {
            if output.status.success() && output.stderr.is_empty() {
                return Ok(output.stdout);
            }
            return crate::log_core::transport_capture(
                output.stdout,
                &String::from_utf8_lossy(&output.stderr),
            );
        }
        // Unified log-export contract: the desktop adapter rejects the binary
        // log export on any stderr even with a zero exit, so the Linux CLI
        // must fail closed on the same response instead of accepting a
        // degraded export as success.
        #[cfg(test)]
        if operation == TransportOperation::DownloadLogs
            && (!output.status.success() || !output.stderr.is_empty())
        {
            return Err(crate::log_core::export_failure(
                output.status.code(),
                output.stdout.len(),
                &String::from_utf8_lossy(&output.stderr),
            ));
        }
        if matches!(
            operation,
            TransportOperation::Observe
                | TransportOperation::ObserveNativeCan(_)
                | TransportOperation::WaitForNativeCan
        ) && !output.stderr.is_empty()
        {
            return Err("passive observation stderr is unavailable".into());
        }
        if !output.status.success() {
            if operation == TransportOperation::Observe {
                return Err(format!(
                    "passive observation failed (exit {:?})",
                    output.status.code()
                ));
            }
            let detail = command_error(&output);
            let detail = if detail.is_empty() {
                "ADB returned no diagnostic output"
            } else {
                detail.as_str()
            };
            return Err(format!(
                "{} failed (exit {:?}): {detail}",
                transport_operation_id(operation),
                output.status.code()
            ));
        }
        Ok(output.stdout)
    }
}

fn transport_operation_id(operation: TransportOperation) -> &'static str {
    match operation {
        TransportOperation::EmulatorInstallAdmission => "emulator-install-admission",
        TransportOperation::WaitBootCompleted => "wait-boot-completed",
        TransportOperation::RelaxSelinux => "relax-selinux",
        TransportOperation::EnforceSelinux => "enforce-selinux",
        TransportOperation::PrepareIconCacheRecovery => "prepare-icon-cache-recovery",
        TransportOperation::EmergencyUninstall => "emergency-uninstall",
        TransportOperation::UninstallFailureDiagnostics => "uninstall-failure-diagnostics",
        TransportOperation::ObserveBootPolicyUninstallAbsence(_) => {
            "observe-boot-policy-uninstall-absence"
        }
        TransportOperation::ReadBootPolicyInputs => "read-boot-policy-inputs",
        TransportOperation::ReadCurrentBootPolicyInputs => "read-current-boot-policy-inputs",
        TransportOperation::ReadPolicySidecarBackup => "read-policy-sidecar-backup",
        TransportOperation::EmergencyPolicyUninstall(_) => "emergency-uninstall",
        TransportOperation::ReadInstallProgress => "read-install-progress",
        TransportOperation::Root => "root",
        TransportOperation::Reboot => "reboot",
        TransportOperation::Remount => "remount",
        TransportOperation::VerifyWriteAccess => "verify-write-access",
        TransportOperation::InspectOperation => "inspect-operation",
        TransportOperation::InspectPendingInstallStage(_) => "inspect-pending-install-stage",
        TransportOperation::InspectUninstallAdmission => "inspect-uninstall-admission",
        TransportOperation::Observe => "observe",
        TransportOperation::ObserveNativeCan(_) => "observe-native-can",
        TransportOperation::WaitForNativeCan => "wait-for-native-can",
        TransportOperation::InspectInstalled => "inspect-installed",
        TransportOperation::ReadUpdateManifest => "read-update-manifest",
        TransportOperation::InspectQnxApplicability => "inspect-qnx-applicability",
        TransportOperation::ReadBootId => "read-boot-id",
        TransportOperation::RequestStartupMode(_) => "request-startup-mode",
        TransportOperation::RequestInjectionAdmission(_) => "request-injection-admission",
        TransportOperation::ApplyOfflineUpdate { .. } => "apply-offline-update",
        TransportOperation::ReapplyOfflineProduct { .. } => "reapply-offline-product",
        TransportOperation::StartInstall => "start-install",
        TransportOperation::StartInstalledInstall => "start-installed-install",
        TransportOperation::StartRestore => "start-restore",
        TransportOperation::RequestUninstall => "request-uninstall",
        TransportOperation::DiagnosticRead(source) => source.name(),
        #[cfg(test)]
        TransportOperation::DownloadLogs => "download-logs",
        #[cfg(test)]
        TransportOperation::DiagnosticBundle => "diagnostic-bundle",
        #[cfg(test)]
        TransportOperation::PrivilegedDiagnosticBundle => "privileged-diagnostic-bundle",
        TransportOperation::ObserveUninstallAbsence => "observe-uninstall-absence",
        TransportOperation::ObserveCleanInstallAbsence => "observe-clean-install-absence",
        TransportOperation::ObserveEmergencyUninstallAbsence => {
            "observe-emergency-uninstall-absence"
        }
        TransportOperation::WaitForDevice => "wait-device",
        TransportOperation::WaitForDisconnect => "wait-disconnect",
    }
}

#[cfg(any(target_os = "linux", test))]
impl LinuxAdbAuthority {
    fn prepare_stage_in(
        &mut self,
        namespace: &str,
        serial: &DeviceSerial,
        transaction_id: &str,
    ) -> Result<(), String> {
        validate_transaction(transaction_id)?;
        let preparation_guard = if namespace == "install-offline" {
            offline_stage_prepare_guard("/data/voboost", "0:0", transaction_id)?
        } else {
            String::new()
        };
        self.required(
            serial,
            root_script(format!(
                "{preparation_guard}umask 077; root=/data/voboost; install=$root/{namespace}; stage=$install/{transaction_id}; ensure_dir() {{ path=$1; parent=$2; failure=$3; mode=$4; if test -e \"$path\" || test -L \"$path\"; then test -d \"$path\" && test ! -L \"$path\" && test \"$(stat -c '%u:%g:%a' -- \"$path\")\" = \"0:0:$mode\" || exit \"$failure\"; else mkdir -m \"$mode\" \"$path\" && chown 0:0 \"$path\" && chmod \"$mode\" \"$path\" || exit \"$failure\"; fi; sync \"$path\" && sync \"$parent\" || exit \"$failure\"; }}; ensure_dir \"$root\" /data 42 755; ensure_dir \"$install\" \"$root\" 43 700; unexpected=$(find \"$install\" -mindepth 1 -maxdepth 1 ! -name '{transaction_id}' -print) || exit 41; test -z \"$unexpected\" || exit 41; ensure_dir \"$stage\" \"$install\" 44 700"
            )),
            None,
            Duration::from_secs(60),
        )
    }

    fn upload_in(
        &mut self,
        namespace: &str,
        serial: &DeviceSerial,
        file: &StageFile,
        reader: &mut (dyn Read + Send),
    ) -> Result<(), String> {
        validate_stage_file(file)?;
        let stage = format!("/data/voboost/{namespace}/{}", file.transaction_id);
        self.required(
            serial,
            root_script(format!(
                "stage={stage}; final=$stage/{name}; upload=$final.upload; test -d \"$stage\" && test ! -L \"$stage\" || exit 49; if test -e \"$final\" || test -L \"$final\"; then test -f \"$final\" && test ! -L \"$final\" || exit 49; fi; if test -e \"$upload\" || test -L \"$upload\"; then test -d \"$upload\" && test ! -L \"$upload\" || exit 49; actual=$(find \"$upload\" -mindepth 1 -maxdepth 1 -print) || exit 49; test -z \"$actual\" || test \"$actual\" = \"$upload/content\" || exit 49; test ! -L \"$upload/content\" || exit 49; rm -f \"$upload/content\" || exit 50; else mkdir -m 700 \"$upload\" || exit 50; fi",
                name = file.name
            )),
            None,
            Duration::from_secs(60),
        )?;
        let mut verified = VerifyingReader::new(reader, file.size, &file.sha256)?;
        self.required(
            serial,
            root_script(format!(
                "stage={stage}; upload=$stage/{name}.upload; tmp=$upload/content; test -d \"$upload\" && test ! -L \"$upload\" && test ! -e \"$tmp\" && test ! -L \"$tmp\" || exit 51; umask 077; set -C; exec sh -c 'cat > \"$1\"' sh \"$tmp\"",
                name = file.name
            )),
            Some(&mut verified),
            Duration::from_secs(300),
        )?;
        verified.finish()?;
        self.required(
            serial,
            root_script(format!(
                "stage={stage}; upload=$stage/{name}.upload; tmp=$upload/content; final=$stage/{name}; test -d \"$upload\" && test ! -L \"$upload\" && test -f \"$tmp\" && test ! -L \"$tmp\" || exit 51; test \"$(stat -c %s \"$tmp\")\" = \"{size}\" || exit 52; test \"$(sha256sum \"$tmp\" | cut -d ' ' -f 1)\" = \"{sha}\" || exit 53; if test -e \"$final\" || test -L \"$final\"; then test -f \"$final\" && test ! -L \"$final\" && test \"$(stat -c %s \"$final\")\" = \"{size}\" && test \"$(sha256sum \"$final\" | cut -d ' ' -f 1)\" = \"{sha}\" || exit 55; rm -f \"$tmp\" && rmdir \"$upload\" && sync \"$stage\" || exit 54; else chown 0:0 \"$tmp\" && chmod 600 \"$tmp\" && sync \"$tmp\" && mv \"$tmp\" \"$final\" && sync \"$final\" && rmdir \"$upload\" && sync \"$stage\" || exit 54; fi",
                name = file.name,
                size = file.size,
                sha = file.sha256
            )),
            None,
            Duration::from_secs(60),
        )
    }
}

#[cfg(any(target_os = "linux", test))]
impl InstallTransport for LinuxAdbAuthority {
    fn start_server_bounded(&mut self, remaining: Duration) -> Result<(), String> {
        let output = self.run(
            None,
            &strings(&["start-server"]),
            None,
            Duration::from_secs(20).min(remaining),
            64 * 1024,
        )?;
        if output.status.success() {
            Ok(())
        } else {
            Err(command_error(&output))
        }
    }

    fn list_devices(&mut self) -> Result<Vec<AdbDevice>, String> {
        self.list_devices_bounded(Duration::from_secs(20))
    }

    fn list_devices_bounded(&mut self, remaining: Duration) -> Result<Vec<AdbDevice>, String> {
        let output = self.run(
            None,
            &strings(&["devices", "-l"]),
            None,
            Duration::from_secs(20).min(remaining),
            64 * 1024,
        )?;
        if !output.status.success() {
            return Err(command_error(&output));
        }
        parse_devices(&output.stdout)
    }

    fn prepare_stage(&mut self, serial: &DeviceSerial, transaction_id: &str) -> Result<(), String> {
        self.prepare_stage_in("install", serial, transaction_id)
    }

    fn prepare_offline_stage(
        &mut self,
        serial: &DeviceSerial,
        transaction_id: &str,
    ) -> Result<(), String> {
        self.prepare_stage_in("install-offline", serial, transaction_id)
    }

    fn upload(
        &mut self,
        serial: &DeviceSerial,
        file: &StageFile,
        reader: &mut (dyn Read + Send),
    ) -> Result<(), String> {
        self.upload_in("install", serial, file, reader)
    }

    fn upload_offline(
        &mut self,
        serial: &DeviceSerial,
        file: &StageFile,
        reader: &mut (dyn Read + Send),
    ) -> Result<(), String> {
        self.upload_in("install-offline", serial, file, reader)
    }

    fn seal_stage(
        &mut self,
        serial: &DeviceSerial,
        transaction_id: &str,
        files: &[String],
        bootstrap_size: u64,
        bootstrap_sha256: &str,
    ) -> Result<(), String> {
        validate_transaction(transaction_id)?;
        if files.is_empty()
            || files.len() > MAX_PRODUCT_STAGE_ENTRIES
            || files
                .iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len()
                != files.len()
            || !lower_hash(bootstrap_sha256)
            || bootstrap_size == 0
            || files.iter().any(|name| !stage_basename(name))
        {
            return Err("product stage seal identity is invalid".to_string());
        }
        let expected = files.join("\n");
        let publication = bootstrap_publish_script(
            "/data/voboost",
            "0:0",
            bootstrap_size,
            bootstrap_sha256,
            "/data/local/tmp",
        );
        self.required(
            serial,
            root_script(format!(
                "root=/data/voboost; tmp=$root/.voboost-install.upload; live=$root/voboost-install; if test -e \"$tmp\" || test -L \"$tmp\"; then test -f \"$tmp\" && test ! -L \"$tmp\" && test \"$(stat -c '%u:%g' -- \"$tmp\")\" = '0:0' && test \"$(stat -c %h -- \"$tmp\")\" = 1 || exit 69; mode=$(stat -c %a -- \"$tmp\") || exit 69; test \"$mode\" = 600 || test \"$mode\" = 700 || exit 69; rm -f \"$tmp\" && sync \"$root\" || exit 69; fi; if test -e \"$live\" || test -L \"$live\"; then test -f \"$live\" && test ! -L \"$live\" && test \"$(stat -c '%u:%g:%a:%h' -- \"$live\")\" = '0:0:700:1' && test \"$(stat -c %s -- \"$live\")\" = \"{bootstrap_size}\" && test \"$(sha256sum \"$live\" | cut -d ' ' -f 1)\" = \"{bootstrap_sha256}\" || exit 69; rm -f \"$live\" && sync \"$root\" || exit 69; fi"
            )),
            None,
            Duration::from_secs(60),
        )?;
        self.required(
            serial,
            root_script(format!(
                "root=/data/voboost; stage=$root/install/{transaction_id}; expected='{expected}'; actual=$(cd \"$stage\" && find . -mindepth 1 -maxdepth 1 -print | sed 's#^./##' | sort) || exit 61; test \"$actual\" = \"$expected\" || exit 62; old_ifs=$IFS; IFS='\n'; for file in $expected; do test -f \"$stage/$file\" && test ! -L \"$stage/$file\" && test \"$(stat -c '%u:%g:%a:%h' -- \"$stage/$file\")\" = '0:0:600:1' || exit 62; done; IFS=$old_ifs; {publication}"
            )),
            None,
            Duration::from_secs(60),
        )
    }
}

fn transport_deadline(operation: &TransportOperation) -> Duration {
    if let TransportOperation::DiagnosticRead(source) = operation {
        return source.deadline();
    }
    #[cfg(test)]
    if matches!(
        operation,
        TransportOperation::DiagnosticBundle | TransportOperation::PrivilegedDiagnosticBundle
    ) {
        return Duration::from_secs(180);
    }
    if matches!(
        operation,
        TransportOperation::Observe
            | TransportOperation::ObserveNativeCan(_)
            | TransportOperation::WaitForNativeCan
    ) {
        return Duration::from_secs(10);
    }
    if matches!(
        operation,
        TransportOperation::WaitForDevice | TransportOperation::WaitForDisconnect
    ) {
        Duration::from_secs(240)
    } else if matches!(
        operation,
        TransportOperation::EmergencyUninstall | TransportOperation::EmergencyPolicyUninstall(_)
    ) || matches!(
        operation,
        TransportOperation::ObserveBootPolicyUninstallAbsence(_)
    ) || *operation == TransportOperation::ObserveUninstallAbsence
        || *operation == TransportOperation::ObserveCleanInstallAbsence
        || *operation == TransportOperation::ObserveEmergencyUninstallAbsence
    {
        Duration::from_secs(300)
    } else if *operation == TransportOperation::StartInstall {
        Duration::from_secs(600)
    } else {
        Duration::from_secs(60)
    }
}

#[cfg(any(target_os = "linux", test))]
impl LinuxAdbAuthority {
    fn required(
        &self,
        serial: &DeviceSerial,
        arguments: Vec<String>,
        input: Option<&mut (dyn Read + Send)>,
        deadline: Duration,
    ) -> Result<(), String> {
        let output = self.run(Some(serial), &arguments, input, deadline, 64 * 1024)?;
        if output.status.success() {
            Ok(())
        } else {
            Err(command_error(&output))
        }
    }
}

#[cfg(any(target_os = "linux", test))]
fn command_error(output: &ProcessOutput) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    if stderr.trim().is_empty() {
        stdout.trim().to_string()
    } else {
        stderr.trim().to_string()
    }
}

#[cfg(any(target_os = "linux", test))]
fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_string()).collect()
}

#[cfg(any(target_os = "linux", test))]
fn root_script(script: String) -> Vec<String> {
    // Connection prep roots adbd (adb root), so scripts already run as root.
    // Wrapping in `su 0` breaks on OEM car builds whose su domain denies
    // executing the su binary from the rooted adbd context.
    vec![
        "shell".to_string(),
        "sh".to_string(),
        "-c".to_string(),
        script,
    ]
}

#[cfg(any(target_os = "linux", test))]
fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn validate_transaction(value: &str) -> Result<(), String> {
    if lower_hash(value) {
        Ok(())
    } else {
        Err("install transaction id is invalid".to_string())
    }
}

fn stage_basename(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value != "."
        && value != ".."
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
}

fn validate_stage_file(file: &StageFile) -> Result<(), String> {
    validate_transaction(&file.transaction_id)?;
    if !stage_basename(&file.name) || file.size == 0 || !lower_hash(&file.sha256) {
        return Err("product stage file identity is invalid".to_string());
    }
    Ok(())
}

struct VerifyingReader<'a> {
    inner: &'a mut (dyn Read + Send),
    expected_size: u64,
    expected_sha256: [u8; 32],
    size: u64,
    hasher: Sha256,
    complete: bool,
}

impl<'a> VerifyingReader<'a> {
    fn new(
        inner: &'a mut (dyn Read + Send),
        expected_size: u64,
        sha256: &str,
    ) -> Result<Self, String> {
        let expected_sha256 = hex::decode(sha256)
            .ok()
            .and_then(|bytes| bytes.try_into().ok())
            .ok_or_else(|| "product stage digest is invalid".to_string())?;
        Ok(Self {
            inner,
            expected_size,
            expected_sha256,
            size: 0,
            hasher: Sha256::new(),
            complete: false,
        })
    }

    fn finish(self) -> Result<(), String> {
        if !self.complete
            || self.size != self.expected_size
            || self.hasher.finalize().as_slice() != self.expected_sha256
        {
            return Err("packaged artifact changed during upload".to_string());
        }
        Ok(())
    }
}

impl Read for VerifyingReader<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let bound = buffer.len().min(64 * 1024);
        let read = self.inner.read(&mut buffer[..bound])?;
        if read == 0 {
            self.complete = true;
            return Ok(0);
        }
        self.size = self.size.saturating_add(read as u64);
        if self.size > self.expected_size {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "artifact exceeds declared size",
            ));
        }
        self.hasher.update(&buffer[..read]);
        Ok(read)
    }
}

pub fn parse_devices(bytes: &[u8]) -> Result<Vec<AdbDevice>, String> {
    if bytes.is_empty() || bytes.len() > 64 * 1024 || bytes.last() != Some(&b'\n') {
        return Err("ADB device list byte envelope is invalid".to_string());
    }
    let text =
        std::str::from_utf8(bytes).map_err(|_| "ADB device list is not UTF-8".to_string())?;
    let mut lines = text.split('\n');
    if lines.next() != Some("List of devices attached") {
        return Err("ADB device list header is invalid".to_string());
    }
    let mut devices = Vec::new();
    let mut serials = std::collections::BTreeSet::new();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        if devices.len() >= 32 {
            return Err("ADB device list exceeds its bound".to_string());
        }
        let mut fields = line.split_ascii_whitespace();
        let serial = fields
            .next()
            .ok_or_else(|| "ADB device row is invalid".to_string())?;
        let state = fields
            .next()
            .ok_or_else(|| "ADB device row is invalid".to_string())?;
        if !matches!(state, "device" | "offline" | "unauthorized") {
            return Err("ADB device state is invalid".to_string());
        }
        let serial = DeviceSerial::parse(serial.to_string())?;
        if !serials.insert(serial.clone()) {
            return Err("ADB device list contains a duplicate serial".to_string());
        }
        devices.push(AdbDevice {
            serial,
            state: state.to_string(),
        });
    }
    Ok(devices)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::operation_lifecycle::{DeviceError, OperationReport};
    use ed25519_dalek::{Signer, SigningKey};
    use std::collections::VecDeque;

    #[test]
    fn passive_observation_linux_failed_exit_does_not_copy_wide_invalid_stdout_into_an_error() {
        let root =
            std::env::temp_dir().join(format!("voboost-observe-failed-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let script = root.join("fake-adb.sh");
        std::fs::write(
            &script,
            "head -c 1048576 /dev/zero | tr '\\000' '\\377'\nexit 7\n",
        )
        .unwrap();
        let mut transport = LinuxAdbAuthority::test_shell(script).unwrap();
        let serial = DeviceSerial::parse("emulator-5588".to_string()).unwrap();
        let error = transport
            .execute_bounded(
                &serial,
                TransportOperation::Observe,
                None,
                Duration::from_secs(5),
            )
            .unwrap_err();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(error.len() < 128);
        assert!(error.contains("exit Some(7)"));
    }

    #[test]
    fn passive_observation_linux_large_stdout_does_not_widen_stderr_or_preallocate_the_budget() {
        let run = |script: &str| {
            run_bounded_with_stderr_limit(
                OsStr::new("/bin/sh"),
                &[OsString::from("-c"), OsString::from(script)],
                None,
                Duration::from_secs(5),
                crate::observe_core::MAX_WIRE_BYTES,
                64 * 1024,
            )
        };
        let small = run("printf ok; printf e >&2").unwrap();
        assert_eq!(small.stdout, b"ok");
        assert!(small.stdout.capacity() < 64 * 1024);
        assert!(small.stderr.capacity() < 64 * 1024);
        let error = run("printf ok; head -c 65537 /dev/zero >&2").unwrap_err();
        assert!(error.contains("exceeds its bound"));
    }

    #[derive(Default)]
    struct FakeTransport {
        operations: Vec<TransportOperation>,
        operation: Vec<u8>,
    }

    impl DeviceTransport for FakeTransport {
        fn execute(
            &mut self,
            _serial: &DeviceSerial,
            operation: TransportOperation,
            _input: Option<&mut (dyn Read + Send)>,
        ) -> Result<Vec<u8>, String> {
            self.operations.push(operation.clone());
            Ok(match operation {
                TransportOperation::InspectOperation => self.operation.clone(),
                TransportOperation::InspectInstalled => b"installed\n".to_vec(),
                _ => b"ok\n".to_vec(),
            })
        }
    }

    #[derive(Default)]
    struct FakeInstallTransport {
        devices: Vec<AdbDevice>,
        reports: VecDeque<Vec<u8>>,
        absence: Vec<u8>,
        boot_id: Vec<u8>,
        operations: Vec<TransportOperation>,
        prepared: Vec<String>,
        uploads: Vec<(StageFile, Vec<usize>)>,
        seal: Option<(String, Vec<String>)>,
        injected_errors: VecDeque<(TransportOperation, String)>,
        inspection_errors: VecDeque<Option<String>>,
        start_server_errors: VecDeque<String>,
        inspections: VecDeque<Vec<u8>>,
        admission_rejection: Option<String>,
        update_manifest: Vec<u8>,
    }

    impl DeviceTransport for FakeInstallTransport {
        fn admit_install(
            &mut self,
            serial: &DeviceSerial,
            _transaction: &str,
            _progress: &mut crate::progress::Progress,
        ) -> Result<Vec<u8>, InstallAdmissionFailure> {
            if let Some(error) = self.admission_rejection.take() {
                self.operations.push(TransportOperation::StartInstall);
                return Err(InstallAdmissionFailure::NotExecutable(error));
            }
            self.execute(serial, TransportOperation::StartInstall, None)
                .map_err(InstallAdmissionFailure::Uncertain)
        }

        fn execute(
            &mut self,
            _serial: &DeviceSerial,
            operation: TransportOperation,
            _input: Option<&mut (dyn Read + Send)>,
        ) -> Result<Vec<u8>, String> {
            self.operations.push(operation.clone());
            if self
                .injected_errors
                .front()
                .is_some_and(|(expected, _)| expected == &operation)
            {
                return Err(self.injected_errors.pop_front().unwrap().1);
            }
            if operation == TransportOperation::InspectOperation {
                if let Some(Some(error)) = self.inspection_errors.pop_front() {
                    return Err(error);
                }
                return self
                    .reports
                    .pop_front()
                    .ok_or_else(|| "fake operation report exhausted".to_string());
            }
            if let TransportOperation::ReapplyOfflineProduct {
                staged_transaction_id,
                ..
            } = &operation
            {
                self.reports.push_back(workflow_report(
                    "update",
                    "update-product-complete",
                    "complete",
                    staged_transaction_id,
                    "00000000-0000-0000-0000-000000000001",
                    0,
                ));
            }
            if operation == TransportOperation::ReadPolicySidecarBackup {
                return Ok(b"absent\n".to_vec());
            }
            if operation == TransportOperation::ObserveUninstallAbsence {
                return Ok(self.absence.clone());
            }
            if operation == TransportOperation::ReadBootId {
                return Ok(self.boot_id.clone());
            }
            if matches!(operation, TransportOperation::InspectPendingInstallStage(_)) {
                return Ok(b"absent\n".to_vec());
            }
            if operation == TransportOperation::InspectQnxApplicability {
                return Ok(b"ro.product.board=msmnile\nro.board.platform=msmnile\nro.hardware=ranchu\nro.build.product_3rdparty=\nro.build.product=f0505h\nro.product.device=f0505h\nro.build.version.release=9\nro.product.locale=zh-CN\n".to_vec());
            }
            if operation == TransportOperation::InspectInstalled {
                return self
                    .inspections
                    .pop_front()
                    .ok_or_else(|| "fake installed inspection exhausted".to_string());
            }
            if operation == TransportOperation::ReadUpdateManifest {
                return Ok(self.update_manifest.clone());
            }
            Ok(Vec::new())
        }

        fn pause(&mut self) {}

        fn pause_for(&mut self, _duration: Duration) {}
    }

    impl InstallTransport for FakeInstallTransport {
        fn start_server_bounded(&mut self, _remaining: Duration) -> Result<(), String> {
            self.start_server_errors.pop_front().map_or(Ok(()), Err)
        }

        fn list_devices(&mut self) -> Result<Vec<AdbDevice>, String> {
            Ok(self.devices.clone())
        }

        fn prepare_stage(
            &mut self,
            _serial: &DeviceSerial,
            transaction_id: &str,
        ) -> Result<(), String> {
            self.prepared.push(transaction_id.to_string());
            Ok(())
        }

        fn upload(
            &mut self,
            _serial: &DeviceSerial,
            file: &StageFile,
            reader: &mut (dyn Read + Send),
        ) -> Result<(), String> {
            let mut chunks = Vec::new();
            let mut size = 0_u64;
            let mut hasher = Sha256::new();
            let mut buffer = [0_u8; 64 * 1024];
            loop {
                let read = reader
                    .read(&mut buffer)
                    .map_err(|_| "fake upload read failed".to_string())?;
                if read == 0 {
                    break;
                }
                chunks.push(read);
                size += read as u64;
                hasher.update(&buffer[..read]);
            }
            if size != file.size || hex::encode(hasher.finalize()) != file.sha256 {
                return Err("fake upload identity mismatch".to_string());
            }
            self.uploads.push((file.clone(), chunks));
            Ok(())
        }

        fn seal_stage(
            &mut self,
            _serial: &DeviceSerial,
            transaction_id: &str,
            files: &[String],
            _bootstrap_size: u64,
            _bootstrap_sha256: &str,
        ) -> Result<(), String> {
            self.seal = Some((transaction_id.to_string(), files.to_vec()));
            Ok(())
        }
    }

    struct DeviceSequenceTransport {
        snapshots: VecDeque<Vec<AdbDevice>>,
        pauses: usize,
    }

    struct ReadinessTransport {
        inspections: VecDeque<Result<Vec<u8>, String>>,
        pauses: usize,
    }

    struct ObservationReconnectTransport {
        results: VecDeque<Result<Vec<u8>, String>>,
        operations: Vec<TransportOperation>,
        pauses: usize,
    }

    impl DeviceTransport for ObservationReconnectTransport {
        fn execute(
            &mut self,
            _serial: &DeviceSerial,
            operation: TransportOperation,
            _input: Option<&mut (dyn Read + Send)>,
        ) -> Result<Vec<u8>, String> {
            self.operations.push(operation);
            self.results
                .pop_front()
                .unwrap_or_else(|| Err("observation fixture exhausted".to_string()))
        }

        fn execute_bounded(
            &mut self,
            serial: &DeviceSerial,
            operation: TransportOperation,
            input: Option<&mut (dyn Read + Send)>,
            _remaining: Duration,
        ) -> Result<Vec<u8>, String> {
            self.execute(serial, operation, input)
        }

        fn pause(&mut self) {
            self.pauses += 1;
        }

        fn pause_for(&mut self, _duration: Duration) {
            self.pauses += 1;
        }
    }

    impl DeviceTransport for ReadinessTransport {
        fn execute(
            &mut self,
            _serial: &DeviceSerial,
            operation: TransportOperation,
            _input: Option<&mut (dyn Read + Send)>,
        ) -> Result<Vec<u8>, String> {
            match operation {
                TransportOperation::InspectOperation => {
                    Ok(b"{\"schemaVersion\":1,\"state\":\"absent\"}\n".to_vec())
                }
                TransportOperation::InspectInstalled => {
                    if self.inspections.len() > 1 {
                        self.inspections.pop_front().unwrap()
                    } else {
                        self.inspections
                            .front()
                            .cloned()
                            .unwrap_or_else(|| Err("inspection unavailable".to_string()))
                    }
                }
                _ => Ok(Vec::new()),
            }
        }

        fn pause(&mut self) {
            self.pauses += 1;
        }

        fn pause_for(&mut self, _duration: Duration) {
            self.pauses += 1;
        }
    }

    impl DeviceTransport for DeviceSequenceTransport {
        fn execute(
            &mut self,
            _serial: &DeviceSerial,
            _operation: TransportOperation,
            _input: Option<&mut (dyn Read + Send)>,
        ) -> Result<Vec<u8>, String> {
            unreachable!("device selection does not execute device operations")
        }

        fn pause(&mut self) {
            self.pauses += 1;
        }

        fn pause_for(&mut self, _duration: Duration) {
            self.pauses += 1;
        }
    }

    impl InstallTransport for DeviceSequenceTransport {
        fn list_devices(&mut self) -> Result<Vec<AdbDevice>, String> {
            Ok(if self.snapshots.len() > 1 {
                self.snapshots.pop_front().unwrap()
            } else {
                self.snapshots.front().cloned().unwrap_or_default()
            })
        }

        fn prepare_stage(
            &mut self,
            _serial: &DeviceSerial,
            _transaction_id: &str,
        ) -> Result<(), String> {
            unreachable!("device selection does not prepare staging")
        }

        fn upload(
            &mut self,
            _serial: &DeviceSerial,
            _file: &StageFile,
            _reader: &mut (dyn Read + Send),
        ) -> Result<(), String> {
            unreachable!("device selection does not upload")
        }

        fn seal_stage(
            &mut self,
            _serial: &DeviceSerial,
            _transaction_id: &str,
            _files: &[String],
            _bootstrap_size: u64,
            _bootstrap_sha256: &str,
        ) -> Result<(), String> {
            unreachable!("device selection does not seal staging")
        }
    }

    fn device(serial: &str, state: &str) -> AdbDevice {
        AdbDevice {
            serial: DeviceSerial::parse(serial.to_string()).unwrap(),
            state: state.to_string(),
        }
    }

    #[test]
    fn wait_budget_with_no_remaining_time_never_authorizes_io() {
        let zero = WaitBudget {
            deadline: Instant::now(),
        };
        assert!(zero.remaining().is_none());
        assert!(zero.pause().is_none());
        let expired = WaitBudget::expired_for_test();
        assert!(expired.remaining().is_none());
        assert!(expired.pause().is_none());
    }

    #[test]
    fn read_only_observation_reconnects_after_wait_root_and_read_failures() {
        let ok = || Ok(Vec::new());
        let absent = b"{\"schemaVersion\":1,\"state\":\"absent\"}\n".to_vec();
        let transport = ObservationReconnectTransport {
            results: VecDeque::from([
                Err("wait-device: offline".to_string()),
                ok(),
                Err("root: adbd restarting".to_string()),
                ok(),
                ok(),
                ok(),
                Err("inspect-operation exit 1: device offline".to_string()),
                ok(),
                ok(),
                ok(),
                Ok(absent.clone()),
            ]),
            operations: Vec::new(),
            pauses: 0,
        };
        let serial = DeviceSerial::parse("vehicle-1".to_string()).unwrap();
        let mut core = DeviceCore::new(transport);

        assert_eq!(core.observe_operation_bounded(&serial).unwrap(), absent);
        assert_eq!(core.transport.pauses, 3);
        assert_eq!(
            core.transport.operations.last(),
            Some(&TransportOperation::InspectOperation)
        );
    }

    #[test]
    fn read_only_observation_timeout_retains_last_transport_reason() {
        let transport = ObservationReconnectTransport {
            results: std::iter::repeat_with(|| Err("wait-device: still offline".to_string()))
                .take(DEVICE_WAIT_ATTEMPTS)
                .collect(),
            operations: Vec::new(),
            pauses: 0,
        };
        let serial = DeviceSerial::parse("vehicle-1".to_string()).unwrap();
        let mut core = DeviceCore::new(transport);

        let error = core.observe_operation_bounded(&serial).unwrap_err();
        assert!(error.contains("operation observation reconnect deadline expired"));
        assert!(error.contains("wait-device: still offline"));
        assert_eq!(core.transport.pauses, DEVICE_WAIT_ATTEMPTS - 1);
        assert!(core
            .transport
            .operations
            .iter()
            .all(|operation| *operation == TransportOperation::WaitForDevice));
    }

    #[test]
    fn successful_transport_with_malformed_observation_fails_without_retry() {
        let transport = ObservationReconnectTransport {
            results: VecDeque::from([
                Ok(Vec::new()),
                Ok(Vec::new()),
                Ok(Vec::new()),
                Ok(b"not canonical operation json\n".to_vec()),
            ]),
            operations: Vec::new(),
            pauses: 0,
        };
        let serial = DeviceSerial::parse("vehicle-1".to_string()).unwrap();
        let mut core = DeviceCore::new(transport);

        assert!(core.restore(&serial).unwrap_err().contains("operation"));
        assert_eq!(core.transport.operations.len(), 4);
        assert_eq!(core.transport.pauses, 0);
    }

    #[test]
    fn read_only_reconnect_rejects_mutating_operation_before_transport() {
        let transport = ObservationReconnectTransport {
            results: VecDeque::new(),
            operations: Vec::new(),
            pauses: 0,
        };
        let serial = DeviceSerial::parse("vehicle-1".to_string()).unwrap();
        let mut core = DeviceCore::new(transport);

        assert_eq!(
            core.read_only_operation_bounded(&serial, TransportOperation::StartRestore)
                .unwrap_err(),
            "operation is not authorized for read-only reconnect"
        );
        assert!(core.transport.operations.is_empty());
    }

    #[test]
    fn selected_device_waits_through_missing_offline_and_unauthorized_until_ready() {
        let transport = DeviceSequenceTransport {
            snapshots: VecDeque::from([
                vec![],
                vec![device("vehicle-1", "offline")],
                vec![device("vehicle-1", "unauthorized")],
                vec![device("vehicle-1", "device")],
            ]),
            pauses: 0,
        };
        let mut core = DeviceCore::new(transport);
        assert_eq!(
            core.select_device(Some("vehicle-1".to_string())).unwrap(),
            DeviceSerial::parse("vehicle-1".to_string()).unwrap()
        );
        assert_eq!(core.transport.pauses, 3);
    }

    #[test]
    fn selected_device_never_substitutes_another_authorized_serial() {
        let transport = DeviceSequenceTransport {
            snapshots: VecDeque::from([
                vec![device("vehicle-2", "device")],
                vec![device("vehicle-2", "device"), device("vehicle-1", "device")],
            ]),
            pauses: 0,
        };
        let mut core = DeviceCore::new(transport);
        assert_eq!(
            core.select_device(Some("vehicle-1".to_string())).unwrap(),
            DeviceSerial::parse("vehicle-1".to_string()).unwrap()
        );
        assert_eq!(core.transport.pauses, 1);
    }

    #[test]
    fn selected_device_timeout_is_bounded_and_preserves_the_existing_error() {
        let transport = DeviceSequenceTransport {
            snapshots: VecDeque::from([vec![device("vehicle-2", "device")]]),
            pauses: 0,
        };
        let mut core = DeviceCore::new(transport);
        assert_eq!(
            core.select_device(Some("vehicle-1".to_string()))
                .unwrap_err(),
            "selected device is not connected and authorized"
        );
        assert_eq!(core.transport.pauses, DEVICE_WAIT_ATTEMPTS - 1);
    }

    #[test]
    fn device_selection_rejects_invalid_serial_early_and_keeps_multiple_behavior() {
        let transport = DeviceSequenceTransport {
            snapshots: VecDeque::from([vec![
                device("vehicle-1", "device"),
                device("vehicle-2", "device"),
            ]]),
            pauses: 0,
        };
        let mut core = DeviceCore::new(transport);
        assert_eq!(
            core.select_device(Some("../vehicle".to_string()))
                .unwrap_err(),
            "invalid device serial"
        );
        assert_eq!(core.transport.snapshots.len(), 1);
        assert_eq!(
            core.select_device(None).unwrap_err(),
            "multiple devices are connected; select one device"
        );
        assert_eq!(core.transport.pauses, 0);
    }

    fn healthy_probe(version: &str) -> Vec<u8> {
        String::from_utf8(include_bytes!("../tests/fixtures/wire/installed-healthy.json").to_vec())
            .unwrap()
            .replace("1.0.0-beta1", version)
            .into_bytes()
    }

    #[test]
    fn readiness_wait_retries_absent_stale_and_transport_failure_until_healthy() {
        let serial = DeviceSerial::parse("vehicle-1".to_string()).unwrap();
        let transport = ReadinessTransport {
            inspections: VecDeque::from([
                Ok(b"{\"schemaVersion\":1,\"installed\":false}\n".to_vec()),
                Err("device temporarily offline".to_string()),
                Ok(healthy_probe("0.9.0")),
                Ok(healthy_probe(env!("VOBOOST_PRODUCT_VERSION"))),
            ]),
            pauses: 0,
        };
        let mut core = DeviceCore::new(transport);
        assert_eq!(
            core.wait_until_ready(
                &serial,
                Some(env!("VOBOOST_PRODUCT_VERSION")),
                env!("VOBOOST_PRODUCT_VERSION")
            )
            .unwrap(),
            env!("VOBOOST_PRODUCT_VERSION")
        );
        assert_eq!(core.transport.pauses, 3);
    }

    #[test]
    fn readiness_wait_times_out_on_degraded_and_install_rejects_foreign_release() {
        let serial = DeviceSerial::parse("vehicle-1".to_string()).unwrap();
        let degraded = String::from_utf8(healthy_probe(env!("VOBOOST_PRODUCT_VERSION")))
            .unwrap()
            .replace("\"health\":\"healthy\"", "\"health\":\"degraded\"")
            .into_bytes();
        let transport = ReadinessTransport {
            inspections: VecDeque::from([Ok(degraded)]),
            pauses: 0,
        };
        let mut core = DeviceCore::new(transport);
        assert_eq!(
            core.wait_until_ready(
                &serial,
                Some(env!("VOBOOST_PRODUCT_VERSION")),
                env!("VOBOOST_PRODUCT_VERSION")
            )
            .unwrap_err(),
            "device operation completed, but readiness was not confirmed: installed health is degraded"
        );
        assert_eq!(core.transport.pauses, DEVICE_WAIT_ATTEMPTS - 1);
        assert!(!installed_ready(
            "0.9.0",
            Health::Healthy,
            DaemonStatus::Running,
            None,
            Some(env!("VOBOOST_PRODUCT_VERSION"))
        ));
        assert!(installed_ready(
            "0.9.0",
            Health::Healthy,
            DaemonStatus::Running,
            None,
            None
        ));
        assert_eq!(
            readiness_reason(
                "0.9.0",
                Health::Healthy,
                DaemonStatus::Running,
                None,
                Some(env!("VOBOOST_PRODUCT_VERSION"))
            ),
            format!(
                "installed version 0.9.0 does not match packaged release {}",
                env!("VOBOOST_PRODUCT_VERSION")
            )
        );
    }

    /// A held product is installed and running: a completed operation reaches
    /// readiness at once, while a stopped or foreign product still does not.
    #[test]
    fn readiness_wait_accepts_a_paused_product_of_the_requested_release() {
        let serial = DeviceSerial::parse("vehicle-1".to_string()).unwrap();
        let paused = String::from_utf8(healthy_probe(env!("VOBOOST_PRODUCT_VERSION")))
            .unwrap()
            .replace("\"health\":\"healthy\"", "\"health\":\"paused\"")
            .into_bytes();
        let transport = ReadinessTransport {
            inspections: VecDeque::from([Ok(paused)]),
            pauses: 0,
        };
        let mut core = DeviceCore::new(transport);
        assert_eq!(
            core.wait_until_ready(
                &serial,
                Some(env!("VOBOOST_PRODUCT_VERSION")),
                env!("VOBOOST_PRODUCT_VERSION")
            )
            .unwrap(),
            env!("VOBOOST_PRODUCT_VERSION")
        );
        assert_eq!(core.transport.pauses, 0);
        assert!(!installed_ready(
            "0.9.0",
            Health::Paused,
            DaemonStatus::Running,
            None,
            Some(env!("VOBOOST_PRODUCT_VERSION"))
        ));
        assert!(!installed_ready(
            env!("VOBOOST_PRODUCT_VERSION"),
            Health::Paused,
            DaemonStatus::Stopped,
            None,
            None
        ));
        assert_eq!(
            readiness_reason(
                env!("VOBOOST_PRODUCT_VERSION"),
                Health::Paused,
                DaemonStatus::Stopped,
                None,
                None
            ),
            "daemon status is stopped"
        );
    }

    /// The Linux core path checks the installed state, sends one fixed owner
    /// request and accepts only the matching canonical confirmation.
    #[test]
    fn set_injection_admission_sends_one_owner_request_and_confirms_it() {
        let dir = std::env::temp_dir().join(format!(
            "voboost-injection-admission-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let probe = dir.join("probe.json");
        std::fs::write(&probe, installed_probe_bytes(Some(&"a".repeat(64)))).unwrap();
        let script = dir.join("fake-adb.sh");
        std::fs::write(
            &script,
            r#"#!/bin/sh
set -eu
cd "${0%/*}"
test "$1" = -s && test "$2" = vehicle-1
case "$3" in
  wait-for-device|root) exit 0;;
  shell) ;;
  *) exit 91;;
esac
case "$*" in
  *--inspect-installed*) cat probe.json;;
  *operation.json*) printf '%s\n' '{"schemaVersion":1,"state":"absent"}';;
  *--request-injection-pause*|*--request-injection-resume*)
    # The authority quotes the whole script for the device shell.
    request=${6#\'}; printf '%s\n' "${request%\'}" >> requests
    case "$request" in
      *--request-injection-pause*) printf '%s\n' '{"schemaVersion":1,"operation":"injection-admission","requested":"paused","confirmed":"paused","installedVersion":"1.0.0-beta1"}';;
      *) printf '%s\n' '{"schemaVersion":1,"operation":"injection-admission","requested":"open","confirmed":"open","installedVersion":"1.0.0-beta1"}';;
    esac;;
  *) printf '%s\n' "$*" >> unexpected; exit 92;;
esac
"#,
        )
        .unwrap();
        let transport = LinuxAdbAuthority::test_shell(script).unwrap();
        let serial = DeviceSerial::parse("vehicle-1".into()).unwrap();
        let mut core = DeviceCore::new(transport);
        assert_eq!(
            core.set_injection_admission(&serial, true, "1.0.0-beta1")
                .unwrap(),
            "1.0.0-beta1"
        );
        let held = String::from_utf8(installed_probe_bytes(Some(&"a".repeat(64))))
            .unwrap()
            .replace("\"health\":\"healthy\"", "\"health\":\"paused\"")
            .into_bytes();
        std::fs::write(&probe, &held).unwrap();
        assert_eq!(
            core.set_injection_admission(&serial, false, "1.0.0-beta1")
                .unwrap(),
            "1.0.0-beta1"
        );
        let requests = std::fs::read_to_string(dir.join("requests")).unwrap();
        assert_eq!(
            requests,
            "exec /data/voboost/voboost-daemon --request-injection-pause\n\
             exec /data/voboost/voboost-daemon --request-injection-resume\n"
        );
        // A degraded product does not authorize the request: nothing is sent.
        std::fs::write(
            &probe,
            String::from_utf8(installed_probe_bytes(Some(&"a".repeat(64))))
                .unwrap()
                .replace("\"health\":\"healthy\"", "\"health\":\"degraded\"")
                .replace(
                    "\"recoveryStatus\":\"managed\"",
                    "\"recoveryStatus\":\"recoverable\"",
                ),
        )
        .unwrap();
        assert_eq!(
            core.set_injection_admission(&serial, true, "1.0.0-beta1")
                .unwrap_err(),
            "installed health does not authorize injection-admission changes"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("requests")).unwrap(),
            requests
        );
        assert!(!requests.contains("voboost-inject"));
        assert!(!dir.join("unexpected").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn operation_bytes(report: &OperationReport) -> Vec<u8> {
        let mut bytes = serde_json::to_vec(report).unwrap();
        bytes.push(b'\n');
        bytes
    }

    fn workflow_report(
        operation: &str,
        phase: &str,
        outcome: &str,
        transaction_id: &str,
        boot: &str,
        reboot_count: u32,
    ) -> Vec<u8> {
        operation_bytes(&OperationReport {
            schema_version: 1,
            operation: operation.to_string(),
            transaction_id: transaction_id.to_string(),
            journal: format!(
                "recovery/{transaction_id}/{}",
                crate::operation_lifecycle::journal_basename(operation).unwrap()
            ),
            phase: phase.to_string(),
            outcome: outcome.to_string(),
            reboot_count,
            boot_id: boot.to_string(),
            status_sequence: operation_status_sequence(operation, phase, outcome).unwrap(),
            journal_sha256: "b".repeat(64),
            error: (outcome == "failed").then(|| DeviceError {
                code: format!("{operation}-failed"),
                message: "fixture failure".to_string(),
            }),
            installed_apk: None,
        })
    }

    #[test]
    fn observation_can_wait_beyond_ninety_six_polls_without_readmitting() {
        let transaction = "3".repeat(64);
        let first = "00000000-0000-0000-0000-000000000001";
        let final_boot = "00000000-0000-0000-0000-000000000003";
        let running = workflow_report(
            "restore",
            "restore-prepare",
            "running",
            &transaction,
            first,
            0,
        );
        let mut reports = VecDeque::from(vec![running; 130]);
        reports.push_back(workflow_report(
            "restore",
            "restore-complete",
            "complete",
            &transaction,
            final_boot,
            2,
        ));
        let mut core = DeviceCore::new(FakeInstallTransport {
            admission_rejection: None,
            reports,
            ..Default::default()
        });
        let serial = DeviceSerial::parse("vehicle-1".into()).unwrap();
        assert_eq!(core.restore(&serial).unwrap(), transaction);
        assert!(!core
            .transport
            .operations
            .contains(&TransportOperation::StartRestore));
        assert!(
            core.transport
                .operations
                .iter()
                .filter(|op| **op == TransportOperation::InspectOperation)
                .count()
                > 96
        );
    }

    struct EmergencyTransport {
        operations: Vec<TransportOperation>,
        cleaned: bool,
        rebooted: bool,
        fail_cleanup: bool,
        missing_daemon: bool,
    }

    impl DeviceTransport for EmergencyTransport {
        fn execute(
            &mut self,
            _serial: &DeviceSerial,
            operation: TransportOperation,
            _input: Option<&mut (dyn Read + Send)>,
        ) -> Result<Vec<u8>, String> {
            self.operations.push(operation.clone());
            match operation {
                TransportOperation::InspectOperation => {
                    Ok(b"{\"schemaVersion\":1,\"state\":\"absent\"}\n".to_vec())
                }
                TransportOperation::InspectInstalled if self.missing_daemon => {
                    Err("Installed daemon is missing".into())
                }
                TransportOperation::InspectInstalled => {
                    Ok(b"{\"schemaVersion\":1,\"installed\":false}\n".to_vec())
                }
                TransportOperation::ReadBootId => Ok(format!(
                    "00000000-0000-0000-0000-00000000000{}\n",
                    if self.rebooted { 2 } else { 1 }
                )
                .into_bytes()),
                TransportOperation::PrepareIconCacheRecovery => {
                    Ok(br#"{"schemaVersion":1,"needsReboot":false}"#.to_vec())
                }
                TransportOperation::EmergencyUninstall if self.fail_cleanup => {
                    Err("Pristine policy backup is corrupt".into())
                }
                TransportOperation::EmergencyUninstall => {
                    self.cleaned = true;
                    Ok(Vec::new())
                }
                TransportOperation::ReadBootPolicyInputs => {
                    Err("unexpected stock CIL capture".into())
                }
                TransportOperation::ReadPolicySidecarBackup => Ok(b"absent\n".to_vec()),
                TransportOperation::Reboot => {
                    self.rebooted = true;
                    Ok(Vec::new())
                }
                TransportOperation::ObserveUninstallAbsence
                | TransportOperation::ObserveEmergencyUninstallAbsence => {
                    let mut document: UninstallAbsence = serde_json::from_slice(include_bytes!(
                        "../tests/fixtures/wire/uninstall-absence.json"
                    ))
                    .unwrap();
                    document.boot_id = format!(
                        "00000000-0000-0000-0000-00000000000{}",
                        if self.rebooted { 2 } else { 1 }
                    );
                    if !self.cleaned {
                        document.checks[2].absent = false;
                    }
                    let mut bytes = serde_json::to_vec(&document).unwrap();
                    bytes.push(b'\n');
                    Ok(bytes)
                }
                _ => Ok(Vec::new()),
            }
        }
        fn pause_for(&mut self, _duration: Duration) {}
    }

    #[test]
    fn uninstall_recovers_missing_daemon_and_orphan_hook_with_one_verified_emergency_boot() {
        for missing_daemon in [true, false] {
            let transport = EmergencyTransport {
                operations: Vec::new(),
                cleaned: false,
                rebooted: false,
                fail_cleanup: false,
                missing_daemon,
            };
            let mut core = DeviceCore::new(transport);
            let serial = DeviceSerial::parse("vehicle-1".into()).unwrap();
            let outcome = core.uninstall(&serial, "1.0.0-beta1").unwrap();
            let UninstallOutcome::EmergencyRemoval(proof) = outcome else {
                panic!("expected emergency proof")
            };
            assert_eq!(proof.state, "emergency-removed");
            assert_eq!(proof.checks.len(), ABSENCE_CHECKS.len());
            let operations = &core.transport.operations;
            let remount = operations
                .iter()
                .position(|op| *op == TransportOperation::Remount)
                .unwrap();
            let relax = operations
                .iter()
                .position(|op| *op == TransportOperation::RelaxSelinux)
                .unwrap();
            let cleanup = operations
                .iter()
                .position(|op| *op == TransportOperation::EmergencyUninstall)
                .unwrap();
            let enforce = operations
                .iter()
                .position(|op| *op == TransportOperation::EnforceSelinux)
                .unwrap();
            assert!(remount < relax && relax < cleanup && cleanup < enforce);
            assert_eq!(
                operations
                    .iter()
                    .filter(|op| **op == TransportOperation::Reboot)
                    .count(),
                1
            );
            assert!(!operations.contains(&TransportOperation::RequestUninstall));
        }
    }

    #[test]
    fn failed_emergency_cleanup_restores_enforcing_and_never_reboots() {
        let transport = EmergencyTransport {
            operations: Vec::new(),
            cleaned: false,
            rebooted: false,
            fail_cleanup: true,
            missing_daemon: true,
        };
        let mut core = DeviceCore::new(transport);
        let serial = DeviceSerial::parse("vehicle-1".into()).unwrap();
        let error = core.uninstall(&serial, "1.0.0-beta1").unwrap_err();
        assert!(error.contains("Pristine policy backup is corrupt"));
        assert_eq!(
            core.transport.operations.last(),
            Some(&TransportOperation::EnforceSelinux)
        );
        assert!(!core
            .transport
            .operations
            .contains(&TransportOperation::Reboot));
    }

    fn log_stream(records: &[u8], context: &[u8]) -> Vec<u8> {
        let header = serde_json::to_vec(&serde_json::json!({
            "schemaVersion": 1,
            "recordsLength": records.len(),
            "contextLength": context.len()
        }))
        .unwrap();
        let payload = [records, context].concat();
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"VBOOSTLOG1");
        bytes.push(1);
        bytes.extend_from_slice(&(header.len() as u32).to_be_bytes());
        bytes.extend_from_slice(&(payload.len() as u64).to_be_bytes());
        bytes.extend_from_slice(&Sha256::digest(&payload));
        bytes.extend(header);
        bytes.extend(payload);
        bytes
    }

    fn test_product() -> (
        std::path::PathBuf,
        crate::product_core::VerifiedProduct<crate::product_core::DirectoryArtifactSource>,
    ) {
        use std::sync::atomic::{AtomicUsize, Ordering};

        static NEXT_FIXTURE_ID: AtomicUsize = AtomicUsize::new(0);
        let fixture_id = NEXT_FIXTURE_ID.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "voboost-device-core-product-{}-{}-{fixture_id}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let mut manifest = crate::product_core::Manifest::parse(include_bytes!(
            "../../../voboost/release/fixtures/voboost/valid/minimal.json"
        ))
        .unwrap();
        let module = manifest.artifact("agent-settings.dex").unwrap().clone();
        for index in 0..50 {
            let mut artifact = module.clone();
            artifact.file = format!("agent-t{index:03}.dex");
            manifest.artifacts.push(artifact);
        }
        manifest.artifacts.sort_by(|left, right| {
            left.role
                .cmp(&right.role)
                .then_with(|| left.file.cmp(&right.file))
        });
        manifest.validate().unwrap();
        for artifact in &mut manifest.artifacts {
            let bytes = if artifact.file == "voboost-app.apk" {
                vec![0x51; 70 * 1024]
            } else {
                format!("artifact:{}", artifact.file).into_bytes()
            };
            std::fs::write(root.join(&artifact.file), &bytes).unwrap();
            artifact.size = bytes.len() as u64;
            artifact.sha256 = hex::encode(Sha256::digest(&bytes));
        }
        let mut manifest_bytes = serde_json::to_vec(&manifest).unwrap();
        manifest_bytes.push(b'\n');
        let key = SigningKey::from_bytes(&[71; 32]);
        std::fs::write(
            root.join(crate::product_core::MANIFEST_NAME),
            &manifest_bytes,
        )
        .unwrap();
        std::fs::write(
            root.join(crate::product_core::MANIFEST_SIGNATURE_NAME),
            key.sign(&manifest_bytes).to_bytes(),
        )
        .unwrap();
        let product = crate::product_core::VerifiedProduct::open(
            crate::product_core::DirectoryArtifactSource::new(root.clone()).unwrap(),
            key.verifying_key().as_bytes(),
        )
        .unwrap();
        (root, product)
    }

    fn installed_probe_bytes(manifest_sha256: Option<&str>) -> Vec<u8> {
        let probe = InstalledProbe {
            schema_version: 1,
            installed: true,
            installed_version: Some("1.0.0-beta1".to_string()),
            health: Some(Health::Healthy),
            startup_mode: Some(StartupMode::Interface),
            daemon_status: Some(DaemonStatus::Running),
            active_generation: Some("77".repeat(32)),
            manifest_sha256: manifest_sha256.map(str::to_string),
            last_operation: None,
            recovery_status: Some(RecoveryStatus::Managed),
            startup_control_available: Some(true),
            logs_available: Some(true),
            upgrade_compatible: Some(true),
            diagnostic: None,
        };
        let mut bytes = serde_json::to_vec(&probe).unwrap();
        bytes.push(b'\n');
        bytes
    }

    #[test]
    fn serial_and_path_candidate_surfaces_are_closed_and_bounded() {
        assert_eq!(
            DeviceSerial::parse("device-1:5555".into())
                .unwrap()
                .as_str(),
            "device-1:5555"
        );
        for invalid in ["", "../device", "device name", "device/one"] {
            assert!(DeviceSerial::parse(invalid.into()).is_err());
        }
        let candidates = adb_path_candidates(Some(OsStr::new("/opt/sdk/bin:/usr/bin"))).unwrap();
        assert_eq!(candidates[0], PathBuf::from("/opt/sdk/bin/adb"));
        assert_eq!(candidates[1], PathBuf::from("/usr/bin/adb"));
        assert!(adb_path_candidates(Some(OsStr::new("relative:/usr/bin"))).is_err());
        let excessive = std::iter::repeat_n("/usr/bin", 33)
            .collect::<Vec<_>>()
            .join(":");
        assert!(adb_path_candidates(Some(OsStr::new(&excessive))).is_err());

        let devices = parse_devices(
            b"List of devices attached\nvehicle-1 device product:voyah model:Free\nvehicle-2 unauthorized\n",
        )
        .unwrap();
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[0].serial.as_str(), "vehicle-1");
        assert_eq!(devices[1].state, "unauthorized");
        assert!(parse_devices(b"List of devices attached\nvehicle-1 device").is_err());
        assert!(
            parse_devices(b"List of devices attached\nvehicle-1 device\nvehicle-1 device\n")
                .is_err()
        );
    }

    #[cfg(unix)]
    #[test]
    fn bounded_reader_joins_after_direct_child_exit_dont_outlive_the_deadline() {
        // A descendant holding the inherited pipe keeps the stdout reader
        // blocked after the direct child exits. The supervisor must not let
        // the joins outlive the configured deadline: the pipe readers are
        // aborted and the returned output reflects the partial capture.
        let started = Instant::now();
        let result = run_bounded(
            OsStr::new("/bin/sh"),
            &[OsString::from("-c"), OsString::from("sleep 0.35 & exit 0")],
            None,
            Duration::from_millis(20),
            1024,
        );
        let elapsed = started.elapsed();
        assert!(
            elapsed < Duration::from_millis(250),
            "pipe reader join outlived the deadline: {elapsed:?}"
        );
        // The direct child exited by itself, but the descendant keeps the
        // capture incomplete past the deadline — the supervisor fails closed
        // with an explicit bounded-reader error instead of silently dropping
        // output or hanging on the join.
        let reason = result.unwrap_err();
        assert_eq!(
            reason,
            "supervised stdout reader did not finish by the deadline"
        );
    }

    #[cfg(unix)]
    #[test]
    fn bounded_supervisor_reaps_timeout_and_rejects_output_overflow() {
        let timeout = run_bounded(
            OsStr::new("/bin/sh"),
            &[OsString::from("-c"), OsString::from("sleep 30")],
            None,
            Duration::from_millis(25),
            64,
        )
        .unwrap_err();
        assert!(timeout.contains("timed out") && timeout.contains("reaped"));

        let overflow = run_bounded(
            OsStr::new("/bin/sh"),
            &[OsString::from("-c"), OsString::from("printf 12345")],
            None,
            Duration::from_secs(1),
            4,
        )
        .unwrap_err();
        assert!(overflow.contains("exceeds"));

        let started = Instant::now();
        let mut input = std::io::Cursor::new(vec![0_u8; 4 * 1024 * 1024]);
        let blocked = run_bounded(
            OsStr::new("/bin/sh"),
            &[OsString::from("-c"), OsString::from("sleep 30")],
            Some(&mut input),
            Duration::from_millis(25),
            64,
        )
        .unwrap_err();
        assert!(blocked.contains("timed out") && blocked.contains("reaped"));
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[cfg(unix)]
    #[test]
    fn diagnostics_resume_read_without_daemon_or_mutation() {
        use crate::log_core::DiagnosticCompleteness;
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!(
            ".diagnostics-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&dir).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                std::fs::remove_dir_all(&self.0).unwrap();
            }
        }
        let _cleanup = Cleanup(dir.clone());
        let script = dir.join("adb.sh");
        let progress = b"{\"phase\":\"apply\",\"password\":\"guest-secret\"}\n";
        std::fs::write(dir.join("progress.jsonl"), progress).unwrap();
        std::fs::write(
            &script,
            r#"#!/bin/sh
set -eu
cd "${0%/*}"
test "$1" = -s && test "$2" = vehicle-1
printf '%s\n' "$3" >> commands
case "$3" in
  root) touch rooted; printf 'adb: device offline\n' >&2; exit 1;;
  wait-for-device) exit 0;;
  shell) test "$4" = -T && test "$5" = sh && test "$6" = -c;;
  *) exit 91;;
esac
header=$(printf '%s\n' "$7" | head -n 1)
case "$header" in
  *diagnostic_source=*) ;;
  *) exit 92;;
esac
printf '%s\n' "$header" >> reads
uid=2000
test ! -e rooted || uid=0
printf 'BOOT 00000000-0000-0000-0000-000000000001 UID %s\n' "$uid"
case "$header" in
  *identity*) printf '\nEND ok\n';;
  *logcat*) test ! -e rooted; printf 'early logcat\n\nEND exit-0\n';;
  *android-state*) test ! -e rooted; printf 'Enforcing\n\nEND exit-0\n';;
  *kernel*) printf 'kernel evidence\n\nEND exit-0\n';;
  *install-progress*)
    test "$uid" = 0
    if test ! -e interrupted; then
      touch interrupted
      printf 'FILE install-progress.jsonl 42\n{"phase":'
      printf 'adb: device offline\n' >&2
      exit 1
    fi
    printf 'FILE install-progress.jsonl %s\n' "$(wc -c < progress.jsonl | tr -d ' ')"
    cat progress.jsonl
    printf '\nFILE-END\n\nEND ok\n';;
  *status*) printf 'ERROR status.json permission-denied\n\nEND ok\n';;
  *) printf '\nEND absent\n';;
esac
"#,
        )
        .unwrap();
        let transport = LinuxAdbAuthority::test_shell(script).unwrap();
        let serial = DeviceSerial::parse("vehicle-1".into()).unwrap();
        let result = DeviceCore::new(transport)
            .collect_diagnostics(&serial, serde_json::json!([{"message":"host snapshot"}]))
            .save(&dir)
            .unwrap();
        assert_eq!(result.completeness, DiagnosticCompleteness::Partial);
        assert_eq!(
            result.issues,
            ["status (permission-denied: status.json (permission-denied))"]
        );
        let output = Command::new("/usr/bin/tar")
            .args(["-xOf", &result.path, "context.json"])
            .output()
            .unwrap();
        assert!(output.status.success());
        let context: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        let bundle = &context["diagnosticBundle"];
        assert_eq!(bundle["completeness"], "partial");
        assert_eq!(
            bundle["installerCurrentSession"][0]["message"],
            "host snapshot"
        );
        let sources = bundle["sources"].as_array().unwrap();
        let install = sources
            .iter()
            .rev()
            .find(|source| source["source"] == "install-progress")
            .unwrap();
        assert!(sources.iter().any(|source| {
            source["source"] == "install-progress" && source["reason"] == "adb-disconnected"
        }));
        assert_eq!(install["status"], "collected");
        assert_eq!(install["errors"][0], "adb-disconnected");
        assert_eq!(install["evidence"][0]["phase"], "apply");
        assert!(!String::from_utf8(output.stdout)
            .unwrap()
            .contains("guest-secret"));
        let commands = std::fs::read_to_string(dir.join("commands")).unwrap();
        assert_eq!(commands.lines().filter(|line| *line == "root").count(), 1);
        assert_eq!(
            commands
                .lines()
                .filter(|line| *line == "wait-for-device")
                .count(),
            2
        );
        assert!(commands
            .lines()
            .all(|line| matches!(line, "root" | "wait-for-device" | "shell")));
        let reads = std::fs::read_to_string(dir.join("reads")).unwrap();
        assert_eq!(
            reads
                .lines()
                .filter(|line| line.contains("install-progress"))
                .count(),
            2
        );
        assert_eq!(std::fs::read(dir.join("progress.jsonl")).unwrap(), progress);
        assert!(!dir.join("voboost-daemon").exists());
    }

    #[test]
    fn download_logs_roots_adbd_before_export_and_stops_on_preparation_failure() {
        struct RootedLogs {
            operations: Vec<TransportOperation>,
            fail_at: Option<usize>,
        }
        impl DeviceTransport for RootedLogs {
            fn execute(
                &mut self,
                serial: &DeviceSerial,
                operation: TransportOperation,
                _input: Option<&mut (dyn Read + Send)>,
            ) -> Result<Vec<u8>, String> {
                assert_eq!(serial.as_str(), "vehicle-1");
                self.operations.push(operation);
                if self.fail_at == Some(self.operations.len()) {
                    return Err("root channel unavailable".into());
                }
                Ok(Vec::new())
            }
        }
        let serial = DeviceSerial::parse("vehicle-1".into()).unwrap();
        let expected = vec![
            TransportOperation::WaitForDevice,
            TransportOperation::Root,
            TransportOperation::WaitForDevice,
            TransportOperation::DownloadLogs,
        ];
        for fail_at in [None, Some(1), Some(2), Some(3)] {
            let mut core = DeviceCore::new(RootedLogs {
                operations: Vec::new(),
                fail_at,
            });
            let result = core.download_logs(&serial);
            assert_eq!(result.is_err(), fail_at.is_some());
            let count = fail_at.unwrap_or(expected.len());
            assert_eq!(core.transport.operations, expected[..count]);
        }
        for fail_at in [2, 4] {
            let mut core = DeviceCore::new(RootedLogs {
                operations: Vec::new(),
                fail_at: Some(fail_at),
            });
            let preparation = core.prepare_log_download(&serial);
            let prepared = preparation.is_ok();
            let product = preparation.and_then(|_| core.download_log_stream(&serial));
            assert!(product.is_err());
            core.diagnostic_bundle(&serial, prepared).unwrap();
            let expected = if fail_at == 4 {
                TransportOperation::PrivilegedDiagnosticBundle
            } else {
                TransportOperation::DiagnosticBundle
            };
            assert_eq!(core.transport.operations.last(), Some(&expected));
        }
    }

    #[test]
    fn typed_transport_routes_inspection_management_restore_logs_and_uninstall() {
        let serial = DeviceSerial::parse("vehicle-1".into()).unwrap();
        let transport = FakeTransport {
            operation: b"{\"schemaVersion\":1,\"state\":\"absent\"}\n".to_vec(),
            ..FakeTransport::default()
        };
        let mut core = DeviceCore::new(transport);
        assert_eq!(core.inspect(&serial).unwrap(), b"installed\n");
        core.request_startup_mode(&serial, StartupMode::Hidden)
            .unwrap();
        core.request_restore(&serial).unwrap();
        core.download_logs(&serial).unwrap();
        core.request_uninstall(&serial).unwrap();
        assert_eq!(
            core.transport.operations,
            [
                TransportOperation::WaitForDevice,
                TransportOperation::Root,
                TransportOperation::WaitForDevice,
                TransportOperation::InspectOperation,
                TransportOperation::InspectInstalled,
                TransportOperation::RequestStartupMode(StartupMode::Hidden),
                TransportOperation::StartRestore,
                TransportOperation::WaitForDevice,
                TransportOperation::Root,
                TransportOperation::WaitForDevice,
                TransportOperation::DownloadLogs,
                TransportOperation::RequestUninstall,
            ]
        );
    }

    #[test]
    fn shared_installed_probe_classifies_health_versions_and_closed_actions() {
        let healthy_bytes = String::from_utf8(
            include_bytes!("../tests/fixtures/wire/installed-healthy.json").to_vec(),
        )
        .unwrap()
        .replace("1.0.0-beta1", "0.9.0")
        .into_bytes();
        let healthy =
            installed_state(&healthy_bytes, env!("VOBOOST_PRODUCT_VERSION"), None).unwrap();
        let InstalledState::Management {
            health,
            version_relation,
            actions,
            ..
        } = healthy
        else {
            panic!("healthy fixture did not reach management")
        };
        assert_eq!(health, Health::Healthy);
        assert_eq!(version_relation, VersionRelation::Newer);
        assert!(actions.startup_mode && actions.restore && actions.logs && actions.uninstall);

        let unknown = installed_state(
            include_bytes!("../tests/fixtures/wire/installed-unknown-no-version.json"),
            env!("VOBOOST_PRODUCT_VERSION"),
            None,
        )
        .unwrap();
        assert!(matches!(
            unknown,
            InstalledState::Unknown {
                logs_available: true,
                ..
            }
        ));
        let unavailable_manifest = b"{\"schemaVersion\":1,\"installed\":true,\"health\":\"unknown\",\"startupMode\":\"none\",\"daemonStatus\":\"unknown\",\"recoveryStatus\":\"unknown\",\"startupControlAvailable\":false,\"logsAvailable\":true,\"upgradeCompatible\":false,\"diagnostic\":\"signed manifest is unavailable\"}\n";
        assert!(matches!(
            installed_state(unavailable_manifest, env!("VOBOOST_PRODUCT_VERSION"), None).unwrap(),
            InstalledState::Unknown { .. }
        ));
        let hostile = [b"{\"extra\":true,".as_slice(), &healthy_bytes[1..]].concat();
        assert!(installed_state(&hostile, env!("VOBOOST_PRODUCT_VERSION"), None).is_err());
    }

    #[test]
    fn shared_core_consumes_the_product_wire_golden_bytes() {
        let operation = include_bytes!("../tests/fixtures/wire/operation-install-complete.json");
        assert!(matches!(
            install_action(operation).unwrap(),
            InstallAction::Complete(transaction, _) if transaction == "55".repeat(32)
        ));

        let healthy = installed_state(
            include_bytes!("../tests/fixtures/wire/installed-healthy.json"),
            env!("VOBOOST_PRODUCT_VERSION"),
            None,
        )
        .unwrap();
        assert!(matches!(
            healthy,
            InstalledState::Management {
                version_relation: VersionRelation::Equal,
                health: Health::Healthy,
                startup_mode: StartupMode::Interface,
                ..
            }
        ));
        assert!(matches!(
            installed_state(
                include_bytes!("../tests/fixtures/wire/installed-unknown-no-version.json"),
                env!("VOBOOST_PRODUCT_VERSION"),
                None,
            )
            .unwrap(),
            InstalledState::Unknown { .. }
        ));

        let receipt = uninstall_receipt(
            include_bytes!("../tests/fixtures/wire/uninstall-absence.json"),
            "88".repeat(32),
            "00000000-0000-0000-0000-000000000001",
        )
        .unwrap();
        assert_eq!(
            receipt.checks,
            ABSENCE_CHECKS
                .into_iter()
                .map(str::to_string)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn stage_plan_accepts_small_and_large_manifest_sets_and_rejects_duplicates() {
        for count in [18, 67, 100] {
            let names = (0..count)
                .map(|i| format!("artifact-{i}"))
                .chain(["voboost.json".into(), "voboost.json.sig".into()])
                .collect();
            let plan = product_stage_plan(names).unwrap();
            assert_eq!(plan.upload_order.len(), count + 3);
            assert_eq!(plan.sealed_inventory.len(), count + 3);
        }
        assert!(product_stage_plan(vec![]).is_err());
        assert!(product_stage_plan(vec!["same".into(), "same".into()]).is_err());
        assert!(product_stage_plan(vec!["staging.json".into()]).is_err());
    }

    #[test]
    fn write_readiness_stops_before_staging_on_failed_remount_or_probe() {
        let serial = DeviceSerial::parse("emulator-5574".into()).unwrap();
        for failure in [
            TransportOperation::Remount,
            TransportOperation::VerifyWriteAccess,
        ] {
            let mut transport = FakeInstallTransport::default();
            transport
                .injected_errors
                .push_back((failure.clone(), "not writable".into()));
            let mut core = DeviceCore::new(transport);
            assert!(core.prepare_write_access(&serial).is_err());
            assert_eq!(core.transport.operations.last(), Some(&failure));
        }
    }

    #[test]
    fn initial_install_uses_root_remount_permissive_and_restores_enforcing_on_preflight_failure() {
        let serial = DeviceSerial::parse("emulator-5574".into()).unwrap();
        let mut core = DeviceCore::new(FakeInstallTransport::default());
        core.prepare_install_write_access(&serial).unwrap();
        assert_eq!(
            core.transport.operations,
            vec![
                TransportOperation::WaitForDevice,
                TransportOperation::Root,
                TransportOperation::WaitForDevice,
                TransportOperation::Remount,
                TransportOperation::RelaxSelinux,
                TransportOperation::VerifyWriteAccess,
            ]
        );
        for failure in [
            TransportOperation::Remount,
            TransportOperation::RelaxSelinux,
            TransportOperation::VerifyWriteAccess,
        ] {
            let mut transport = FakeInstallTransport::default();
            transport
                .injected_errors
                .push_back((failure, "preflight failed".into()));
            let mut core = DeviceCore::new(transport);
            assert!(core.prepare_install_write_access(&serial).is_err());
            assert_eq!(
                core.transport.operations.last(),
                Some(&TransportOperation::EnforceSelinux)
            );
            assert!(core.transport.prepared.is_empty());
            assert!(core.transport.uploads.is_empty());
        }
    }

    #[test]
    fn shared_stage_plan_adds_only_staging_json_to_the_signed_closure() {
        let signed = (0..67)
            .map(|index| format!("artifact-{index:02}"))
            .chain([
                crate::product_core::MANIFEST_NAME.to_string(),
                crate::product_core::MANIFEST_SIGNATURE_NAME.to_string(),
            ])
            .collect::<Vec<_>>();
        let plan = product_stage_plan(signed).unwrap();
        assert_eq!(plan.upload_order.len(), 70);
        assert_eq!(
            plan.upload_order[0],
            crate::product_core::STAGING_DESCRIPTOR_NAME
        );
        assert_eq!(plan.sealed_inventory.len(), 70);
        assert!(plan
            .sealed_inventory
            .contains(&crate::product_core::STAGING_DESCRIPTOR_NAME.to_string()));
    }

    #[test]
    fn clean_install_checks_absence_before_staging() {
        let (root, product) = test_product();
        let serial = DeviceSerial::parse("vehicle-1".into()).unwrap();
        let tx = product.install_transaction_id();
        let absent_operation = b"{\"schemaVersion\":1,\"state\":\"absent\"}\n".to_vec();
        let mut core = DeviceCore::new(FakeInstallTransport {
            reports: VecDeque::from([absent_operation.clone(), absent_operation]),
            inspections: VecDeque::from([b"{\"schemaVersion\":1,\"installed\":false}\n".to_vec()]),
            absence: include_bytes!("../tests/fixtures/wire/uninstall-absence.json").to_vec(),
            boot_id: b"fedcba98-7654-3210-fedc-ba9876543210\n".to_vec(),
            admission_rejection: Some("fixture stops after staging".into()),
            ..Default::default()
        });
        core.prepare_clean_install(&serial, &tx, "1.0.0", false, || Ok(()))
            .unwrap();
        assert!(core.transport.prepared.is_empty());
        let operations = &core.transport.operations;
        let absence = operations
            .iter()
            .position(|operation| *operation == TransportOperation::ObserveUninstallAbsence)
            .unwrap();
        let boot = operations
            .iter()
            .rposition(|operation| *operation == TransportOperation::ReadBootId)
            .unwrap();
        assert!(absence < boot);
        assert_eq!(operations.last(), Some(&TransportOperation::ReadBootId));
        let result = core.install(&serial, &product, &tx);
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("fixture stops after staging"));
        assert_eq!(core.transport.prepared, [tx]);
        drop(product);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn clean_install_with_residual_overlay_never_stages() {
        let serial = DeviceSerial::parse("vehicle-1".into()).unwrap();
        let absent_operation = b"{\"schemaVersion\":1,\"state\":\"absent\"}\n".to_vec();
        let absent_install = b"{\"schemaVersion\":1,\"installed\":false}\n".to_vec();
        let mut absence: UninstallAbsence = serde_json::from_slice(include_bytes!(
            "../tests/fixtures/wire/uninstall-absence.json"
        ))
        .unwrap();
        absence
            .checks
            .iter_mut()
            .find(|check| check.name == "localization-overlays")
            .unwrap()
            .absent = false;
        let mut bytes = serde_json::to_vec(&absence).unwrap();
        bytes.push(b'\n');
        let mut core = DeviceCore::new(FakeInstallTransport {
            reports: VecDeque::from([absent_operation.clone(), absent_operation]),
            inspections: VecDeque::from([absent_install.clone(), absent_install]),
            absence: bytes,
            boot_id: format!("{}\n", absence.boot_id).into_bytes(),
            injected_errors: VecDeque::from([(
                TransportOperation::PrepareIconCacheRecovery,
                "overlay present: /vendor/overlay/voboost-launcher-ru.apk".into(),
            )]),
            ..Default::default()
        });
        let error = core
            .prepare_clean_install(&serial, &"a".repeat(64), "1.0.0", false, || Ok(()))
            .unwrap_err();
        assert!(error.contains("localization-overlays"), "{error}");
        assert!(
            error.contains("/vendor/overlay/voboost-launcher-ru.apk"),
            "{error}"
        );
        assert!(core.transport.prepared.is_empty());
        assert!(core.transport.uploads.is_empty());
        assert!(!core
            .transport
            .operations
            .contains(&TransportOperation::EmergencyUninstall));
    }

    #[test]
    fn install_faults_restore_enforcing_and_preserve_both_errors() {
        let (root, product) = test_product();
        let serial = DeviceSerial::parse("vehicle-1".into()).unwrap();
        let tx = "a".repeat(64);
        for restore_fails in [false, true] {
            let mut transport = FakeInstallTransport {
                reports: VecDeque::from([b"{\"schemaVersion\":1,\"state\":\"absent\"}\n".to_vec()]),
                admission_rejection: Some("controlled admission failure".into()),
                ..Default::default()
            };
            if restore_fails {
                transport.injected_errors.push_back((
                    TransportOperation::EnforceSelinux,
                    "controlled readback failure".into(),
                ));
            }
            let mut core = DeviceCore::new(transport);
            let error = core
                .install(&serial, &product, &tx)
                .unwrap_err()
                .to_string();
            assert!(error.contains("controlled admission failure"));
            assert_eq!(error.contains("controlled readback failure"), restore_fails);
            let ops = &core.transport.operations;
            let relax = ops
                .iter()
                .position(|op| *op == TransportOperation::RelaxSelinux)
                .unwrap();
            let enforce = ops
                .iter()
                .rposition(|op| *op == TransportOperation::EnforceSelinux)
                .unwrap();
            assert!(relax < enforce);
            assert!(!ops.contains(&TransportOperation::Reboot));
        }
        drop(product);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn install_reboot_is_blocked_when_enforcing_readback_fails() {
        let (root, product) = test_product();
        let tx = "a".repeat(64);
        let report = workflow_report(
            "install",
            "install-reboot-first",
            "reboot-required",
            &tx,
            "00000000-0000-0000-0000-000000000001",
            1,
        );
        let transport = FakeInstallTransport {
            reports: VecDeque::from([report.clone(), report]),
            injected_errors: VecDeque::from([(
                TransportOperation::EnforceSelinux,
                "controlled readback failure".into(),
            )]),
            ..Default::default()
        };
        let mut core = DeviceCore::new(transport);
        let error = core
            .install(
                &DeviceSerial::parse("vehicle-1".into()).unwrap(),
                &product,
                &tx,
            )
            .unwrap_err()
            .to_string();
        assert!(error.contains("controlled readback failure"));
        assert!(core
            .transport
            .operations
            .contains(&TransportOperation::EnforceSelinux));
        assert!(!core
            .transport
            .operations
            .contains(&TransportOperation::Reboot));
        drop(product);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn install_observer_selects_new_adopt_reconnect_retry_and_complete() {
        assert_eq!(
            install_action(b"{\"schemaVersion\":1,\"state\":\"absent\"}\n").unwrap(),
            InstallAction::New
        );
        let transaction = "a".repeat(64);
        let installed = InstalledApk {
            package_name: "ru.voboost".to_string(),
            version_code: 1,
            certificate_sha256: "c".repeat(64),
            path: "/data/app/ru.voboost/base.apk".to_string(),
            size: 1,
            sha256: "d".repeat(64),
        };
        for (outcome, action) in [
            ("running", InstallAction::Observe(transaction.clone())),
            (
                "reboot-required",
                InstallAction::Reconnect(transaction.clone()),
            ),
            ("failed", InstallAction::RetrySame(transaction.clone())),
            (
                "complete",
                InstallAction::Complete(transaction.clone(), installed.clone()),
            ),
        ] {
            let phase = match outcome {
                "complete" => "install-complete",
                "reboot-required" => "install-reboot-first",
                _ => "install-prepare",
            };
            let report = OperationReport {
                schema_version: 1,
                operation: "install".to_string(),
                transaction_id: transaction.clone(),
                journal: format!("recovery/{transaction}/install-journal.json"),
                phase: phase.to_string(),
                outcome: outcome.to_string(),
                reboot_count: match outcome {
                    "reboot-required" => 1,
                    "complete" => 2,
                    _ => 0,
                },
                boot_id: "00000000-0000-0000-0000-000000000001".to_string(),
                status_sequence: install_status_sequence(phase, outcome).unwrap(),
                journal_sha256: "b".repeat(64),
                error: (outcome == "failed").then(|| DeviceError {
                    code: "install-failed".to_string(),
                    message: "failure".to_string(),
                }),
                installed_apk: (outcome == "complete").then(|| installed.clone()),
            };
            let mut bytes = serde_json::to_vec(&report).unwrap();
            bytes.push(b'\n');
            assert_eq!(install_action(&bytes).unwrap(), action);
        }
        let foreign = format!(
            "{{\"schemaVersion\":1,\"operation\":\"restore\",\"transactionId\":\"{}\",\"journal\":\"x\",\"phase\":\"restore-prepare\",\"outcome\":\"running\",\"rebootCount\":0,\"bootId\":\"x\",\"statusSequence\":1,\"journalSha256\":\"{}\",\"error\":null,\"installedApk\":null}}\n",
            "a".repeat(64),
            "b".repeat(64)
        );
        assert!(install_action(foreign.as_bytes()).is_err());

        let mut observer = OperationObserver::new("install");
        let running = OperationReport {
            schema_version: 1,
            operation: "install".to_string(),
            transaction_id: transaction.clone(),
            journal: format!("recovery/{transaction}/install-journal.json"),
            phase: "install-policy-backup".to_string(),
            outcome: "running".to_string(),
            reboot_count: 0,
            boot_id: "00000000-0000-0000-0000-000000000001".to_string(),
            status_sequence: 4,
            journal_sha256: "b".repeat(64),
            error: None,
            installed_apk: None,
        };
        let running_bytes = operation_bytes(&running);
        observer.observe(&running_bytes).unwrap();
        let mut regressed = running;
        regressed.phase = "install-prepare".to_string();
        regressed.status_sequence = 1;
        let regressed_bytes = operation_bytes(&regressed);
        assert!(observer.observe(&regressed_bytes).is_err());
    }

    #[test]
    fn install_exec_rejection_does_not_wait_for_a_nonexistent_transaction() {
        let (root, product) = test_product();
        let serial = DeviceSerial::parse("vehicle-1".to_string()).unwrap();
        let transport = FakeInstallTransport {
            reports: VecDeque::from([b"{\"schemaVersion\":1,\"state\":\"absent\"}\n".to_vec()]),
            admission_rejection: Some(
                "The installation driver could not start: Permission denied".into(),
            ),
            ..Default::default()
        };
        let mut core = DeviceCore::new(transport);
        let error = core
            .install(&serial, &product, &"a".repeat(64))
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            "The installation driver could not start: Permission denied"
        );
        assert_eq!(
            core.transport
                .operations
                .iter()
                .filter(|op| **op == TransportOperation::InspectOperation)
                .count(),
            1
        );
        assert_eq!(
            core.transport
                .operations
                .iter()
                .filter(|op| **op == TransportOperation::StartInstall)
                .count(),
            1
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn c19_new_install_recovers_from_admission_and_inspection_errors_once() {
        assert_eq!(
            reconnect_failure(true, "adb: device offline"),
            "device admission reconnect deadline expired: adb: device offline"
        );
        assert_eq!(
            reconnect_failure(false, "typed operation absence was observed"),
            "operation observation reconnect deadline expired: typed operation absence was observed"
        );
        let (root, product) = test_product();
        let transaction = "a".repeat(64);
        let app = product.manifest.artifact("voboost-app.apk").unwrap();
        let complete = OperationReport {
            schema_version: 1,
            operation: "install".to_string(),
            transaction_id: transaction.clone(),
            journal: format!("recovery/{transaction}/install-journal.json"),
            phase: "install-complete".to_string(),
            outcome: "complete".to_string(),
            reboot_count: 2,
            boot_id: "00000000-0000-0000-0000-000000000003".to_string(),
            status_sequence: 36,
            journal_sha256: "b".repeat(64),
            error: None,
            installed_apk: Some(InstalledApk {
                package_name: app.package_name.clone().unwrap(),
                version_code: app.version_code.unwrap(),
                certificate_sha256: app.certificate_sha256.clone().unwrap(),
                path: "/data/app/ru.voboost/base.apk".to_string(),
                size: app.size,
                sha256: app.sha256.clone(),
            }),
        };
        let running = OperationReport {
            schema_version: 1,
            operation: "install".to_string(),
            transaction_id: transaction.clone(),
            journal: format!("recovery/{transaction}/install-journal.json"),
            phase: "install-prepare".to_string(),
            outcome: "running".to_string(),
            reboot_count: 0,
            boot_id: "00000000-0000-0000-0000-000000000001".to_string(),
            status_sequence: 1,
            journal_sha256: "b".repeat(64),
            error: None,
            installed_apk: None,
        };
        let serial = DeviceSerial::parse("vehicle-1".to_string()).unwrap();
        let transport = FakeInstallTransport {
            admission_rejection: None,
            devices: vec![AdbDevice {
                serial: serial.clone(),
                state: "device".to_string(),
            }],
            reports: VecDeque::from([
                b"{\"schemaVersion\":1,\"state\":\"absent\"}\n".to_vec(),
                b"{\"schemaVersion\":1,\"state\":\"absent\"}\n".to_vec(),
                operation_bytes(&running),
                operation_bytes(&complete),
            ]),
            absence: Vec::new(),
            boot_id: Vec::new(),
            operations: Vec::new(),
            prepared: Vec::new(),
            uploads: Vec::new(),
            seal: None,
            injected_errors: VecDeque::from([(
                TransportOperation::StartInstall,
                "adb: device offline".to_string(),
            )]),
            inspection_errors: VecDeque::from([
                None,
                Some("inspect-operation failed: adb: device offline".to_string()),
            ]),
            start_server_errors: VecDeque::new(),
            update_manifest: Vec::new(),
            inspections: VecDeque::from([installed_probe_bytes(Some(
                &product
                    .identity(crate::product_core::MANIFEST_NAME)
                    .unwrap()
                    .1,
            ))]),
        };
        let mut core = DeviceCore::new(transport);
        assert_eq!(
            core.select_device(None).unwrap(),
            DeviceSerial::parse("vehicle-1".to_string()).unwrap()
        );
        assert_eq!(
            core.install(&serial, &product, &transaction).unwrap(),
            transaction
        );
        assert_eq!(core.transport.prepared, std::slice::from_ref(&transaction));
        assert_eq!(
            core.transport.uploads.len(),
            product.list().unwrap().len() + 1
        );
        assert_eq!(
            core.transport.uploads[0].0.name,
            crate::product_core::STAGING_DESCRIPTOR_NAME
        );
        assert!(core
            .transport
            .uploads
            .iter()
            .flat_map(|(_, chunks)| chunks)
            .all(|size| *size <= 64 * 1024));
        assert_eq!(
            core.transport.seal.as_ref().unwrap().1.len(),
            product.list().unwrap().len() + 1
        );
        assert_eq!(
            core.transport
                .operations
                .iter()
                .filter(|operation| **operation == TransportOperation::StartInstall)
                .count(),
            1
        );
        assert!(core.transport.injected_errors.is_empty());
        assert!(core.transport.inspection_errors.is_empty());
        drop(product);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn completed_install_with_different_product_content_is_not_success() {
        let (root, product) = test_product();
        let requested = product
            .identity(crate::product_core::MANIFEST_NAME)
            .unwrap()
            .1;
        let transaction = "a".repeat(64);
        let app = product.manifest.artifact("voboost-app.apk").unwrap();
        let complete = OperationReport {
            schema_version: 1,
            operation: "install".to_string(),
            transaction_id: transaction.clone(),
            journal: format!("recovery/{transaction}/install-journal.json"),
            phase: "install-complete".to_string(),
            outcome: "complete".to_string(),
            reboot_count: 2,
            boot_id: "00000000-0000-0000-0000-000000000003".to_string(),
            status_sequence: 36,
            journal_sha256: "b".repeat(64),
            error: None,
            installed_apk: Some(InstalledApk {
                package_name: app.package_name.clone().unwrap(),
                version_code: app.version_code.unwrap(),
                certificate_sha256: app.certificate_sha256.clone().unwrap(),
                path: "/data/app/ru.voboost/base.apk".to_string(),
                size: app.size + 1,
                sha256: "8".repeat(64),
            }),
        };
        let serial = DeviceSerial::parse("vehicle-1".to_string()).unwrap();
        let stale_content = "9".repeat(64);
        for (inspections, expected) in [
            (
                VecDeque::from([installed_probe_bytes(Some(&stale_content))]),
                InstallError::DifferentProductContent {
                    current_manifest_sha256: Some(stale_content.clone()),
                    requested_manifest_sha256: requested.clone(),
                },
            ),
            (
                VecDeque::from([installed_probe_bytes(None)]),
                InstallError::ContentIdentityUnavailable {
                    requested_manifest_sha256: requested.clone(),
                    reason: "the installed inspection did not report a verified content identity"
                        .to_string(),
                },
            ),
            (
                VecDeque::from([installed_probe_bytes(Some(&requested))]),
                InstallError::Message(
                    "installed APK evidence differs from the verified product".to_string(),
                ),
            ),
        ] {
            let transport = FakeInstallTransport {
                admission_rejection: None,
                devices: Vec::new(),
                reports: VecDeque::from([operation_bytes(&complete), operation_bytes(&complete)]),
                absence: Vec::new(),
                boot_id: Vec::new(),
                operations: Vec::new(),
                prepared: Vec::new(),
                uploads: Vec::new(),
                seal: None,
                injected_errors: VecDeque::new(),
                inspection_errors: VecDeque::new(),
                start_server_errors: VecDeque::new(),
                update_manifest: Vec::new(),
                inspections,
            };
            let mut core = DeviceCore::new(transport);
            assert_eq!(
                core.install(&serial, &product, &transaction).unwrap_err(),
                expected
            );
            assert!(core.transport.prepared.is_empty());
            assert!(core.transport.uploads.is_empty());
            assert!(!core
                .transport
                .operations
                .contains(&TransportOperation::StartInstall));
        }
        drop(product);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn content_identity_parsing_and_relations_are_strict() {
        let requested = "1".repeat(64);
        let other = "2".repeat(64);
        assert_eq!(
            installed_content_identity(&installed_probe_bytes(Some(&requested))).unwrap(),
            Some(requested.clone())
        );
        assert_eq!(
            installed_content_identity(&installed_probe_bytes(None)).unwrap(),
            None
        );
        assert!(installed_content_identity(b"installed\n").is_err());
        let mut truncated = installed_probe_bytes(Some(&requested));
        truncated.pop();
        assert!(installed_content_identity(&truncated).is_err());
        let hostile = installed_probe_bytes(Some("XYZ"));
        assert!(installed_content_identity(&hostile).is_err());

        assert_eq!(
            content_relation(Some(&requested), Some(&requested)),
            ContentRelation::Same
        );
        assert_eq!(
            content_relation(Some(&other), Some(&requested)),
            ContentRelation::Different
        );
        assert_eq!(
            content_relation(None, Some(&requested)),
            ContentRelation::Unknown
        );
        assert_eq!(
            content_relation(Some(&requested), None),
            ContentRelation::Unknown
        );
    }

    #[test]
    fn installed_retry_revalidates_exact_authority_and_waits_for_new_outcome() {
        let (root, product) = test_product();
        let tx = "a".repeat(64);
        let boot = "00000000-0000-0000-0000-000000000001";
        let failed = workflow_report("install", "install-agents", "failed", &tx, boot, 1);
        let foreign = workflow_report(
            "install",
            "install-agents",
            "running",
            &"d".repeat(64),
            boot,
            1,
        );
        assert!(require_unchanged_install_retry(&failed, &failed, &tx).is_ok());
        assert!(require_unchanged_install_retry(&failed, &foreign, &tx).is_err());
        assert!(require_unchanged_install_retry(&failed, &failed, &"d".repeat(64)).is_err());
        let serial = DeviceSerial::parse("vehicle-1".into()).unwrap();
        let transport = FakeInstallTransport {
            // Re-observe before request; afterwards the old failed document
            // remains stale, so only the foreign new record can terminate.
            reports: VecDeque::from([failed.clone(), failed.clone(), failed, foreign]),
            ..Default::default()
        };
        let mut core = DeviceCore::new(transport);
        assert!(core.install(&serial, &product, &tx).is_err());
        assert_eq!(
            core.transport
                .operations
                .iter()
                .filter(|op| **op == TransportOperation::StartInstalledInstall)
                .count(),
            1
        );
        assert!(!core
            .transport
            .operations
            .contains(&TransportOperation::StartInstall));
        assert!(!core
            .transport
            .operations
            .contains(&TransportOperation::RelaxSelinux));
        assert!(core
            .transport
            .operations
            .contains(&TransportOperation::EnforceSelinux));
        drop(product);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn installed_retry_accepts_only_new_complete_for_same_product() {
        let (root, product) = test_product();
        let tx = "a".repeat(64);
        let boot = "00000000-0000-0000-0000-000000000001";
        let failed = workflow_report("install", "install-agents", "failed", &tx, boot, 1);
        let running = workflow_report(
            "install",
            "install-runtime-verify",
            "running",
            &tx,
            "00000000-0000-0000-0000-000000000003",
            2,
        );
        let app = product.manifest.artifact("voboost-app.apk").unwrap();
        let complete = OperationReport {
            schema_version: 1,
            operation: "install".into(),
            transaction_id: tx.clone(),
            journal: format!("recovery/{tx}/install-journal.json"),
            phase: "install-complete".into(),
            outcome: "complete".into(),
            reboot_count: 2,
            boot_id: "00000000-0000-0000-0000-000000000003".into(),
            status_sequence: 36,
            journal_sha256: "b".repeat(64),
            error: None,
            installed_apk: Some(InstalledApk {
                package_name: app.package_name.clone().unwrap(),
                version_code: app.version_code.unwrap(),
                certificate_sha256: app.certificate_sha256.clone().unwrap(),
                path: "/data/app/ru.voboost/base.apk".into(),
                size: app.size,
                sha256: app.sha256.clone(),
            }),
        };
        let manifest = product
            .identity(crate::product_core::MANIFEST_NAME)
            .unwrap()
            .1;
        let transport = FakeInstallTransport {
            reports: VecDeque::from([
                failed.clone(),
                failed.clone(),
                failed,
                running,
                operation_bytes(&complete),
            ]),
            inspections: VecDeque::from([installed_probe_bytes(Some(&manifest))]),
            ..Default::default()
        };
        let mut core = DeviceCore::new(transport);
        let serial = DeviceSerial::parse("vehicle-1".into()).unwrap();
        assert_eq!(core.install(&serial, &product, &tx).unwrap(), tx);
        assert!(core.transport.reports.is_empty());
        assert!(core.transport.inspections.is_empty());
        assert_eq!(
            core.transport
                .operations
                .iter()
                .filter(|op| **op == TransportOperation::StartInstalledInstall)
                .count(),
            1
        );
        assert!(!core
            .transport
            .operations
            .contains(&TransportOperation::StartInstall));
        assert!(!core
            .transport
            .operations
            .contains(&TransportOperation::RelaxSelinux));
        assert!(core
            .transport
            .operations
            .contains(&TransportOperation::EnforceSelinux));
        assert!(core.transport.uploads.is_empty());
        drop(product);
        std::fs::remove_dir_all(root).unwrap();
    }

    fn offline_tx(manifest_sha256: &str) -> String {
        offline_update_transaction_id(manifest_sha256)
    }

    fn signed_update_manifest(candidate: &[u8], different_file: Option<&str>) -> (String, Vec<u8>) {
        let mut manifest = voboost_contract_core::release::Manifest::parse(candidate).unwrap();
        if let Some(file) = different_file {
            let artifact = manifest
                .artifacts
                .iter_mut()
                .find(|item| item.file == file)
                .unwrap();
            artifact.size += 1;
        }
        let bytes = manifest.canonical_bytes().unwrap();
        let key = SigningKey::from_bytes(&[71; 32]);
        let mut response = key.sign(&bytes).to_bytes().to_vec();
        response.extend_from_slice(&bytes);
        (manifest.digest().unwrap(), response)
    }

    #[test]
    fn update_preflight_rejects_an_unproved_or_unsupported_plan_before_writing() {
        let (root, product) = test_product();
        let (identity, unsupported) =
            signed_update_manifest(product.manifest_bytes(), Some("voboost-app.apk"));
        let mut tampered = unsupported.clone();
        tampered[0] ^= 1;
        for (bytes, installed) in [
            (unsupported.clone(), identity),
            (unsupported, "a".repeat(64)),
            (tampered, "a".repeat(64)),
        ] {
            let transport = FakeInstallTransport {
                reports: VecDeque::from([b"{\"schemaVersion\":1,\"state\":\"absent\"}\n".to_vec()]),
                inspections: VecDeque::from([installed_probe_bytes(Some(&installed))]),
                update_manifest: bytes,
                ..Default::default()
            };
            let mut core = DeviceCore::new(transport);
            assert!(core
                .update(&DeviceSerial::parse("vehicle-1".into()).unwrap(), &product)
                .is_err());
            assert!(core
                .transport
                .operations
                .contains(&TransportOperation::ReadUpdateManifest));
            assert!(!core
                .transport
                .operations
                .contains(&TransportOperation::Remount));
            assert!(!core
                .transport
                .operations
                .contains(&TransportOperation::RelaxSelinux));
            assert!(core.transport.prepared.is_empty());
            assert!(core.transport.uploads.is_empty());
        }
        drop(product);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn update_with_identical_installed_content_is_a_mutatless_noop() {
        let (root, product) = test_product();
        let requested = product
            .identity(crate::product_core::MANIFEST_NAME)
            .unwrap()
            .1;
        let serial = DeviceSerial::parse("vehicle-1".to_string()).unwrap();
        let transport = FakeInstallTransport {
            admission_rejection: None,
            devices: Vec::new(),
            reports: VecDeque::from([b"{\"schemaVersion\":1,\"state\":\"absent\"}\n".to_vec()]),
            absence: Vec::new(),
            boot_id: Vec::new(),
            operations: Vec::new(),
            prepared: Vec::new(),
            uploads: Vec::new(),
            seal: None,
            injected_errors: VecDeque::new(),
            inspection_errors: VecDeque::new(),
            start_server_errors: VecDeque::new(),
            update_manifest: Vec::new(),
            inspections: VecDeque::from([installed_probe_bytes(Some(&requested))]),
        };
        let mut core = DeviceCore::new(transport);
        assert_eq!(
            core.update(&serial, &product).unwrap(),
            offline_tx(&requested)
        );
        assert!(core.transport.prepared.is_empty());
        assert!(core.transport.uploads.is_empty());
        assert!(!core
            .transport
            .operations
            .iter()
            .any(|operation| matches!(operation, TransportOperation::ApplyOfflineUpdate { .. })));
        drop(product);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn incompatible_update_is_rejected_before_preparation_or_upload() {
        let (root, product) = test_product();
        let installed = installed_probe_bytes(Some(&"a".repeat(64)));
        let mut probe: InstalledProbe = serde_json::from_slice(&installed).unwrap();
        probe.upgrade_compatible = Some(false);
        let mut inspection = serde_json::to_vec(&probe).unwrap();
        inspection.push(b'\n');

        let mut transport = FakeInstallTransport::default();
        transport
            .reports
            .push_back(b"{\"schemaVersion\":1,\"state\":\"absent\"}\n".to_vec());
        transport.inspections.push_back(inspection);
        let serial = DeviceSerial::parse("vehicle-1".into()).unwrap();
        let mut core = DeviceCore::new(transport);

        let error = core.update(&serial, &product).unwrap_err();
        assert!(error.to_string().contains("Use a clean installation"));
        assert!(core.transport.prepared.is_empty());
        assert!(core.transport.uploads.is_empty());
        drop(product);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn management_offers_update_for_verified_different_content_including_the_same_release() {
        let installed = "a".repeat(64);
        let candidate = "b".repeat(64);
        let probe = installed_probe_bytes(Some(&installed));
        for (version, requested, allowed) in [
            ("1.0.0-beta1", Some(candidate.as_str()), true),
            ("1.0.0-beta2", Some(candidate.as_str()), true),
            ("1.0.0-alpha1", Some(candidate.as_str()), false),
            ("1.0.0-beta1", Some(installed.as_str()), false),
            ("1.0.0-beta2", None, false),
        ] {
            match installed_state(&probe, version, requested).unwrap() {
                InstalledState::Management { actions, .. } => assert_eq!(actions.upgrade, allowed),
                other => panic!("expected management state: {other:?}"),
            }
        }
    }

    #[test]
    fn reinstall_admission_requires_known_compatible_recoverable_non_downgrade_identity() {
        let original = installed_probe_bytes(Some(&"a".repeat(64)));
        assert!(validate_reinstall_admission(&original, "1.0.0-beta1").is_ok());
        for (field, value) in [
            ("health", serde_json::json!("unrecoverable")),
            ("recoveryStatus", serde_json::json!("unrecoverable")),
            ("upgradeCompatible", serde_json::json!(false)),
            ("installedVersion", serde_json::json!("2.0.0")),
            ("manifestSha256", serde_json::Value::Null),
        ] {
            let mut probe: serde_json::Value = serde_json::from_slice(&original).unwrap();
            probe[field] = value;
            let typed: InstalledProbe = serde_json::from_value(probe).unwrap();
            let mut bytes = serde_json::to_vec(&typed).unwrap();
            bytes.push(b'\n');
            assert!(
                validate_reinstall_admission(&bytes, "1.0.0-beta1").is_err(),
                "{field}"
            );
        }
    }

    #[test]
    fn reinstall_admission_accepts_degraded_recoverable_product() {
        let original = installed_probe_bytes(Some(&"a".repeat(64)));
        let mut probe: InstalledProbe = serde_json::from_slice(&original).unwrap();
        probe.health = Some(Health::Degraded);
        probe.recovery_status = Some(RecoveryStatus::Recoverable);
        probe.diagnostic = Some("resident target failed".into());
        let mut bytes = serde_json::to_vec(&probe).unwrap();
        bytes.push(b'\n');
        validate_reinstall_admission(&bytes, "1.0.0-beta1").unwrap();
        // Repair admission does not enable ordinary GUI Upgrade.
        let state = installed_state(&bytes, "1.0.1", None).unwrap();
        match state {
            InstalledState::Management { actions, .. } => assert!(!actions.upgrade),
            other => panic!("expected recoverable management state: {other:?}"),
        }
    }

    /// A hold is sound product state: a forced reinstall and an update of the
    /// same product are admitted, only other content waits for a resume.
    #[test]
    fn reinstall_admission_accepts_a_paused_product_without_offering_update() {
        let mut probe: InstalledProbe =
            serde_json::from_slice(&installed_probe_bytes(Some(&"a".repeat(64)))).unwrap();
        probe.health = Some(Health::Paused);
        probe.recovery_status = Some(RecoveryStatus::Managed);
        let mut bytes = serde_json::to_vec(&probe).unwrap();
        bytes.push(b'\n');
        validate_reinstall_admission(&bytes, "1.0.0-beta1").unwrap();
        validate_update_admission(&bytes, "1.0.0-beta1").unwrap();
        match installed_state(&bytes, "1.0.1", None).unwrap() {
            InstalledState::Management {
                health, actions, ..
            } => {
                assert_eq!(health, Health::Paused);
                assert!(actions.injection_admission);
                assert!(actions.startup_mode);
                assert!(actions.restore);
                assert!(actions.uninstall);
                assert!(!actions.upgrade);
            }
            other => panic!("expected paused management state: {other:?}"),
        }
        // A stopped owner cannot take the request; a broken product needs recovery.
        probe.daemon_status = Some(DaemonStatus::Stopped);
        probe.recovery_status = Some(RecoveryStatus::Unrecoverable);
        let mut bytes = serde_json::to_vec(&probe).unwrap();
        bytes.push(b'\n');
        assert!(validate_reinstall_admission(&bytes, "1.0.0-beta1").is_err());
        match installed_state(&bytes, "1.0.1", None).unwrap() {
            InstalledState::Management { actions, .. } => {
                assert!(!actions.injection_admission);
                assert!(!actions.restore);
            }
            other => panic!("expected unrecoverable management state: {other:?}"),
        }
    }

    #[test]
    fn force_repairs_degraded_content_using_one_admitted_identity_snapshot() {
        let (root, product) = test_product();
        let requested = product
            .identity(crate::product_core::MANIFEST_NAME)
            .unwrap()
            .1;
        let mut degraded: InstalledProbe =
            serde_json::from_slice(&installed_probe_bytes(Some(&requested))).unwrap();
        degraded.health = Some(Health::Degraded);
        degraded.recovery_status = Some(RecoveryStatus::Recoverable);
        degraded.daemon_status = Some(DaemonStatus::Stopped);
        degraded.diagnostic = Some("installed agent payload is damaged".into());
        let mut snapshot = serde_json::to_vec(&degraded).unwrap();
        snapshot.push(b'\n');
        let mut transport = FakeInstallTransport::default();
        transport.update_manifest = signed_update_manifest(product.manifest_bytes(), None).1;
        transport
            .reports
            .push_back(b"{\"schemaVersion\":1,\"state\":\"absent\"}\n".to_vec());
        transport.inspections = VecDeque::from([snapshot, installed_probe_bytes(Some(&requested))]);
        let serial = DeviceSerial::parse("vehicle-1".into()).unwrap();
        let mut core = DeviceCore::new(transport);
        let transaction = core.update_with_force(&serial, &product, true).unwrap();
        assert!(core.transport.operations.iter().any(|operation| matches!(operation,
            TransportOperation::ReapplyOfflineProduct { expected_active_manifest_sha256, staged_transaction_id }
                if expected_active_manifest_sha256 == &requested && staged_transaction_id == &transaction)));
        assert_eq!(
            core.transport
                .operations
                .iter()
                .filter(|op| **op == TransportOperation::InspectInstalled)
                .count(),
            2
        );
        assert!(!core.transport.operations.iter().any(|operation| matches!(
            operation,
            TransportOperation::RequestUninstall | TransportOperation::EmergencyUninstall
        )));
        drop(product);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn force_different_manifest_keeps_fresh_intent_and_full_reapply() {
        let (root, product) = test_product();
        let requested = product
            .identity(crate::product_core::MANIFEST_NAME)
            .unwrap()
            .1;
        let (previous, update_manifest) =
            signed_update_manifest(product.manifest_bytes(), Some("agent-common.dex"));
        assert_ne!(previous, requested);
        let mut transport = FakeInstallTransport::default();
        transport.update_manifest = update_manifest;
        transport
            .reports
            .push_back(b"{\"schemaVersion\":1,\"state\":\"absent\"}\n".to_vec());
        // The old partial-update route must fail immediately rather than
        // spending the reconnect budget waiting for a full-reapply receipt.
        transport
            .reports
            .push_back(b"{\"schemaVersion\":1,\"state\":\"absent\"}\n".to_vec());
        transport.injected_errors.push_back((
            TransportOperation::ApplyOfflineUpdate {
                expected_active_manifest_sha256: previous.clone(),
                staged_transaction_id: offline_update_transaction_id(&requested),
            },
            "partial update route is forbidden for force".into(),
        ));
        transport.inspections = VecDeque::from([
            installed_probe_bytes(Some(&previous)),
            installed_probe_bytes(Some(&requested)),
        ]);
        let mut core = DeviceCore::new(transport);
        let serial = DeviceSerial::parse("vehicle-1".into()).unwrap();
        let transaction = core.update_with_force(&serial, &product, true).unwrap();
        assert_ne!(transaction, offline_update_transaction_id(&requested));
        assert!(core.transport.operations.iter().any(|operation| matches!(operation,
            TransportOperation::ReapplyOfflineProduct { expected_active_manifest_sha256, staged_transaction_id }
            if expected_active_manifest_sha256 == &previous && staged_transaction_id == &transaction)));
        assert!(!core
            .transport
            .operations
            .iter()
            .any(|operation| matches!(operation, TransportOperation::ApplyOfflineUpdate { .. })));
        assert_eq!(core.transport.uploads.len(), product.list().unwrap().len());
        drop(product);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn force_does_not_overwrite_an_active_or_failed_transaction() {
        let (root, product) = test_product();
        let serial = DeviceSerial::parse("vehicle-1".into()).unwrap();
        for (operation, phase, outcome) in [
            ("update", "update-product-copying", "running"),
            ("restore", "restore-prepare", "running"),
            ("install", "install-prepare", "running"),
            ("uninstall", "uninstall-prepare", "running"),
            ("update", "update-product-complete", "failed"),
            ("restore", "restore-complete", "failed"),
        ] {
            let mut transport = FakeInstallTransport::default();
            transport.reports.push_back(workflow_report(
                operation,
                phase,
                outcome,
                &"a".repeat(64),
                "00000000-0000-0000-0000-000000000001",
                0,
            ));
            let mut core = DeviceCore::new(transport);
            assert!(core.update_with_force(&serial, &product, true).is_err());
            assert_eq!(
                core.transport.operations,
                vec![
                    TransportOperation::WaitForDevice,
                    TransportOperation::Root,
                    TransportOperation::WaitForDevice,
                    TransportOperation::InspectOperation,
                ]
            );
            assert!(core.transport.uploads.is_empty());
        }
        drop(product);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn force_reapplies_identical_content_with_a_new_transaction_without_uninstall() {
        let (root, product) = test_product();
        let requested = product
            .identity(crate::product_core::MANIFEST_NAME)
            .unwrap()
            .1;
        let serial = DeviceSerial::parse("vehicle-1".into()).unwrap();
        let old = offline_tx(&requested);
        let mut transport = FakeInstallTransport::default();
        transport.update_manifest = signed_update_manifest(product.manifest_bytes(), None).1;
        transport.reports = VecDeque::from([
            workflow_report(
                "update",
                "update-product-complete",
                "complete",
                &old,
                "00000000-0000-0000-0000-000000000001",
                0,
            ),
            workflow_report(
                "update",
                "update-product-complete",
                "complete",
                &old,
                "00000000-0000-0000-0000-000000000001",
                0,
            ),
        ]);
        transport.inspections = VecDeque::from([
            installed_probe_bytes(Some(&requested)),
            installed_probe_bytes(Some(&requested)),
            installed_probe_bytes(Some(&requested)),
        ]);
        let mut core = DeviceCore::new(transport);
        let transaction = core.update_with_force(&serial, &product, true).unwrap();
        assert_ne!(transaction, old);
        let ops = &core.transport.operations;
        let relaxed = ops
            .iter()
            .position(|op| *op == TransportOperation::RelaxSelinux)
            .unwrap();
        let remounted = ops
            .iter()
            .position(|op| *op == TransportOperation::Remount)
            .unwrap();
        let admitted = ops
            .iter()
            .position(|op| matches!(op, TransportOperation::ReapplyOfflineProduct { .. }))
            .unwrap();
        assert!(remounted < relaxed && relaxed < admitted);
        assert_eq!(
            ops.iter()
                .filter(|op| **op == TransportOperation::EnforceSelinux)
                .count(),
            2
        );
        assert_eq!(transaction.len(), 64);
        assert!(!core.transport.uploads.is_empty());
        assert!(core.transport.operations.iter().any(|operation| matches!(operation, TransportOperation::ReapplyOfflineProduct { staged_transaction_id, .. } if staged_transaction_id == &transaction)));
        assert!(!core.transport.operations.iter().any(|operation| matches!(
            operation,
            TransportOperation::RequestUninstall | TransportOperation::EmergencyUninstall
        )));
        drop(product);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn update_first_phase_restores_enforcing_on_preflight_or_admission_failure() {
        let (root, product) = test_product();
        let requested = product
            .identity(crate::product_core::MANIFEST_NAME)
            .unwrap()
            .1;
        let (expected, update_manifest) =
            signed_update_manifest(product.manifest_bytes(), Some("agent-common.dex"));
        let admission = TransportOperation::ApplyOfflineUpdate {
            expected_active_manifest_sha256: expected.clone(),
            staged_transaction_id: offline_tx(&requested),
        };
        for failure in [
            TransportOperation::Remount,
            TransportOperation::RelaxSelinux,
            TransportOperation::VerifyWriteAccess,
            admission.clone(),
        ] {
            let mut transport = FakeInstallTransport::default();
            transport.update_manifest = update_manifest.clone();
            transport.reports = VecDeque::from([
                b"{\"schemaVersion\":1,\"state\":\"absent\"}\n".to_vec(),
                b"{\"schemaVersion\":1,\"state\":\"absent\"}\n".to_vec(),
            ]);
            transport
                .inspections
                .push_back(installed_probe_bytes(Some(&expected)));
            transport
                .injected_errors
                .push_back((failure.clone(), "controlled first-phase failure".into()));
            let mut core = DeviceCore::new(transport);
            let error = core
                .update(&DeviceSerial::parse("vehicle-1".into()).unwrap(), &product)
                .unwrap_err();
            assert!(error.to_string().contains("controlled first-phase failure"));
            let operations = &core.transport.operations;
            let failed = operations.iter().position(|op| *op == failure).unwrap();
            let enforced = operations
                .iter()
                .rposition(|op| *op == TransportOperation::EnforceSelinux)
                .unwrap();
            assert!(enforced > failed);
            if failure != admission {
                assert!(!operations.contains(&admission));
            }
        }
        drop(product);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn update_observes_admitted_operation_after_lost_receipt_and_enforce_connection() {
        let (root, product) = test_product();
        let requested = product
            .identity(crate::product_core::MANIFEST_NAME)
            .unwrap()
            .1;
        let (expected, update_manifest) =
            signed_update_manifest(product.manifest_bytes(), Some("agent-common.dex"));
        let transaction = offline_tx(&requested);
        let admission = TransportOperation::ApplyOfflineUpdate {
            expected_active_manifest_sha256: expected.clone(),
            staged_transaction_id: transaction.clone(),
        };
        let completed = workflow_report(
            "update",
            "update-product-complete",
            "complete",
            &transaction,
            "00000000-0000-0000-0000-000000000001",
            0,
        );
        let mut transport = FakeInstallTransport::default();
        transport.update_manifest = update_manifest;
        transport.reports = VecDeque::from([
            b"{\"schemaVersion\":1,\"state\":\"absent\"}\n".to_vec(),
            completed.clone(),
            completed,
        ]);
        transport.inspections = VecDeque::from([
            installed_probe_bytes(Some(&expected)),
            installed_probe_bytes(Some(&requested)),
        ]);
        transport.injected_errors = VecDeque::from([
            (admission.clone(), "admission receipt lost".into()),
            (
                TransportOperation::EnforceSelinux,
                "device rebooting".into(),
            ),
        ]);
        let mut core = DeviceCore::new(transport);
        let serial = DeviceSerial::parse("vehicle-1".into()).unwrap();
        assert_eq!(core.update(&serial, &product).unwrap(), transaction);
        assert_eq!(
            core.transport
                .operations
                .iter()
                .filter(|op| **op == admission)
                .count(),
            1
        );
        assert_eq!(
            core.transport
                .operations
                .iter()
                .filter(|op| **op == TransportOperation::EnforceSelinux)
                .count(),
            2
        );
        drop(product);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn update_without_installed_identity_fails_closed() {
        let (root, product) = test_product();
        let requested = product
            .identity(crate::product_core::MANIFEST_NAME)
            .unwrap()
            .1;
        let serial = DeviceSerial::parse("vehicle-1".to_string()).unwrap();
        let transport = FakeInstallTransport {
            admission_rejection: None,
            devices: Vec::new(),
            reports: VecDeque::from([b"{\"schemaVersion\":1,\"state\":\"absent\"}\n".to_vec()]),
            absence: Vec::new(),
            boot_id: Vec::new(),
            operations: Vec::new(),
            prepared: Vec::new(),
            uploads: Vec::new(),
            seal: None,
            injected_errors: VecDeque::new(),
            inspection_errors: VecDeque::new(),
            start_server_errors: VecDeque::new(),
            update_manifest: Vec::new(),
            inspections: VecDeque::from([installed_probe_bytes(None)]),
        };
        let mut core = DeviceCore::new(transport);
        assert_eq!(
            core.update(&serial, &product).unwrap_err(),
            InstallError::ContentIdentityUnavailable {
                requested_manifest_sha256: requested,
                reason: "the installed inspection did not report a verified content identity"
                    .to_string(),
            }
        );
        drop(product);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn update_stages_applies_once_and_verifies_completed_content() {
        verify_update_after_previous_operation(false);
    }

    #[test]
    fn update_can_follow_a_completed_update_for_another_candidate() {
        verify_update_after_previous_operation(true);
    }

    #[test]
    fn update_rejects_a_changed_previous_receipt_before_the_candidate_starts() {
        verify_update_rejects_foreign_receipt(false, false);
    }

    #[test]
    fn update_rejects_the_previous_receipt_after_the_candidate_starts() {
        verify_update_rejects_foreign_receipt(true, false);
    }

    #[test]
    fn update_checks_the_first_receipt_after_losing_the_admission_response() {
        verify_update_rejects_foreign_receipt(false, true);
    }

    // A byte-identical prior completion can linger after apply until the new
    // update reports progress. Any other foreign receipt ends observation.
    fn verify_update_rejects_foreign_receipt(candidate_started: bool, admission_lost: bool) {
        let (root, product) = test_product();
        let requested = product
            .identity(crate::product_core::MANIFEST_NAME)
            .unwrap()
            .1;
        let (previous, update_manifest) =
            signed_update_manifest(product.manifest_bytes(), Some("agent-common.dex"));
        let transaction = offline_tx(&requested);
        let boot = "00000000-0000-0000-0000-000000000001";
        let prior = workflow_report(
            "update",
            "update-product-complete",
            "complete",
            &offline_tx(&previous),
            boot,
            0,
        );
        let running = workflow_report(
            "update",
            "update-product-copying",
            "running",
            &transaction,
            boot,
            0,
        );
        let mut reports = VecDeque::from([prior.clone()]);
        if candidate_started {
            reports.push_back(running.clone());
            reports.push_back(prior);
        } else {
            let mut changed = operation_report(&prior).unwrap();
            changed.boot_id = "00000000-0000-0000-0000-000000000002".into();
            reports.push_back(operation_bytes(&changed));
            reports.push_back(running);
        }
        reports.push_back(workflow_report(
            "update",
            "update-product-complete",
            "complete",
            &transaction,
            boot,
            0,
        ));
        let admission = TransportOperation::ApplyOfflineUpdate {
            expected_active_manifest_sha256: previous.clone(),
            staged_transaction_id: transaction,
        };
        let mut transport = FakeInstallTransport {
            reports,
            update_manifest,
            inspections: VecDeque::from([
                installed_probe_bytes(Some(&previous)),
                installed_probe_bytes(Some(&requested)),
            ]),
            ..Default::default()
        };
        if admission_lost {
            transport
                .injected_errors
                .push_back((admission.clone(), "admission response lost".into()));
        }
        let mut core = DeviceCore::new(transport);
        let serial = DeviceSerial::parse("vehicle-1".into()).unwrap();
        let result = core.update(&serial, &product);
        drop(product);
        std::fs::remove_dir_all(root).unwrap();
        assert_eq!(
            result,
            Err(InstallError::Message(
                "update transaction changed during observation".into(),
            ))
        );
        assert_eq!(core.transport.inspections.len(), 1);
        assert_eq!(
            core.transport
                .operations
                .iter()
                .filter(|op| **op == admission)
                .count(),
            1
        );
    }

    fn verify_update_after_previous_operation(previous_update_complete: bool) {
        let (root, product) = test_product();
        let requested = product
            .identity(crate::product_core::MANIFEST_NAME)
            .unwrap()
            .1;
        let transaction = offline_tx(&requested);
        let (stale, update_manifest) =
            signed_update_manifest(product.manifest_bytes(), Some("agent-common.dex"));
        let serial = DeviceSerial::parse("vehicle-1".to_string()).unwrap();
        let boot = "00000000-0000-0000-0000-000000000001";
        let mut reports = if previous_update_complete {
            let prior = workflow_report(
                "update",
                "update-product-complete",
                "complete",
                &offline_tx(&stale),
                boot,
                0,
            );
            VecDeque::from([prior.clone(), prior])
        } else {
            VecDeque::from([b"{\"schemaVersion\":1,\"state\":\"absent\"}\n".to_vec()])
        };
        reports.extend([
            workflow_report(
                "update",
                "update-product-copying",
                "running",
                &transaction,
                boot,
                0,
            ),
            workflow_report(
                "update",
                "update-product-complete",
                "complete",
                &transaction,
                boot,
                0,
            ),
        ]);
        let transport = FakeInstallTransport {
            admission_rejection: None,
            devices: Vec::new(),
            reports,
            absence: Vec::new(),
            boot_id: Vec::new(),
            operations: Vec::new(),
            prepared: Vec::new(),
            uploads: Vec::new(),
            seal: None,
            injected_errors: VecDeque::new(),
            inspection_errors: VecDeque::new(),
            start_server_errors: VecDeque::new(),
            update_manifest,
            inspections: VecDeque::from([
                installed_probe_bytes(Some(&stale)),
                installed_probe_bytes(Some(&requested)),
            ]),
        };
        let mut core = DeviceCore::new(transport);
        assert_eq!(core.update(&serial, &product).unwrap(), transaction);
        assert!(core.transport.reports.is_empty());
        let staged_files = core.transport.uploads.len();
        assert!(staged_files >= 2, "closure must be staged");
        assert_eq!(core.transport.prepared, std::slice::from_ref(&transaction));
        let applies = core
            .transport
            .operations
            .iter()
            .filter(|operation| matches!(operation, TransportOperation::ApplyOfflineUpdate { .. }))
            .count();
        assert_eq!(applies, 1, "admission must be sent exactly once");
        if let TransportOperation::ApplyOfflineUpdate {
            expected_active_manifest_sha256,
            staged_transaction_id,
        } = core
            .transport
            .operations
            .iter()
            .find(|operation| matches!(operation, TransportOperation::ApplyOfflineUpdate { .. }))
            .unwrap()
        {
            assert_eq!(expected_active_manifest_sha256, &stale);
            assert_eq!(staged_transaction_id, &transaction);
        } else {
            panic!("apply operation record missing");
        }
        drop(product);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn update_resume_of_a_running_transaction_never_applies_twice() {
        verify_update_resume(false);
    }

    #[test]
    fn update_resume_rejects_a_regressed_report_for_the_adopted_transaction() {
        verify_update_resume(true);
    }

    // The preflight report supplies the first phase for an adopted update.
    fn verify_update_resume(regressed: bool) {
        let (root, product) = test_product();
        let requested = product
            .identity(crate::product_core::MANIFEST_NAME)
            .unwrap()
            .1;
        let transaction = offline_tx(&requested);
        let serial = DeviceSerial::parse("vehicle-1".to_string()).unwrap();
        let boot = "00000000-0000-0000-0000-000000000001";
        let mut reports = VecDeque::from([workflow_report(
            "update",
            "update-product-pending",
            "running",
            &transaction,
            boot,
            0,
        )]);
        if regressed {
            reports.push_back(workflow_report(
                "update",
                "update-product-copying",
                "running",
                &transaction,
                boot,
                0,
            ));
        }
        reports.push_back(workflow_report(
            "update",
            "update-product-complete",
            "complete",
            &transaction,
            boot,
            0,
        ));
        let transport = FakeInstallTransport {
            reports,
            inspections: VecDeque::from([installed_probe_bytes(Some(&requested))]),
            ..Default::default()
        };
        let mut core = DeviceCore::new(transport);
        let result = core.update(&serial, &product);
        drop(product);
        std::fs::remove_dir_all(root).unwrap();
        if regressed {
            assert_eq!(
                result,
                Err(InstallError::Message(
                    "device operation status regressed".into()
                ))
            );
            assert_eq!(core.transport.inspections.len(), 1);
        } else {
            assert_eq!(result.unwrap(), transaction);
        }
        assert!(core.transport.prepared.is_empty());
        assert!(core.transport.uploads.is_empty());
        assert!(!core
            .transport
            .operations
            .iter()
            .any(|operation| matches!(operation, TransportOperation::ApplyOfflineUpdate { .. })));
    }

    // An accepted update reboot request stays under device ownership. The
    // first post-reboot report must advance the epoch and change the boot ID.
    #[test]
    fn update_observation_adopts_first_native_and_system_reboot_requests() {
        let (root, product) = test_product();
        let requested = product
            .identity(crate::product_core::MANIFEST_NAME)
            .unwrap()
            .1;
        let transaction = offline_tx(&requested);
        let serial = DeviceSerial::parse("vehicle-1".into()).unwrap();
        let before = "00000000-0000-0000-0000-000000000001";
        let after = "00000000-0000-0000-0000-000000000002";
        for phase in [
            "update-product-native-reboot-required",
            "update-product-system-reboot-required",
        ] {
            let request =
                workflow_report("update", phase, "reboot-required", &transaction, before, 0);
            let transport = FakeInstallTransport {
                reports: VecDeque::from([
                    request.clone(),
                    request,
                    workflow_report(
                        "update",
                        "update-product-complete",
                        "complete",
                        &transaction,
                        after,
                        1,
                    ),
                ]),
                inspections: VecDeque::from([installed_probe_bytes(Some(&requested))]),
                ..Default::default()
            };
            let mut core = DeviceCore::new(transport);
            let result = core.update(&serial, &product);
            assert_eq!(result.as_ref(), Ok(&transaction), "{phase}");
            assert!(core.transport.prepared.is_empty());
            assert!(core.transport.uploads.is_empty());
            assert!(!core.transport.operations.iter().any(|operation| matches!(
                operation,
                TransportOperation::ApplyOfflineUpdate { .. } | TransportOperation::Reboot
            )));
        }
        drop(product);
        std::fs::remove_dir_all(root).unwrap();
    }

    // A correlated rollback ends the request without confirming that the kit
    // was applied. Identical manifest bytes are possible on a forced reapply.
    #[test]
    fn update_observation_reports_rollback_when_installed_content_matches() {
        let transaction = "a".repeat(64);
        let requested = "b".repeat(64);
        let boot = "00000000-0000-0000-0000-000000000001";
        let serial = DeviceSerial::parse("vehicle-1".into()).unwrap();
        let running = workflow_report(
            "update",
            "update-product-generation-switched",
            "running",
            &transaction,
            boot,
            0,
        );
        let rolled_back = workflow_report(
            "update",
            "update-product-rolled-back",
            "complete",
            &transaction,
            boot,
            0,
        );
        let transport = FakeInstallTransport {
            reports: VecDeque::from([rolled_back]),
            inspections: VecDeque::from([installed_probe_bytes(Some(&requested))]),
            ..Default::default()
        };
        let mut core = DeviceCore::new(transport);
        let result = core.observe_update_to_completion(
            &serial,
            &requested,
            &transaction,
            None,
            Some(running),
        );
        assert!(
            matches!(result, Err(InstallError::Message(ref message)) if message.contains("rolled back")),
            "{result:?}"
        );
        assert!(core
            .transport
            .operations
            .contains(&TransportOperation::EnforceSelinux));
        assert!(!core
            .transport
            .operations
            .contains(&TransportOperation::InspectInstalled));
    }

    #[test]
    fn update_reuses_the_preflight_completion_and_checks_installed_identity() {
        let (root, product) = test_product();
        let requested = product
            .identity(crate::product_core::MANIFEST_NAME)
            .unwrap()
            .1;
        let transaction = offline_tx(&requested);
        let report = workflow_report(
            "update",
            "update-product-complete",
            "complete",
            &transaction,
            "00000000-0000-0000-0000-000000000001",
            0,
        );
        let transport = FakeInstallTransport {
            reports: VecDeque::from([report.clone(), report]),
            inspections: VecDeque::from([installed_probe_bytes(Some(&requested))]),
            ..Default::default()
        };
        let mut core = DeviceCore::new(transport);
        let serial = DeviceSerial::parse("vehicle-1".into()).unwrap();
        let result = core.update(&serial, &product);
        drop(product);
        std::fs::remove_dir_all(root).unwrap();
        assert_eq!(result.unwrap(), transaction);
        assert_eq!(core.transport.reports.len(), 1);
        assert!(core.transport.inspections.is_empty());
        assert!(core
            .transport
            .operations
            .contains(&TransportOperation::EnforceSelinux));
        assert!(core.transport.prepared.is_empty());
    }

    #[test]
    fn device_selection_recovers_from_transient_start_server_error_for_exact_serial() {
        let serial = DeviceSerial::parse("vehicle-1".to_string()).unwrap();
        let transport = FakeInstallTransport {
            admission_rejection: None,
            devices: vec![AdbDevice {
                serial: serial.clone(),
                state: "device".to_string(),
            }],
            reports: VecDeque::new(),
            absence: Vec::new(),
            boot_id: Vec::new(),
            operations: Vec::new(),
            prepared: Vec::new(),
            uploads: Vec::new(),
            seal: None,
            injected_errors: VecDeque::new(),
            inspection_errors: VecDeque::new(),
            start_server_errors: VecDeque::from(["adb server unavailable".to_string()]),
            update_manifest: Vec::new(),
            inspections: VecDeque::new(),
        };
        let mut core = DeviceCore::new(transport);

        assert_eq!(
            core.select_device(Some(serial.as_str().to_string()))
                .unwrap(),
            serial
        );
        assert!(core.transport.start_server_errors.is_empty());
    }

    #[test]
    fn existing_restore_recovers_from_absence_and_inspection_error_without_admission() {
        let transaction = "3".repeat(64);
        let boot_one = "00000000-0000-0000-0000-000000000001";
        let boot_two = "00000000-0000-0000-0000-000000000002";
        let boot_three = "00000000-0000-0000-0000-000000000003";
        let update = workflow_report(
            "update",
            "update-product-copying",
            "failed",
            &transaction,
            boot_one,
            0,
        );
        let active = active_operation(&update).unwrap().unwrap();
        assert_eq!(active.operation, "update");
        assert!(!active.retry_available);
        let legacy_journal = String::from_utf8(update.clone())
            .unwrap()
            .replace("product-proposal.json", "update-journal.json");
        assert!(active_operation(legacy_journal.as_bytes()).is_err());

        let serial = DeviceSerial::parse("vehicle-1".to_string()).unwrap();
        let transport = FakeInstallTransport {
            admission_rejection: None,
            devices: Vec::new(),
            reports: VecDeque::from([
                workflow_report(
                    "restore",
                    "restore-prepare",
                    "running",
                    &transaction,
                    boot_one,
                    0,
                ),
                b"{\"schemaVersion\":1,\"state\":\"absent\"}\n".to_vec(),
                workflow_report(
                    "restore",
                    "restore-reboot-first",
                    "reboot-required",
                    &transaction,
                    boot_one,
                    1,
                ),
                workflow_report(
                    "restore",
                    "restore-runtime-apply",
                    "running",
                    &transaction,
                    boot_two,
                    1,
                ),
                workflow_report(
                    "restore",
                    "restore-complete",
                    "complete",
                    &transaction,
                    boot_three,
                    2,
                ),
            ]),
            absence: Vec::new(),
            boot_id: Vec::new(),
            operations: Vec::new(),
            prepared: Vec::new(),
            uploads: Vec::new(),
            seal: None,
            injected_errors: VecDeque::new(),
            inspection_errors: VecDeque::from([
                None,
                None,
                Some("inspect-operation failed: adb: device offline".to_string()),
            ]),
            start_server_errors: VecDeque::new(),
            update_manifest: Vec::new(),
            inspections: VecDeque::new(),
        };
        let mut core = DeviceCore::new(transport);
        assert_eq!(core.restore(&serial).unwrap(), transaction);
        assert!(!core
            .transport
            .operations
            .contains(&TransportOperation::StartRestore));
        assert!(core.transport.inspection_errors.is_empty());
    }

    #[test]
    fn wrong_install_transaction_and_fresh_restore_failure_fail_closed_once() {
        let (root, product) = test_product();
        let expected_transaction = "a".repeat(64);
        let wrong_transaction = "d".repeat(64);
        let serial = DeviceSerial::parse("vehicle-1".to_string()).unwrap();
        let wrong_install = FakeInstallTransport {
            admission_rejection: None,
            devices: Vec::new(),
            reports: VecDeque::from([
                b"{\"schemaVersion\":1,\"state\":\"absent\"}\n".to_vec(),
                workflow_report(
                    "install",
                    "install-prepare",
                    "running",
                    &wrong_transaction,
                    "00000000-0000-0000-0000-000000000001",
                    0,
                ),
            ]),
            absence: Vec::new(),
            boot_id: Vec::new(),
            operations: Vec::new(),
            prepared: Vec::new(),
            uploads: Vec::new(),
            seal: None,
            injected_errors: VecDeque::from([(
                TransportOperation::StartInstall,
                "adb: device offline".to_string(),
            )]),
            inspection_errors: VecDeque::new(),
            start_server_errors: VecDeque::new(),
            update_manifest: Vec::new(),
            inspections: VecDeque::new(),
        };
        let mut core = DeviceCore::new(wrong_install);
        assert_eq!(
            core.install(&serial, &product, &expected_transaction)
                .unwrap_err(),
            InstallError::Message(
                "install operation transaction changed during observation".to_string()
            )
        );
        assert_eq!(
            core.transport
                .operations
                .iter()
                .filter(|operation| **operation == TransportOperation::StartInstall)
                .count(),
            1
        );
        assert!(core.transport.injected_errors.is_empty());

        let transaction = "5".repeat(64);
        let boot = "00000000-0000-0000-0000-000000000001";
        let transport = FakeInstallTransport {
            admission_rejection: None,
            devices: Vec::new(),
            reports: VecDeque::from([
                b"{\"schemaVersion\":1,\"state\":\"absent\"}\n".to_vec(),
                workflow_report(
                    "restore",
                    "restore-prepare",
                    "failed",
                    &transaction,
                    boot,
                    0,
                ),
            ]),
            absence: Vec::new(),
            boot_id: Vec::new(),
            operations: Vec::new(),
            prepared: Vec::new(),
            uploads: Vec::new(),
            seal: None,
            injected_errors: VecDeque::new(),
            inspection_errors: VecDeque::new(),
            start_server_errors: VecDeque::new(),
            update_manifest: Vec::new(),
            inspections: VecDeque::new(),
        };
        let mut core = DeviceCore::new(transport);

        assert_eq!(core.restore(&serial).unwrap_err(), "fixture failure");
        assert_eq!(
            core.transport
                .operations
                .iter()
                .filter(|operation| **operation == TransportOperation::StartRestore)
                .count(),
            1
        );
        drop(product);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn explicit_initial_failed_restore_retries_once_and_tolerates_identical_pending_bytes() {
        let transaction = "6".repeat(64);
        let boot_one = "00000000-0000-0000-0000-000000000001";
        let boot_two = "00000000-0000-0000-0000-000000000002";
        let boot_three = "00000000-0000-0000-0000-000000000003";
        let failed = workflow_report(
            "restore",
            "restore-prepare",
            "failed",
            &transaction,
            boot_one,
            0,
        );
        let serial = DeviceSerial::parse("vehicle-1".to_string()).unwrap();
        let transport = FakeInstallTransport {
            admission_rejection: None,
            devices: Vec::new(),
            reports: VecDeque::from([
                failed.clone(),
                failed,
                workflow_report(
                    "restore",
                    "restore-firmware-verify",
                    "running",
                    &transaction,
                    boot_one,
                    0,
                ),
                workflow_report(
                    "restore",
                    "restore-reboot-first",
                    "reboot-required",
                    &transaction,
                    boot_one,
                    1,
                ),
                workflow_report(
                    "restore",
                    "restore-runtime-apply",
                    "running",
                    &transaction,
                    boot_two,
                    1,
                ),
                workflow_report(
                    "restore",
                    "restore-complete",
                    "complete",
                    &transaction,
                    boot_three,
                    2,
                ),
            ]),
            absence: Vec::new(),
            boot_id: Vec::new(),
            operations: Vec::new(),
            prepared: Vec::new(),
            uploads: Vec::new(),
            seal: None,
            injected_errors: VecDeque::new(),
            inspection_errors: VecDeque::new(),
            start_server_errors: VecDeque::new(),
            update_manifest: Vec::new(),
            inspections: VecDeque::new(),
        };
        let mut core = DeviceCore::new(transport);

        assert_eq!(core.restore(&serial).unwrap(), transaction);
        assert_eq!(
            core.transport
                .operations
                .iter()
                .filter(|operation| **operation == TransportOperation::StartRestore)
                .count(),
            1
        );
    }

    fn requested_ack(transaction: &str, boot: &str) -> Vec<u8> {
        format!("{{\"schemaVersion\":1,\"operation\":\"uninstall\",\"state\":\"requested\",\"transactionId\":\"{transaction}\",\"bootId\":\"{boot}\"}}\n").into_bytes()
    }

    struct FastUninstallTransport {
        inner: FakeInstallTransport,
        ack: Vec<u8>,
    }
    impl DeviceTransport for FastUninstallTransport {
        fn execute(
            &mut self,
            serial: &DeviceSerial,
            op: TransportOperation,
            input: Option<&mut (dyn Read + Send)>,
        ) -> Result<Vec<u8>, String> {
            if op == TransportOperation::RequestUninstall {
                self.inner.operations.push(op);
                return Ok(self.ack.clone());
            }
            self.inner.execute(serial, op, input)
        }
        fn pause(&mut self) {
            panic!("fast deletion must not poll for a missed report");
        }
        fn pause_for(&mut self, _: Duration) {
            panic!("fast deletion must not poll for a missed report");
        }
    }

    #[test]
    fn uninstall_fast_removal_uses_real_request_authority_without_observed_report() {
        let transaction = "4".repeat(64);
        let old = "00000000-0000-0000-0000-000000000001";
        let new = "00000000-0000-0000-0000-000000000002";
        let mut absence = serde_json::to_vec(&UninstallAbsence {
            schema_version: 1,
            boot_id: new.into(),
            checks: ABSENCE_CHECKS
                .into_iter()
                .map(|name| AbsenceCheck {
                    name: name.into(),
                    absent: true,
                })
                .collect(),
        })
        .unwrap();
        absence.push(b'\n');
        let absent = b"{\"schemaVersion\":1,\"state\":\"absent\"}\n".to_vec();
        let inner = FakeInstallTransport {
            reports: VecDeque::from([absent.clone(), absent.clone(), absent]),
            inspections: VecDeque::from([healthy_probe("1.0.0"), healthy_probe("1.0.0")]),
            absence,
            boot_id: format!("{new}\n").into_bytes(),
            ..Default::default()
        };
        let mut core = DeviceCore::new(FastUninstallTransport {
            inner,
            ack: requested_ack(&transaction, old),
        });
        let serial = DeviceSerial::parse("vehicle-1".into()).unwrap();
        let UninstallOutcome::Receipt(receipt) = core.uninstall(&serial, "1.0.0").unwrap() else {
            panic!("expected correlated receipt");
        };
        assert_eq!(receipt.transaction_id, transaction);
        assert_eq!(receipt.boot_id, new);
        assert_eq!(receipt.checks.len(), ABSENCE_CHECKS.len());
        assert_eq!(
            core.transport
                .inner
                .operations
                .iter()
                .filter(|x| **x == TransportOperation::RequestUninstall)
                .count(),
            1
        );
        assert!(core
            .transport
            .inner
            .operations
            .contains(&TransportOperation::EnforceSelinux));
    }

    fn fast_negative_transport(ack: Vec<u8>, next: Vec<u8>) -> FastUninstallTransport {
        FastUninstallTransport {
            inner: FakeInstallTransport {
                reports: VecDeque::from([
                    b"{\"schemaVersion\":1,\"state\":\"absent\"}\n".to_vec(),
                    next,
                ]),
                inspections: VecDeque::from([healthy_probe("1.0.0")]),
                ..Default::default()
            },
            ack,
        }
    }

    #[test]
    fn uninstall_fast_flow_rejects_nonempty_bad_ack_before_absence_completion() {
        let mut core = DeviceCore::new(fast_negative_transport(b"{}\n".to_vec(), Vec::new()));
        let serial = DeviceSerial::parse("vehicle-1".into()).unwrap();
        assert!(core
            .uninstall_normal(&serial, "1.0.0")
            .unwrap_err()
            .contains("acknowledgement"));
        assert!(!core
            .transport
            .inner
            .operations
            .contains(&TransportOperation::ObserveUninstallAbsence));
    }

    #[test]
    fn uninstall_fast_flow_rejects_foreign_report_and_initial_boot() {
        let tx = "4".repeat(64);
        let old = "00000000-0000-0000-0000-000000000001";
        let new = "00000000-0000-0000-0000-000000000002";
        for (report_tx, report_boot) in [("5".repeat(64), old), (tx.clone(), new)] {
            let report = workflow_report(
                "uninstall",
                "uninstall-prepare",
                "running",
                &report_tx,
                report_boot,
                0,
            );
            let mut core =
                DeviceCore::new(fast_negative_transport(requested_ack(&tx, old), report));
            let serial = DeviceSerial::parse("vehicle-1".into()).unwrap();
            assert!(core
                .uninstall_normal(&serial, "1.0.0")
                .unwrap_err()
                .contains("requested authority"));
            assert!(!core
                .transport
                .inner
                .operations
                .contains(&TransportOperation::ObserveUninstallAbsence));
        }
    }

    #[test]
    fn uninstall_ack_cannot_replace_a_report_observed_before_admission() {
        let tx = "4".repeat(64);
        let old = "00000000-0000-0000-0000-000000000001";
        let failed = workflow_report("uninstall", "uninstall-prepare", "failed", &tx, old, 0);
        let mut transport =
            fast_negative_transport(requested_ack(&"5".repeat(64), old), Vec::new());
        transport.inner.reports = VecDeque::from([failed]);
        let mut core = DeviceCore::new(transport);
        let serial = DeviceSerial::parse("vehicle-1".into()).unwrap();
        assert!(core
            .uninstall_normal(&serial, "1.0.0")
            .unwrap_err()
            .contains("requested authority"));
        assert!(!core
            .transport
            .inner
            .operations
            .contains(&TransportOperation::ObserveUninstallAbsence));
    }

    fn correlated_uninstall_request() -> UninstallRequestedAuthority {
        uninstall_requested_authority(
            format!("{{\"schemaVersion\":2,\"operation\":\"uninstall\",\"state\":\"requested\",\"transactionId\":\"{}\",\"bootId\":\"00000000-0000-0000-0000-000000000001\",\"requestNonce\":\"{}\",\"manifestSha256\":\"{}\"}}\n",
                "4".repeat(64), "5".repeat(64), "6".repeat(64)).as_bytes()
        ).unwrap().unwrap()
    }

    fn correlated_uninstall_reply(authority: &UninstallRequestedAuthority) -> Vec<u8> {
        let mut bytes = serde_json::to_vec(&serde_json::json!({
            "schemaVersion": 1, "operation": "uninstall", "state": "prepare-rolled-back",
            "transactionId": authority.transaction_id, "bootId": authority.boot_id,
            "requestNonce": authority.request_nonce, "manifestSha256": authority.manifest_sha256,
            "reason": "foreign recovery entry rejected"
        }))
        .unwrap();
        bytes.push(b'\n');
        bytes
    }

    struct CorrelatedResultTransport {
        inner: FastUninstallTransport,
        result: Result<Vec<u8>, String>,
        recovery_errors: VecDeque<String>,
        admission_seen: bool,
        pauses: usize,
    }
    impl DeviceTransport for CorrelatedResultTransport {
        fn execute(
            &mut self,
            serial: &DeviceSerial,
            operation: TransportOperation,
            input: Option<&mut (dyn Read + Send)>,
        ) -> Result<Vec<u8>, String> {
            if operation == TransportOperation::InspectUninstallAdmission {
                self.inner.inner.operations.push(operation);
                self.admission_seen = true;
                return self.result.clone();
            }
            if operation == TransportOperation::InspectInstalled && self.admission_seen {
                if let Some(error) = self.recovery_errors.pop_front() {
                    self.inner.inner.operations.push(operation);
                    return Err(error);
                }
            }
            self.inner.execute(serial, operation, input)
        }
        fn pause(&mut self) {
            panic!("definitive preadmission result must not wait");
        }
        fn pause_for(&mut self, _: Duration) {
            self.pauses += 1;
        }
    }

    fn correlated_result_transport(result: Result<Vec<u8>, String>) -> CorrelatedResultTransport {
        let authority = correlated_uninstall_request();
        let mut ack = serde_json::to_vec(&authority).unwrap();
        ack.push(b'\n');
        let mut inner = fast_negative_transport(
            ack,
            b"{\"schemaVersion\":1,\"state\":\"absent\"}\n".to_vec(),
        );
        inner.inner.inspections.push_back(healthy_probe("1.0.0"));
        inner.inner.inspections.push_back(healthy_probe("1.0.0"));
        CorrelatedResultTransport {
            inner,
            result,
            recovery_errors: VecDeque::new(),
            admission_seen: false,
            pauses: 0,
        }
    }

    #[test]
    fn uninstall_preparation_failure_exits_observer_without_wait_or_request_replay() {
        let authority = correlated_uninstall_request();
        let mut core = DeviceCore::new(correlated_result_transport(Ok(
            correlated_uninstall_reply(&authority),
        )));
        let serial = DeviceSerial::parse("vehicle-1".into()).unwrap();
        assert!(core
            .uninstall_normal(&serial, "1.0.0")
            .unwrap_err()
            .contains("foreign recovery entry rejected"));
        let ops = &core.transport.inner.inner.operations;
        assert_eq!(
            ops.iter()
                .filter(|op| **op == TransportOperation::RequestUninstall)
                .count(),
            1
        );
        assert_eq!(
            ops.iter()
                .filter(|op| **op == TransportOperation::InspectUninstallAdmission)
                .count(),
            1
        );
        assert!(!ops.contains(&TransportOperation::EmergencyUninstall));
    }

    #[test]
    fn uninstall_correlated_success_does_not_read_rollback_reply_after_admission() {
        let mut transport =
            correlated_result_transport(Err("must not read after admission".into()));
        let authority = correlated_uninstall_request();
        let new_boot = "00000000-0000-0000-0000-000000000002";
        transport.inner.inner.reports = VecDeque::from([
            b"{\"schemaVersion\":1,\"state\":\"absent\"}\n".to_vec(),
            workflow_report(
                "uninstall",
                "uninstall-absence-verify",
                "reboot-required",
                &authority.transaction_id,
                &authority.boot_id,
                1,
            ),
        ]);
        let mut absence: UninstallAbsence = serde_json::from_slice(include_bytes!(
            "../tests/fixtures/wire/uninstall-absence.json"
        ))
        .unwrap();
        absence.boot_id = new_boot.into();
        transport.inner.inner.absence = serde_json::to_vec(&absence).unwrap();
        transport.inner.inner.absence.push(b'\n');
        transport.inner.inner.boot_id = format!("{new_boot}\n").into_bytes();
        let mut core = DeviceCore::new(transport);
        let serial = DeviceSerial::parse("vehicle-1".into()).unwrap();
        let UninstallOutcome::Receipt(receipt) = core.uninstall_normal(&serial, "1.0.0").unwrap()
        else {
            panic!("expected correlated success receipt");
        };
        assert_eq!(receipt.transaction_id, authority.transaction_id);
        let ops = &core.transport.inner.inner.operations;
        assert!(!ops.contains(&TransportOperation::InspectUninstallAdmission));
        assert_eq!(
            ops.iter()
                .filter(|op| **op == TransportOperation::RequestUninstall)
                .count(),
            1
        );
    }

    #[test]
    fn uninstall_removed_admission_endpoint_still_requires_full_correlated_receipt() {
        let authority = correlated_uninstall_request();
        let new_boot = "00000000-0000-0000-0000-000000000002";
        let mut transport =
            correlated_result_transport(Err("sh: /data/voboost/voboost-daemon: not found".into()));
        transport.recovery_errors = VecDeque::from([
            "sh: /data/voboost/voboost-daemon: not found".into(),
            "error: device offline".into(),
        ]);
        transport.inner.inner.inspections = VecDeque::from([
            healthy_probe("1.0.0"),
            b"{\"schemaVersion\":1,\"installed\":false}\n".to_vec(),
        ]);
        let mut absence: UninstallAbsence = serde_json::from_slice(include_bytes!(
            "../tests/fixtures/wire/uninstall-absence.json"
        ))
        .unwrap();
        absence.boot_id = new_boot.into();
        transport.inner.inner.absence = serde_json::to_vec(&absence).unwrap();
        transport.inner.inner.absence.push(b'\n');
        transport.inner.inner.boot_id = format!("{new_boot}\n").into_bytes();
        let mut core = DeviceCore::new(transport);
        let serial = DeviceSerial::parse("vehicle-1".into()).unwrap();
        let UninstallOutcome::Receipt(receipt) = core.uninstall_normal(&serial, "1.0.0").unwrap()
        else {
            panic!("expected full uninstall receipt");
        };
        assert_eq!(receipt.transaction_id, authority.transaction_id);
        assert_eq!(receipt.boot_id, new_boot);
        assert_eq!(receipt.checks.len(), ABSENCE_CHECKS.len());
        let ops = &core.transport.inner.inner.operations;
        assert!(ops.contains(&TransportOperation::EnforceSelinux));
        assert!(ops.contains(&TransportOperation::WaitBootCompleted));
        assert!(!ops.contains(&TransportOperation::EmergencyUninstall));
        assert_eq!(
            ops.iter()
                .filter(|op| **op == TransportOperation::RequestUninstall)
                .count(),
            1
        );
    }

    #[test]
    fn uninstall_removed_endpoint_rejects_each_remaining_surface() {
        for failed_check in 0..ABSENCE_CHECKS.len() {
            let new_boot = "00000000-0000-0000-0000-000000000002";
            let mut transport = correlated_result_transport(Err(
                "sh: /data/voboost/voboost-daemon: not found".into(),
            ));
            transport.inner.inner.inspections = VecDeque::from([
                healthy_probe("1.0.0"),
                b"{\"schemaVersion\":1,\"installed\":false}\n".to_vec(),
            ]);
            let mut absence: UninstallAbsence = serde_json::from_slice(include_bytes!(
                "../tests/fixtures/wire/uninstall-absence.json"
            ))
            .unwrap();
            absence.boot_id = new_boot.into();
            absence.checks[failed_check].absent = false;
            transport.inner.inner.absence = serde_json::to_vec(&absence).unwrap();
            transport.inner.inner.absence.push(b'\n');
            transport.inner.inner.boot_id = format!("{new_boot}\n").into_bytes();
            let mut core = DeviceCore::new(transport);
            let serial = DeviceSerial::parse("vehicle-1".into()).unwrap();
            let error = core.uninstall_normal(&serial, "1.0.0").unwrap_err();
            assert!(
                error.contains(ABSENCE_CHECKS[failed_check]),
                "{failed_check}: {error}"
            );
            let ops = &core.transport.inner.inner.operations;
            assert!(ops.contains(&TransportOperation::EnforceSelinux));
            assert!(ops.contains(&TransportOperation::WaitBootCompleted));
            assert!(!ops.contains(&TransportOperation::EmergencyUninstall));
            assert_eq!(
                ops.iter()
                    .filter(|op| **op == TransportOperation::RequestUninstall)
                    .count(),
                1
            );
        }
    }

    #[test]
    fn uninstall_missing_admission_endpoint_rejects_non_absent_installation() {
        for inspection in [
            healthy_probe("1.0.0"),
            b"{}\n".to_vec(),
            b"{\"schemaVersion\":1,\"installed\":false,\"extra\":true}\n".to_vec(),
        ] {
            let mut transport = correlated_result_transport(Err("endpoint unavailable".into()));
            transport.inner.inner.inspections =
                VecDeque::from([healthy_probe("1.0.0"), inspection]);
            let mut core = DeviceCore::new(transport);
            let serial = DeviceSerial::parse("vehicle-1".into()).unwrap();
            let error = core.uninstall_normal(&serial, "1.0.0").unwrap_err();
            assert!(error.starts_with(ADMISSION_OBSERVATION_REJECTED), "{error}");
            let ops = &core.transport.inner.inner.operations;
            assert!(!ops.contains(&TransportOperation::ObserveUninstallAbsence));
            assert!(!ops.contains(&TransportOperation::EmergencyUninstall));
        }
    }

    #[test]
    fn uninstall_missing_endpoint_inspection_deadline_does_not_authorize_completion() {
        let mut core = DeviceCore::new(correlated_result_transport(Err(
            "endpoint unavailable".into()
        )));
        let serial = DeviceSerial::parse("vehicle-1".into()).unwrap();
        let error = core
            .wait_for_removed_installation(&serial, "1.0.0", WaitBudget::expired_for_test())
            .unwrap_err();
        assert!(
            error.contains("installed inspection deadline expired"),
            "unexpected deadline failure: {error}"
        );
        assert!(core.transport.inner.inner.operations.is_empty());
    }

    #[test]
    fn uninstall_malformed_admission_envelope_never_falls_back_to_absence() {
        let mut transport = correlated_result_transport(Ok(b"{}\n".to_vec()));
        transport.inner.inner.inspections = VecDeque::from([
            healthy_probe("1.0.0"),
            b"{\"schemaVersion\":1,\"installed\":false}\n".to_vec(),
        ]);
        let mut core = DeviceCore::new(transport);
        let serial = DeviceSerial::parse("vehicle-1".into()).unwrap();
        let error = core.uninstall_normal(&serial, "1.0.0").unwrap_err();
        assert!(error.starts_with(ADMISSION_OBSERVATION_REJECTED));
        assert_eq!(core.transport.inner.inner.inspections.len(), 1);
        assert!(!core
            .transport
            .inner
            .inner
            .operations
            .contains(&TransportOperation::ObserveUninstallAbsence));
    }

    #[test]
    fn uninstall_untrusted_result_read_never_authorizes_emergency_cleanup() {
        for result in [Err("untrusted result symlink".into()), Ok(b"{}".to_vec())] {
            let mut core = DeviceCore::new(correlated_result_transport(result));
            let serial = DeviceSerial::parse("vehicle-1".into()).unwrap();
            let error = core.uninstall(&serial, "1.0.0").unwrap_err();
            assert!(error.starts_with(ADMISSION_OBSERVATION_REJECTED), "{error}");
            let ops = &core.transport.inner.inner.operations;
            assert!(!ops.contains(&TransportOperation::EmergencyUninstall));
            assert!(!ops.contains(&TransportOperation::RelaxSelinux));
            assert_eq!(
                ops.iter()
                    .filter(|op| **op == TransportOperation::RequestUninstall)
                    .count(),
                1
            );
        }
    }

    #[test]
    fn uninstall_preparation_failure_is_correlated_and_definitive_without_replay() {
        let authority = correlated_uninstall_request();
        let reply = correlated_uninstall_reply(&authority);
        let reason = uninstall_preparation_failure(&reply, &authority)
            .unwrap()
            .unwrap();
        assert!(reason.contains("foreign recovery entry rejected"));
        assert!(reason.contains("before admission"));
        assert_eq!(
            uninstall_preparation_failure(
                b"{\"schemaVersion\":1,\"state\":\"absent\"}\n",
                &authority
            )
            .unwrap(),
            None
        );
    }

    #[test]
    fn correlated_cluster_failure_is_not_described_as_rollback_or_pending() {
        let authority = correlated_uninstall_request();
        let mut reply: serde_json::Value =
            serde_json::from_slice(&correlated_uninstall_reply(&authority)).unwrap();
        reply["state"] = "prepare-failed".into();
        reply["reason"] = "Cluster receipt journal unavailable; retry removal".into();
        let reason =
            uninstall_preparation_failure(&serde_json::to_vec(&reply).unwrap(), &authority)
                .unwrap()
                .unwrap();
        assert!(reason.contains("failed before admission"));
        assert!(reason.contains("retry removal"));
        assert!(!reason.contains("rolled back"));
    }

    #[test]
    fn uninstall_preparation_failure_does_not_adopt_old_nonce_boot_manifest_or_transaction() {
        let authority = correlated_uninstall_request();
        for key in ["requestNonce", "manifestSha256", "transactionId", "bootId"] {
            let mut reply: serde_json::Value =
                serde_json::from_slice(&correlated_uninstall_reply(&authority)).unwrap();
            reply[key] = serde_json::Value::String(if key == "bootId" {
                "00000000-0000-0000-0000-000000000002".into()
            } else {
                "7".repeat(64)
            });
            assert_eq!(
                uninstall_preparation_failure(&serde_json::to_vec(&reply).unwrap(), &authority)
                    .unwrap(),
                None,
                "{key}"
            );
        }
    }

    #[test]
    fn uninstall_preparation_failure_rejects_untrusted_shape_without_emergency_authority() {
        let authority = correlated_uninstall_request();
        for bytes in [
            b"{}".as_slice(),
            b"null",
            b"{\"schemaVersion\":1,\"state\":\"complete\"}",
        ] {
            assert!(uninstall_preparation_failure(bytes, &authority)
                .unwrap_err()
                .starts_with(ADMISSION_OBSERVATION_REJECTED));
        }
        let mut reply: serde_json::Value =
            serde_json::from_slice(&correlated_uninstall_reply(&authority)).unwrap();
        reply["reason"] = serde_json::Value::String("x".repeat(257));
        assert!(
            uninstall_preparation_failure(&serde_json::to_vec(&reply).unwrap(), &authority)
                .unwrap_err()
                .starts_with(ADMISSION_OBSERVATION_REJECTED)
        );
        reply["reason"] = "fine".into();
        reply["foreignField"] = true.into();
        assert!(
            uninstall_preparation_failure(&serde_json::to_vec(&reply).unwrap(), &authority)
                .is_err()
        );
    }

    #[test]
    fn uninstall_requested_authority_strict_parser_and_legacy() {
        let tx = "4".repeat(64);
        let boot = "00000000-0000-0000-0000-000000000001";
        assert_eq!(uninstall_requested_authority(b"").unwrap(), None);
        let good = requested_ack(&tx, boot);
        let value = uninstall_requested_authority(&good).unwrap().unwrap();
        assert_eq!(value.transaction_id, tx);
        for bad in [
            b" ".to_vec(),
            b"{}\n".to_vec(),
            good[..good.len() - 1].to_vec(),
            String::from_utf8(good.clone())
                .unwrap()
                .replace("requested", "prepared")
                .into_bytes(),
            String::from_utf8(good.clone())
                .unwrap()
                .replace("uninstall", "install")
                .into_bytes(),
            String::from_utf8(good.clone())
                .unwrap()
                .replace("schemaVersion\":1", "schemaVersion\":2")
                .into_bytes(),
            String::from_utf8(good.clone())
                .unwrap()
                .replace("transactionId", "extra")
                .into_bytes(),
            String::from_utf8(good.clone())
                .unwrap()
                .replace(&tx, "invalid")
                .into_bytes(),
            String::from_utf8(good.clone())
                .unwrap()
                .replace(boot, "invalid")
                .into_bytes(),
            String::from_utf8(good.clone())
                .unwrap()
                .replace(
                    "\"schemaVersion\":1",
                    "\"schemaVersion\":1,\"schemaVersion\":1",
                )
                .into_bytes(),
            vec![b'x'; 1025],
        ] {
            assert!(
                uninstall_requested_authority(&bad).is_err(),
                "accepted {:?}",
                bad
            );
        }
    }

    #[test]
    fn uninstall_requested_authority_checks_initial_identity_preserves_reboot_lineage() {
        let tx = "4".repeat(64);
        let old = "00000000-0000-0000-0000-000000000001";
        let new = "00000000-0000-0000-0000-000000000002";
        let value = uninstall_requested_authority(&requested_ack(&tx, old))
            .unwrap()
            .unwrap();
        assert!(value.check_report(&tx, old, 0).is_ok());
        assert!(value.check_report(&"5".repeat(64), old, 0).is_err());
        assert!(value.check_report(&tx, new, 0).is_err());
        assert!(value.check_report(&tx, new, 1).is_ok());
        assert!(value.check_report(&"5".repeat(64), new, 1).is_err());
    }

    #[test]
    fn uninstall_requires_new_boot_and_exact_external_absence_receipt() {
        let transaction = "4".repeat(64);
        let boot_one = "00000000-0000-0000-0000-000000000001";
        let boot_two = "00000000-0000-0000-0000-000000000002";
        let mut absence = serde_json::to_vec(&UninstallAbsence {
            schema_version: 1,
            boot_id: boot_two.to_string(),
            checks: ABSENCE_CHECKS
                .into_iter()
                .map(|name| AbsenceCheck {
                    name: name.to_string(),
                    absent: true,
                })
                .collect(),
        })
        .unwrap();
        absence.push(b'\n');
        let serial = DeviceSerial::parse("vehicle-1".to_string()).unwrap();
        let transport = FakeInstallTransport {
            admission_rejection: None,
            devices: Vec::new(),
            reports: VecDeque::from([
                b"{\"schemaVersion\":1,\"state\":\"absent\"}\n".to_vec(),
                b"{\"schemaVersion\":1,\"state\":\"absent\"}\n".to_vec(),
                workflow_report(
                    "uninstall",
                    "uninstall-absence-verify",
                    "reboot-required",
                    &transaction,
                    boot_one,
                    1,
                ),
            ]),
            absence,
            boot_id: format!("{boot_two}\n").into_bytes(),
            operations: Vec::new(),
            prepared: Vec::new(),
            uploads: Vec::new(),
            seal: None,
            injected_errors: VecDeque::new(),
            inspection_errors: VecDeque::new(),
            start_server_errors: VecDeque::new(),
            update_manifest: Vec::new(),
            // Preflight and ordinary admission independently confirm installed identity.
            inspections: VecDeque::from([healthy_probe("1.0.0"), healthy_probe("1.0.0")]),
        };
        let mut core = DeviceCore::new(transport);
        let receipt = match core.uninstall(&serial, "1.0.0").unwrap() {
            UninstallOutcome::Receipt(receipt) => receipt,
            _ => panic!("expected correlated receipt"),
        };
        assert_eq!(receipt.transaction_id, transaction);
        assert_eq!(receipt.boot_id, boot_two);
        assert_eq!(receipt.checks.len(), ABSENCE_CHECKS.len());
        assert!(core
            .transport
            .operations
            .contains(&TransportOperation::RequestUninstall));
        assert!(core
            .transport
            .operations
            .contains(&TransportOperation::ReadBootId));
        assert!(!core
            .transport
            .operations
            .contains(&TransportOperation::WaitForDisconnect));
        assert!(core
            .transport
            .operations
            .contains(&TransportOperation::ObserveUninstallAbsence));

        let mut hostile = serde_json::to_vec(&UninstallAbsence {
            schema_version: 1,
            boot_id: boot_one.to_string(),
            checks: ABSENCE_CHECKS
                .into_iter()
                .map(|name| AbsenceCheck {
                    name: name.to_string(),
                    absent: true,
                })
                .collect(),
        })
        .unwrap();
        hostile.push(b'\n');
        assert!(uninstall_receipt(&hostile, "5".repeat(64), boot_one).is_err());
    }

    #[test]
    fn uninstall_already_absent_succeeds_without_mutation_when_proven_absent() {
        let boot = "00000000-0000-0000-0000-00000000000a";
        let mut absence = serde_json::to_vec(&UninstallAbsence {
            schema_version: 1,
            boot_id: boot.to_string(),
            checks: ABSENCE_CHECKS
                .into_iter()
                .map(|name| AbsenceCheck {
                    name: name.to_string(),
                    absent: true,
                })
                .collect(),
        })
        .unwrap();
        absence.push(b'\n');
        let serial = DeviceSerial::parse("vehicle-1".to_string()).unwrap();
        let transport = FakeInstallTransport {
            admission_rejection: None,
            devices: Vec::new(),
            reports: VecDeque::from([b"{\"schemaVersion\":1,\"state\":\"absent\"}\n".to_vec()]),
            absence,
            boot_id: Vec::new(),
            operations: Vec::new(),
            prepared: Vec::new(),
            uploads: Vec::new(),
            seal: None,
            injected_errors: VecDeque::new(),
            inspection_errors: VecDeque::new(),
            start_server_errors: VecDeque::new(),
            update_manifest: Vec::new(),
            inspections: VecDeque::from([b"{\"schemaVersion\":1,\"installed\":false}\n".to_vec()]),
        };
        let mut core = DeviceCore::new(transport);
        let outcome = core.uninstall(&serial, "1.0.0").unwrap();
        let already_absent = match outcome {
            UninstallOutcome::AlreadyAbsent(already_absent) => already_absent,
            _ => panic!("expected already-absent outcome"),
        };
        assert_eq!(already_absent.boot_id, boot);
        assert_eq!(already_absent.checks.len(), ABSENCE_CHECKS.len());
        assert!(!core
            .transport
            .operations
            .contains(&TransportOperation::RequestUninstall));
        assert!(core
            .transport
            .operations
            .contains(&TransportOperation::InspectInstalled));
        assert!(core
            .transport
            .operations
            .contains(&TransportOperation::ObserveUninstallAbsence));
    }

    #[test]
    fn uninstall_already_absent_fails_closed_on_partial_absence() {
        let boot = "00000000-0000-0000-0000-00000000000b";
        let partial_checks: Vec<AbsenceCheck> = ABSENCE_CHECKS
            .into_iter()
            .map(|name| AbsenceCheck {
                name: name.to_string(),
                absent: name != "package",
            })
            .collect();
        let mut absence = serde_json::to_vec(&UninstallAbsence {
            schema_version: 1,
            boot_id: boot.to_string(),
            checks: partial_checks,
        })
        .unwrap();
        absence.push(b'\n');
        let serial = DeviceSerial::parse("vehicle-1".to_string()).unwrap();
        let transport = FakeInstallTransport {
            admission_rejection: None,
            devices: Vec::new(),
            reports: VecDeque::from([b"{\"schemaVersion\":1,\"state\":\"absent\"}\n".to_vec()]),
            absence,
            boot_id: Vec::new(),
            operations: Vec::new(),
            prepared: Vec::new(),
            uploads: Vec::new(),
            seal: None,
            injected_errors: VecDeque::new(),
            inspection_errors: VecDeque::new(),
            start_server_errors: VecDeque::new(),
            update_manifest: Vec::new(),
            inspections: VecDeque::from([b"{\"schemaVersion\":1,\"installed\":false}\n".to_vec()]),
        };
        let mut core = DeviceCore::new(transport);
        assert!(core.uninstall(&serial, "1.0.0").is_err());
        assert!(!core
            .transport
            .operations
            .contains(&TransportOperation::RequestUninstall));
    }

    #[test]
    fn uninstall_already_absent_falls_through_to_admission_when_installed() {
        let transaction = "7".repeat(64);
        let boot_one = "00000000-0000-0000-0000-000000000001";
        let boot_two = "00000000-0000-0000-0000-000000000002";
        let mut absence = serde_json::to_vec(&UninstallAbsence {
            schema_version: 1,
            boot_id: boot_two.to_string(),
            checks: ABSENCE_CHECKS
                .into_iter()
                .map(|name| AbsenceCheck {
                    name: name.to_string(),
                    absent: true,
                })
                .collect(),
        })
        .unwrap();
        absence.push(b'\n');
        let serial = DeviceSerial::parse("vehicle-1".to_string()).unwrap();
        let transport = FakeInstallTransport {
            admission_rejection: None,
            devices: Vec::new(),
            reports: VecDeque::from([
                b"{\"schemaVersion\":1,\"state\":\"absent\"}\n".to_vec(),
                b"{\"schemaVersion\":1,\"state\":\"absent\"}\n".to_vec(),
                workflow_report(
                    "uninstall",
                    "uninstall-absence-verify",
                    "reboot-required",
                    &transaction,
                    boot_one,
                    1,
                ),
            ]),
            absence,
            boot_id: format!("{boot_two}\n").into_bytes(),
            operations: Vec::new(),
            prepared: Vec::new(),
            uploads: Vec::new(),
            seal: None,
            injected_errors: VecDeque::new(),
            inspection_errors: VecDeque::new(),
            start_server_errors: VecDeque::new(),
            update_manifest: Vec::new(),
            // Preflight and ordinary admission independently confirm installed identity.
            inspections: VecDeque::from([healthy_probe("1.0.0"), healthy_probe("1.0.0")]),
        };
        let mut core = DeviceCore::new(transport);
        let receipt = match core.uninstall(&serial, "1.0.0").unwrap() {
            UninstallOutcome::Receipt(receipt) => receipt,
            _ => panic!("expected correlated receipt"),
        };
        assert_eq!(receipt.transaction_id, transaction);
        assert_eq!(receipt.boot_id, boot_two);
        assert!(core
            .transport
            .operations
            .contains(&TransportOperation::RequestUninstall));
    }

    #[cfg(unix)]
    #[test]
    fn native_can_observation_rejects_stderr_on_its_exact_readonly_route() {
        let snapshot = r#"{"schemaVersion":1,"producer":"actual_kernel_rx","bootId":"11111111-1111-1111-1111-111111111111","writerId":"11111111111111111111111111111111","receiverEpoch":"1","status":"active","earliestSeq":"1","latestSeq":"0","nextCursor":"0","dropped":"0","discarded":"0","errors":"0","hasMore":false,"gap":false,"sampledBootMs":"1","records":[]}"#;
        for operation in [
            TransportOperation::WaitForNativeCan,
            TransportOperation::ObserveNativeCan(7),
        ] {
            for warning in [false, true] {
                let directory = std::env::temp_dir().join(format!(
                    "voboost-native-can-stderr-{}-{}-{warning}",
                    std::process::id(),
                    if operation == TransportOperation::WaitForNativeCan {
                        "wait"
                    } else {
                        "read"
                    }
                ));
                std::fs::create_dir(&directory).unwrap();
                let script = directory.join("fake-adb.sh");
                let arguments = directory.join("arguments.txt");
                std::fs::write(&script,format!("printf '%s\n' \"$@\" > '{arguments}'\nprintf '%s\n' '{snapshot}'\n{stderr}\n",arguments=arguments.display(),stderr=if warning {"printf 'native receive warning\n' >&2"}else{""})).unwrap();
                let mut transport = LinuxAdbAuthority::test_shell(script).unwrap();
                let serial = DeviceSerial::parse("emulator-5584".into()).unwrap();
                let result = transport.execute(&serial, operation.clone(), None);
                let actual = std::fs::read_to_string(arguments).unwrap();
                let expected = if operation == TransportOperation::WaitForNativeCan {
                    vec!["-s", "emulator-5584", "wait-for-device"]
                } else {
                    vec![
                        "-s",
                        "emulator-5584",
                        "shell",
                        "-T",
                        "sh",
                        "-c",
                        "'exec /data/voboost/voboost-daemon --observe-native-can 7'",
                    ]
                };
                assert_eq!(actual.lines().collect::<Vec<_>>(), expected);
                if warning {
                    assert!(result.unwrap_err().contains("stderr"));
                } else {
                    assert_eq!(result.unwrap(), format!("{snapshot}\n").as_bytes());
                }
                std::fs::remove_dir_all(directory).unwrap();
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn download_logs_rejects_stderr_even_on_a_zero_exit() {
        // Unified stderr/completeness contract (desktop logs.rs rejects any
        // stderr on the binary log export): the same response with a warning
        // on stderr must fail closed here too, not surface the stdout bytes
        // as a successful export.
        let directory =
            std::env::temp_dir().join(format!("voboost-fake-adb-stderr-{}", std::process::id()));
        std::fs::create_dir(&directory).unwrap();
        let script = directory.join("fake-adb.sh");
        let export = directory.join("export.bin");
        std::fs::write(&export, log_stream(b"{}\n", b"{}")).unwrap();
        std::fs::write(
            &script,
            format!(
                "if test \"$1\" = start-server; then exit 0; fi\nif test \"$1\" = devices; then printf 'List of devices attached\nvehicle-1 device product:voyah model:Free\n'; exit 0; fi\nif test \"$1\" = -s && {{ test \"$3\" = wait-for-device || test \"$3\" = root; }}; then exit 0; fi\nif test \"$1\" = -s && test \"$3\" = shell && test \"$4\" = -T; then cat '{export}'; printf 'warning: log collection degraded\n' >&2; exit 0; fi\nexit 91\n",
            export = export.display()
            ),
        )
        .unwrap();
        let transport = LinuxAdbAuthority::test_shell(script).unwrap();
        let mut core = DeviceCore::new(transport);
        let serial = core.select_device(None).unwrap();
        let refused = core.download_logs(&serial).unwrap_err();
        assert!(refused.contains("exit=Some(0)"));
        assert!(refused.contains("stdoutBytes="));
        assert!(!refused.contains("collection degraded"));
        assert!(
            refused.contains("stderr"),
            "a zero-exit export with stderr must fail closed with an explicit stderr reason, got: {refused}"
        );
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn fake_adb_process_binds_enumeration_and_logs_to_the_selected_serial() {
        let directory = std::env::temp_dir().join(format!(
            "voboost-fake-adb-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&directory).unwrap();
        let script = directory.join("fake-adb.sh");
        let capture = directory.join("args.txt");
        let export = directory.join("export.bin");
        std::fs::write(&export, log_stream(b"{}\n", b"{}")).unwrap();
        std::fs::write(
            &script,
            format!(
                "printf '%s\\n' \"$@\" > '{capture}'\nif test \"$1\" = start-server; then exit 0; fi\nif test \"$1\" = devices; then printf 'List of devices attached\\nvehicle-1 device product:voyah model:Free\\n'; exit 0; fi\nif test \"$1\" = -s && {{ test \"$3\" = wait-for-device || test \"$3\" = root; }}; then exit 0; fi\nif test \"$1\" = -s && test \"$2\" = vehicle-1 && test \"$3\" = shell && test \"$4\" = -T && test \"$5\" = sh && test \"$6\" = -c && test \"$7\" = \"'exec /data/voboost/voboost-daemon --logs'\"; then cat '{export}'; exit 0; fi\nexit 91\n",
                capture = capture.display(),
                export = export.display()
            ),
        )
        .unwrap();
        let transport = LinuxAdbAuthority::test_shell(script).unwrap();
        let mut core = DeviceCore::new(transport);
        let serial = core.select_device(None).unwrap();
        let bytes = core.download_logs(&serial).unwrap();
        assert_eq!(
            crate::log_core::parse_export(bytes).unwrap().records,
            b"{}\n"
        );
        assert_eq!(
            std::fs::read_to_string(capture).unwrap(),
            "-s\nvehicle-1\nshell\n-T\nsh\n-c\n'exec /data/voboost/voboost-daemon --logs'\n"
        );
        std::fs::remove_dir_all(directory).unwrap();
    }
}

#[cfg(test)]
mod icon_cache_recovery_tests {
    use super::icon_cache_recovery_needs_reboot;
    #[test]
    fn icon_cache_recovery_admission_is_closed_and_required() {
        assert!(
            icon_cache_recovery_needs_reboot(br#"{"schemaVersion":1,"needsReboot":true}"#).unwrap()
        );
        assert!(
            !icon_cache_recovery_needs_reboot(br#"{"schemaVersion":1,"needsReboot":false}"#)
                .unwrap()
        );
        for bytes in [
            br#"{}"#.as_slice(),
            br#"{"schemaVersion":2,"needsReboot":true}"#,
            br#"{"schemaVersion":1,"needsReboot":true,"path":"/other"}"#,
            br#"{"schemaVersion":1,"needsReboot":true,"needsReboot":false}"#,
        ] {
            assert!(icon_cache_recovery_needs_reboot(bytes).is_err());
        }
    }
}

#[cfg(test)]
mod absent_policy_reboot_tests {
    use super::*;
    fn absence(policy: bool, residual: bool) -> Vec<u8> {
        let v = UninstallAbsence {
            schema_version: 1,
            boot_id: "00000000-0000-0000-0000-000000000001".into(),
            checks: ABSENCE_CHECKS
                .iter()
                .enumerate()
                .map(|(i, n)| AbsenceCheck {
                    name: (*n).into(),
                    absent: if *n == "policy" {
                        policy
                    } else {
                        !(residual && i == 0)
                    },
                })
                .collect(),
        };
        let mut b = serde_json::to_vec(&v).unwrap();
        b.push(b'\n');
        b
    }
    #[test]
    fn only_policy_fence_rejects_residual_and_malformed_observations() {
        assert!(already_absent_only_policy_unproven(&absence(false, false)).unwrap());
        assert!(!already_absent_only_policy_unproven(&absence(true, false)).unwrap());
        assert!(!already_absent_only_policy_unproven(&absence(false, true)).unwrap());
        assert!(already_absent_only_policy_unproven(b"{}\n").is_err());
        let mut v = absence(false, false);
        v.pop();
        assert!(already_absent_only_policy_unproven(&v).is_err());
    }
    struct Probe {
        operations: Vec<TransportOperation>,
        residual: bool,
    }
    impl DeviceTransport for Probe {
        fn execute(
            &mut self,
            _: &DeviceSerial,
            op: TransportOperation,
            _: Option<&mut (dyn Read + Send)>,
        ) -> Result<Vec<u8>, String> {
            self.operations.push(op.clone());
            match op {
                TransportOperation::InspectInstalled => {
                    Ok(b"{\"schemaVersion\":1,\"installed\":false}\n".to_vec())
                }
                TransportOperation::ObserveUninstallAbsence => Ok(absence(false, self.residual)),
                TransportOperation::ObserveCleanInstallAbsence => Ok(absence(false, self.residual)),
                TransportOperation::ReadCurrentBootPolicyInputs => Ok(b"{}\n".to_vec()),
                TransportOperation::WaitForDevice | TransportOperation::Root => Ok(vec![]),
                _ => panic!("forbidden/unexpected operation: {op:?}"),
            }
        }
    }
    #[test]
    fn invalid_stock_witness_never_reboots_or_enters_emergency() {
        let mut core = DeviceCore::new(Probe {
            operations: vec![],
            residual: false,
        });
        let serial = DeviceSerial::parse("emulator-5562".into()).unwrap();
        assert!(core
            .retry_absent_policy_with_stock_boot(&serial, "1.0.0-beta1")
            .is_err());
        assert_eq!(
            core.transport
                .operations
                .iter()
                .filter(|o| !matches!(
                    o,
                    TransportOperation::WaitForDevice | TransportOperation::Root
                ))
                .cloned()
                .collect::<Vec<_>>(),
            vec![
                TransportOperation::InspectInstalled,
                TransportOperation::ObserveUninstallAbsence,
                TransportOperation::ObserveCleanInstallAbsence,
                TransportOperation::ReadCurrentBootPolicyInputs
            ]
        );
    }
    #[test]
    fn residual_product_does_not_authorize_stock_reboot() {
        let mut core = DeviceCore::new(Probe {
            operations: vec![],
            residual: true,
        });
        let serial = DeviceSerial::parse("emulator-5562".into()).unwrap();
        assert!(core
            .retry_absent_policy_with_stock_boot(&serial, "1.0.0-beta1")
            .unwrap()
            .is_none());
        assert_eq!(
            core.transport
                .operations
                .iter()
                .filter(|o| !matches!(
                    o,
                    TransportOperation::WaitForDevice | TransportOperation::Root
                ))
                .cloned()
                .collect::<Vec<_>>(),
            vec![
                TransportOperation::InspectInstalled,
                TransportOperation::ObserveUninstallAbsence
            ]
        );
    }

    struct FreshProbe {
        operations: Vec<TransportOperation>,
        rebooted: bool,
        final_policy: bool,
        final_old_boot: bool,
        initial_policy: bool,
        direct_policy: bool,
    }
    impl DeviceTransport for FreshProbe {
        fn execute(
            &mut self,
            _: &DeviceSerial,
            op: TransportOperation,
            _: Option<&mut (dyn Read + Send)>,
        ) -> Result<Vec<u8>, String> {
            self.operations.push(op.clone());
            match op {
                TransportOperation::InspectInstalled => {
                    Ok(b"{\"schemaVersion\":1,\"installed\":false}\n".to_vec())
                }
                TransportOperation::ObserveUninstallAbsence => {
                    Ok(absence(self.initial_policy, false))
                }
                TransportOperation::ObserveCleanInstallAbsence => {
                    Ok(absence(self.direct_policy, false))
                }
                TransportOperation::ReadCurrentBootPolicyInputs => {
                    let bytes = vec![b'a'; 64];
                    let v = serde_json::json!({"schemaVersion":2,"path":"/vendor/etc/selinux/precompiled_sepolicy","size":372436,
                    "sha256":"b".repeat(64),"uid":0,"gid":0,"mode":"0644","context":"u:object_r:vendor_file:s0",
                    "sidecars":[{"path":"/vendor/etc/selinux/precompiled_sepolicy.plat_and_mapping.sha256","present":true,
                    "pristine":bytes,"sha256":format!("{:x}",Sha256::digest(&bytes)),"uid":0,"gid":0,"mode":420,"selinuxContext":b"u:object_r:vendor_file:s0".to_vec()}]});
                    let mut b = serde_json::to_vec(&v).unwrap();
                    b.push(b'\n');
                    Ok(b)
                }
                TransportOperation::ReadBootPolicyInputs => {
                    let mut s = "stock-cil-v1|28|28.0|30\n".to_string();
                    for p in [
                        "/system/bin/secilc",
                        "/vendor/etc/selinux/plat_sepolicy_vers.txt",
                        "/system/etc/selinux/plat_sepolicy.cil",
                        "/system/etc/selinux/mapping/28.0.cil",
                        "/vendor/etc/selinux/vendor_sepolicy.cil",
                        "/vendor/etc/selinux/plat_pub_versioned.cil",
                    ] {
                        let meta = if p == "/system/bin/secilc" {
                            "0:0:755:1"
                        } else {
                            "0:0:644:1"
                        };
                        s.push_str(&format!(
                            "{p}|1|{}|{meta}|u:object_r:vendor_file:s0\n",
                            "c".repeat(64)
                        ));
                    }
                    s.push_str("/vendor/etc/selinux/nonplat_sepolicy.cil|absent\n/odm/etc/selinux/odm_sepolicy.cil|absent\n");
                    s.push_str(&format!("/system/etc/selinux/plat_and_mapping_sepolicy.cil.sha256|1|{}|0:0:644:1|u:object_r:vendor_file:s0\n","d".repeat(64)));
                    Ok(s.into_bytes())
                }
                TransportOperation::ReadBootId => Ok(format!(
                    "00000000-0000-0000-0000-00000000000{}\n",
                    if self.rebooted { 2 } else { 1 }
                )
                .into_bytes()),
                TransportOperation::Reboot => {
                    self.rebooted = true;
                    Ok(vec![])
                }
                TransportOperation::WaitForDevice
                | TransportOperation::Root
                | TransportOperation::WaitBootCompleted => Ok(vec![]),
                TransportOperation::ObserveBootPolicyUninstallAbsence(proof) => {
                    assert!(self.rebooted);
                    assert!(proof.script().contains("stage=stock-cil"));
                    let mut b = absence(self.final_policy, false);
                    if !self.final_old_boot {
                        b = String::from_utf8(b)
                            .unwrap()
                            .replace(
                                "00000000-0000-0000-0000-000000000001",
                                "00000000-0000-0000-0000-000000000002",
                            )
                            .into_bytes();
                    }
                    Ok(b)
                }
                _ => panic!("forbidden mutation: {op:?}"),
            }
        }
    }
    #[test]
    fn stock_witness_requires_fresh_boot_and_all_checks_without_emergency() {
        let serial = DeviceSerial::parse("emulator-5562".into()).unwrap();
        for (policy, old, ok) in [
            (true, false, true),
            (false, false, false),
            (true, true, false),
        ] {
            let mut core = DeviceCore::new(FreshProbe {
                operations: vec![],
                rebooted: false,
                final_policy: policy,
                final_old_boot: old,
                initial_policy: false,
                direct_policy: false,
            });
            let result = core.retry_absent_policy_with_stock_boot(&serial, "1.0.0-beta1");
            assert_eq!(result.is_ok(), ok, "policy={policy} old={old}");
            assert_eq!(
                core.transport
                    .operations
                    .iter()
                    .filter(|o| **o == TransportOperation::Reboot)
                    .count(),
                1
            );
            assert_eq!(
                core.transport
                    .operations
                    .iter()
                    .filter(|o| **o == TransportOperation::ObserveUninstallAbsence)
                    .count(),
                1
            );

            assert!(!core.transport.operations.iter().any(|o| matches!(
                o,
                TransportOperation::Remount
                    | TransportOperation::RelaxSelinux
                    | TransportOperation::EmergencyUninstall
                    | TransportOperation::PrepareIconCacheRecovery
                    | TransportOperation::EnforceSelinux
            )));
        }
    }

    #[test]
    fn direct_stock_policy_proof_avoids_capture_and_reboot() {
        let serial = DeviceSerial::parse("emulator-5562".into()).unwrap();
        let mut core = DeviceCore::new(FreshProbe {
            operations: vec![],
            rebooted: false,
            final_policy: false,
            final_old_boot: false,
            initial_policy: false,
            direct_policy: true,
        });
        assert!(core
            .retry_absent_policy_with_stock_boot(&serial, "1.0.0-beta1")
            .unwrap()
            .is_some());
        assert_eq!(
            core.transport
                .operations
                .iter()
                .filter(|operation| **operation == TransportOperation::ObserveCleanInstallAbsence)
                .count(),
            1
        );
        assert!(!core.transport.operations.iter().any(|operation| matches!(
            operation,
            TransportOperation::Reboot
                | TransportOperation::ReadCurrentBootPolicyInputs
                | TransportOperation::RelaxSelinux
                | TransportOperation::EmergencyUninstall
        )));
        assert!(clean_install_absence(&absence(false, true)).is_err());
        assert!(clean_install_absence(b"{}\n").is_err());
    }

    #[test]
    fn already_proved_absent_does_not_capture_or_reboot() {
        let serial = DeviceSerial::parse("emulator-5562".into()).unwrap();
        let mut core = DeviceCore::new(FreshProbe {
            operations: vec![],
            rebooted: false,
            final_policy: true,
            final_old_boot: false,
            initial_policy: true,
            direct_policy: false,
        });
        assert!(core
            .retry_absent_policy_with_stock_boot(&serial, "1.0.0-beta1")
            .unwrap()
            .is_some());
        assert_eq!(
            core.transport
                .operations
                .iter()
                .filter(|o| **o == TransportOperation::ObserveUninstallAbsence)
                .count(),
            1
        );
        assert!(!core.transport.operations.iter().any(|o| matches!(
            o,
            TransportOperation::Reboot | TransportOperation::ReadCurrentBootPolicyInputs
        )));
    }
}

#[cfg(test)]
mod installed_retry_boundary_tests {
    use super::*;
    #[test]
    fn installed_retry_uses_existing_init_boundary_only() {
        for phase in [
            "install-agents",
            "install-reboot-second",
            "install-runtime-verify",
            "install-inventory-commit",
            "install-cleanup",
            "install-complete",
        ] {
            assert_eq!(installed_install_retry(phase), Ok(true));
        }
        for phase in [
            "install-prepare",
            "install-policy-backup",
            "install-runtime-apply",
            "install-app",
            "install-policy-apply",
            "install-reboot-first",
        ] {
            assert_eq!(installed_install_retry(phase), Ok(false));
        }
        assert!(installed_install_retry("unknown").is_err());
        assert!(START_INSTALLED_INSTALL.contains("Enforcing"));
        assert!(START_INSTALLED_INSTALL.ends_with("setprop ctl.start voboost-install"));
        for forbidden in ["exec /data", "chmod", "chcon", "setenforce 0"] {
            assert!(!START_INSTALLED_INSTALL.contains(forbidden));
        }
    }
}
