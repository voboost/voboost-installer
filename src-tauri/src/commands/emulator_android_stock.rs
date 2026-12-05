//! Host-only Android stock observation through the existing fixed device checks.

use std::future::Future;
use std::io::Write;
use std::time::Duration;

use serde_json::{json, Value};
use tauri::AppHandle;

use super::{adb, canonical_boot, cli_runner, AdbOperation, DeviceSerial, Request};
use crate::device_core::{already_absent_only_policy_unproven, uninstall_absence_after_boot};
use crate::policy_recovery::BootPolicy;

const POLICY_MODE: &str = "absence-policy-mode witness=";
const ARMED: &str = "android-stock-policy-witness-armed-v1";

#[derive(Debug)]
struct BootObservation {
    id: String,
    body: String,
}

#[derive(Debug)]
struct StockAbsence {
    body: String,
    before: BootObservation,
    after: BootObservation,
    only_policy_unproved: bool,
}

pub(super) async fn observe(
    app: &AppHandle,
    serial: &DeviceSerial,
    after_reboot: bool,
) -> Result<Value, String> {
    let _lease = cli_runner::acquire_device_lock(app, serial)?;
    let evidence = observe_with(
        |operation| adb::execute_operation(app.clone(), operation, Some(serial.clone())),
        after_reboot,
        |boot| {
            let mut stderr = std::io::stderr().lock();
            writeln!(stderr, "{ARMED} bootId={boot}")
                .and_then(|()| stderr.flush())
                .map_err(|_| "Android stock policy witness notification failed".into())
        },
    )
    .await?;
    let envelope = |body: String| json!({"schemaVersion":1,"serial":serial.as_str(),"body":body});
    let mut report = envelope(evidence.body);
    if after_reboot {
        report["beforeBoot"] = envelope(evidence.before.body);
        report["afterBoot"] = envelope(evidence.after.body);
    }
    Ok(report)
}

async fn observe_with<F, Fut>(
    mut execute: F,
    after_reboot: bool,
    armed: impl FnOnce(&str) -> Result<(), String>,
) -> Result<StockAbsence, String>
where
    F: FnMut(AdbOperation) -> Fut,
    Fut: Future<Output = Result<adb::CommandResult, String>>,
{
    let before = ready_stock_boot(&mut execute).await?;
    let direct = absence(&mut execute, AdbOperation::ObserveUninstallAbsence, before).await?;
    if !after_reboot {
        return Ok(direct);
    }
    if !direct.only_policy_unproved {
        return Err(
            "Android stock reboot witness requires only the loaded policy to be unproved".into(),
        );
    }

    let metadata = checked(&mut execute, AdbOperation::ReadCurrentBootPolicyInputs).await?;
    let mut policy = BootPolicy::capture_current(metadata.stdout.as_bytes())?;
    let inventory = checked(&mut execute, AdbOperation::ReadBootPolicyInputs).await?;
    policy.capture_cil(inventory.stdout.as_bytes())?;
    let prior = direct.before.id;
    if ready_stock_boot(&mut execute).await?.id != prior {
        return Err("Android stock policy inputs crossed the prior boot".into());
    }
    armed(&prior)?;

    let current = wait_for_reboot(&mut execute, &prior).await?;
    let before = ready_stock_boot(&mut execute).await?;
    if before.id != current {
        return Err("Android stock reboot readiness belongs to another boot".into());
    }
    let evidence = absence(
        &mut execute,
        AdbOperation::ObserveBootPolicyUninstallAbsence(policy),
        before,
    )
    .await?;
    uninstall_absence_after_boot(evidence.body.as_bytes(), &prior)?;
    Ok(evidence)
}

