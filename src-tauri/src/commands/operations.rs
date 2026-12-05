use std::time::Duration;

use crate::commands::device_workflow::{
    self, DeviceOperation, DeviceOutcome, DeviceProgram, DeviceReport,
};
use crate::commands::management::StartupMode;
pub(crate) use crate::device_core::DeviceSerial;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum OfflineStage {
    Prepare {
        transaction: String,
    },
    PrepareFile {
        transaction: String,
        file: String,
    },
    StreamFile {
        transaction: String,
        file: String,
    },
    CommitFile {
        transaction: String,
        file: String,
        size: u64,
        sha256: String,
    },
}

impl OfflineStage {
    fn operation(&self) -> AdbOperation {
        match self {
            Self::Prepare { transaction } => AdbOperation::PrepareProductStage {
                transaction: transaction.clone(),
            },
            Self::PrepareFile { transaction, file } => AdbOperation::PrepareInstallFile {
                transaction: transaction.clone(),
                relative_path: file.clone(),
            },
            Self::StreamFile { transaction, file } => AdbOperation::StreamProductFile {
                transaction: transaction.clone(),
                file: file.clone(),
            },
            Self::CommitFile {
                transaction,
                file,
                size,
                sha256,
            } => AdbOperation::CommitInstallFile {
                transaction: transaction.clone(),
                relative_path: file.clone(),
                size: *size,
                sha256: sha256.clone(),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AdbOperation {
    OfflineStage(OfflineStage),
    ApplyOfflineProduct {
        expected_manifest: String,
        transaction: String,
    },
    ReapplyOfflineProduct {
        expected_manifest: String,
        transaction: String,
    },
    Observe,
    ObserveNativeCan(u64),
    #[cfg(any(test, feature = "emulator-driver"))]
    EmulatorGuard,
    #[cfg(any(test, feature = "emulator-driver"))]
    EmulatorIdentity,
    #[cfg(any(test, feature = "emulator-driver"))]
    EmulatorSdk,
    #[cfg(any(test, feature = "emulator-driver"))]
    EmulatorLegacySnapshot,
    #[cfg(any(test, feature = "emulator-driver"))]
    EmulatorCheck(super::emulator_check::Request),
    StartServer,
    ListDevices,
    WaitForDevice,
    #[allow(dead_code)]
    WaitForDisconnect,
    Root,
    Reboot,
    Remount,
    VerifyWriteAccess,
    PrepareInstallFile {
        transaction: String,
        relative_path: String,
    },
    StreamProductFile {
        transaction: String,
        file: String,
    },
    CommitInstallFile {
        transaction: String,
        relative_path: String,
        size: u64,
        sha256: String,
    },
    PrepareProductStage {
        transaction: String,
    },
    SealProductStage {
        transaction: String,
        files: Vec<String>,
        bootstrap_size: u64,
        bootstrap_sha256: String,
    },
    RecoverInstallBootstrap {
        size: u64,
        sha256: String,
    },
    DeviceWorkflow(DeviceProgram),
    StartInstalledInstall,
    ClusterProvision {
        transaction: String,
    },
    StageClusterInstall {
        transaction: String,
        size: usize,
    },
    InspectClusterInstall(String),
    ClusterUninstallExport,
    ClusterRecoveryExport,
    InspectUninstallProtocol,
    ClusterUninstallFinalize,
    ClusterUninstallProvisional,
    ClusterUninstallProvisionalExport,
    InspectOperation,
    InspectUpdateProposal(String),
    InspectPendingInstallStage(String),
    InspectInstalled,
    ReadUpdateManifest,
    InspectDeviceCompatibility,
    ReadBootId,
    WaitBootCompleted,
    #[allow(dead_code)]
    ObserveDeviceWorkflow,
    RequestDesktopUninstall,
    ResumeResourceUninstall(Box<DeviceReport>),
    InspectUninstallAdmission,
    RequestStartupMode(StartupMode),
    /// `true` holds new injection and rebind admissions, `false` releases them.
    RequestInjectionAdmission(bool),
    ObserveUninstallAbsence,
    ObserveCleanInstallAbsence,
    ObserveBootPolicyUninstallAbsence(crate::policy_recovery::BootPolicy),
    ObserveEmergencyUninstallAbsence,
    DiagnosticRead(crate::log_core::DiagnosticSource),
    #[cfg(test)]
    DownloadLogs,
    RelaxFirstPhase,
    EnforceSelinux,
    VerifyEnforcing,
    PrepareIconCacheRecovery,
    StopRecoveryWriters,
    EmergencyUninstall,
    UninstallFailureDiagnostics,
    ReadPolicySidecarBackup,
    ReadBootPolicyInputs,
    ReadCurrentBootPolicyInputs,
    EmergencyPolicyUninstall(crate::policy_recovery::Plan),
    EmergencyRecoveryUninstall {
        policy: Option<crate::policy_recovery::Plan>,
        completion: crate::cluster_uninstall::RecoveryCompletion,
    },
    ReadInstallProgress,
}

impl AdbOperation {
    pub(crate) fn id(&self) -> &'static str {
        match self {
            Self::OfflineStage(stage) => stage.operation().id(),
            Self::ApplyOfflineProduct { .. } => "apply-offline-product",
            Self::ReapplyOfflineProduct { .. } => "reapply-offline-product",
            Self::Observe => "observe",
            Self::ObserveNativeCan(_) => "observe-native-can",
            #[cfg(any(test, feature = "emulator-driver"))]
            Self::EmulatorGuard => "emulator-guard",
            #[cfg(any(test, feature = "emulator-driver"))]
            Self::EmulatorIdentity => "emulator-identity",
            #[cfg(any(test, feature = "emulator-driver"))]
            Self::EmulatorSdk => "emulator-sdk",
            #[cfg(any(test, feature = "emulator-driver"))]
            Self::EmulatorLegacySnapshot => "emulator-legacy-snapshot",
            #[cfg(any(test, feature = "emulator-driver"))]
            Self::EmulatorCheck(_) => "emulator-check",
            Self::StartServer => "start-server",
            Self::ListDevices => "list-devices",
            Self::WaitForDevice => "wait-device",
            Self::WaitForDisconnect => "wait-disconnect",
            Self::Root => "root",
            Self::Reboot => "reboot",
            Self::Remount => "remount",
            Self::VerifyWriteAccess => "verify-write-access",
            Self::PrepareInstallFile { .. } => "prepare-install-file",
            Self::StreamProductFile { .. } => "stream-product-file",
            Self::CommitInstallFile { .. } => "commit-install-file",
            Self::PrepareProductStage { .. } => "prepare-product-stage",
            Self::SealProductStage { .. } => "seal-product-stage",
            Self::RecoverInstallBootstrap { .. } => "recover-install-bootstrap",
            Self::StartInstalledInstall => "start-installed-install",
            Self::ClusterProvision { .. } => "cluster-provision",
            Self::StageClusterInstall { .. } => "stage-cluster-install",
            Self::InspectClusterInstall(_) => "inspect-cluster-install",
            Self::ClusterUninstallExport => "cluster-uninstall-export",
            Self::ClusterRecoveryExport => "cluster-recovery-export",
            Self::InspectUninstallProtocol => "inspect-uninstall-protocol",
            Self::ClusterUninstallFinalize => "cluster-uninstall-finalize",
            Self::ClusterUninstallProvisional => "cluster-uninstall-provisional",
            Self::ClusterUninstallProvisionalExport => "cluster-uninstall-provisional-export",
            Self::DeviceWorkflow(DeviceProgram::Install) => "device-install",
            Self::DeviceWorkflow(DeviceProgram::Restore) => "device-restore",
            Self::InspectOperation => "inspect-operation",
            Self::InspectUpdateProposal(_) => "inspect-update-proposal",
            Self::InspectPendingInstallStage(_) => "inspect-pending-install-stage",
            Self::InspectInstalled => "inspect-installed",
            Self::ReadUpdateManifest => "read-update-manifest",
            Self::InspectDeviceCompatibility => "inspect-device-compatibility",
            Self::ReadBootId => "read-boot-id",
            Self::WaitBootCompleted => "wait-boot-completed",
            Self::ObserveDeviceWorkflow => "observe-device-workflow",
            Self::RequestDesktopUninstall => "request-desktop-uninstall",
            Self::ResumeResourceUninstall(_) => "resume-resource-uninstall",
            Self::InspectUninstallAdmission => "inspect-uninstall-admission",
            Self::RequestStartupMode(_) => "request-startup-mode",
            Self::RequestInjectionAdmission(_) => "request-injection-admission",
            Self::ObserveUninstallAbsence => "observe-uninstall-absence",
            Self::ObserveCleanInstallAbsence => "observe-clean-install-absence",
            Self::ObserveBootPolicyUninstallAbsence(_) => "observe-boot-policy-uninstall-absence",
            Self::DiagnosticRead(source) => source.name(),
            #[cfg(test)]
            Self::DownloadLogs => "download-logs",
            Self::RelaxFirstPhase => "relax-first-phase",
            Self::EnforceSelinux => "enforce-selinux",
            Self::VerifyEnforcing => "verify-enforcing",
            Self::PrepareIconCacheRecovery => "prepare-icon-cache-recovery",
            Self::StopRecoveryWriters => "stop-recovery-writers",
            Self::EmergencyUninstall => "emergency-uninstall",
            Self::UninstallFailureDiagnostics => "uninstall-failure-diagnostics",
            Self::ReadBootPolicyInputs => "read-boot-policy-inputs",
            Self::ReadCurrentBootPolicyInputs => "read-current-boot-policy-inputs",
            Self::ReadPolicySidecarBackup => "read-policy-sidecar-backup",
            Self::EmergencyPolicyUninstall(_) | Self::EmergencyRecoveryUninstall { .. } => {
                "emergency-uninstall"
            }
            Self::ReadInstallProgress => "read-install-progress",
            Self::ObserveEmergencyUninstallAbsence => "observe-emergency-uninstall-absence",
        }
    }

    pub(crate) fn deadline(&self) -> Duration {
        match self {
            Self::OfflineStage(stage) => stage.operation().deadline(),
            Self::ApplyOfflineProduct { .. } | Self::ReapplyOfflineProduct { .. } => {
                Duration::from_secs(60)
            }
            Self::Observe
            | Self::ObserveNativeCan(_)
            | Self::InspectDeviceCompatibility
            | Self::InspectPendingInstallStage(_)
            | Self::InspectClusterInstall(_) => Duration::from_secs(10),
            #[cfg(any(test, feature = "emulator-driver"))]
            Self::EmulatorGuard | Self::EmulatorIdentity | Self::EmulatorSdk => {
                Duration::from_secs(20)
            }
            #[cfg(any(test, feature = "emulator-driver"))]
            Self::EmulatorCheck(
                super::emulator_check::Request::BootObservation {}
                | super::emulator_check::Request::LocaleObservation {}
                | super::emulator_check::Request::ResidentStatus {}
                | super::emulator_check::Request::LauncherPageObserve { .. },
            ) => Duration::from_secs(20),
            #[cfg(any(test, feature = "emulator-driver"))]
            Self::EmulatorCheck(_) | Self::EmulatorLegacySnapshot => Duration::from_secs(180),
            Self::StartServer
            | Self::ListDevices
            | Self::Root
            | Self::ReadBootId
            | Self::Reboot => Duration::from_secs(20),
            Self::WaitBootCompleted => Duration::from_secs(30),
            // The Android absence observer scans every process, mount and
            // the full binary policy; under a freshly booting emulated system
            // that legitimately runs for minutes, not seconds.
            Self::ObserveUninstallAbsence
            | Self::ObserveCleanInstallAbsence
            | Self::ObserveBootPolicyUninstallAbsence(_)
            | Self::ObserveEmergencyUninstallAbsence => Duration::from_secs(300),
            Self::RelaxFirstPhase | Self::EnforceSelinux | Self::VerifyEnforcing | Self::ReadInstallProgress => {
                Duration::from_secs(20)
            }
            Self::EmergencyUninstall
            | Self::EmergencyPolicyUninstall(_)
            | Self::EmergencyRecoveryUninstall { .. } => Duration::from_secs(300),
            Self::PrepareIconCacheRecovery
            | Self::ReadBootPolicyInputs
            | Self::ReadCurrentBootPolicyInputs => Duration::from_secs(60),
            Self::ReadPolicySidecarBackup => Duration::from_secs(20),
            Self::UninstallFailureDiagnostics => Duration::from_secs(20),
            Self::StopRecoveryWriters => Duration::from_secs(20),
            Self::DiagnosticRead(source) => source.deadline(),
            Self::WaitForDevice | Self::WaitForDisconnect => Duration::from_secs(240),
            Self::StreamProductFile { .. } => Duration::from_secs(300),
            Self::StartInstalledInstall | Self::ResumeResourceUninstall(_) => {
                Duration::from_secs(20)
            }
            Self::ClusterProvision { .. } | Self::StageClusterInstall { .. } => Duration::from_secs(60),
            Self::ClusterRecoveryExport
            | Self::ClusterUninstallExport
            | Self::InspectUninstallProtocol
            | Self::ClusterUninstallFinalize
            | Self::ClusterUninstallProvisional
            | Self::ClusterUninstallProvisionalExport => Duration::from_secs(30),
            Self::DeviceWorkflow(_) => Duration::from_secs(600),
            Self::Remount
            | Self::VerifyWriteAccess
            | Self::InspectOperation
            | Self::InspectUpdateProposal(_)
            | Self::InspectInstalled
            | Self::ReadUpdateManifest
            | Self::ObserveDeviceWorkflow
            | Self::RequestDesktopUninstall
            | Self::InspectUninstallAdmission
            | Self::RequestStartupMode(_)
            | Self::RequestInjectionAdmission(_) => Duration::from_secs(60),
            #[cfg(test)]
            Self::DownloadLogs => Duration::from_secs(60),
            Self::PrepareInstallFile { .. }
            | Self::CommitInstallFile { .. }
            | Self::RecoverInstallBootstrap { .. }
            | Self::PrepareProductStage { .. }
            | Self::SealProductStage { .. } => Duration::from_secs(60),
        }
    }

    pub(crate) fn adb_args(&self) -> Vec<String> {
        match self {
            Self::OfflineStage(stage) => {
                let guard = if let OfflineStage::Prepare { transaction } = stage {
                    match crate::device_core::offline_stage_prepare_guard("/data/voboost", "0:0", transaction) {
                        Ok(guard) => guard,
                        Err(_) => return root_script("exit 41"),
                    }
                } else { String::new() };
                stage.operation().adb_args().into_iter().map(|arg| {
                    let rewritten = arg.replace("/data/voboost/install/", "/data/voboost/install-offline/").replace("install=$root/install;", "install=$root/install-offline;");
                    if !guard.is_empty() && rewritten.starts_with("umask 077;") { format!("{guard}{rewritten}") } else { rewritten }
                }).collect()
            },
            Self::ApplyOfflineProduct { expected_manifest, transaction } => root_script(&format!("exec /data/voboost/voboost-inject --apply-offline-product {expected_manifest} {transaction}")),
            Self::ReapplyOfflineProduct { expected_manifest, transaction } => root_script(&format!("exec /data/voboost/voboost-inject --reapply-offline-product {expected_manifest} {transaction}")),
            Self::Observe => strings(&["shell", "-T", "sh", "-c", crate::observe_core::SCRIPT]),
            Self::ObserveNativeCan(cursor) => strings(&["shell", "-T", "sh", "-c", &crate::native_can_observation::script(*cursor)]),
            #[cfg(any(test, feature = "emulator-driver"))]
            Self::EmulatorGuard => root_script(super::emulator_check::GUARD),
            #[cfg(any(test, feature = "emulator-driver"))]
            Self::EmulatorIdentity => root_script(super::emulator_check::IDENTITY),
            #[cfg(any(test, feature = "emulator-driver"))]
            Self::EmulatorSdk => strings(&["shell", "getprop", "ro.build.version.sdk"]),
            #[cfg(any(test, feature = "emulator-driver"))]
            Self::EmulatorLegacySnapshot => strings(&["shell", "-T", "sh", "-c", super::emulator_check::UI_SNAPSHOT]),
            #[cfg(any(test, feature = "emulator-driver"))]
            Self::EmulatorCheck(request) => request.args(),
            Self::PrepareIconCacheRecovery => root_script(&crate::device_core::icon_cache_recovery_prepare_script()),
            Self::StopRecoveryWriters => root_script(&crate::device_core::stop_recovery_writers_script()),
            Self::EmergencyUninstall => root_script(&crate::device_core::emergency_uninstall_script()),
            Self::UninstallFailureDiagnostics => root_script(crate::device_core::UNINSTALL_FAILURE_DIAGNOSTICS),
            Self::DiagnosticRead(source) => source.adb_args(),
            Self::ReadBootPolicyInputs => root_script(crate::policy_recovery::READ_CIL),
            Self::ReadCurrentBootPolicyInputs => root_script(crate::policy_recovery::READ_CURRENT),
            Self::ReadPolicySidecarBackup => root_script(crate::policy_recovery::READ),
            Self::EmergencyPolicyUninstall(plan) => root_script(&plan.script()),
            Self::EmergencyRecoveryUninstall { policy, completion } => {
                let script = policy.as_ref().map(|plan| plan.script())
                    .unwrap_or_else(crate::device_core::emergency_uninstall_script);
                root_script(&completed_recovery_script(script, completion))
            }
            Self::EnforceSelinux => root_script(crate::device_core::ENFORCE_SELINUX),
            Self::VerifyEnforcing => root_script("test \"$(getenforce)\" = Enforcing"),
            Self::ReadInstallProgress => root_script(crate::progress::READ_INSTALL_PROGRESS),
            Self::StartServer => strings(&["start-server"]),
            Self::ListDevices => strings(&["devices", "-l"]),
            Self::InspectDeviceCompatibility => strings(&["shell", "-T", "sh", "-c", super::device_compatibility::READ_PROPERTIES]),
            Self::WaitForDevice => strings(&["wait-for-device"]),
            Self::WaitForDisconnect => strings(&["wait-for-disconnect"]),
            Self::Root => strings(&["root"]),
            Self::Reboot => strings(&["reboot"]),
            Self::Remount => strings(&["remount"]),
            Self::VerifyWriteAccess => root_script(crate::device_core::VERIFY_WRITE_ACCESS_SCRIPT),
            Self::ClusterUninstallExport => root_script("exec /data/voboost/voboost-inject --cluster-uninstall-export"),
            Self::ClusterRecoveryExport => root_script(&cluster_recovery_export_script("/data/voboost", "0:0")),
            Self::InspectUninstallProtocol => root_script("exec /data/voboost/voboost-inject --uninstall-protocol"),
            Self::ClusterUninstallFinalize => root_script(&cluster_receipt_script("/data/voboost", "0:0", ClusterReceipt::Final, true)),
            Self::ClusterUninstallProvisional => root_script(&cluster_receipt_script("/data/voboost", "0:0", ClusterReceipt::Provisional, true)),
            Self::ClusterUninstallProvisionalExport => root_script(&cluster_receipt_script("/data/voboost", "0:0", ClusterReceipt::Provisional, false)),
            Self::ClusterProvision { transaction } => {
                if transaction.len() != 64 || !transaction.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
                    return root_script("exit 41");
                }
                root_script(&cluster_provision_script("/data/voboost", "0:0", transaction))
            },
            Self::StageClusterInstall { transaction, size } => root_script(
                &cluster_install_stage_script("/data/voboost", "0:0", transaction, *size)
                    .unwrap_or_else(|| "exit 41".into()),
            ),
            Self::InspectClusterInstall(transaction) => root_script(
                &cluster_install_observation_script("/data/voboost", "0:0", transaction)
                    .unwrap_or_else(|| "exit 41".into()),
            ),
            Self::PrepareInstallFile { transaction, relative_path } => root_script(&format!(
                "stage=/data/voboost/install/{transaction}; final=$stage/{relative_path}; upload=$final.upload; parent=${{final%/*}}; test -d \"$parent\" && test ! -L \"$parent\" || exit 49; if test -e \"$final\" || test -L \"$final\"; then test -f \"$final\" && test ! -L \"$final\" || exit 49; fi; if test -e \"$upload\" || test -L \"$upload\"; then test -d \"$upload\" && test ! -L \"$upload\" || exit 49; actual=$(find \"$upload\" -mindepth 1 -maxdepth 1 -print) || exit 49; test -z \"$actual\" || test \"$actual\" = \"$upload/content\" || exit 49; test ! -L \"$upload/content\" || exit 49; rm -f \"$upload/content\" || exit 50; else mkdir -m 700 \"$upload\" || exit 50; fi; test -d \"$upload\" && test ! -L \"$upload\" || exit 50"
            )),
            Self::StreamProductFile { transaction, file } => root_script(&format!(
                "stage=/data/voboost/install/{transaction}; upload=$stage/{file}.upload; tmp=$upload/content; test -d \"$upload\" && test ! -L \"$upload\" && test ! -e \"$tmp\" && test ! -L \"$tmp\" || exit 51; umask 077; set -C; exec sh -c 'cat > \"$1\"' sh \"$tmp\""
            )),
            Self::CommitInstallFile { transaction, relative_path, size, sha256 } => root_script(&format!(
                "stage=/data/voboost/install/{transaction}; upload=$stage/{relative_path}.upload; tmp=$upload/content; final=$stage/{relative_path}; test -d \"$upload\" && test ! -L \"$upload\" && test -f \"$tmp\" && test ! -L \"$tmp\" || exit 51; test \"$(stat -c %s \"$tmp\")\" = \"{size}\" || exit 52; test \"$(sha256sum \"$tmp\" | cut -d ' ' -f 1)\" = \"{sha256}\" || exit 53; if test -e \"$final\" || test -L \"$final\"; then test -f \"$final\" && test ! -L \"$final\" && test \"$(stat -c %s \"$final\")\" = \"{size}\" && test \"$(sha256sum \"$final\" | cut -d ' ' -f 1)\" = \"{sha256}\" || exit 55; rm -f \"$tmp\" && rmdir \"$upload\" && sync \"$stage\" || exit 54; else chown root:root \"$tmp\" && chmod 600 \"$tmp\" && sync \"$tmp\" && mv \"$tmp\" \"$final\" && sync \"$final\" && rmdir \"$upload\" && sync \"$stage\" || exit 54; fi; test -f \"$final\" && test ! -L \"$final\" || exit 55"
            )),
            Self::PrepareProductStage { transaction } => root_script(
                &prepare_product_stage_script("/data/voboost", "/data", "0:0", transaction),
            ),
            Self::SealProductStage { transaction, files, bootstrap_size, bootstrap_sha256 } => {
                root_script(&seal_product_stage_script(
                    "/data/voboost",
                    "0:0",
                    transaction,
                    files,
                    *bootstrap_size,
                    bootstrap_sha256,
                ))
            }
            Self::RecoverInstallBootstrap { size, sha256 } => root_script(
                &recover_install_bootstrap_script("/data/voboost", "0:0", *size, sha256),
            ),
            Self::StartInstalledInstall => root_script(crate::device_core::START_INSTALLED_INSTALL),
            Self::DeviceWorkflow(operation) => root_script(&format!("exec {}", operation.executable())),
            Self::InspectOperation => root_script(
                "operation=/data/voboost/operation.json; if test ! -e \"$operation\" && test ! -L \"$operation\"; then printf '%s\\n' '{\"schemaVersion\":1,\"state\":\"absent\"}'; else test -f \"$operation\" && test ! -L \"$operation\" && test \"$(stat -c '%u:%g:%a:%h' -- \"$operation\")\" = '0:0:600:1' || { printf '%s\\n' 'inspect-operation stage=metadata' >&2; stat -c 'metadata=%u:%g:%a:%h:%f' -- \"$operation\" >&2 2>/dev/null; exit 73; }; cat \"$operation\" || { printf '%s\\n' 'inspect-operation stage=read' >&2; exit 74; }; fi",
            ),
            Self::InspectUpdateProposal(transaction) => {
                if transaction.len() != 64
                    || !transaction
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                {
                    return root_script("exit 75");
                }
                root_script(&format!(
                    r#"file=/data/voboost/recovery/{transaction}/product-proposal.json; test -f "$file" && test ! -L "$file" && test "$(stat -c '%u:%g:%a:%h' -- "$file")" = '0:0:600:1' && test "$(stat -c '%s' -- "$file")" -le 65536 && exec head -c 65537 "$file""#
                ))
            }
            Self::ReadBootId => root_script("exec cat /proc/sys/kernel/random/boot_id"),
            Self::WaitBootCompleted => root_script(READY_BOOT),
            Self::ObserveDeviceWorkflow => root_script(
                "operation=/data/voboost/operation.json; test -f \"$operation\" && test ! -L \"$operation\" && test \"$(stat -c '%u:%g:%a:%h' -- \"$operation\")\" = '0:0:600:1' && exec cat \"$operation\"",
            ),
            Self::InspectPendingInstallStage(transaction) => {
                match crate::device_core::inspect_pending_install_stage_script(transaction) {
                    Ok(script) => root_script(&script),
                    Err(_) => root_script("exit 75"),
                }
            }
            Self::InspectUninstallAdmission => root_script(
                crate::device_core::INSPECT_UNINSTALL_ADMISSION
            ),
            Self::RequestDesktopUninstall => root_script(
                "/data/voboost/voboost-inject --request-desktop-uninstall || exit $?; setprop ctl.start voboost-inject || { printf '%s\\n' 'Uninstall request retained, but the installed injection service could not be started; retry uninstall.' >&2; exit 75; }",
            ),
            Self::ResumeResourceUninstall(report) => root_script(
                &resource_uninstall_resume_script(report).unwrap_or_else(|| "exit 73".into()),
            ),
            Self::InspectInstalled => root_script(
                "root=/data/voboost; inject=$root/voboost-inject; package=$(pm path ru.voboost 2>/dev/null); if test ! -e \"$root\" && test ! -L \"$root\" && test -z \"$package\"; then printf '%s\\n' '{\"schemaVersion\":1,\"installed\":false}'; else test -f \"$inject\" && test ! -L \"$inject\" && test \"$(stat -c '%u:%g:%a:%h' -- \"$inject\")\" = '0:0:700:1' && exec \"$inject\" --inspect-installed; fi",
            ),
            Self::ReadUpdateManifest => strings(&[
                "shell", "-T", "sh", "-c", &crate::device_core::update_manifest_script(),
            ]),
            Self::RequestStartupMode(mode) => root_script(&format!(
                "exec /data/voboost/voboost-daemon --request-startup-mode {}",
                mode.as_str()
            )),
            Self::RequestInjectionAdmission(paused) => root_script(&format!(
                "exec /data/voboost/voboost-daemon {}",
                if *paused {
                    "--request-injection-pause"
                } else {
                    "--request-injection-resume"
                }
            )),
            Self::ObserveUninstallAbsence => root_script(crate::device_core::UNINSTALL_ABSENCE_OBSERVER),
            Self::ObserveCleanInstallAbsence => root_script(&crate::device_core::clean_install_absence_script()),
            Self::ObserveBootPolicyUninstallAbsence(proof) => root_script(&proof.absence_script()),
            Self::ObserveEmergencyUninstallAbsence => root_script(&crate::device_core::emergency_absence_script()),
            #[cfg(test)]
            Self::DownloadLogs => strings(&[
                "shell",
                "-T",
                "sh",
                "-c",
                "exec /data/voboost/voboost-daemon --logs",
            ]),
            // Only emergency uninstall/cleanup uses this access window.
            Self::RelaxFirstPhase => root_script("setenforce 0 && test \"$(getenforce)\" = Permissive"),
        }
    }
}

// The caller cannot add paths or predicates to this post-root observer.
// Durable residue is terminal; only loaded process, mount, init and policy
// state is reboot-recoverable.

fn cluster_recovery_script(root: &str, owner: &str) -> String {
    include_str!("cluster-recovery.sh")
        .replace("__ROOT__", root)
        .replace("__OWNER__", owner)
}

fn cluster_recovery_export_script(root: &str, owner: &str) -> String {
    format!(
        "{}\nexec cat \"$selected/uninstall-authority.json\"\n",
        cluster_recovery_script(root, owner)
    )
}

#[derive(Clone, Copy)]
enum ClusterReceipt {
    Provisional,
    Final,
}

impl ClusterReceipt {
    fn file(self) -> &'static str {
        match self {
            Self::Provisional => "uninstall-provisional-report.vbc",
            Self::Final => "uninstall-final-report.vbc",
        }
    }
    fn command(self) -> &'static str {
        match self {
            Self::Provisional => "--cluster-uninstall-provisional -",
            Self::Final => "--cluster-uninstall-finalize -",
        }
    }
}

