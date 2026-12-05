//! Bounded readonly observations; native CAN uses the closed diagnostic daemon command, never guest preparation.
use super::{
    adb,
    operations::{AdbOperation, DeviceSerial},
};
use crate::observe_core::parse;

pub(crate) async fn run(app: tauri::AppHandle, requested: Option<String>) -> ! {
    let result = async {
        let serial = DeviceSerial::parse(requested.ok_or("explicit device serial required")?)?;
        read_selected(
            &serial,
            AdbOperation::Observe.deadline(),
            |operation, serial, remaining| {
                adb::execute_operation_bounded(app.clone(), operation, Some(serial), remaining)
            },
        )
        .await
    }
    .await;
    match result {
        Ok(value) => println!("{value}"),
        Err(error) => println!("{}", crate::observe_core::unavailable(&error)),
    }
    std::process::exit(0);
}

async fn read_selected<Run, RunFuture>(
    serial: &DeviceSerial,
    budget: std::time::Duration,
    mut run: Run,
) -> Result<serde_json::Value, String>
where
    Run: FnMut(AdbOperation, DeviceSerial, std::time::Duration) -> RunFuture,
    RunFuture: std::future::Future<Output = Result<adb::CommandResult, String>>,
{
    let deadline = std::time::Instant::now() + budget;
    let mut observation = None;
    for operation in [AdbOperation::WaitForDevice, AdbOperation::Observe] {
        let stage = operation.id();
        let reading = operation == AdbOperation::Observe;
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            debug_transport_failure(stage, "timeout");
            return Err("passive observation timed out".into());
        }
        let result = match tokio::time::timeout(
            remaining,
            run(operation, serial.clone(), remaining),
        )
        .await
        {
            Ok(Ok(result)) => result,
            Ok(Err(error)) => {
                debug_transport_failure(stage, &error);
                return Err(error);
            }
            Err(_) => {
                debug_transport_failure(stage, "timeout");
                return Err("passive observation timed out".into());
            }
        };
        if !result.success || result.exit_code != Some(0) || (reading && !result.stderr.is_empty())
        {
            crate::utils::logger::log("DEBUG", &format!(
                "Passive observation failed: stage={stage} success={} exit={:?} stdoutBytes={} stderrBytes={}",
                result.success, result.exit_code, result.stdout.len(), result.stderr.len()));
            return Err("passive read unavailable".into());
        }
        observation = Some(result);
    }
    let result = observation.ok_or("passive observation missing")?;
    parse(&result.stdout)
}