async fn ready_stock_boot<F, Fut>(execute: &mut F) -> Result<BootObservation, String>
where
    F: FnMut(AdbOperation) -> Fut,
    Fut: Future<Output = Result<adb::CommandResult, String>>,
{
    let result = checked(
        execute,
        AdbOperation::EmulatorCheck(Request::BootObservation {}),
    )
    .await?;
    let (boot, state) = result
        .stdout
        .strip_prefix("bootCompleted=1\nbootId=")
        .and_then(|body| body.split_once('\n'))
        .ok_or("Android stock observation requires a ready boot")?;
    if !result.stderr.is_empty()
        || !canonical_boot(boot)
        || state != "enforcing=Enforcing\noperation:\n"
    {
        return Err(
            "Android stock observation requires the ready Enforcing boot with no active operation"
                .into(),
        );
    }
    Ok(BootObservation {
        id: boot.to_owned(),
        body: result.stdout,
    })
}

async fn absence<F, Fut>(
    execute: &mut F,
    operation: AdbOperation,
    before: BootObservation,
) -> Result<StockAbsence, String>
where
    F: FnMut(AdbOperation) -> Fut,
    Fut: Future<Output = Result<adb::CommandResult, String>>,
{
    let expected_witness = if matches!(
        operation,
        AdbOperation::ObserveBootPolicyUninstallAbsence(_)
    ) {
        "true"
    } else {
        "false"
    };
    let result = checked(execute, operation).await?;
    let only_policy_unproved = already_absent_only_policy_unproven(result.stdout.as_bytes())?;
    let value: Value =
        serde_json::from_str(&result.stdout).map_err(|_| "invalid Android stock absence")?;
    if value.get("bootId").and_then(Value::as_str) != Some(before.id.as_str()) {
        return Err("Android stock absence crossed the selected boot".into());
    }
    let after = ready_stock_boot(execute).await?;
    if before.id != after.id {
        return Err("Android stock absence crossed the selected boot".into());
    }
    let mut witness = result
        .stderr
        .lines()
        .filter_map(|line| line.strip_prefix(POLICY_MODE));
    if witness.next() != Some(expected_witness) || witness.next().is_some() {
        return Err("Android stock absence policy witness differs".into());
    }
    Ok(StockAbsence {
        body: result.stdout,
        before,
        after,
        only_policy_unproved,
    })
}