fn cluster_receipt_script(root: &str, owner: &str, receipt: ClusterReceipt, write: bool) -> String {
    let command = if write {
        receipt.command()
    } else {
        "--cluster-uninstall-provisional-export"
    };
    let delegate = format!("if test -e '{root}/voboost-inject' || test -L '{root}/voboost-inject'; then exec '{root}/voboost-inject' {command}; fi\n");
    let body = if write {
        include_str!("cluster-recovery-receipt-write.sh").replace("__MEMBER__", receipt.file())
    } else {
        include_str!("cluster-recovery-receipt-read.sh").into()
    };
    format!("{delegate}{}\n{body}", cluster_recovery_script(root, owner))
}

fn completed_recovery_script(
    script: String,
    completion: &crate::cluster_uninstall::RecoveryCompletion,
) -> String {
    let boundary = "\nrecovery_prerequisites || exit 74";
    if script.matches(boundary).count() != 1 {
        return "exit 74".into();
    }
    script.replacen(
        boundary,
        &format!(
            "\n{}\n{}\nrecovery_prerequisites || exit 74",
            cluster_recovery_script("/data/voboost", "0:0"),
            completion.guard_script()
        ),
        1,
    )
}

fn prepare_product_stage_script(
    root_path: &str,
    root_parent: &str,
    owner: &str,
    transaction: &str,
) -> String {
    format!(
        "umask 077; root='{root_path}'; root_parent='{root_parent}'; install=$root/install; stage=$install/{transaction}; owner='{owner}'; ensure_dir() {{ path=$1; parent=$2; failure=$3; mode=$4; if test -e \"$path\" || test -L \"$path\"; then test -d \"$path\" && test ! -L \"$path\" && test \"$(stat -c '%u:%g:%a' -- \"$path\")\" = \"$owner:$mode\" || exit \"$failure\"; else mkdir -m \"$mode\" \"$path\" && chown \"$owner\" \"$path\" && chmod \"$mode\" \"$path\" || exit \"$failure\"; fi; sync \"$path\" && sync \"$parent\" || exit \"$failure\"; }}; ensure_dir \"$root\" \"$root_parent\" 42 755; ensure_dir \"$install\" \"$root\" 43 700; unexpected=$(find \"$install\" -mindepth 1 -maxdepth 1 ! -name '{transaction}' -print) || exit 41; test -z \"$unexpected\" || exit 41; ensure_dir \"$stage\" \"$install\" 44 700"
    )
}

