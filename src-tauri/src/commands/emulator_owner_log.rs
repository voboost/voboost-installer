use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;
use tauri::AppHandle;

use super::{adb, checked, AdbOperation, DeviceSerial, Request};
use crate::log_core::{self, HostEnvelope};

pub(super) fn directory_name(value: &str) -> bool {
    value.strip_prefix("logs-").is_some_and(|number| {
        !number.is_empty()
            && number.len() <= 10
            && !number.starts_with('0')
            && number.bytes().all(|character| character.is_ascii_digit())
    })
}

fn destination(request: &Path, directory: &str) -> Result<PathBuf, String> {
    if !request.is_absolute() || !directory_name(directory) {
        return Err("owner log directory must be beside its absolute request".into());
    }
    let parent = request.parent().ok_or("owner log request has no parent")?;
    let directory = std::fs::canonicalize(parent)
        .map_err(|_| "owner log request directory is unavailable")?
        .join(directory);
    let metadata = std::fs::symlink_metadata(&directory)
        .map_err(|_| "owner log destination is unavailable")?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err("owner log destination must be a private existing directory".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.uid() != unsafe { libc::geteuid() } || metadata.mode() & 0o777 != 0o700 {
            return Err("owner log destination must be a private existing directory".into());
        }
    }
    Ok(directory)
}

fn require_context(context: &[u8], expected_boot: &str) -> Result<(), String> {
    let context: Value = serde_json::from_slice(context).map_err(|_| "invalid owner log context")?;
    let session = &context["currentLogSession"];
    let writer = session["writerId"].as_str().unwrap_or_default();
    if context.get("observedLogSession").is_some()
        || context["logSource"] != "root-owned-segments"
        || session["availability"] != "available"
        || session["bootId"].as_str() != Some(expected_boot)
        || writer.len() != 32
        || !writer.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        || session["sequence"].as_u64().is_none()
    {
        return Err("authenticated owner log watermark not available for the selected Android boot".into());
    }
    Ok(())
}

pub(super) async fn capture(
    app: &AppHandle,
    serial: &DeviceSerial,
    request: &Request,
    request_file: &Path,
    directory: &str,
    expected_boot: &str,
) -> Result<PathBuf, String> {
    let output = destination(request_file, directory)?;
    let before = checked(app, serial, AdbOperation::WaitBootCompleted).await?;
    if before.strip_suffix('\n') != Some(expected_boot) {
        return Err("owner log capture started on another Android boot".into());
    }
    let stream = adb::execute_binary_operation_bounded(
        app.clone(),
        AdbOperation::EmulatorCheck(request.clone()),
        serial.clone(),
        log_core::MAX_STREAM_BYTES,
        Duration::from_secs(60),
    )
    .await?;
    if !stream.success || stream.exit_code != Some(0) || !stream.stderr.is_empty() {
        return Err(format!("signed daemon log export failed (exit {:?})", stream.exit_code));
    }
    if checked(app, serial, AdbOperation::WaitBootCompleted).await? != before
        || checked(app, serial, AdbOperation::EmulatorGuard).await?
            != "voboost-emulator-enforcing-root-v1\n"
    {
        return Err("owner log capture crossed Android boot or Enforcing boundary".into());
    }
    let envelope = HostEnvelope {
        device_serial: Some(serial.as_str().into()),
        installer_version: Some(env!("VOBOOST_PRODUCT_VERSION").into()),
        observed_release: None,
        collected_at_utc: chrono::Utc::now().to_rfc3339(),
        completeness: "verified-stream".into(),
    };
    let boot = expected_boot.to_owned();
    tokio::task::spawn_blocking(move || {
        let mut export = log_core::parse_export(stream.stdout)?;
        require_context(&export.context, &boot)?;
        export.host_envelope = envelope;
        log_core::write_archive(export, &output)
    })
    .await
    .map_err(|_| "owner log archive worker failed".to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_the_current_authenticated_writer_for_this_boot_is_usable() {
        let boot = "12345678-1234-1234-1234-123456789abc";
        let context = json!({
            "logSource":"root-owned-segments",
            "currentLogSession":{"availability":"available", "bootId":boot, "writerId":"a".repeat(32), "sequence":47}
        });
        assert!(require_context(context.to_string().as_bytes(), boot).is_ok());
        assert!(require_context(context.to_string().as_bytes(), "foreign-boot").is_err());
        let mut unavailable = context.clone();
        unavailable["currentLogSession"]["availability"] = "unavailable".into();
        assert!(require_context(unavailable.to_string().as_bytes(), boot).is_err());
        let mut observed = context;
        observed["observedLogSession"] = json!({"authority":"observed-open-android-segment"});
        assert!(require_context(observed.to_string().as_bytes(), boot).is_err());
    }
}