async fn wait_for_reboot<F, Fut>(execute: &mut F, prior: &str) -> Result<String, String>
where
    F: FnMut(AdbOperation) -> Fut,
    Fut: Future<Output = Result<adb::CommandResult, String>>,
{
    tokio::time::timeout(Duration::from_secs(240), async {
        loop {
            if let Ok(result) = checked(execute, AdbOperation::WaitBootCompleted).await {
                let boot = result
                    .stdout
                    .strip_suffix('\n')
                    .filter(|boot| canonical_boot(boot))
                    .ok_or("Android stock reboot returned an invalid ready boot")?;
                if boot != prior {
                    return Ok(boot.to_owned());
                }
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    })
    .await
    .map_err(|_| "Android stock witness timed out waiting for the independently owned reboot")?
}

async fn checked<F, Fut>(
    execute: &mut F,
    operation: AdbOperation,
) -> Result<adb::CommandResult, String>
where
    F: FnMut(AdbOperation) -> Fut,
    Fut: Future<Output = Result<adb::CommandResult, String>>,
{
    let name = operation.id();
    let result = execute(operation).await?;
    if !result.success || result.exit_code != Some(0) {
        return Err(format!("Android stock observation failed at {name}"));
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRIOR: &str = "fedcba98-7654-3210-fedc-ba9876543210";
    const CURRENT: &str = "01234567-89ab-cdef-0123-456789abcdef";
    const ABSENCE: &str = include_str!("../../tests/fixtures/wire/uninstall-absence.json");

    fn success(stdout: impl Into<String>, stderr: impl Into<String>) -> adb::CommandResult {
        adb::CommandResult {
            success: true,
            exit_code: Some(0),
            stdout: stdout.into(),
            stderr: stderr.into(),
        }
    }

    fn boot(id: &str) -> adb::CommandResult {
        success(
            format!("bootCompleted=1\nbootId={id}\nenforcing=Enforcing\noperation:\n"),
            "",
        )
    }

    fn observed(id: &str, policy: bool, witness: bool) -> adb::CommandResult {
        let body = ABSENCE.replace(PRIOR, id).replace(
            "\"name\":\"policy\",\"absent\":true",
            &format!("\"name\":\"policy\",\"absent\":{policy}"),
        );
        success(body, format!("{POLICY_MODE}{witness}\n"))
    }

    fn metadata() -> adb::CommandResult {
        let selectors: Value =
            serde_json::from_str(include_str!("../../tests/fixtures/policy-sidecars.json"))
                .unwrap();
        success(
            format!(
                "{}\n",
                json!({
                    "schemaVersion": 2,
                    "path": "/vendor/etc/selinux/precompiled_sepolicy",
                    "size": 372436,
                    "sha256": "b".repeat(64),
                    "uid": 0,
                    "gid": 0,
                    "mode": "0644",
                    "context": "u:object_r:vendor_file:s0",
                    "sidecars": selectors["sidecars"],
                })
            ),
            "",
        )
    }

    fn cil() -> adb::CommandResult {
        let mut rows = "stock-cil-v1|28|28.0|30\n".to_owned();
        for (path, metadata) in [
            ("/system/bin/secilc", "0:0:755:1"),
            ("/vendor/etc/selinux/plat_sepolicy_vers.txt", "0:0:644:1"),
            ("/system/etc/selinux/plat_sepolicy.cil", "0:0:644:1"),
            ("/system/etc/selinux/mapping/28.0.cil", "0:0:644:1"),
            ("/vendor/etc/selinux/vendor_sepolicy.cil", "0:0:644:1"),
            ("/vendor/etc/selinux/plat_pub_versioned.cil", "0:0:644:1"),
        ] {
            rows.push_str(&format!(
                "{path}|1|{}|{metadata}|u:object_r:vendor_file:s0\n",
                "c".repeat(64)
            ));
        }
        rows.push_str("/vendor/etc/selinux/nonplat_sepolicy.cil|absent\n/odm/etc/selinux/odm_sepolicy.cil|absent\n");
        rows.push_str(&format!("/system/etc/selinux/plat_and_mapping_sepolicy.cil.sha256|1|{}|0:0:644:1|u:object_r:vendor_file:s0\n", "d".repeat(64)));
        success(rows, "")
    }

    async fn predict<const N: usize>(
        expected: [(&str, adb::CommandResult); N],
        after_reboot: bool,
        expect_marker: bool,
    ) -> Result<StockAbsence, String> {
        let mut expected = expected.into_iter();
        let mut armed = false;
        let result = observe_with(
            |operation| {
                let (name, result) = expected.next().expect("unexpected Android operation");
                assert_eq!(operation.id(), name);
                if let AdbOperation::ObserveBootPolicyUninstallAbsence(proof) = operation {
                    assert!(proof.script().contains("stage=stock-cil"));
                    assert!(!proof.script().contains("setenforce"));
                }
                std::future::ready(Ok(result))
            },
            after_reboot,
            |boot| {
                assert_eq!(boot, PRIOR);
                armed = true;
                Ok(())
            },
        )
        .await;
        assert!(expected.next().is_none());
        assert_eq!(armed, expect_marker);
        result
    }

    #[tokio::test]
    async fn direct_android_stock_keeps_real_negative_policy_evidence() {
        for policy in [true, false] {
            let report = observed(PRIOR, policy, false);
            let original = report.stdout.clone();
            let result = predict(
                [
                    ("emulator-check", boot(PRIOR)),
                    ("observe-uninstall-absence", report),
                    ("emulator-check", boot(PRIOR)),
                ],
                false,
                false,
            )
            .await;
            assert_eq!(result.unwrap().body, original);
        }
    }

    #[tokio::test]
    async fn direct_android_stock_requires_ready_enforcing_operation_free_boot_and_same_after_boot()
    {
        let ready = boot(PRIOR).stdout;
        for invalid in [
            ready.replace("bootCompleted=1", "bootCompleted=0"),
            ready.replace("enforcing=Enforcing", "enforcing=Permissive"),
            format!("{ready}{{\"operation\":\"install\",\"outcome\":\"unknown\"}}\n"),
        ] {
            assert!(
                predict([("emulator-check", success(invalid, ""))], false, false)
                    .await
                    .is_err()
            );
        }
        assert!(predict(
            [
                ("emulator-check", boot(PRIOR)),
                ("observe-uninstall-absence", observed(PRIOR, true, false)),
                ("emulator-check", boot(CURRENT)),
            ],
            false,
            false
        )
        .await
        .is_err());
    }

    #[tokio::test]
    async fn android_stock_rejects_unexpected_policy_witness_and_malformed_stdout() {
        assert!(predict(
            [
                ("emulator-check", boot(PRIOR)),
                ("observe-uninstall-absence", observed(PRIOR, true, true)),
                ("emulator-check", boot(PRIOR)),
            ],
            false,
            false
        )
        .await
        .is_err());
        assert!(predict(
            [
                ("emulator-check", boot(PRIOR)),
                (
                    "observe-uninstall-absence",
                    success(format!("{ABSENCE}unexpected\n"), "")
                ),
            ],
            false,
            false
        )
        .await
        .is_err());
    }

    #[tokio::test]
    async fn android_stock_reboot_cannot_arm_on_incomplete_product_absence_or_invalid_cil() {
        let mut residual = observed(PRIOR, false, false);
        residual.stdout = residual.stdout.replace(
            "\"name\":\"root\",\"absent\":true",
            "\"name\":\"root\",\"absent\":false",
        );
        assert!(predict(
            [
                ("emulator-check", boot(PRIOR)),
                ("observe-uninstall-absence", residual),
                ("emulator-check", boot(PRIOR)),
            ],
            true,
            false
        )
        .await
        .is_err());
        assert!(predict(
            [
                ("emulator-check", boot(PRIOR)),
                ("observe-uninstall-absence", observed(PRIOR, false, false)),
                ("emulator-check", boot(PRIOR)),
                ("read-current-boot-policy-inputs", metadata()),
                (
                    "read-boot-policy-inputs",
                    success("stock-cil-v1|28|28.0|30\n", "")
                ),
            ],
            true,
            false
        )
        .await
        .is_err());
    }

    #[tokio::test]
    async fn android_stock_reboot_proves_all_checks_only_with_the_owned_witness_on_the_new_boot() {
        for (policy, witness) in [(true, true), (false, true), (true, false)] {
            let report = observed(CURRENT, policy, witness);
            let original = report.stdout.clone();
            let result = predict(
                [
                    ("emulator-check", boot(PRIOR)),
                    ("observe-uninstall-absence", observed(PRIOR, false, false)),
                    ("emulator-check", boot(PRIOR)),
                    ("read-current-boot-policy-inputs", metadata()),
                    ("read-boot-policy-inputs", cil()),
                    ("emulator-check", boot(PRIOR)),
                    ("wait-boot-completed", success(format!("{CURRENT}\n"), "")),
                    ("emulator-check", boot(CURRENT)),
                    ("observe-boot-policy-uninstall-absence", report),
                    ("emulator-check", boot(CURRENT)),
                ],
                true,
                true,
            )
            .await;
            if policy && witness {
                let evidence = result.unwrap();
                assert_eq!(evidence.body, original);
                assert_eq!(evidence.before.body, boot(CURRENT).stdout);
                assert_eq!(evidence.after.body, boot(CURRENT).stdout);
            } else {
                assert!(result.is_err());
            }
        }
    }
}