fn seal_product_stage_script(
    root_path: &str,
    owner: &str,
    transaction: &str,
    files: &[String],
    bootstrap_size: u64,
    bootstrap_sha256: &str,
) -> String {
    let expected = files.join("\n");
    let publication = crate::device_core::bootstrap_publish_script(
        root_path,
        owner,
        bootstrap_size,
        bootstrap_sha256,
        "/data/local/tmp",
    );
    format!(
        "root='{root_path}'; owner='{owner}'; stage=$root/install/{transaction}; expected='{expected}'; actual=$(cd \"$stage\" && find . -mindepth 1 -maxdepth 1 -print | sed 's#^./##' | sort) || exit 61; test \"$actual\" = \"$expected\" || exit 62; old_ifs=$IFS; IFS='\n'; for file in $expected; do test -f \"$stage/$file\" && test ! -L \"$stage/$file\" && test \"$(stat -c '%u:%g:%a:%h' -- \"$stage/$file\")\" = \"$owner:600:1\" || exit 62; done; IFS=$old_ifs; {publication}"
    )
}

fn recover_install_bootstrap_script(
    root_path: &str,
    owner: &str,
    size: u64,
    sha256: &str,
) -> String {
    format!(
        "root='{root_path}'; owner='{owner}'; tmp=$root/.voboost-install.upload; live=$root/voboost-install; if test -e \"$tmp\" || test -L \"$tmp\"; then test -f \"$tmp\" && test ! -L \"$tmp\" && test \"$(stat -c '%u:%g' -- \"$tmp\")\" = \"$owner\" && test \"$(stat -c %h -- \"$tmp\")\" = 1 || exit 69; mode=$(stat -c %a -- \"$tmp\") || exit 69; test \"$mode\" = 600 || test \"$mode\" = 700 || exit 69; rm -f \"$tmp\" && sync \"$root\" || exit 69; fi; if test -e \"$live\" || test -L \"$live\"; then test -f \"$live\" && test ! -L \"$live\" && test \"$(stat -c '%u:%g:%a:%h' -- \"$live\")\" = \"$owner:700:1\" && test \"$(stat -c %s -- \"$live\")\" = \"{size}\" && test \"$(sha256sum \"$live\" | cut -d ' ' -f 1)\" = \"{sha256}\" || exit 69; rm -f \"$live\" && sync \"$root\" || exit 69; fi"
    )
}

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_string()).collect()
}

