use serde::Serialize;
#[cfg(any(target_os = "windows", target_os = "macos"))]
use std::process::Stdio;
#[cfg(any(target_os = "windows", target_os = "macos"))]
use std::time::Duration;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum PlatformFamily {
    Windows,
    Macos,
    Linux,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum PlatformGeneration {
    Old,
    New,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PlatformOverride {
    pub(crate) family: PlatformFamily,
    pub(crate) generation: PlatformGeneration,
}

impl PlatformOverride {
    pub(crate) fn parse(value: &str) -> Result<Self, String> {
        let (family, generation) = match value {
            "win-old" => (PlatformFamily::Windows, PlatformGeneration::Old),
            "win-new" => (PlatformFamily::Windows, PlatformGeneration::New),
            "mac-old" => (PlatformFamily::Macos, PlatformGeneration::Old),
            "mac-new" => (PlatformFamily::Macos, PlatformGeneration::New),
            "linux-old" => (PlatformFamily::Linux, PlatformGeneration::Old),
            "linux-new" => (PlatformFamily::Linux, PlatformGeneration::New),
            _ => return Err(
                "--platform requires win-old, win-new, mac-old, mac-new, linux-old, or linux-new"
                    .to_string(),
            ),
        };
        Ok(Self { family, generation })
    }
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
async fn fixed_probe_contains(program: &str, args: &[&str], needles: &[&str]) -> Option<bool> {
    fixed_probe_contains_with_deadline(program, args, needles, Duration::from_secs(10)).await
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
async fn fixed_probe_contains_with_deadline(
    program: &str,
    args: &[&str],
    needles: &[&str],
    deadline: Duration,
) -> Option<bool> {
    use tokio::io::AsyncReadExt;

    const PROBE_OUTPUT_LIMIT: u64 = 64 * 1024;
    let expires_at = tokio::time::Instant::now() + deadline;
    let mut child = tokio::process::Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .ok()?;
    let stdout = child.stdout.take()?;
    let mut output_task = tokio::spawn(async move {
        let mut stdout = stdout;
        let mut bytes = Vec::with_capacity(PROBE_OUTPUT_LIMIT as usize);
        let mut buffer = [0_u8; 8192];
        loop {
            let count = stdout.read(&mut buffer).await.ok()?;
            if count == 0 {
                break;
            }
            let remaining = PROBE_OUTPUT_LIMIT as usize - bytes.len();
            bytes.extend_from_slice(&buffer[..remaining.min(count)]);
        }
        Some(String::from_utf8_lossy(&bytes).into_owned())
    });

    let status = match tokio::time::timeout_at(expires_at, child.wait()).await {
        Ok(Ok(status)) => status,
        _ => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            output_task.abort();
            return None;
        }
    };
    if !status.success() {
        output_task.abort();
        return None;
    }
    let output = match tokio::time::timeout_at(expires_at, &mut output_task).await {
        Ok(Ok(Some(output))) => output,
        _ => {
            output_task.abort();
            return None;
        }
    };
    Some(needles.iter().any(|needle| output.contains(needle)))
}

#[tauri::command]
pub async fn has_usb_type_c() -> Result<bool, String> {
    #[cfg(target_os = "windows")]
    {
        // Windows: Check UCM class (USB Connector Manager) for Type-C ports
        // UCM class GUID: {e6f1aa1c-7f3b-4473-b2e8-c97d8ac71d53}
        let detected = fixed_probe_contains(
            "pnputil",
            &[
                "/enum-devices",
                "/class",
                "{e6f1aa1c-7f3b-4473-b2e8-c97d8ac71d53}",
            ],
            &["Class GUID:", "Device Name:"],
        )
        .await;
        Ok(detected.unwrap_or(true))
    }

    #[cfg(target_os = "macos")]
    {
        // macOS: Check for Thunderbolt controllers (all USB-C Macs have Thunderbolt)
        let detected = fixed_probe_contains(
            "system_profiler",
            &["SPThunderboltDataType", "-json"],
            &["thunderbolt", "Thunderbolt"],
        )
        .await;
        Ok(detected.unwrap_or(true))
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        // Linux: default to true. A precise detection would parse `lsusb`
        // (USB Type-C class / PD controllers) or sysfs, but Type-C is the
        // dominant port on modern Linux hardware and the connection-step
        // instructions cover both USB-C and USB-A cables, so a conservative
        // `true` is acceptable until a per-port probe is needed.
        Ok(true)
    }
}

use tauri::State;

#[tauri::command]
pub async fn get_platform_override(
    launch: State<'_, crate::LaunchOptions>,
) -> Result<Option<PlatformOverride>, String> {
    Ok(launch.platform_override())
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[tokio::test]
    async fn fixed_probe_matches_bounded_output_and_times_out() {
        assert_eq!(
            fixed_probe_contains_with_deadline(
                "/bin/sh",
                &["-c", "printf Thunderbolt"],
                &["Thunderbolt"],
                Duration::from_secs(1),
            )
            .await,
            Some(true)
        );
        assert_eq!(
            fixed_probe_contains_with_deadline(
                "/bin/sh",
                &["-c", "sleep 1"],
                &["Thunderbolt"],
                Duration::from_millis(10),
            )
            .await,
            None
        );
        assert_eq!(
            fixed_probe_contains_with_deadline(
                "/bin/sh",
                &["-c", "(sleep 1) & printf Thunderbolt"],
                &["Thunderbolt"],
                Duration::from_millis(10),
            )
            .await,
            None
        );
    }
}