fn debug_transport_failure(stage: &str, error: &str) {
    let cause = if error == "Selected device is not connected and authorized." {
        "device-not-connected-or-authorized"
    } else if error.contains("timed out") || error == "timeout" {
        "timeout"
    } else if error.contains("cancelled") {
        "cancelled"
    } else {
        "transport-error"
    };
    crate::utils::logger::log(
        "DEBUG",
        &format!("Passive observation failed: stage={stage} cause={cause}"),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    fn success(stdout: &str) -> adb::CommandResult {
        adb::CommandResult {
            success: true,
            exit_code: Some(0),
            stdout: stdout.into(),
            stderr: String::new(),
        }
    }

    #[tokio::test]
    async fn passive_read_waits_for_the_exact_delayed_device() {
        let serial = DeviceSerial::parse("emulator-5588".into()).unwrap();
        let connected = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let calls = Arc::new(Mutex::new(Vec::new()));
        let (arrival, arrived) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            tokio::task::yield_now().await;
            arrival.send("emulator-5588").unwrap();
        });
        let mut arrived = Some(arrived);
        let result = read_selected(&serial, Duration::from_secs(1), |operation, selected, remaining| {
            assert_eq!(selected.as_str(), "emulator-5588");
            assert!(remaining <= Duration::from_secs(1));
            calls.lock().unwrap().push(operation.clone());
            let arrival = if operation == AdbOperation::WaitForDevice { arrived.take() } else { None };
            let connected = Arc::clone(&connected);
            async move {
                if operation == AdbOperation::WaitForDevice {
                    assert_eq!(arrival.unwrap().await.unwrap(), selected.as_str());
                    connected.store(true, std::sync::atomic::Ordering::Release);
                    return Ok(success(""));
                }
                if !connected.load(std::sync::atomic::Ordering::Acquire) {
                    return Err("Selected device is not connected and authorized.".into());
                }
                Ok(success("boot\t11111111-1111-1111-1111-111111111111\nroot\tabsent\nafter\t11111111-1111-1111-1111-111111111111\n"))
            }
        }).await.unwrap();
        assert_eq!(result["status"], "ready");
        assert_eq!(result["data"]["root"], "absent");
        assert_eq!(
            *calls.lock().unwrap(),
            vec![AdbOperation::WaitForDevice, AdbOperation::Observe]
        );
    }

    #[tokio::test]
    async fn failed_wait_never_reads_or_prepares_the_guest() {
        let serial = DeviceSerial::parse("emulator-5588".into()).unwrap();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let result = read_selected(&serial, Duration::from_secs(1), |operation, selected, _| {
            assert_eq!(selected, serial);
            calls.lock().unwrap().push(operation);
            std::future::ready(Err("authorization is unavailable".into()))
        })
        .await;
        assert!(result.is_err());
        assert_eq!(*calls.lock().unwrap(), vec![AdbOperation::WaitForDevice]);
    }

    #[tokio::test]
    async fn nonzero_or_stderr_observations_never_become_absence() {
        let serial = DeviceSerial::parse("emulator-5588".into()).unwrap();
        for failed in [
            adb::CommandResult {
                success: false,
                exit_code: Some(1),
                stdout: String::new(),
                stderr: String::new(),
            },
            adb::CommandResult {
                success: true,
                exit_code: Some(0),
                stdout: String::new(),
                stderr: "unexpected".into(),
            },
        ] {
            let mut failed = Some(failed);
            let result = read_selected(&serial, Duration::from_secs(1), |operation, _, _| {
                std::future::ready(Ok(if operation == AdbOperation::WaitForDevice {
                    success("")
                } else {
                    failed.take().unwrap()
                }))
            })
            .await;
            assert_eq!(result.unwrap_err(), "passive read unavailable");
        }
    }

    #[tokio::test]
    async fn readiness_and_read_share_one_bounded_budget() {
        let serial = DeviceSerial::parse("emulator-5588".into()).unwrap();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let result = read_selected(
            &serial,
            Duration::from_millis(30),
            |operation, _, remaining| {
                assert!(remaining <= Duration::from_millis(30));
                calls.lock().unwrap().push(operation);
                std::future::pending::<Result<adb::CommandResult, String>>()
            },
        )
        .await;
        assert_eq!(result.unwrap_err(), "passive observation timed out");
        assert_eq!(*calls.lock().unwrap(), vec![AdbOperation::WaitForDevice]);
    }

    #[tokio::test]
    async fn readiness_diagnostics_do_not_replace_the_passive_read() {
        let serial = DeviceSerial::parse("emulator-5588".into()).unwrap();
        let result = read_selected(&serial, Duration::from_secs(1), |operation, _, _| {
            std::future::ready(Ok(if operation == AdbOperation::WaitForDevice {
                adb::CommandResult { success: true, exit_code: Some(0), stdout: String::new(), stderr: "daemon started".into() }
            } else {
                success("boot\t11111111-1111-1111-1111-111111111111\nroot\tabsent\nafter\t11111111-1111-1111-1111-111111111111\n")
            }))
        }).await.unwrap();
        assert_eq!(result["status"], "ready");
        assert_eq!(result["data"]["root"], "absent");
    }
}

pub(crate) async fn run_native_can(app: tauri::AppHandle, requested: Option<String>, cursor: u64) -> ! {
    let result = async {
        let serial = DeviceSerial::parse(requested.ok_or("explicit device serial required")?)?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        for operation in [
            AdbOperation::WaitForDevice,
            AdbOperation::ObserveNativeCan(cursor),
        ] {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                return Err("native CAN observation timed out".to_string());
            }
            let reading = matches!(operation, AdbOperation::ObserveNativeCan(_));
            let reply = tokio::time::timeout(
                remaining,
                adb::execute_operation_bounded(
                    app.clone(),
                    operation,
                    Some(serial.clone()),
                    remaining,
                ),
            )
            .await
            .map_err(|_| "native CAN observation timed out".to_string())??;
            if !reply.success || reply.exit_code != Some(0) || !reply.stderr.is_empty() {
                return Err("native CAN read unavailable".into());
            }
            if reading {
                return crate::native_can_observation::parse(&reply.stdout, cursor);
            }
        }
        Err("native CAN observation missing".into())
    }
    .await;
    match result {
        Ok(value) => {
            println!("{value}");
            std::process::exit(0);
        }
        Err(error) => {
            crate::utils::logger::error(&error);
            std::process::exit(1);
        }
    }
}