fn cluster_install_stage_script(root: &str, owner: &str, transaction: &str, size: usize) -> Option<String> {
    use voboost_contract_core::qnx_pairing::{INSTALL_SETUP_FILE, MAX_INSTALL_SETUP};
    if !voboost_contract_core::digest(transaction) || !(1..=MAX_INSTALL_SETUP).contains(&size) {
        return None;
    }
    let read_limit = size + 1;
    Some(format!(r#"
stage='{root}/install/{transaction}'
final=$stage/{INSTALL_SETUP_FILE}
temp=$stage/.{INSTALL_SETUP_FILE}.upload
private_file() {{
    test -f "$1" && test ! -L "$1" && test "$(stat -c '%u:%g:%a:%h' -- "$1")" = '{owner}:600:1'
}}
test -d '{root}' && test ! -L '{root}' && test "$(stat -c '%u:%g:%a' -- '{root}')" = '{owner}:755' || exit 41
test -d '{root}/install' && test ! -L '{root}/install' && test "$(stat -c '%u:%g:%a' -- '{root}/install')" = '{owner}:700' || exit 41
test -d "$stage" && test ! -L "$stage" && test "$(stat -c '%u:%g:%a' -- "$stage")" = '{owner}:700' || exit 41
if test -e "$temp" || test -L "$temp"; then
    private_file "$temp" && rm -- "$temp" || exit 42
fi
if test -e "$final" || test -L "$final"; then
    private_file "$final" || exit 43
    retained_size=$(stat -c %s -- "$final") || exit 43
    test "$retained_size" -gt 0 && test "$retained_size" -le {MAX_INSTALL_SETUP} || exit 43
    head -c {read_limit} >/dev/null || exit 44
    sync "$final" && sync "$stage" || exit 45
    printf '%s\n' retained
    exit 0
fi
umask 077
(set -C; head -c {read_limit} > "$temp") || exit 44
private_file "$temp" && test "$(stat -c %s -- "$temp")" = '{size}' || exit 44
sync "$temp" && mv -n -- "$temp" "$final" || exit 45
test ! -e "$temp" && private_file "$final" && sync "$final" && sync "$stage" || exit 45
printf '%s\n' staged
"#))
}

fn cluster_install_observation_script(root: &str, owner: &str, transaction: &str) -> Option<String> {
    use voboost_contract_core::qnx_pairing::{INSTALL_COMPLETION_FILE, INSTALL_RECOVERY_DIRECTORY, MAX_INSTALL_COMPLETION};
    if !voboost_contract_core::digest(transaction) {
        return None;
    }
    let read_limit = MAX_INSTALL_COMPLETION + 1;
    Some(format!(r#"
for dir in '{root}/recovery' '{root}/recovery/{INSTALL_RECOVERY_DIRECTORY}' '{root}/recovery/{INSTALL_RECOVERY_DIRECTORY}/{transaction}'; do
    if ! test -e "$dir" && ! test -L "$dir"; then printf '%s\n' pending; exit 0; fi
    test -d "$dir" && test ! -L "$dir" && test "$(stat -c '%u:%g:%a' -- "$dir")" = '{owner}:700' || exit 41
done
file=$dir/{INSTALL_COMPLETION_FILE}
if ! test -e "$file" && ! test -L "$file"; then printf '%s\n' pending; exit 0; fi
test -f "$file" && test ! -L "$file" && test "$(stat -c '%u:%g:%a:%h' -- "$file")" = '{owner}:600:1' || exit 42
test "$(stat -c %s -- "$file")" -le {MAX_INSTALL_COMPLETION} || exit 42
exec head -c {read_limit} "$file"
"#))
}
fn cluster_provision_script(root: &str, owner: &str, transaction: &str) -> String {
    format!(
        "root='{root}'; offline=$root/install-offline; stage=$offline/{transaction}; \
         test -d \"$root\" && test ! -L \"$root\" && test \"$(stat -c '%u:%g:%a' \"$root\")\" = '{owner}:755' || exit 41; \
         test -d \"$offline\" && test ! -L \"$offline\" && test \"$(stat -c '%u:%g:%a' \"$offline\")\" = '{owner}:700' || exit 41; \
         validate_cluster_stage() {{ \
           test -d \"$stage\" && test ! -L \"$stage\" && test \"$(stat -c '%u:%g:%a' \"$stage\")\" = '{owner}:700' || return 1; \
           for entry in \"$stage\"/* \"$stage\"/.[!.]* \"$stage\"/..?*; do \
             if test -e \"$entry\" || test -L \"$entry\"; then \
               case \"$entry\" in \"$stage/provision.json\"|\"$stage/device-signing.seed\"|\"$stage/transport.p12\") ;; *) return 1;; esac; \
             fi; \
           done; \
           for file in provision.json device-signing.seed transport.p12; do \
             test -f \"$stage/$file\" && test ! -L \"$stage/$file\" && test \"$(stat -c '%u:%g:%a:%h' \"$stage/$file\")\" = '{owner}:600:1' || return 1; \
           done; \
         }}; \
         validate_cluster_stage || exit 41; \
         \"$root/voboost-inject\" --cluster-provision \"$stage\" || exit $?; \
         validate_cluster_stage || exit 42; \
         rm -f -- \"$stage/provision.json\" \"$stage/device-signing.seed\" \"$stage/transport.p12\" && rmdir \"$stage\" && sync \"$offline\" || exit 43; \
         test ! -e \"$stage\" && test ! -L \"$stage\""
    )
}

const READY_BOOT: &str = r#"test "$(getprop sys.boot_completed)" = 1 &&
test "$(service check package)" = "Service package: found" &&
test "$(service check appops)" = "Service appops: found" &&
cat /proc/sys/kernel/random/boot_id"#;

// The desktop may wake only the installed init primary, and only for the
// unchanged AppRemove reboot receipt. The signed primary authenticates the
// uninstall inventory, prepared marker and WAL again under its own lease.
fn resource_uninstall_resume_script(report: &DeviceReport) -> Option<String> {
    if report.operation != DeviceOperation::Uninstall
        || report.phase != "uninstall-app-remove"
        || report.outcome != DeviceOutcome::RebootRequired
        || report.reboot_count != 1
    {
        return None;
    }
    let mut canonical = serde_json::to_string(report).ok()?;
    canonical.push('\n');
    device_workflow::parse_device_report(canonical.as_bytes()).ok()?;
    canonical.pop();
    Some(format!(
        r#"test "$(id -u)" = 0 && test "$(getenforce)" = Enforcing || exit 73
before=$(cat /proc/sys/kernel/random/boot_id) || exit 73
printf '%s\n' "$before" | grep -Eq '^[0-9a-f]{{8}}-[0-9a-f]{{4}}-[0-9a-f]{{4}}-[0-9a-f]{{4}}-[0-9a-f]{{12}}$' || exit 73
if test "$before" = '{old_boot}' || ! test "$(getprop sys.boot_completed)" = 1 ||
   ! test "$(service check package)" = 'Service package: found' ||
   ! test "$(service check overlay)" = 'Service overlay: found'; then
    printf 'waiting\n'
    exit 0
fi
dedicated=$(getprop init.svc.voboost-resource-uninstall-resume) || exit 73
primary=$(getprop init.svc.voboost-uninstall) || exit 73
case "$dedicated:$primary" in
    running:*|restarting:*|*:running|*:restarting) printf 'waiting\n'; exit 0;;
esac
case "$dedicated" in ''|stopped) ;; *) exit 73;; esac
case "$primary" in ''|stopped) ;; *) exit 73;; esac
op=/data/voboost/operation.json
journal=/data/voboost/{journal}
trusted_wal_file() {{
    test -f "$1" && test ! -L "$1" &&
        test "$(stat -c '%u:%g:%a:%h' -- "$1")" = '0:0:600:1'
}}
same_pause() {{
    if ! test -e "$op" && ! test -L "$op"; then return 1; fi
    trusted_wal_file "$op" || exit 73
    observed=$(head -c 16385 "$op" && printf .) || exit 73
    test "$observed" = '{report}
.'
}}
if ! same_pause; then printf 'observe\n'; exit 0; fi
trusted_wal_file "$journal" &&
    test "$(head -c 256 "$journal" && printf .)" = '{{"schemaVersion":1,"phase":"uninstall-app-remove"}}.' || exit 73
rc=/system/etc/init/voboost.rc
test -f "$rc" && test ! -L "$rc" &&
    test "$(stat -c '%u:%g:%a:%h' -- "$rc")" = '0:0:644:1' &&
    awk '
        $1 == "service" {{
            selected = ($2 == "voboost-uninstall")
            if (selected) {{
                definitions++
                exact = (NF == 3 && $3 == "/data/voboost/voboost-uninstall")
            }}
        }}
        selected && $1 == "seclabel" && NF == 2 && $2 == "u:r:voboost_uninstall:s0" {{ label++ }}
        END {{ exit !(definitions == 1 && exact && label == 1) }}
    ' "$rc" || exit 73
if ! same_pause; then printf 'observe\n'; exit 0; fi
test "$(cat /proc/sys/kernel/random/boot_id)" = "$before" &&
    test "$(getprop sys.boot_completed)" = 1 &&
    test "$(getenforce)" = Enforcing || exit 73
setprop ctl.start voboost-uninstall || exit 75
printf 'started\n'
"#,
        old_boot = report.boot_id,
        journal = report.journal,
        report = canonical,
    ))
}

fn root_script(script: &str) -> Vec<String> {
    // Connection prep roots adbd (adb root), so scripts already run as root.
    // Wrapping in `su 0` breaks on OEM car builds whose su domain denies
    // executing the su binary from the rooted adbd context.
    strings(&["shell", "sh", "-c", script])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ready_boot_reports_identity_only_after_android_services_are_ready() {
        for (completed, package, appops) in [
            ("0", "found", "found"),
            ("1", "not found", "found"),
            ("1", "found", "not found"),
            ("1", "found", "found"),
        ] {
            let script = format!(
                "getprop() {{ echo '{completed}'; }}\nservice() {{ case \"$2\" in package) echo 'Service package: {package}';; appops) echo 'Service appops: {appops}';; esac; }}\ncat() {{ echo '01234567-89ab-cdef-0123-456789abcdef'; }}\n{READY_BOOT}"
            );
            let output = std::process::Command::new("sh")
                .args(["-c", &script])
                .output()
                .unwrap();
            if completed == "1" && package == "found" && appops == "found" {
                assert!(output.status.success());
                assert_eq!(output.stdout, b"01234567-89ab-cdef-0123-456789abcdef\n");
            } else {
                assert!(!output.status.success());
                assert!(output.stdout.is_empty());
            }
        }
    }

    #[test]
    fn resource_resume_starts_only_the_primary_after_the_exact_resource_boot() {
        let old_boot = "11111111-1111-4111-8111-111111111111";
        let fresh_boot = "22222222-2222-4222-8222-222222222222";
        let report = serde_json::from_value::<DeviceReport>(serde_json::json!({
            "schemaVersion": 1,
            "operation": "uninstall",
            "transactionId": "a".repeat(64),
            "journal": format!("recovery/{}/uninstall-journal.json", "a".repeat(64)),
            "phase": "uninstall-app-remove",
            "outcome": "reboot-required",
            "rebootCount": 1,
            "bootId": old_boot,
            "statusSequence": 11,
            "journalSha256": "b".repeat(64),
            "error": null,
            "installedApk": null,
        }))
        .unwrap();
        let fixture = ShellFixture::new();
        let journal = fixture.base.join(&report.journal);
        fs::create_dir_all(journal.parent().unwrap()).unwrap();
        let operation_path = fixture.base.join("operation.json");
        let rc = fixture.base.join("init.rc");
        let canonical = serde_json::to_string(&report).unwrap();
        let mut early = report.clone();
        early.phase = "uninstall-policy-restore-prepare".into();
        assert!(resource_uninstall_resume_script(&early).is_none());
        let operation = AdbOperation::ResumeResourceUninstall(Box::new(report));
        let args = operation.adb_args();
        let script = args
            .last()
            .unwrap()
            .replace(
                "/data/voboost/operation.json",
                operation_path.to_str().unwrap(),
            )
            .replace(
                "/data/voboost/recovery/",
                &format!("{}/recovery/", fixture.base.display()),
            )
            .replace("/system/etc/init/voboost.rc", rc.to_str().unwrap());
        for (case, code, stdout) in [
            ("same-boot", 0, "waiting\n"),
            ("boot-not-ready", 0, "waiting\n"),
            ("dedicated-active", 0, "waiting\n"),
            ("primary-active", 0, "waiting\n"),
            ("operation-advanced", 0, "observe\n"),
            ("journal-changed", 73, ""),
            ("init-absent", 73, ""),
            ("permissive", 73, ""),
            (
                "dedicated-missing",
                0,
                "ctl.start voboost-uninstall\nstarted\n",
            ),
            (
                "dedicated-stopped",
                0,
                "ctl.start voboost-uninstall\nstarted\n",
            ),
        ] {
            fs::write(
                &operation_path,
                if case == "operation-advanced" {
                    "{}\n".into()
                } else {
                    format!("{canonical}\n")
                },
            )
            .unwrap();
            fs::write(
                &journal,
                if case == "journal-changed" {
                    r#"{"schemaVersion":1,"phase":"uninstall-runtime-remove"}"#
                } else {
                    r#"{"schemaVersion":1,"phase":"uninstall-app-remove"}"#
                },
            )
            .unwrap();
            fs::write(
                &rc,
                if case == "init-absent" {
                    "service other /system/bin/other\n"
                } else {
                    "service voboost-uninstall /data/voboost/voboost-uninstall\n    seclabel u:r:voboost_uninstall:s0\n"
                },
            )
            .unwrap();
            let stubs = format!(
                r#"id() {{ echo 0; }}
getenforce() {{ echo '{enforce}'; }}
cat() {{ echo '{boot}'; }}
getprop() {{
    case "$1" in
        sys.boot_completed) echo '{boot_ready}';;
        init.svc.voboost-resource-uninstall-resume) echo '{dedicated}';;
        init.svc.voboost-uninstall) echo '{primary}';;
        *) return 98;;
    esac
}}
service() {{ printf 'Service %s: found\n' "$2"; }}
stat() {{ case "$4" in *.rc) echo 0:0:644:1;; *) echo 0:0:600:1;; esac; }}
setprop() {{ printf '%s %s\n' "$1" "$2"; }}
"#,
                enforce = if case == "permissive" {
                    "Permissive"
                } else {
                    "Enforcing"
                },
                boot = if case == "same-boot" {
                    old_boot
                } else {
                    fresh_boot
                },
                boot_ready = if case == "boot-not-ready" { 0 } else { 1 },
                dedicated = match case {
                    "dedicated-active" => "running",
                    "dedicated-stopped" => "stopped",
                    _ => "",
                },
                primary = if case == "primary-active" {
                    "restarting"
                } else {
                    ""
                },
            );
            let output = Command::new("sh")
                .args(["-c", &format!("{stubs}{script}")])
                .output()
                .unwrap();
            assert_eq!(output.status.code(), Some(code), "{case}: {output:?}");
            assert_eq!(output.stdout, stdout.as_bytes(), "{case}");
        }
    }

    #[test]
    fn native_can_observation_is_one_fixed_bounded_read() {
        assert_eq!(
            AdbOperation::ObserveNativeCan(41).adb_args(),
            vec![
                "shell",
                "-T",
                "sh",
                "-c",
                "exec /data/voboost/voboost-daemon --observe-native-can 41"
            ]
        );
        assert_eq!(
            AdbOperation::ObserveNativeCan(41).deadline(),
            Duration::from_secs(10)
        );
    }

    #[cfg(unix)]
    #[test]
    fn offline_cluster_export_is_private_unique_bounded_and_read_only() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        struct Scratch(std::path::PathBuf);
        impl Drop for Scratch {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        for (case, expected) in [
            ("ready", 0),
            ("inject-present", 71),
            ("inject-symlink", 71),
            ("root-writable", 72),
            ("transaction-symlink", 73),
            ("authority-symlink", 74),
            ("authority-public", 74),
            ("authority-empty", 74),
            ("authority-large", 74),
            ("marker-missing", 74),
            ("multiple", 75),
            ("absent", 76),
            ("foreign-member", 77),
            ("hidden-member", 77),
        ] {
            let parent = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
            std::fs::create_dir_all(&parent).unwrap();
            let scratch = Scratch(parent.join(format!(
                "cluster-recovery-reader-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            )));
            std::fs::create_dir(&scratch.0).unwrap();
            let root = scratch.0.join("voboost");
            let transaction = root.join("recovery").join("a".repeat(64));
            std::fs::create_dir_all(transaction.join("cluster")).unwrap();
            for dir in [
                &root,
                &root.join("recovery"),
                &transaction,
                &transaction.join("cluster"),
            ] {
                std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).unwrap();
            }
            let marker = transaction.join("recovery.json");
            let authority = transaction.join("cluster/uninstall-authority.json");
            for file in [&marker, &authority] {
                std::fs::write(file, b"fixture\n").unwrap();
                std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o600)).unwrap();
            }
            match case {
                "foreign-member" => std::fs::write(root.join("unexpected"), b"foreign").unwrap(),
                "hidden-member" => std::fs::write(root.join(".unexpected"), b"foreign").unwrap(),
                "inject-present" => std::fs::write(root.join("voboost-inject"), b"inert").unwrap(),
                "inject-symlink" => symlink("missing", root.join("voboost-inject")).unwrap(),
                "root-writable" => {
                    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o777)).unwrap()
                }
                "transaction-symlink" => {
                    std::fs::rename(&transaction, scratch.0.join("outside")).unwrap();
                    symlink(scratch.0.join("outside"), &transaction).unwrap();
                }
                "authority-symlink" => {
                    std::fs::remove_file(&authority).unwrap();
                    symlink(&marker, &authority).unwrap();
                }
                "authority-public" => {
                    std::fs::set_permissions(&authority, std::fs::Permissions::from_mode(0o644))
                        .unwrap()
                }
                "authority-empty" => std::fs::write(&authority, b"").unwrap(),
                "authority-large" => std::fs::write(&authority, vec![b'x'; 65537]).unwrap(),
                "marker-missing" => std::fs::remove_file(&marker).unwrap(),
                "multiple" => {
                    let other = root.join("recovery").join("b".repeat(64));
                    std::fs::create_dir(&other).unwrap();
                    std::fs::set_permissions(&other, std::fs::Permissions::from_mode(0o700))
                        .unwrap();
                    std::fs::create_dir(other.join("cluster")).unwrap();
                    std::fs::set_permissions(
                        other.join("cluster"),
                        std::fs::Permissions::from_mode(0o700),
                    )
                    .unwrap();
                    for name in ["recovery.json", "cluster/uninstall-authority.json"] {
                        std::fs::write(other.join(name), b"other").unwrap();
                        std::fs::set_permissions(
                            other.join(name),
                            std::fs::Permissions::from_mode(0o600),
                        )
                        .unwrap();
                    }
                }
                "absent" => std::fs::remove_dir_all(&transaction).unwrap(),
                _ => {}
            }
            let owner = format!("{}:{}", unsafe { libc::geteuid() }, unsafe {
                libc::getegid()
            });
            let mut script = cluster_recovery_export_script(root.to_str().unwrap(), &owner);
            if cfg!(target_os = "macos") {
                script = script
                    .replace("stat -c '%u:%g:%a:%h'", "stat -f '%u:%g:%Lp:%l'")
                    .replace("stat -c '%u:%g:%a'", "stat -f '%u:%g:%Lp'")
                    .replace("stat -c '%s'", "stat -f '%z'");
            }
            let output = std::process::Command::new("sh")
                .args(["-c", &script])
                .output()
                .unwrap();
            assert_eq!(output.status.code(), Some(expected), "{case}: {output:?}");
            assert_eq!(
                output.stdout.as_slice(),
                if expected == 0 {
                    b"fixture\n".as_slice()
                } else {
                    b"".as_slice()
                },
                "{case}"
            );
            assert!(root.exists(), "reader removed recovery root: {case}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn recovery_receipts_are_atomic_private_idempotent_and_never_overwrite_foreign_data() {
        use std::io::Write;
        use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
        struct Scratch(std::path::PathBuf);
        impl Drop for Scratch {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let parent = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
        std::fs::create_dir_all(&parent).unwrap();
        let scratch = Scratch(parent.join(format!(
            "cluster-receipts-{}-{}",
            std::process::id(),
            getrandom::u64().unwrap()
        )));
        let root = scratch.0.join("voboost");
        let transaction = root.join("recovery").join("a".repeat(64));
        let cluster = transaction.join("cluster");
        std::fs::create_dir_all(&cluster).unwrap();
        for dir in [&root, &root.join("recovery"), &transaction, &cluster] {
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        for path in [
            transaction.join("recovery.json"),
            cluster.join("uninstall-authority.json"),
        ] {
            std::fs::write(&path, b"retained authority").unwrap();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        let owner = format!("{}:{}", unsafe { libc::geteuid() }, unsafe {
            libc::getegid()
        });
        let execute = |receipt, write, input: &[u8], sync_ok| {
            let mut script = cluster_receipt_script(root.to_str().unwrap(), &owner, receipt, write);
            if cfg!(target_os = "macos") {
                script = script
                    .replace("stat -c '%u:%g:%a:%h'", "stat -f '%u:%g:%Lp:%l'")
                    .replace("stat -c '%u:%g:%a'", "stat -f '%u:%g:%Lp'")
                    .replace("stat -c '%s'", "stat -f '%z'");
            }
            let sync_status = if sync_ok { 0 } else { 1 };
            let script = format!(
                "sync() {{ return {sync_status}; }}\nln() {{ return 1; }}\n{script}"
            );
            let mut child = std::process::Command::new("sh")
                .args(["-c", &script])
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            let mut stdin = child.stdin.take().unwrap();
            let _ = stdin.write_all(input);
            drop(stdin);
            child.wait_with_output().unwrap()
        };
        let provisional = cluster.join(ClusterReceipt::Provisional.file());
        let final_receipt = cluster.join(ClusterReceipt::Final.file());
        let incoming = cluster.join(format!("{}.incoming", ClusterReceipt::Final.file()));
        let bytes = (0..=255u8).collect::<Vec<_>>();
        let read = execute(ClusterReceipt::Provisional, false, &[], true);
        assert!(read.status.success());
        assert!(read.stdout.is_empty());
        let write = execute(ClusterReceipt::Provisional, true, &bytes, true);
        assert!(write.status.success(), "{write:?}");
        assert_eq!(write.stdout, b"{\"schemaVersion\":1,\"retained\":true}\n");
        assert_eq!(std::fs::read(&provisional).unwrap(), bytes);
        assert_eq!(
            std::fs::metadata(&provisional)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        let inode = std::fs::metadata(&provisional).unwrap().ino();
        assert!(execute(ClusterReceipt::Provisional, true, &bytes, true)
            .status
            .success());
        assert_eq!(std::fs::metadata(&provisional).unwrap().ino(), inode);
        let conflict = execute(ClusterReceipt::Provisional, true, b"unrelated", true);
        assert_eq!(conflict.status.code(), Some(80));
        assert!(conflict.stdout.is_empty());
        assert_eq!(std::fs::read(&provisional).unwrap(), bytes);
        assert_eq!(
            execute(ClusterReceipt::Final, true, &[], true)
                .status
                .code(),
            Some(79)
        );
        assert_eq!(
            execute(ClusterReceipt::Final, true, &vec![b'x'; 65537], true)
                .status
                .code(),
            Some(79)
        );
        assert!(!final_receipt.exists());
        assert!(!incoming.exists());
        symlink(&provisional, &final_receipt).unwrap();
        assert_eq!(
            execute(ClusterReceipt::Final, true, &bytes, true)
                .status
                .code(),
            Some(80)
        );
        assert_eq!(
            execute(ClusterReceipt::Provisional, false, &[], true)
                .status
                .code(),
            Some(78)
        );
        assert_eq!(std::fs::read(&provisional).unwrap(), bytes);
        std::fs::remove_file(&final_receipt).unwrap();
        symlink(&provisional, &incoming).unwrap();
        assert!(execute(ClusterReceipt::Final, true, &bytes, true)
            .status
            .success());
        assert!(std::fs::symlink_metadata(&incoming)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(std::fs::read(&provisional).unwrap(), bytes);
        std::fs::remove_file(&incoming).unwrap();
        std::fs::remove_file(&final_receipt).unwrap();
        std::fs::write(&incoming, b"interrupted upload").unwrap();
        std::fs::set_permissions(&incoming, std::fs::Permissions::from_mode(0o600)).unwrap();
        let final_bytes = bytes.iter().rev().copied().collect::<Vec<_>>();
        let unsynced = execute(ClusterReceipt::Final, true, &final_bytes, false);
        assert_eq!(unsynced.status.code(), Some(79));
        assert!(unsynced.stdout.is_empty());
        assert!(!final_receipt.exists());
        assert!(execute(ClusterReceipt::Final, true, &final_bytes, true)
            .status
            .success());
        assert_eq!(
            execute(ClusterReceipt::Provisional, false, &[], true).stdout,
            final_bytes
        );
        assert_eq!(
            std::fs::read(cluster.join("uninstall-authority.json")).unwrap(),
            b"retained authority"
        );
        assert_eq!(std::fs::read(&incoming).unwrap(), b"interrupted upload");
        std::fs::remove_file(&incoming).unwrap();
        assert!(!std::fs::read_dir(&cluster).unwrap().any(|entry| entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .contains(".incoming.")));
        std::fs::write(root.join("voboost-inject"), b"#!/bin/sh\nexit 87\n").unwrap();
        std::fs::set_permissions(
            root.join("voboost-inject"),
            std::fs::Permissions::from_mode(0o700),
        )
        .unwrap();
        assert_eq!(
            execute(ClusterReceipt::Final, true, &bytes, true)
                .status
                .code(),
            Some(87)
        );
        assert_eq!(std::fs::read(&final_receipt).unwrap(), final_bytes);
    }

    #[test]
    fn management_helpers_use_inject_while_logs_use_the_owner() {
        for operation in [
            AdbOperation::InspectInstalled,
            AdbOperation::InspectUninstallAdmission,
            AdbOperation::RequestDesktopUninstall,
            AdbOperation::ClusterUninstallExport,
            AdbOperation::ClusterUninstallFinalize,
            AdbOperation::ClusterUninstallProvisional,
            AdbOperation::ClusterUninstallProvisionalExport,
        ] {
            let args = operation.adb_args();
            let script = args.last().unwrap();
            assert!(script.contains("voboost-inject"), "{}", operation.id());
            assert!(!script.contains("voboost-daemon"), "{}", operation.id());
        }
        let args = AdbOperation::DownloadLogs.adb_args();
        assert_eq!(
            args.last().unwrap(),
            "exec /data/voboost/voboost-daemon --logs"
        );
        for mode in [
            StartupMode::None,
            StartupMode::Hidden,
            StartupMode::Interface,
        ] {
            let args = AdbOperation::RequestStartupMode(mode).adb_args();
            assert_eq!(
                args.last().unwrap(),
                &format!(
                    "exec /data/voboost/voboost-daemon --request-startup-mode {}",
                    mode.as_str()
                )
            );
        }
        // The hold goes through the owner daemon like the startup mode; the
        // injection host management CLI is never addressed for it.
        for (paused, option) in [(true, "pause"), (false, "resume")] {
            let operation = AdbOperation::RequestInjectionAdmission(paused);
            let args = operation.adb_args();
            assert_eq!(
                args.last().unwrap(),
                &format!("exec /data/voboost/voboost-daemon --request-injection-{option}")
            );
            assert!(!args.iter().any(|arg| arg.contains("voboost-inject")));
            assert_eq!(operation.id(), "request-injection-admission");
            assert_eq!(operation.deadline(), Duration::from_secs(60));
        }
    }

    #[test]
    fn cluster_provision_is_a_closed_protected_transaction_command() {
        let transaction = "a".repeat(64);
        let operation = AdbOperation::ClusterProvision {
            transaction: transaction.clone(),
        };
        assert_eq!(operation.id(), "cluster-provision");
        let args = operation.adb_args();
        let command = args.last().unwrap();
        assert!(command.contains(&format!("stage=$offline/{transaction}")));
        assert!(command.contains("offline=$root/install-offline"));
        assert!(!command.contains("/data/voboost/install/"));
        assert!(command.contains("'0:0:700'"));
        assert!(command.contains("\"$root/voboost-inject\" --cluster-provision"));
        for invalid in ["../stage", "a;reboot", "", "A"] {
            assert_eq!(
                AdbOperation::ClusterProvision {
                    transaction: invalid.into()
                }
                .adb_args(),
                root_script("exit 41")
            );
        }
    }

    use sha2::{Digest, Sha256};
    use std::fs;
    use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
    use std::path::PathBuf;
    use std::process::Command;
    use std::sync::atomic::{AtomicU64, Ordering};

    #[test]
    fn offline_stage_uses_the_canonical_private_namespace_and_retains_safety_checks() {
        let transaction = "a".repeat(64);
        let stage = AdbOperation::OfflineStage(OfflineStage::Prepare {
            transaction: transaction.clone(),
        });
        let args = stage.adb_args().join(" ");
        assert!(args.contains("install=$root/install-offline;"));
        assert!(args.contains("test -z \"$unexpected\" || exit 41"));
        assert!(args.contains("test ! -L"));
        assert!(args.contains("43 700"));
        let stream = AdbOperation::OfflineStage(OfflineStage::StreamFile {
            transaction: transaction.clone(),
            file: "voboost.json".into(),
        })
        .adb_args()
        .join(" ");
        assert!(stream.contains(&format!("/data/voboost/install-offline/{transaction}")));
        assert!(!stream.contains("/data/voboost/install/"));
        let apply = AdbOperation::ReapplyOfflineProduct {
            expected_manifest: "b".repeat(64),
            transaction,
        }
        .adb_args()
        .join(" ");
        assert!(apply.contains("--reapply-offline-product"));
        assert!(!apply.contains("uninstall"));
    }

    #[test]
    fn cache_recovery_prepare_has_a_bounded_fixed_operation() {
        let operation = AdbOperation::PrepareIconCacheRecovery;
        assert_eq!(operation.deadline(), Duration::from_secs(60));
        assert_eq!(operation.id(), "prepare-icon-cache-recovery");
        assert_eq!(
            operation.adb_args(),
            root_script(&crate::device_core::icon_cache_recovery_prepare_script())
        );
        assert!(operation.deadline() < AdbOperation::EmergencyUninstall.deadline());
    }

    static TEST_SEQUENCE: AtomicU64 = AtomicU64::new(0);

    struct ShellFixture {
        base: PathBuf,
        root: PathBuf,
        owner: String,
    }

    impl ShellFixture {
        fn new() -> Self {
            let base = std::env::temp_dir().join(format!(
                "voboost-install-recovery-{}-{}",
                std::process::id(),
                TEST_SEQUENCE.fetch_add(1, Ordering::Relaxed)
            ));
            let bin = base.join("bin");
            fs::create_dir_all(&bin).unwrap();
            write_executable(
                &bin.join("stat"),
                "#!/bin/sh\nformat=$2\nshift 2\ntest \"$1\" = -- && shift\ncase \"$format\" in\n  %u:%g:%a) exec /usr/bin/stat -f '%u:%g:%Lp' \"$1\";;\n  %u:%g:%a:%h) exec /usr/bin/stat -f '%u:%g:%Lp:%l' \"$1\";;\n  %u:%g) exec /usr/bin/stat -f '%u:%g' \"$1\";;\n  %a) exec /usr/bin/stat -f '%Lp' \"$1\";;\n  %h) exec /usr/bin/stat -f '%l' \"$1\";;\n  %d) exec /usr/bin/stat -f '%d' \"$1\";;\n  %s) exec /usr/bin/stat -f '%z' \"$1\";;\n  *) exit 97;;\nesac\n",
            );
            write_executable(
                &bin.join("sync"),
                "#!/bin/sh\nprintf '%s\\n' \"$1\" >> \"$SYNC_LOG\"\n",
            );
            write_executable(
                &bin.join("sha256sum"),
                "#!/bin/sh\nexec /usr/bin/shasum -a 256 \"$@\"\n",
            );
            let owner = format!(
                "{}:{}",
                fs::metadata(&base).unwrap().uid(),
                fs::metadata(&base).unwrap().gid()
            );
            Self {
                root: base.join("voboost"),
                base,
                owner,
            }
        }

        fn run(&self, script: &str) -> bool {
            self.output(script).status.success()
        }

        fn output(&self, script: &str) -> std::process::Output {
            self.output_with_input(script, &[])
        }

        fn output_with_input(&self, script: &str, input: &[u8]) -> std::process::Output {
            use std::{io::Write, process::Stdio};
            let path = format!(
                "{}:{}",
                self.base.join("bin").display(),
                std::env::var("PATH").unwrap_or_default()
            );
            let mut process = Command::new("sh")
                .arg("-c")
                .arg(script)
                .env("PATH", path)
                .env("SYNC_LOG", self.base.join("sync.log"))
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            let written = process.stdin.take().unwrap().write_all(input);
            let output = process.wait_with_output().unwrap();
            if output.status.success() {
                written.unwrap();
            }
            output
        }
    }

    impl Drop for ShellFixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.base);
        }
    }

    fn write_executable(path: &std::path::Path, contents: &str) {
        fs::write(path, contents).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }

    #[test]
    fn cluster_install_stage_replays_prior_complete_bundle_without_disclosing_it() {
        use voboost_contract_core::qnx_pairing::INSTALL_SETUP_FILE;
        let fixture = ShellFixture::new();
        let transaction = "a".repeat(64);
        let root = fixture.root.to_str().unwrap();
        assert!(fixture.run(&prepare_product_stage_script(root, fixture.base.to_str().unwrap(), &fixture.owner, &transaction)));
        let planned = |size| cluster_install_stage_script(root, &fixture.owner, &transaction, size).unwrap();
        let directory = fixture.root.join("install").join(&transaction);
        let file = directory.join(INSTALL_SETUP_FILE);
        let original = b"original private bytes";

        let interrupted = fixture.output_with_input(&planned(original.len()), &original[..5]);
        assert!(!interrupted.status.success());
        assert!(!file.exists());
        let staged = fixture.output_with_input(&planned(original.len()), original);
        assert!(staged.status.success(), "{:?}", staged.status);
        assert_eq!(staged.stdout, b"staged\n");
        let replacement = b"discarded replacement";
        let replay = fixture.output_with_input(&planned(replacement.len()), replacement);
        assert!(replay.status.success());
        assert_eq!(replay.stdout, b"retained\n");
        assert_eq!(fs::read(&file).unwrap(), original);

        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(!fixture.output_with_input(&planned(replacement.len()), replacement).status.success());
        assert_eq!(fs::read(&file).unwrap(), original);
        assert!(cluster_install_stage_script(root, &fixture.owner, "../other", 10).is_none());
    }

    #[test]
    fn cluster_install_observation_only_reads_its_private_completion_file() {
        use voboost_contract_core::qnx_pairing::{INSTALL_COMPLETION_FILE, INSTALL_RECOVERY_DIRECTORY, INSTALL_SETUP_FILE};
        let fixture = ShellFixture::new();
        let transaction = "a".repeat(64);
        let recovery = fixture.root.join("recovery");
        let cluster = recovery.join(INSTALL_RECOVERY_DIRECTORY);
        let job = cluster.join(&transaction);
        fs::create_dir_all(&job).unwrap();
        for dir in [&recovery, &cluster, &job] {
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let script = cluster_install_observation_script(fixture.root.to_str().unwrap(), &fixture.owner, &transaction).unwrap();
        let setup = job.join(INSTALL_SETUP_FILE);
        fs::write(&setup, b"private").unwrap();
        fs::set_permissions(&setup, fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(fixture.output(&script).stdout, b"pending\n");
        let complete = job.join(INSTALL_COMPLETION_FILE);
        std::os::unix::fs::symlink(&setup, &complete).unwrap();
        let rejected = fixture.output(&script);
        assert!(!rejected.status.success());
        assert!(rejected.stdout.is_empty());
        fs::remove_file(&complete).unwrap();
        fs::write(&complete, b"accepted completion\n").unwrap();
        fs::set_permissions(&complete, fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(fixture.output(&script).stdout, b"accepted completion\n");
    }

    #[tokio::test]
    async fn cluster_provision_retry_executes_private_stage_script_and_preserves_failed_inputs() {
        for (case, attempts, succeeds) in [
            ("transient", 3, true),
            ("busy", 6, false),
            ("rejected", 1, false),
        ] {
            let fixture = ShellFixture::new();
            mkdir_mode(&fixture.root, 0o755);
            let offline = fixture.root.join("install-offline");
            mkdir_700(&offline);
            let transaction = "a".repeat(64);
            let stage = offline.join(&transaction);
            mkdir_700(&stage);
            for name in ["provision.json", "device-signing.seed", "transport.p12"] {
                fs::write(stage.join(name), b"private input").unwrap();
                fs::set_permissions(stage.join(name), fs::Permissions::from_mode(0o600)).unwrap();
            }
            let counter = fixture.base.join("attempts");
            fs::write(&counter, "0").unwrap();
            let failure = if case == "rejected" {
                "printf '%s\\n' 'signature invalid' >&2; exit 1".to_string()
            } else {
                format!("exit {}", voboost_contract_core::wire::PROVISION_BUSY_EXIT)
            };
            let success = if case == "transient" {
                "test \"$n\" -ge 3 && exit 0"
            } else {
                ":"
            };
            write_executable(&fixture.root.join("voboost-inject"), &format!(
                "#!/bin/sh\ntest \"$1\" = --cluster-provision || exit 90\nn=$(cat '{}'); n=$((n+1)); printf '%s' \"$n\" > '{}'\n{success}\n{failure}\n",
                counter.display(), counter.display()
            ));
            let script = cluster_provision_script(
                fixture.root.to_str().unwrap(),
                &fixture.owner,
                &transaction,
            );
            let result = crate::commands::device_workflow::provision_cluster_with_retry(|| {
                let output = fixture.output(&script);
                std::future::ready(Ok(crate::commands::adb::CommandResult {
                    success: output.status.success(),
                    exit_code: output.status.code(),
                    stdout: String::from_utf8(output.stdout).unwrap(),
                    stderr: String::from_utf8(output.stderr).unwrap(),
                }))
            })
            .await;
            assert_eq!(result.is_ok(), succeeds, "{case}");
            assert_eq!(
                fs::read_to_string(&counter).unwrap(),
                attempts.to_string(),
                "{case}"
            );
            assert_eq!(stage.exists(), !succeeds, "{case}");
            if !succeeds {
                assert_eq!(
                    fs::read(stage.join("device-signing.seed")).unwrap(),
                    b"private input"
                );
            }
        }
    }

    #[test]
    fn cluster_ingress_is_retired_only_after_durable_import_without_removing_foreign_data() {
        for case in [
            "accepted",
            "rejected",
            "foreign",
            "symlink",
            "changed-after-import",
        ] {
            let fixture = ShellFixture::new();
            fs::create_dir_all(&fixture.root).unwrap();
            fs::set_permissions(&fixture.root, fs::Permissions::from_mode(0o755)).unwrap();
            let offline = fixture.root.join("install-offline");
            mkdir_700(&offline);
            let transaction = "a".repeat(64);
            let stage = offline.join(&transaction);
            mkdir_700(&stage);
            for name in ["provision.json", "device-signing.seed", "transport.p12"] {
                fs::write(stage.join(name), b"private input").unwrap();
                fs::set_permissions(stage.join(name), fs::Permissions::from_mode(0o600)).unwrap();
            }
            let outside = fixture.base.join("outside");
            fs::write(&outside, b"preserve").unwrap();
            if case == "foreign" {
                fs::write(stage.join("foreign"), b"preserve").unwrap();
            }
            if case == "symlink" {
                fs::remove_file(stage.join("transport.p12")).unwrap();
                symlink(&outside, stage.join("transport.p12")).unwrap();
            }
            let durable = fixture.base.join("durable-import");
            let daemon = if case == "rejected" {
                "#!/bin/sh\nexit 71\n".to_owned()
            } else {
                format!(
                    "#!/bin/sh\ntest \"$1\" = --cluster-provision || exit 90\nprintf accepted > '{}'\n{}\n",
                    durable.display(),
                    if case == "changed-after-import" {
                        "printf preserve > \"$2/foreign\""
                    } else {
                        "exit 0"
                    }
                )
            };
            write_executable(&fixture.root.join("voboost-inject"), &daemon);
            assert_eq!(
                fixture.run(&cluster_provision_script(
                    fixture.root.to_str().unwrap(),
                    &fixture.owner,
                    &transaction,
                )),
                case == "accepted",
                "case {case}"
            );
            assert_eq!(
                durable.exists(),
                matches!(case, "accepted" | "changed-after-import")
            );
            assert_eq!(stage.exists(), case != "accepted");
            assert_eq!(fs::read(&outside).unwrap(), b"preserve");
            if case != "accepted" {
                assert_eq!(
                    fs::read(stage.join("provision.json")).unwrap(),
                    b"private input"
                );
            }
        }
    }

    #[test]
    fn bootstrap_publication_requires_stock_label_exact_bytes_and_cleans_only_its_private_temporary(
    ) {
        for case in ["valid", "label", "digest", "occupied"] {
            let fixture = ShellFixture::new();
            mkdir_mode(&fixture.root, 0o755);
            let stage = fixture.base.join("stage");
            let stock = fixture.base.join("stock");
            mkdir_700(&stage);
            mkdir_700(&stock);
            fs::write(stage.join("voboost-install"), b"signed executable").unwrap();
            let context = if case == "label" {
                "u:object_r:system_data_file:s0"
            } else {
                "u:object_r:shell_data_file:s0"
            };
            write_executable(
                &fixture.base.join("bin/ls"),
                &format!("#!/bin/sh\nprintf '%s %s\\n' '{context}' \"$2\"\n"),
            );
            let target = fixture.root.join("voboost-install");
            if case == "occupied" {
                fs::write(&target, b"foreign").unwrap();
            }
            let digest = hex::encode(Sha256::digest(if case == "digest" {
                b"wrong".as_slice()
            } else {
                b"signed executable".as_slice()
            }));
            let script = format!(
                "stage='{}'; {}",
                stage.display(),
                crate::device_core::bootstrap_publish_script(
                    fixture.root.to_str().unwrap(),
                    &fixture.owner,
                    17,
                    &digest,
                    stock.to_str().unwrap()
                )
            );
            assert_eq!(fixture.run(&script), case == "valid", "{case}");
            assert_eq!(
                fs::read_dir(&stock).unwrap().count(),
                0,
                "{case}: temporary leaked"
            );
            if case == "valid" {
                assert_eq!(fs::read(&target).unwrap(), b"signed executable");
                assert_mode(&target, 0o700);
                assert_eq!(fs::metadata(&target).unwrap().nlink(), 1);
            } else if case == "occupied" {
                assert_eq!(fs::read(&target).unwrap(), b"foreign");
            } else {
                assert!(!target.exists());
            }
        }
    }

    fn mkdir_700(path: &std::path::Path) {
        mkdir_mode(path, 0o700);
    }

    fn mkdir_mode(path: &std::path::Path, mode: u32) {
        fs::create_dir(path).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    fn assert_mode(path: &std::path::Path, expected: u32) {
        assert_eq!(fs::symlink_metadata(path).unwrap().mode() & 0o777, expected);
    }
    #[test]
    fn installed_install_retry_desktop_adapter_uses_fixed_init_request() {
        let operation = AdbOperation::StartInstalledInstall;
        assert_eq!(
            operation.adb_args(),
            root_script(crate::device_core::START_INSTALLED_INSTALL)
        );
        assert_eq!(operation.deadline(), Duration::from_secs(20));
        assert_ne!(
            operation.adb_args(),
            AdbOperation::DeviceWorkflow(DeviceProgram::Install).adb_args()
        );
    }

    #[test]
    fn public_install_and_restore_bootstraps_are_no_argument_execs() {
        for operation in [DeviceProgram::Install, DeviceProgram::Restore] {
            let args = AdbOperation::DeviceWorkflow(operation).adb_args();
            assert_eq!(
                args.last().unwrap(),
                &format!("exec {}", operation.executable())
            );
        }
    }

    #[test]
    fn desktop_uninstall_wakes_only_after_authorized_request_publication() {
        for case in [
            "publish-failed",
            "new-request",
            "existing-request",
            "wake-failed",
        ] {
            let fixture = ShellFixture::new();
            let marker = fixture.base.join("request");
            let wake_log = fixture.base.join("wake.log");
            if case == "existing-request" {
                fs::write(&marker, b"").unwrap();
            }
            let daemon = fixture.base.join("daemon");
            write_executable(
                &daemon,
                &format!(
                    "#!/bin/sh\ntest \"$#\" = 1 && test \"$1\" = --request-desktop-uninstall || exit 98\n{}\ntest -f '{}' || : > '{}'\n",
                    if case == "publish-failed" { "exit 126" } else { ":" },
                    marker.display(), marker.display()
                ),
            );
            write_executable(
                &fixture.base.join("bin/setprop"),
                &format!(
                    "#!/bin/sh\ntest \"$#\" = 2 && test \"$1\" = ctl.start && test \"$2\" = voboost-inject || exit 98\ntest -f '{}' || exit 97\nprintf '%s %s\\n' \"$1\" \"$2\" >> '{}'\nexit {}\n",
                    marker.display(), wake_log.display(), if case == "wake-failed" { 1 } else { 0 }
                ),
            );
            let args = AdbOperation::RequestDesktopUninstall.adb_args();
            let script = args
                .last()
                .unwrap()
                .replace("/data/voboost/voboost-inject", daemon.to_str().unwrap());
            let path = format!(
                "{}:{}",
                fixture.base.join("bin").display(),
                std::env::var("PATH").unwrap_or_default()
            );
            let output = Command::new("sh")
                .args(["-c", &script])
                .env("PATH", path)
                .output()
                .unwrap();
            if case == "publish-failed" {
                assert_eq!(output.status.code(), Some(126));
                assert!(!marker.exists());
                assert!(!wake_log.exists());
            } else {
                assert_eq!(fs::read(&marker).unwrap(), b"");
                assert_eq!(
                    fs::read_to_string(&wake_log).unwrap(),
                    "ctl.start voboost-inject\n"
                );
                assert_eq!(
                    output.status.code(),
                    Some(if case == "wake-failed" { 75 } else { 0 })
                );
                if case == "wake-failed" {
                    assert!(String::from_utf8(output.stderr)
                        .unwrap()
                        .contains("Uninstall request retained"));
                }
            }
        }
    }

    #[test]
    fn product_staging_is_flat_manifest_bound_and_streamed_without_host_paths() {
        let transaction = "11".repeat(32);
        let prepared = AdbOperation::PrepareProductStage {
            transaction: transaction.clone(),
        }
        .adb_args()
        .pop()
        .unwrap();
        assert!(!prepared.contains(".manifest-"));
        assert!(!prepared.contains(".descriptor-"));
        assert!(!prepared.contains("stage/payload"));

        let streamed = AdbOperation::StreamProductFile {
            transaction: transaction.clone(),
            file: "voboost-app.apk".to_string(),
        }
        .adb_args()
        .pop()
        .unwrap();
        assert!(streamed.contains("voboost-app.apk.upload"));
        assert!(streamed.contains("cat >"));
        assert!(!streamed.contains("push"));

        let committed = AdbOperation::CommitInstallFile {
            transaction: transaction.clone(),
            relative_path: "staging.json".to_string(),
            size: 1,
            sha256: "22".repeat(32),
        }
        .adb_args()
        .pop()
        .unwrap();
        assert!(committed.contains("sync \"$final\""));
        assert!(committed.contains("sync \"$stage\""));

        let sealed = AdbOperation::SealProductStage {
            transaction,
            files: vec![
                "staging.json".to_string(),
                "voboost-app.apk".to_string(),
                "voboost.json".to_string(),
            ],
            bootstrap_size: 1,
            bootstrap_sha256: "33".repeat(32),
        }
        .adb_args()
        .pop()
        .unwrap();
        assert!(sealed.contains("staging.json\nvoboost-app.apk\nvoboost.json"));
        assert!(sealed.contains("find . -mindepth 1 -maxdepth 1 -print"));
        assert!(!sealed.contains("-type f"));
        assert!(sealed.contains("%u:%g:%a:%h"));
    }

    #[test]
    fn product_seal_rejects_non_regular_extra_and_wrong_mode_entries() {
        fn fixture() -> (ShellFixture, String, Vec<String>, String) {
            let fixture = ShellFixture::new();
            fs::create_dir(&fixture.root).unwrap();
            let install = fixture.root.join("install");
            fs::create_dir(&install).unwrap();
            let transaction = "44".repeat(32);
            let stage = install.join(&transaction);
            fs::create_dir(&stage).unwrap();
            let files = vec!["voboost-install".to_string(), "voboost.json".to_string()];
            for name in &files {
                fs::write(stage.join(name), name.as_bytes()).unwrap();
                fs::set_permissions(stage.join(name), fs::Permissions::from_mode(0o600)).unwrap();
            }
            let digest = hex::encode(Sha256::digest(b"voboost-install"));
            (fixture, transaction, files, digest)
        }

        let (directory, transaction, files, digest) = fixture();
        fs::create_dir(
            directory
                .root
                .join("install")
                .join(&transaction)
                .join("extra"),
        )
        .unwrap();
        assert!(!directory.run(&seal_product_stage_script(
            directory.root.to_str().unwrap(),
            &directory.owner,
            &transaction,
            &files,
            15,
            &digest,
        )));

        let (link, transaction, files, digest) = fixture();
        symlink(
            "voboost.json",
            link.root.join("install").join(&transaction).join("extra"),
        )
        .unwrap();
        assert!(!link.run(&seal_product_stage_script(
            link.root.to_str().unwrap(),
            &link.owner,
            &transaction,
            &files,
            15,
            &digest,
        )));

        let (special, transaction, files, digest) = fixture();
        let fifo = special
            .root
            .join("install")
            .join(&transaction)
            .join("extra");
        let fifo = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
        assert!(!special.run(&seal_product_stage_script(
            special.root.to_str().unwrap(),
            &special.owner,
            &transaction,
            &files,
            15,
            &digest,
        )));

        let (mode, transaction, files, digest) = fixture();
        fs::set_permissions(
            mode.root
                .join("install")
                .join(&transaction)
                .join("voboost.json"),
            fs::Permissions::from_mode(0o644),
        )
        .unwrap();
        assert!(!mode.run(&seal_product_stage_script(
            mode.root.to_str().unwrap(),
            &mode.owner,
            &transaction,
            &files,
            15,
            &digest,
        )));
    }

    #[test]
    fn observer_reads_only_the_canonical_operation_document() {
        let args = AdbOperation::ObserveDeviceWorkflow.adb_args();
        let script = args.last().unwrap();
        assert!(script.contains("/data/voboost/operation.json"));
        assert!(!script.contains("operation-status.json"));
    }

    #[test]
    fn operation_inspector_has_one_closed_absent_result_and_rejects_links() {
        let args = AdbOperation::InspectOperation.adb_args();
        let script = args.last().unwrap();
        assert!(script.contains("/data/voboost/operation.json"));
        assert!(script.contains("test ! -e \"$operation\" && test ! -L \"$operation\""));
        assert!(script.contains("{\"schemaVersion\":1,\"state\":\"absent\"}"));
        assert!(script.contains("0:0:600:1"));
        assert!(!script.contains("operation-status.json"));
        assert_eq!(
            AdbOperation::ReadBootId.adb_args().last().unwrap(),
            "exec cat /proc/sys/kernel/random/boot_id"
        );
    }

    #[test]
    fn installed_inspector_accepts_only_the_installed_mode_0700_inject() {
        let args = AdbOperation::InspectInstalled.adb_args();
        let script = args.last().unwrap();
        assert!(script.contains("inject=$root/voboost-inject"));
        assert!(script.contains("0:0:700:1"));
        assert!(!script.contains("0:0:755:1"));
        assert!(script.ends_with("exec \"$inject\" --inspect-installed; fi"));
    }

    #[test]
    fn first_phase_relaxation_is_one_setenforce_command() {
        assert_eq!(
            AdbOperation::RelaxFirstPhase.adb_args(),
            strings(&[
                "shell",
                "sh",
                "-c",
                "setenforce 0 && test \"$(getenforce)\" = Permissive"
            ])
        );
        assert_eq!(AdbOperation::RelaxFirstPhase.id(), "relax-first-phase");
    }

    #[test]
    fn log_download_is_one_fixed_pathless_endpoint() {
        assert_eq!(
            AdbOperation::DownloadLogs.adb_args(),
            strings(&[
                "shell",
                "-T",
                "sh",
                "-c",
                "exec /data/voboost/voboost-daemon --logs"
            ])
        );
    }

    #[cfg(unix)]
    #[test]
    fn full_absence_rejects_retained_recovery_and_dangling_links() {
        use std::os::unix::fs::symlink;
        struct Scratch(std::path::PathBuf);
        impl Scratch {
            fn path(&self) -> &std::path::Path {
                &self.0
            }
        }
        impl Drop for Scratch {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let tmp = Scratch(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("target")
                .join(format!("absence-{}-{nonce}", std::process::id())),
        );
        std::fs::create_dir_all(tmp.path()).unwrap();
        let root = tmp.path().join("product");
        let recovery = tmp.path().join("recovery");
        let quote = |path: &std::path::Path| {
            format!("'{}'", path.display().to_string().replace('\'', "'\\''"))
        };
        let args = AdbOperation::ObserveUninstallAbsence.adb_args();
        let script = args.last().unwrap();
        let fragment = script
            .split("absence_begin root\n")
            .nth(1)
            .unwrap()
            .split("\nabsence_end root")
            .next()
            .unwrap()
            .replace("/data/voboost/recovery", &quote(&recovery))
            .replace("/data/voboost", &quote(&root));
        let observe = || {
            let out = std::process::Command::new("sh")
                .arg("-c")
                .arg(format!("{fragment}; printf '%s' \"$root\""))
                .output()
                .unwrap();
            assert!(out.status.success());
            String::from_utf8(out.stdout).unwrap()
        };
        assert_eq!(observe(), "true");
        std::fs::create_dir(&recovery).unwrap();
        assert_eq!(observe(), "false");
        std::fs::remove_dir(&recovery).unwrap();
        symlink(tmp.path().join("missing"), &recovery).unwrap();
        assert_eq!(observe(), "false");
        std::fs::remove_file(&recovery).unwrap();
        std::fs::create_dir(&root).unwrap();
        assert_eq!(observe(), "false");
    }

    #[test]
    fn uninstall_absence_observer_has_the_exact_zero_surface() {
        let args = AdbOperation::ObserveUninstallAbsence.adb_args();
        let script = args.last().unwrap();
        for evidence in [
            "/data/voboost",
            "/data/user/0/ru.voboost",
            "/data/user_de/0/ru.voboost",
            "/data/data/ru.voboost",
            "pm list packages -u --user 0 ru.voboost",
            "/system/etc/init/voboost.rc",
            "appops get ru.voboost REQUEST_INSTALL_PACKAGES",
            "/proc/mounts",
            "/proc/[0-9]*",
            "init.svc.$service",
            "/sys/fs/selinux/policy",
            "voboost-reboot",
        ] {
            assert!(
                script.contains(evidence),
                "missing absence evidence: {evidence}"
            );
        }
        assert!(!script.contains("voboost-update-reboot"));
    }

    #[test]
    fn product_file_commit_and_bootstrap_publication_are_verified() {
        let transaction = "01".repeat(32);
        let prepare = AdbOperation::PrepareProductStage {
            transaction: transaction.clone(),
        }
        .adb_args();
        let prepare_script = prepare.last().unwrap();
        assert!(!prepare_script.contains("mkdir -p"));
        assert!(prepare_script.contains("test ! -L \"$path\""));
        assert!(prepare_script.contains("ensure_dir \"$root\" \"$root_parent\" 42 755"));
        assert!(prepare_script.contains("ensure_dir \"$install\" \"$root\" 43 700"));
        assert!(prepare_script.contains("ensure_dir \"$stage\" \"$install\" 44 700"));
        assert!(prepare_script.contains("unexpected=$(find \"$install\""));
        assert!(!prepare_script.contains("-quit"));
        assert!(!prepare_script.contains("payload"));
        assert!(!prepare_script.contains("descriptor"));

        let prepare_file = AdbOperation::PrepareInstallFile {
            transaction: transaction.clone(),
            relative_path: "libimplant-arm64-v8a.so".to_string(),
        }
        .adb_args();
        let prepare_file_script = prepare_file.last().unwrap();
        assert!(prepare_file_script.contains("mkdir -m 700 \"$upload\""));
        assert!(prepare_file_script.contains("test ! -L \"$upload\""));
        assert!(prepare_file_script.contains("rm -f \"$upload/content\""));
        assert!(prepare_file_script.contains("test \"$actual\" = \"$upload/content\""));
        assert!(!prepare_file_script.contains("-quit"));

        let commit = AdbOperation::CommitInstallFile {
            transaction: transaction.clone(),
            relative_path: "libimplant-arm64-v8a.so".to_string(),
            size: 7,
            sha256: "02".repeat(32),
        }
        .adb_args();
        let commit_script = commit.last().unwrap();
        assert!(commit_script.contains("stat -c %s"));
        assert!(commit_script.contains("sha256sum"));
        assert!(commit_script.contains("sync \"$tmp\""));
        assert!(commit_script.contains("mv \"$tmp\" \"$final\""));
        assert!(commit_script.contains("if test -e \"$final\""));
        assert!(commit_script.contains("rm -f \"$tmp\""));

        let seal = AdbOperation::SealProductStage {
            transaction: transaction.clone(),
            files: vec![
                "staging.json".to_string(),
                "voboost-install".to_string(),
                "voboost.json".to_string(),
                "voboost.json.sig".to_string(),
            ],
            bootstrap_size: 9,
            bootstrap_sha256: "03".repeat(32),
        }
        .adb_args();
        let seal_script = seal.last().unwrap();
        assert!(!seal_script.contains("cp "));
        assert!(seal_script.contains(".voboost-install.upload"));
        assert!(seal_script.contains("mv \"$tmp\" \"$live\""));
        assert!(seal_script.contains("find . -mindepth 1 -maxdepth 1"));
        assert!(seal_script.contains("staging.json"));
        assert!(!seal_script.contains("install.json"));
        assert!(!seal_script.contains("payload/"));

        let recover = AdbOperation::RecoverInstallBootstrap {
            size: 9,
            sha256: "03".repeat(32),
        }
        .adb_args();
        let recover_script = recover.last().unwrap();
        assert!(recover_script.contains("stat -c %s"));
        assert!(recover_script.contains("sha256sum"));
        assert!(recover_script.contains("test ! -L \"$tmp\""));
        assert!(recover_script.contains("test ! -L \"$live\""));
        assert!(!recover_script.contains("rm -rf"));
    }

    #[test]
    fn offline_prepare_selects_before_mutation_and_never_falls_back_after_daemon_failure() {
        let transaction = "a".repeat(64);
        for state in ["empty", "same", "consumed", "denied", "symlink"] {
            let fixture = ShellFixture::new();
            mkdir_mode(&fixture.root, 0o755);
            let offline = fixture.root.join("install-offline");
            let fallback = fixture.base.join("fallback");
            let called = fixture.base.join("prepared.log");
            let previous = offline.join(if state == "same" {
                transaction.clone()
            } else {
                "b".repeat(64)
            });
            if state == "symlink" {
                symlink(&fixture.base, &offline).unwrap();
            } else {
                mkdir_700(&offline);
                if state != "empty" {
                    mkdir_700(&previous);
                    fs::write(previous.join("retained"), b"previous recovery").unwrap();
                }
            }
            let daemon = format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\n{}\n",
                called.display(),
                if state == "denied" {
                    "exit 71".to_string()
                } else {
                    format!("mkdir -m 700 '{}/'$2", offline.display())
                }
            );
            write_executable(&fixture.root.join("voboost-inject"), &daemon);
            let strict = prepare_product_stage_script(
                fixture.root.to_str().unwrap(),
                fixture.base.to_str().unwrap(),
                &fixture.owner,
                &transaction,
            )
            .replace("install=$root/install;", "install=$root/install-offline;");
            let guard = crate::device_core::offline_stage_prepare_guard(
                fixture.root.to_str().unwrap(),
                &fixture.owner,
                &transaction,
            )
            .unwrap();
            let script = format!(
                "{guard}printf fallback > '{}'; {strict}",
                fallback.display()
            );
            let success = fixture.run(&script);
            assert_eq!(
                success,
                matches!(state, "empty" | "same" | "consumed"),
                "state {state}"
            );
            assert_eq!(
                fallback.exists(),
                matches!(state, "empty" | "same"),
                "daemon failure must not fall back"
            );
            assert_eq!(called.exists(), matches!(state, "consumed" | "denied"));
            if called.exists() {
                assert_eq!(
                    fs::read_to_string(&called).unwrap(),
                    format!("--prepare-offline-stage\n{transaction}\n")
                );
            }
            if matches!(state, "same" | "consumed" | "denied") {
                assert_eq!(
                    fs::read(previous.join("retained")).unwrap(),
                    b"previous recovery"
                );
            }
            if state != "symlink" {
                assert_eq!(offline.join(&transaction).exists(), success);
            }
        }
        assert!(crate::device_core::offline_stage_prepare_guard(
            "/data/voboost",
            "0:0",
            "not-a-hash"
        )
        .is_err());
    }

    #[test]
    fn product_stage_recovery_rejects_hostile_paths() {
        let transaction = "01".repeat(32);
        for cut in 0..=3 {
            let fixture = ShellFixture::new();
            let install = fixture.root.join("install");
            let stage = install.join(&transaction);
            if cut >= 1 {
                mkdir_mode(&fixture.root, 0o755);
            }
            if cut >= 2 {
                mkdir_700(&install);
            }
            if cut >= 3 {
                mkdir_700(&stage);
            }
            let script = prepare_product_stage_script(
                fixture.root.to_str().unwrap(),
                fixture.base.to_str().unwrap(),
                &fixture.owner,
                &transaction,
            );
            assert!(fixture.run(&script), "crash cut {cut} did not recover");
            if cut == 0 {
                let syncs = fs::read_to_string(fixture.base.join("sync.log")).unwrap();
                let expected_syncs = [
                    fixture.root.clone(),
                    fixture.base.clone(),
                    install.clone(),
                    fixture.root.clone(),
                    stage.clone(),
                    install.clone(),
                ]
                .map(|path| path.display().to_string())
                .join("\n");
                assert_eq!(syncs, format!("{expected_syncs}\n"));
            }
            assert!(fixture.run(&script), "cut {cut} was not idempotent");
            for path in [&fixture.root, &install, &stage] {
                assert_mode(
                    path,
                    if path.as_path() == fixture.root.as_path() {
                        0o755
                    } else {
                        0o700
                    },
                );
            }
            assert_eq!(fs::read_dir(&install).unwrap().count(), 1);
        }

        for hostile in ["symlink", "foreign-mode", "other-transaction"] {
            let fixture = ShellFixture::new();
            mkdir_mode(&fixture.root, 0o755);
            let install = fixture.root.join("install");
            mkdir_700(&install);
            match hostile {
                "symlink" => symlink(&fixture.base, install.join(&transaction)).unwrap(),
                "foreign-mode" => {
                    mkdir_700(&install.join(&transaction));
                    fs::set_permissions(
                        install.join(&transaction),
                        fs::Permissions::from_mode(0o755),
                    )
                    .unwrap();
                }
                "other-transaction" => mkdir_700(&install.join("foreign")),
                _ => unreachable!(),
            }
            let script = prepare_product_stage_script(
                fixture.root.to_str().unwrap(),
                fixture.base.to_str().unwrap(),
                &fixture.owner,
                &transaction,
            );
            assert!(
                !fixture.run(&script),
                "hostile state {hostile} was accepted"
            );
        }
    }

    #[test]
    fn bootstrap_recovery_discards_only_owned_regular_partial_uploads() {
        for (mode, bytes) in [(0o600, b"partial".as_slice()), (0o700, b"wrong".as_slice())] {
            let fixture = ShellFixture::new();
            mkdir_mode(&fixture.root, 0o755);
            let upload = fixture.root.join(".voboost-install.upload");
            fs::write(&upload, bytes).unwrap();
            fs::set_permissions(&upload, fs::Permissions::from_mode(mode)).unwrap();
            let script = recover_install_bootstrap_script(
                fixture.root.to_str().unwrap(),
                &fixture.owner,
                999,
                &"ab".repeat(32),
            );
            assert!(fixture.run(&script));
            assert!(!upload.exists());
        }

        for hostile in ["symlink", "directory", "foreign-mode", "hard-link"] {
            let fixture = ShellFixture::new();
            mkdir_700(&fixture.root);
            let upload = fixture.root.join(".voboost-install.upload");
            match hostile {
                "symlink" => symlink(&fixture.base, &upload).unwrap(),
                "directory" => mkdir_700(&upload),
                "foreign-mode" => {
                    fs::write(&upload, b"partial").unwrap();
                    fs::set_permissions(&upload, fs::Permissions::from_mode(0o644)).unwrap();
                }
                "hard-link" => {
                    let peer = fixture.base.join("peer");
                    fs::write(&peer, b"partial").unwrap();
                    fs::set_permissions(&peer, fs::Permissions::from_mode(0o600)).unwrap();
                    fs::hard_link(peer, &upload).unwrap();
                }
                _ => unreachable!(),
            }
            let script = recover_install_bootstrap_script(
                fixture.root.to_str().unwrap(),
                &fixture.owner,
                7,
                &"ab".repeat(32),
            );
            assert!(
                !fixture.run(&script),
                "hostile state {hostile} was accepted"
            );
            assert!(fs::symlink_metadata(&upload).is_ok());
        }
    }
}
