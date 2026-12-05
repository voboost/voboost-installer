//! Closed, emulator-only acceptance operations. No caller-provided shell or ADB argv.

#[path = "launcher_page.rs"]
mod launcher_page;
#[cfg(feature = "emulator-driver")]
#[path = "emulator_android_stock.rs"]
mod android_stock;
#[cfg(feature = "emulator-driver")]
#[path = "emulator_owner_log.rs"]
mod owner_log;
#[cfg(all(feature = "emulator-driver", target_os = "macos", voboost_native_adb))]
#[path = "emulator_qnx_stock.rs"]
mod qnx_stock;

use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::path::Path;

use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use tauri::AppHandle;

use super::operations::{AdbOperation, DeviceSerial};
use super::{adb, cli_runner};

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Display {
    #[default]
    Primary,
    Secondary,
}

#[derive(Clone, Copy, Debug, Deserialize, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum FaultKind {
    StartupMutationLock,
    VehicleStateReplyLoss,
    NativeStateReadUnavailable,
    NativeStateWriteUnavailable,
    UninstallTransportLoss,
}

impl FaultKind {
    fn name(self) -> &'static str {
        match self {
            Self::StartupMutationLock => "startup-mutation-lock",
            Self::VehicleStateReplyLoss => "vehicle-state-reply-loss",
            Self::NativeStateReadUnavailable => "native-state-read-unavailable",
            Self::NativeStateWriteUnavailable => "native-state-write-unavailable",
            Self::UninstallTransportLoss => "uninstall-transport-loss",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum InstallDecision {
    Status,
    Accept,
    Reject,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ExpectedWindow {
    id: i32,
    package_name: String,
    window_type: i32,
    bounds: String,
    title: String,
    capture_end_uptime_ms: String,
    display_id: u8,
}
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct ExpectedTarget {
    #[serde(rename = "windowId")]
    window_id: i32,
    #[serde(rename = "windowType")]
    window_type: i32,
    #[serde(rename = "packageName")]
    package_name: String,
    bounds: String,
    resource: String,
    text: String,
    #[serde(rename = "windowBounds")]
    window_bounds: String,
    #[serde(rename = "windowTitle")]
    window_title: String,
    #[serde(rename = "rootPackage")]
    root_package: String,
    #[serde(rename = "className")]
    class_name: String,
}

fn screenshot_failure(display: Display, result: &adb::BinaryCommandResult) -> String {
    use sha2::{Digest, Sha256};
    let stderr_preview: String = result.stderr.chars().take(512).collect();
    format!(
        "emulator screenshot failed: {}",
        json!({
            "display": if display == Display::Secondary { "secondary" } else { "primary" },
            "exitCode": result.exit_code,
            "success": result.success,
            "stdoutBytes": result.stdout.len(),
            "stdoutSha256": hex::encode(Sha256::digest(&result.stdout)),
            "stderrBytes": result.stderr.len(),
            "stderrSha256": hex::encode(Sha256::digest(result.stderr.as_bytes())),
            "stderrPreview": stderr_preview,
            "stderrPreviewTruncated": result.stderr.chars().count() > 512
        })
    )
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct VoyemuCapture {
    root: String,
    node: String,
    profile: String,
    runtime_pid: u32,
    runtime_port: u16,
    node_sha256: String,
    cli_sha256: String,
}
impl VoyemuCapture {
    fn valid(&self) -> bool {
        let path =
            |value: &str| Path::new(value).is_absolute() && !value.chars().any(char::is_control);
        let hash = |value: &str| {
            value.len() == 64
                && value
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        };
        path(&self.root)
            && path(&self.node)
            && self.runtime_pid > 0
            && (1024..=65534).contains(&self.runtime_port)
            && self.runtime_port.is_multiple_of(2)
            && !self.profile.is_empty()
            && self.profile.len() <= 64
            && self
                .profile
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b))
            && self.profile.as_bytes()[0].is_ascii_alphanumeric()
            && hash(&self.node_sha256)
            && hash(&self.cli_sha256)
    }
    fn arguments(&self, output: &Path) -> Vec<String> {
        vec![
            Path::new(&self.root)
                .join("src/cli.ts")
                .to_string_lossy()
                .into_owned(),
            "--root".into(),
            self.root.clone(),
            "--json".into(),
            "screenshot".into(),
            self.profile.clone(),
            "--display".into(),
            "secondary".into(),
            "--output".into(),
            output.to_string_lossy().into_owned(),
        ]
    }
    fn verify_inputs(&self) -> Result<(), String> {
        use sha2::{Digest, Sha256};
        if !self.valid() {
            return Err("invalid typed Voyemu screenshot context".into());
        }
        let root = Path::new(&self.root);
        if std::fs::canonicalize(root).map_err(|_| "Voyemu root unavailable")? != root {
            return Err("Voyemu root is not canonical".into());
        }
        for (path, hash, limit) in [
            (
                std::path::PathBuf::from(&self.node),
                &self.node_sha256,
                256 * 1024 * 1024,
            ),
            (root.join("src/cli.ts"), &self.cli_sha256, 1024 * 1024),
        ] {
            if std::fs::canonicalize(&path).map_err(|_| "Voyemu input unavailable")? != path
                || hex::encode(Sha256::digest(read_input(&path, limit)?)) != *hash
            {
                return Err("Voyemu screenshot input identity differs".into());
            }
        }
        let package: serde_json::Value =
            serde_json::from_slice(&read_input(&root.join("package.json"), 65536)?)
                .map_err(|_| "Voyemu package identity unavailable")?;
        if package["name"] != "voyemu" || package["bin"]["voyemu"] != "src/cli.ts" {
            return Err("Voyemu screenshot package identity differs".into());
        }
        Ok(())
    }
}

fn secondary_capture_proof_script() -> String {
    OPEN_SECONDARY_LAUNCHER.replace(
        "am start -W --display 1 -n com.qinggan.app.launcher/com.qinggan.secondlauncher.activity.AllAppActivity >/dev/null || exit 73\n",
        "",
    )
}

fn png_dimensions(bytes: &[u8]) -> Result<(u32, u32), String> {
    if bytes.len() > 8 * 1024 * 1024 || !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err("invalid bounded PNG signature".into());
    }
    let mut offset = 8usize;
    let mut dimensions = None;
    let mut data = false;
    while offset < bytes.len() {
        let head = bytes.get(offset..offset + 8).ok_or("truncated PNG chunk")?;
        let size = u32::from_be_bytes(head[..4].try_into().unwrap()) as usize;
        let end = offset
            .checked_add(size)
            .and_then(|n| n.checked_add(12))
            .ok_or("PNG chunk overflow")?;
        let chunk = bytes
            .get(offset + 4..end - 4)
            .ok_or("truncated PNG payload")?;
        let checksum = bytes.get(end - 4..end).ok_or("truncated PNG checksum")?;
        let mut crc = 0xffffffffu32;
        for byte in chunk {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = (crc >> 1) ^ if crc & 1 == 1 { 0xedb88320 } else { 0 };
            }
        }
        if (crc ^ 0xffffffff).to_be_bytes() != checksum {
            return Err("PNG checksum differs".into());
        }
        match &head[4..8] {
            b"IHDR" if offset == 8 && size == 13 && dimensions.is_none() => {
                let width = u32::from_be_bytes(chunk[4..8].try_into().unwrap());
                let height = u32::from_be_bytes(chunk[8..12].try_into().unwrap());
                if width == 0 || height == 0 || width > 8192 || height > 8192 {
                    return Err("PNG dimensions differ".into());
                }
                dimensions = Some((width, height));
            }
            b"IHDR" => return Err("PNG header repeated or misplaced".into()),
            b"IDAT" if dimensions.is_some() && size > 0 => data = true,
            b"IEND" => {
                if size == 0 && end == bytes.len() && data {
                    return dimensions.ok_or_else(|| "PNG header missing".into());
                }
                return Err("PNG end differs".into());
            }
            _ if dimensions.is_none() => return Err("PNG header missing".into()),
            _ => {}
        }
        offset = end;
    }
    Err("PNG end missing".into())
}

fn verify_voyemu_receipt(
    body: &[u8],
    context: &VoyemuCapture,
    output: &Path,
    png: &[u8],
) -> Result<(), String> {
    use sha2::{Digest, Sha256};
    let value: serde_json::Value =
        serde_json::from_slice(body).map_err(|_| "Voyemu screenshot receipt is invalid")?;
    let report = &value["report"];
    let (width, height) = png_dimensions(png)?;
    if value["schema"] != 1
        || value["command"] != "screenshot"
        || value["profile"] != context.profile
        || value["ok"] != true
        || value["changed"] != false
        || value["stage"] != "screenshot"
        || value["code"] != "OK"
        || report["profile"] != context.profile
        || report["displayId"] != 1
        || report["runtime"]["pid"] != context.runtime_pid
        || report["runtime"]["port"] != context.runtime_port
        || report["pngPath"].as_str() != output.to_str()
        || report["pngSha256"] != hex::encode(Sha256::digest(png))
        || report["width"].as_u64() != Some(u64::from(width))
        || report["height"].as_u64() != Some(u64::from(height))
        || report["timestampUs"]
            .as_str()
            .is_none_or(|s| s.is_empty() || s.len() > 20 || !s.bytes().all(|b| b.is_ascii_digit()))
        || report["capturedAt"]
            .as_str()
            .is_none_or(|s| chrono::DateTime::parse_from_rfc3339(s).is_err())
    {
        return Err("Voyemu screenshot identity or PNG differs".into());
    }
    Ok(())
}

async fn capture_voyemu(context: &VoyemuCapture, output: &Path) -> Result<Vec<u8>, String> {
    use std::process::Stdio;
    use tokio::io::AsyncReadExt;
    context.verify_inputs()?;
    let started = chrono::Utc::now();
    let mut child = tokio::process::Command::new(&context.node)
        .args(context.arguments(output))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| "cannot start official Voyemu screenshot CLI")?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or("Voyemu screenshot stdout missing")?
        .take(65537);
    let mut stderr = child
        .stderr
        .take()
        .ok_or("Voyemu screenshot stderr missing")?
        .take(4097);
    let operation = async {
        let mut out = Vec::new();
        let mut err = Vec::new();
        let (status, a, b) = tokio::join!(
            child.wait(),
            stdout.read_to_end(&mut out),
            stderr.read_to_end(&mut err)
        );
        let status = status.map_err(|_| "Voyemu screenshot process wait failed")?;
        a.map_err(|_| "Voyemu screenshot stdout read failed")?;
        b.map_err(|_| "Voyemu screenshot stderr read failed")?;
        if !status.success() || out.len() > 65536 || err.len() > 4096 {
            use sha2::{Digest, Sha256};
            return Err(format!("Voyemu screenshot failed: exit={:?} stdoutBytes={} stdoutSha256={} stderrBytes={} stderrSha256={}",
                status.code(), out.len(), hex::encode(Sha256::digest(&out)), err.len(), hex::encode(Sha256::digest(&err))));
        }
        Ok(out)
    };
    let receipt = tokio::time::timeout(std::time::Duration::from_secs(20), operation)
        .await
        .map_err(|_| "Voyemu screenshot deadline expired")??;
    context.verify_inputs()?;
    let png = read_input(output, 8 * 1024 * 1024)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let metadata = std::fs::symlink_metadata(output).map_err(|_| "Voyemu PNG missing")?;
        if metadata.uid() != unsafe { libc::geteuid() }
            || metadata.permissions().mode() & 0o777 != 0o600
        {
            return Err("Voyemu PNG owner or mode differs".into());
        }
    }
    verify_voyemu_receipt(&receipt, context, output, &png)?;
    let receipt: serde_json::Value =
        serde_json::from_slice(&receipt).map_err(|_| "Voyemu receipt changed")?;
    let captured = chrono::DateTime::parse_from_rfc3339(
        receipt["report"]["capturedAt"]
            .as_str()
            .ok_or("Voyemu capture time missing")?,
    )
    .map_err(|_| "Voyemu capture time invalid")?;
    let now = chrono::Utc::now().timestamp_millis();
    if captured.timestamp_millis() < started.timestamp_millis() - 1000
        || captured.timestamp_millis() > now + 1000
        || now - captured.timestamp_millis() > 5000
    {
        return Err("Voyemu screenshot receipt is stale".into());
    }
    Ok(png)
}

async fn screenshot_voyemu(
    app: &AppHandle,
    serial: &DeviceSerial,
    context: &VoyemuCapture,
    output: &str,
) -> Result<serde_json::Value, String> {
    if serial.as_str() != format!("emulator-{}", context.runtime_port) {
        return Err("Voyemu screenshot serial differs".into());
    }
    let proof_request = Request::SecondaryCaptureProof {};
    let before = checked(
        app,
        serial,
        AdbOperation::EmulatorCheck(proof_request.clone()),
    )
    .await?;
    let snapshot = freeze_fixture(b"reserved-host-screenshot")?;
    std::fs::remove_file(&snapshot.apk)
        .map_err(|_| "cannot prepare private screenshot directory")?;
    let temporary = snapshot.directory.join("screen.png");
    let capture = capture_voyemu(context, &temporary).await;
    let after = checked(app, serial, AdbOperation::EmulatorCheck(proof_request)).await;
    let _ = std::fs::remove_file(&temporary);
    let after = after?;
    if before != after {
        return Err("secondary screenshot guest identity changed".into());
    }
    let png = capture?;
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
        .open(output)
        .map_err(|_| "screenshot output already exists or is unavailable")?
        .write_all(&png)
        .map_err(|_| "cannot save screenshot")?;
    Ok(json!({"schemaVersion":1,"serial":serial.as_str(),"png":output}))
}

struct FixtureSnapshot {
    directory: std::path::PathBuf,
    apk: std::path::PathBuf,
}
impl Drop for FixtureSnapshot {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.apk);
        let _ = std::fs::remove_dir(&self.directory);
    }
}
// The test fixture has an uncompressed binary manifest. Inspect its real XML nodes,
// not a filename, digest, or a package-like string elsewhere in the APK.
struct FixtureApk {
    package: &'static str,
    basename: &'static str,
    label: &'static str,
    activity: &'static str,
    media: bool,
}

fn fixture_identity(package: &str) -> Option<FixtureApk> {
    let (package, basename, label, activity, media) = match package {
        "ru.voboost.tests.launcherfixture" => (
            "ru.voboost.tests.launcherfixture",
            "voboost-launcher-fixture.apk",
            "Voboost Fixture",
            ".MainActivity",
            false,
        ),
        #[cfg(feature = "emulator-driver")]
        "ru.voboost.tests.mediafixture.alpha" => (
            "ru.voboost.tests.mediafixture.alpha",
            "voboost-media-alpha.apk",
            "Voboost Media Alpha",
            "ru.voboost.tests.mediafixture.MediaActivity",
            true,
        ),
        #[cfg(feature = "emulator-driver")]
        "ru.voboost.tests.mediafixture.bravo" => (
            "ru.voboost.tests.mediafixture.bravo",
            "voboost-media-bravo.apk",
            "Voboost Media Bravo",
            "ru.voboost.tests.mediafixture.MediaActivity",
            true,
        ),
        _ => return None,
    };
    Some(FixtureApk {
        package,
        basename,
        label,
        activity,
        media,
    })
}

pub(crate) struct FixtureInstall {
    package: &'static str,
    bytes: Vec<u8>,
}

impl FixtureInstall {
    fn validate(bytes: Vec<u8>, package: &str) -> Result<Self, String> {
        let fixture = fixture_identity(package).ok_or("unknown fixture package")?;
        fixture_apk(&bytes, &fixture)?;
        Ok(Self {
            package: fixture.package,
            bytes,
        })
    }

    pub(crate) fn into_command(self, serial: &DeviceSerial) -> (Vec<String>, Vec<u8>) {
        let size = self.bytes.len().to_string();
        let args = [
            "-s",
            serial.as_str(),
            "shell",
            "-T",
            "pm",
            "install",
            "-R",
            "--pkg",
            self.package,
            "-S",
            &size,
            // Android 9 otherwise parses the stdin operand as an option.
            "--",
            "-",
        ];
        (args.into_iter().map(str::to_owned).collect(), self.bytes)
    }
}

fn fixture_apk(bytes: &[u8], fixture: &FixtureApk) -> Result<(), String> {
    fn u16_at(b: &[u8], p: usize) -> Result<usize, String> {
        Ok(u16::from_le_bytes(
            b.get(p..p + 2)
                .ok_or("truncated fixture")?
                .try_into()
                .unwrap(),
        ) as usize)
    }
    fn u32_at(b: &[u8], p: usize) -> Result<usize, String> {
        Ok(u32::from_le_bytes(
            b.get(p..p + 4)
                .ok_or("truncated fixture")?
                .try_into()
                .unwrap(),
        ) as usize)
    }
    if bytes.len() < 100 || bytes.len() > 1024 * 1024 {
        return Err("fixture APK bounds".into());
    }
    let mut offset = 0;
    let mut manifest = None;
    let mut entries = std::collections::BTreeMap::new();
    while bytes.get(offset..offset + 4) == Some(b"PK\x03\x04") {
        let flags = u16_at(bytes, offset + 6)?;
        let method = u16_at(bytes, offset + 8)?;
        let compressed = u32_at(bytes, offset + 18)?;
        let size = u32_at(bytes, offset + 22)?;
        let name_len = u16_at(bytes, offset + 26)?;
        let extra = u16_at(bytes, offset + 28)?;
        let name = bytes
            .get(offset + 30..offset + 30 + name_len)
            .ok_or("fixture ZIP name")?;
        if entries
            .insert(name.to_vec(), (offset, flags, method, compressed, size))
            .is_some()
        {
            return Err("duplicate fixture ZIP entry".into());
        }
        let start = offset + 30 + name_len + extra;
        let data = bytes
            .get(start..start + compressed)
            .ok_or("fixture ZIP entry")?;
        if flags & 9 != 0 {
            return Err("fixture ZIP encryption/streaming forbidden".into());
        }
        if name == b"AndroidManifest.xml" {
            if manifest.is_some() || method != 0 || size != compressed || size > 16384 {
                return Err("fixture manifest must be unique, stored and bounded".into());
            }
            manifest = Some(data);
        }
        offset = start + compressed;
    }
    let end = bytes.len() - 22;
    if bytes.get(end..end + 4) != Some(b"PK\x05\x06")
        || u16_at(bytes, end + 20)? != 0
        || u16_at(bytes, end + 4)? != 0
        || u16_at(bytes, end + 6)? != 0
    {
        return Err("fixture ZIP directory footer".into());
    }
    let count = u16_at(bytes, end + 10)?;
    let mut central = u32_at(bytes, end + 16)?;
    if count != entries.len()
        || u16_at(bytes, end + 8)? != count
        || central + u32_at(bytes, end + 12)? != end
        || central < offset
    {
        return Err("fixture ZIP directory bounds".into());
    }
    for _ in 0..count {
        if bytes.get(central..central + 4) != Some(b"PK\x01\x02") {
            return Err("fixture ZIP directory entry".into());
        }
        let n = u16_at(bytes, central + 28)?;
        let extra = u16_at(bytes, central + 30)?;
        let comment = u16_at(bytes, central + 32)?;
        let name = bytes
            .get(central + 46..central + 46 + n)
            .ok_or("fixture directory name")?;
        let identity = (
            u32_at(bytes, central + 42)?,
            u16_at(bytes, central + 8)?,
            u16_at(bytes, central + 10)?,
            u32_at(bytes, central + 20)?,
            u32_at(bytes, central + 24)?,
        );
        if entries.remove(name) != Some(identity) {
            return Err("fixture ZIP directory/local mismatch".into());
        }
        central += 46 + n + extra + comment;
    }
    if central != end || !entries.is_empty() {
        return Err("fixture ZIP directory extent".into());
    }
    let xml = manifest.ok_or("fixture manifest missing")?;
    if u16_at(xml, 0)? != 3 || u16_at(xml, 2)? != 8 || u32_at(xml, 4)? != xml.len() {
        return Err("fixture binary XML frame".into());
    }
    let mut strings: Vec<String> = Vec::new();
    let mut tags = Vec::new();
    let mut at = 8;
    let mut package = false;
    let mut label = false;
    let mut activity = false;
    let mut main = false;
    let mut launcher = false;
    let mut service = false;
    let mut media_action = false;
    let mut exported = [false; 2];
    let mut sdk = [false; 2];
    let mut backup_disabled = false;
    let mut tree = Vec::new();
    let mut resource_ids = Vec::new();
    while at < xml.len() {
        let kind = u16_at(xml, at)?;
        let header = u16_at(xml, at + 2)?;
        let size = u32_at(xml, at + 4)?;
        if size < header || header < 8 || at + size > xml.len() {
            return Err("fixture XML chunk bounds".into());
        }
        if kind == 1 {
            if !strings.is_empty() || header != 28 || u32_at(xml, at + 16)? & 0x100 != 0 {
                return Err("fixture string pool encoding".into());
            }
            let count = u32_at(xml, at + 8)?;
            let start = u32_at(xml, at + 20)?;
            if count > 128 || fixture.media && (start < 28 + count * 4 || start >= size) {
                return Err("fixture string pool bounds".into());
            }
            for i in 0..count {
                let p = at + start + u32_at(xml, at + 28 + i * 4)?;
                let n = u16_at(xml, p)?;
                if n > 512 || fixture.media && p + 4 + n * 2 > at + size {
                    return Err("fixture string bounds".into());
                }
                let raw = xml
                    .get(p + 2..p + 2 + n * 2)
                    .ok_or("fixture string range")?;
                if u16_at(xml, p + 2 + n * 2)? != 0 {
                    return Err("fixture string terminator".into());
                }
                strings.push(
                    String::from_utf16(
                        &raw.chunks_exact(2)
                            .map(|v| u16::from_le_bytes([v[0], v[1]]))
                            .collect::<Vec<_>>(),
                    )
                    .map_err(|_| "fixture UTF16")?,
                );
            }
        } else if fixture.media && kind == 0x180 {
            if header != 8 || (size - header) % 4 != 0 || !resource_ids.is_empty() {
                return Err("media fixture resource map differs".into());
            }
            for offset in (at + header..at + size).step_by(4) {
                resource_ids.push(u32_at(xml, offset)?);
            }
        } else if kind == 0x102 || fixture.media && kind == 0x103 {
            let text = |index: usize| {
                strings
                    .get(index)
                    .map(String::as_str)
                    .ok_or_else(|| "fixture string index".to_string())
            };
            let tag = text(u32_at(xml, at + 20)?)?;
            if fixture.media {
                if header != 16 || size < 24 || u32_at(xml, at + 16)? != 0xffffffff {
                    return Err("media fixture element frame differs".into());
                }
                tree.push((kind == 0x102, tag.to_owned()));
                if kind == 0x103 {
                    if size != 24 {
                        return Err("media fixture closing element frame differs".into());
                    }
                    at += size;
                    continue;
                }
            }
            if ![
                "manifest",
                "uses-sdk",
                "application",
                "activity",
                "intent-filter",
                "action",
                "category",
            ]
            .contains(&tag)
                && !(fixture.media && tag == "service")
            {
                return Err("fixture contains an undeclared component or permission".into());
            }
            let media_filter = fixture.media && tags.iter().any(|parent| parent == "service");
            tags.push(tag.to_owned());
            let attr_start = u16_at(xml, at + 24)?;
            let attr_size = u16_at(xml, at + 26)?;
            let count = u16_at(xml, at + 28)?;
            if attr_size != 20
                || count > 16
                || fixture.media && (attr_start != 20 || size != 36 + count * 20)
            {
                return Err("fixture attributes bounds".into());
            }
            let mut seen = std::collections::BTreeSet::new();
            for i in 0..count {
                let p = at + 16 + attr_start + i * attr_size;
                if p + 20 > at + size {
                    return Err("fixture attribute range".into());
                }
                let index = u32_at(xml, p + 4)?;
                let key = text(index)?;
                let raw = u32_at(xml, p + 8)?;
                let value = if raw == 0xffffffff { "" } else { text(raw)? };
                if fixture.media {
                    let namespace = u32_at(xml, p)?;
                    let resource = resource_ids.get(index).copied().unwrap_or(0);
                    let expected = match key {
                        "versionCode" => 0x0101021b,
                        "versionName" => 0x0101021c,
                        "compileSdkVersion" => 0x01010572,
                        "compileSdkVersionCodename" => 0x01010573,
                        "minSdkVersion" => 0x0101020c,
                        "targetSdkVersion" => 0x01010270,
                        "theme" => 0x01010000,
                        "label" => 0x01010001,
                        "icon" => 0x01010002,
                        "allowBackup" => 0x01010280,
                        "name" => 0x01010003,
                        "exported" => 0x01010010,
                        _ => 0,
                    };
                    if resource != expected
                        || !seen.insert(key)
                        || (if expected == 0 {
                            namespace != 0xffffffff
                        } else {
                            text(namespace)? != "http://schemas.android.com/apk/res/android"
                        })
                        || u16_at(xml, p + 12)? != 8
                        || xml.get(p + 14) != Some(&0)
                    {
                        return Err("media fixture attribute identity differs".into());
                    }
                    if matches!(key, "package" | "label" | "name")
                        && (xml.get(p + 15) != Some(&3) || u32_at(xml, p + 16)? != raw)
                    {
                        return Err("media fixture typed string differs".into());
                    }
                }
                match (tag, key) {
                    ("manifest", "package") => package = value == fixture.package,
                    ("application", "label") => label = value == fixture.label,
                    ("activity", "name") => activity = value == fixture.activity,
                    ("service", "name") if fixture.media => {
                        service = value == "ru.voboost.tests.mediafixture.MediaBrowser";
                    }
                    ("action", "name") if media_filter => {
                        media_action = value == "android.media.browse.MediaBrowserService";
                    }
                    ("action", "name") => main = value == "android.intent.action.MAIN",
                    ("category", "name") => launcher = value == "android.intent.category.LAUNCHER",
                    ("activity" | "service", "exported") if fixture.media => {
                        exported[usize::from(tag == "service")] =
                            xml.get(p + 15) == Some(&0x12) && u32_at(xml, p + 16)? == 0xffffffff;
                    }
                    ("application", "allowBackup") if fixture.media => {
                        backup_disabled =
                            xml.get(p + 15) == Some(&0x12) && u32_at(xml, p + 16)? == 0;
                    }
                    ("uses-sdk", "minSdkVersion" | "targetSdkVersion") if fixture.media => {
                        sdk[usize::from(key == "targetSdkVersion")] =
                            xml.get(p + 15) == Some(&0x10) && u32_at(xml, p + 16)? == 28;
                    }
                    (
                        "manifest",
                        "versionCode"
                        | "versionName"
                        | "compileSdkVersion"
                        | "compileSdkVersionCodename"
                        | "platformBuildVersionCode"
                        | "platformBuildVersionName",
                    )
                    | ("uses-sdk", "minSdkVersion" | "targetSdkVersion")
                    | ("application", "icon" | "theme" | "allowBackup")
                    | ("activity", "exported") => {}
                    _ => return Err("fixture contains an undeclared manifest attribute".into()),
                }
            }
        } else if ![0x180, 0x100, 0x101, 0x103].contains(&kind) {
            return Err("fixture XML chunk unsupported".into());
        }
        at += size;
    }
    if fixture.media {
        let expected = [
            (true, "manifest"),
            (true, "uses-sdk"),
            (false, "uses-sdk"),
            (true, "application"),
            (true, "activity"),
            (true, "intent-filter"),
            (true, "action"),
            (false, "action"),
            (true, "category"),
            (false, "category"),
            (false, "intent-filter"),
            (false, "activity"),
            (true, "service"),
            (true, "intent-filter"),
            (true, "action"),
            (false, "action"),
            (false, "intent-filter"),
            (false, "service"),
            (false, "application"),
            (false, "manifest"),
        ];
        if !tree
            .iter()
            .map(|(open, tag)| (*open, tag.as_str()))
            .eq(expected)
            || !(package
                && label
                && activity
                && main
                && launcher
                && service
                && media_action
                && exported == [true, true]
                && sdk == [true, true]
                && backup_disabled)
        {
            return Err("media fixture manifest identity differs".into());
        }
        return Ok(());
    }
    if tags
        != [
            "manifest",
            "uses-sdk",
            "application",
            "activity",
            "intent-filter",
            "action",
            "category",
        ]
        || !(package && label && activity && main && launcher)
    {
        return Err("fixture manifest identity differs".into());
    }
    Ok(())
}

#[cfg(test)]
fn launcher_fixture_apk(bytes: &[u8]) -> Result<(), String> {
    fixture_apk(
        bytes,
        &fixture_identity("ru.voboost.tests.launcherfixture").unwrap(),
    )
}

#[cfg(test)]
mod launcher_fixture_tests {
    use super::{launcher_fixture_apk, Request};
    fn put16(v: &mut Vec<u8>, n: usize) {
        v.extend_from_slice(&(n as u16).to_le_bytes());
    }
    fn put32(v: &mut Vec<u8>, n: usize) {
        v.extend_from_slice(&(n as u32).to_le_bytes());
    }
    fn fixture(package: &str, extra_tag: bool) -> Vec<u8> {
        let strings = [
            "manifest",
            "uses-sdk",
            "application",
            "activity",
            "intent-filter",
            "action",
            "category",
            "package",
            package,
            "label",
            "Voboost Fixture",
            "name",
            ".MainActivity",
            "android.intent.action.MAIN",
            "android.intent.category.LAUNCHER",
        ];
        let mut data = Vec::new();
        let mut offsets = Vec::new();
        for text in strings {
            offsets.push(data.len());
            let chars: Vec<_> = text.encode_utf16().collect();
            put16(&mut data, chars.len());
            for c in chars {
                put16(&mut data, c as usize);
            }
            put16(&mut data, 0);
        }
        while data.len() % 4 != 0 {
            data.push(0);
        }
        let mut xml = Vec::new();
        put16(&mut xml, 3);
        put16(&mut xml, 8);
        put32(&mut xml, 0);
        put16(&mut xml, 1);
        put16(&mut xml, 28);
        put32(&mut xml, 28 + offsets.len() * 4 + data.len());
        put32(&mut xml, offsets.len());
        put32(&mut xml, 0);
        put32(&mut xml, 0);
        put32(&mut xml, 28 + offsets.len() * 4);
        put32(&mut xml, 0);
        for n in offsets {
            put32(&mut xml, n);
        }
        xml.extend(data);
        for (tag, attrs) in [
            (0, vec![(7, 8)]),
            (1, vec![]),
            (2, vec![(9, 10)]),
            (3, vec![(11, 12)]),
            (4, vec![]),
            (5, vec![(11, 13)]),
            (6, vec![(11, 14)]),
        ]
        .into_iter()
        .chain(extra_tag.then_some((3, vec![(11, 12)])))
        {
            put16(&mut xml, 0x102);
            put16(&mut xml, 16);
            put32(&mut xml, 36 + attrs.len() * 20);
            put32(&mut xml, 1);
            put32(&mut xml, 0xffffffff);
            put32(&mut xml, 0xffffffff);
            put32(&mut xml, tag);
            put16(&mut xml, 20);
            put16(&mut xml, 20);
            put16(&mut xml, attrs.len());
            put16(&mut xml, 0);
            put16(&mut xml, 0);
            put16(&mut xml, 0);
            for (key, value) in attrs {
                put32(&mut xml, 0xffffffff);
                put32(&mut xml, key);
                put32(&mut xml, value);
                put16(&mut xml, 8);
                xml.push(0);
                xml.push(3);
                put32(&mut xml, value);
            }
        }
        let size = xml.len() as u32;
        xml[4..8].copy_from_slice(&size.to_le_bytes());
        let name = b"AndroidManifest.xml";
        let mut apk = Vec::new();
        apk.extend(b"PK\x03\x04");
        put16(&mut apk, 20);
        put16(&mut apk, 0);
        put16(&mut apk, 0);
        put32(&mut apk, 0);
        put32(&mut apk, 0);
        put32(&mut apk, xml.len());
        put32(&mut apk, xml.len());
        put16(&mut apk, name.len());
        put16(&mut apk, 0);
        apk.extend(name);
        apk.extend(&xml);
        let central = apk.len();
        apk.extend(b"PK\x01\x02");
        put16(&mut apk, 20);
        put16(&mut apk, 20);
        put16(&mut apk, 0);
        put16(&mut apk, 0);
        put32(&mut apk, 0);
        put32(&mut apk, 0);
        put32(&mut apk, xml.len());
        put32(&mut apk, xml.len());
        put16(&mut apk, name.len());
        put16(&mut apk, 0);
        put16(&mut apk, 0);
        put16(&mut apk, 0);
        put16(&mut apk, 0);
        put32(&mut apk, 0);
        put32(&mut apk, 0);
        apk.extend(name);
        let size = apk.len() - central;
        apk.extend(b"PK\x05\x06");
        put16(&mut apk, 0);
        put16(&mut apk, 0);
        put16(&mut apk, 1);
        put16(&mut apk, 1);
        put32(&mut apk, size);
        put32(&mut apk, central);
        put16(&mut apk, 0);
        apk
    }
    #[test]
    fn closed_request_refuses_replacement_and_foreign_fixture() {
        let apk = "/owned/voboost-launcher-fixture.apk".to_string();
        let request = Request::InstallFixture {
            apk: apk.clone(),
            package: "ru.voboost.tests.launcherfixture".into(),
        };
        assert!(request.validate().is_ok());
        assert!(
            request.args().is_empty(),
            "installation requires validated stdin"
        );
        assert_eq!(
            Request::RemoveFixture {
                package: "ru.voboost.tests.launcherfixture".into()
            }
            .args(),
            ["shell", "-T", "pm", "uninstall", "ru.voboost.tests.launcherfixture"]
        );
        assert!(Request::InstallFixture {
            apk: apk.clone(),
            package: "foreign.package".into()
        }
        .validate()
        .is_err());
        assert!(Request::RemoveFixture {
            package: "foreign.package".into()
        }
        .validate()
        .is_err());
        assert!(serde_json::from_value::<Request>(serde_json::json!({"action":"install-fixture","apk":apk,"package":"ru.voboost.tests.launcherfixture","sha256":"obsolete"})).is_err());
    }
    #[test]
    fn media_fixture_request_matches_package_to_basename_only_in_the_test_driver() {
        let alpha = "ru.voboost.tests.mediafixture.alpha";
        let bravo = "ru.voboost.tests.mediafixture.bravo";
        for (file, package) in [
            ("voboost-media-alpha.apk", alpha),
            ("voboost-media-bravo.apk", bravo),
        ] {
            let apk = format!("/owned/{file}");
            assert_eq!(
                Request::InstallFixture {
                    apk,
                    package: package.into()
                }
                .validate()
                .is_ok(),
                cfg!(feature = "emulator-driver")
            );
            assert_eq!(
                Request::RemoveFixture {
                    package: package.into()
                }
                .validate()
                .is_ok(),
                cfg!(feature = "emulator-driver")
            );
        }
        assert!(Request::InstallFixture {
            apk: "/owned/voboost-media-alpha.apk".into(),
            package: bravo.into(),
        }
        .validate()
        .is_err());
        assert!(Request::RemoveFixture {
            package: "ru.voboost.tests.mediafixture.other".into()
        }
        .validate()
        .is_err());
    }
    #[test]
    fn own_manifest_admitted() {
        launcher_fixture_apk(&fixture("ru.voboost.tests.launcherfixture", false)).unwrap();
    }
    #[test]
    fn transport_streams_only_retained_fixture_bytes_and_disables_replacement() {
        use super::{DeviceSerial, FixtureInstall};

        let package = "ru.voboost.tests.launcherfixture";
        let bytes = fixture(package, false);
        let size = bytes.len().to_string();
        let serial = DeviceSerial::parse("emulator-5574".into()).unwrap();
        let (args, input) = FixtureInstall::validate(bytes.clone(), package)
            .unwrap()
            .into_command(&serial);
        assert_eq!(
            args,
            [
                "-s", "emulator-5574", "shell", "-T", "pm", "install", "-R", "--pkg", package,
                "-S", &size, "--", "-",
            ]
        );
        assert_eq!(input, bytes);
        assert!(FixtureInstall::validate(fixture("foreign.package", false), package).is_err());
    }
    #[test]
    fn foreign_package_and_extra_activity_rejected() {
        assert!(launcher_fixture_apk(&fixture("foreign.package", false)).is_err());
        assert!(launcher_fixture_apk(&fixture("ru.voboost.tests.launcherfixture", true)).is_err());
    }
    #[test]
    fn alternate_android_directory_view_rejected() {
        let mut apk = fixture("ru.voboost.tests.launcherfixture", false);
        let at = apk.windows(4).position(|v| v == b"PK\x01\x02").unwrap();
        apk[at + 42] = 1;
        assert!(launcher_fixture_apk(&apk).is_err());
    }
    #[test]
    fn compression_streaming_and_truncation_fail_closed() {
        let apk = fixture("ru.voboost.tests.launcherfixture", false);
        for position in [6, 8] {
            let mut changed = apk.clone();
            changed[position] = 8;
            assert!(launcher_fixture_apk(&changed).is_err());
        }
        for size in 0..apk.len() {
            assert!(
                launcher_fixture_apk(&apk[..size]).is_err(),
                "truncated size {size}"
            );
        }
    }
}

fn freeze_fixture(bytes: &[u8]) -> Result<FixtureSnapshot, String> {
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).map_err(|_| "cannot allocate fixture snapshot identity")?;
    let directory = std::env::temp_dir().join(format!("voboost-acceptance-{}", hex::encode(nonce)));
    std::fs::create_dir(&directory).map_err(|_| "cannot reserve private fixture snapshot")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700))
            .map_err(|_| "cannot protect fixture snapshot")?;
    }
    let snapshot = FixtureSnapshot {
        apk: directory.join("fixture.apk"),
        directory,
    };
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
        .open(&snapshot.apk)
        .map_err(|_| "cannot create fixture snapshot")?
        .write_all(bytes)
        .map_err(|_| "cannot copy fixture snapshot")?;
    Ok(snapshot)
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(tag = "action", rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) enum Request {
    #[serde(rename_all = "camelCase")]
    InstallAcceptance {
        transaction_id: String,
        manifest_sha256: String,
        attempt_token: String,
        boot_id: String,
        reboot_count: u8,
        decision: InstallDecision,
    },
    #[serde(rename_all = "camelCase")]
    FaultWindow {
        kind: FaultKind,
        boot_id: String,
        manifest_sha256: String,
        generation_id: String,
        catalog_sha256: String,
        target_pid: i32,
        target_starttime: String,
    },
    Snapshot,
    AnrServerStack {},
    Inspect,
    BootObservation {},
    #[cfg(feature = "emulator-driver")]
    AndroidStock {},
    #[cfg(feature = "emulator-driver")]
    AndroidStockAfterReboot {},
    LocaleObservation {},
    ResidentStatus {},
    LauncherPageObserve {
        #[serde(rename = "requestId")]
        request_id: String,
    },
    ObserveSettingsUninstall {},
    UninstallNormal {},
    #[cfg(feature = "emulator-driver")]
    #[serde(rename_all = "camelCase")]
    QnxStock {
        boot_id: String,
        candidate_signature: String,
        product_public_root: String,
    },
    OpenSettings {},
    OpenVehicleSettings {},
    OpenNavigation {},
    OpenSecondaryLauncher {},
    OpenPrimaryLauncher {},
    SecondaryCaptureProof {},
    FixtureState,
    #[cfg(feature = "emulator-driver")]
    MediaFixtureAdmission {},
    FixtureClassification {},
    PackageInventory {},
    PackageList {},
    Screenshot {
        output: String,
        #[serde(default)]
        display: Display,
        #[serde(default, rename = "voyemuCapture")]
        voyemu_capture: Option<VoyemuCapture>,
    },
    Tap {
        #[serde(rename = "expectedWindow")]
        expected_window: ExpectedWindow,
        #[serde(rename = "expectedTarget")]
        expected_target: ExpectedTarget,
        x: u16,
        y: u16,
    },
    TboxBurst {
        #[serde(rename = "expectedWindow")]
        expected_window: ExpectedWindow,
        #[serde(rename = "expectedTarget")]
        expected_target: ExpectedTarget,
        x: u16,
        y: u16,
    },
    Swipe {
        #[serde(rename = "expectedWindow")]
        expected_window: ExpectedWindow,
        #[serde(rename = "expectedTarget")]
        expected_target: ExpectedTarget,
        x1: u16,
        y1: u16,
        x2: u16,
        y2: u16,
        milliseconds: u16,
    },
    Drag {
        #[serde(rename = "expectedWindow")]
        expected_window: ExpectedWindow,
        #[serde(rename = "expectedTarget")]
        expected_target: ExpectedTarget,
        x1: u16,
        y1: u16,
        x2: u16,
        y2: u16,
        milliseconds: u16,
    },
    Key {
        key: Key,
    },
    Text {
        value: String,
    },
    Reboot,
    InstallFixture {
        apk: String,
        package: String,
    },
    RemoveFixture {
        package: String,
    },
    #[cfg(feature = "emulator-driver")]
    #[serde(rename_all = "camelCase")]
    OwnerLogExport {
        boot_id: String,
        directory: String,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Key {
    Wake,
    Sleep,
    Home,
    Back,
    Enter,
    Delete,
}

impl Request {
    fn media_fixture_admission(&self) -> bool {
        #[cfg(feature = "emulator-driver")]
        if matches!(self, Self::MediaFixtureAdmission {}) {
            return true;
        }
        false
    }

    pub(crate) fn native_state_outage(&self) -> bool {
        matches!(
            self,
            Self::FaultWindow {
                kind: FaultKind::NativeStateReadUnavailable
                    | FaultKind::NativeStateWriteUnavailable,
                ..
            }
        )
    }
    fn requires_enforcing(&self) -> bool {
        !matches!(self, Self::BootObservation {})
    }

    fn exact_transport_wait(&self) -> Option<AdbOperation> {
        (cfg!(feature = "emulator-driver")
            && matches!(self, Self::BootObservation {} | Self::LocaleObservation {}))
        .then_some(AdbOperation::WaitForDevice)
    }

    fn observes_writer(&self) -> bool {
        #[cfg(feature = "emulator-driver")]
        if matches!(
            self,
            Self::AndroidStock {} | Self::AndroidStockAfterReboot {} | Self::OwnerLogExport { .. }
        ) {
            return true;
        }
        self.media_fixture_admission()
            || matches!(
                self,
                Self::InstallAcceptance { .. }
                    | Self::Inspect
                    | Self::BootObservation {}
                    | Self::LocaleObservation {}
                    | Self::FixtureState
                    | Self::FixtureClassification {}
                    | Self::PackageInventory {}
                    | Self::PackageList {}
                    | Self::ResidentStatus {}
                    | Self::LauncherPageObserve { .. }
                    | Self::Snapshot
                    | Self::Screenshot { .. }
                    | Self::SecondaryCaptureProof {}
                    | Self::ObserveSettingsUninstall {}
                    | Self::FaultWindow { .. }
            )
    }

    fn prepares_device(&self) -> bool {
        #[cfg(feature = "emulator-driver")]
        if matches!(self, Self::QnxStock { .. }) {
            return false;
        }
        // The packaged CLI owns the transaction and takes the device lock itself.
        !self.observes_writer()
            && !(cfg!(feature = "emulator-driver") && matches!(self, Self::UninstallNormal {}))
    }

    fn vendor_agree(&self) -> bool {
        let Self::Tap {
            expected_window: w,
            expected_target: t,
            ..
        } = self
        else {
            return false;
        };
        let owner = "com.qinggan.app.vehiclesetting";
        w.window_type == -1
            && t.window_type == -1
            && w.id == t.window_id
            && w.package_name == owner
            && t.package_name == owner
            && t.root_package == owner
            && w.bounds == t.window_bounds
            && w.title == t.window_title
            && t.resource == "com.qinggan.app.vehiclesetting:id/disclaimer_agree"
            && t.class_name == "android.widget.Button"
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        match self {
            Self::Tap {
                expected_window,
                expected_target,
                ..
            }
            | Self::TboxBurst {
                expected_window,
                expected_target,
                ..
            }
            | Self::Swipe {
                expected_window,
                expected_target,
                ..
            }
            | Self::Drag {
                expected_window,
                expected_target,
                ..
            } if expected_window.id < 0
                || (!self.vendor_agree() && ![1, 3].contains(&expected_window.window_type))
                || expected_window.bounds.is_empty()
                || expected_window.bounds.len() > 64
                || !expected_window
                    .bounds
                    .bytes()
                    .all(|b| b.is_ascii_digit() || b"[],-".contains(&b))
                || expected_window.title.len() > 4096
                || expected_target.window_bounds.is_empty()
                || expected_target.window_bounds.len() > 64
                || !expected_target
                    .window_bounds
                    .bytes()
                    .all(|b| b.is_ascii_digit() || b"[],-".contains(&b))
                || expected_target.window_title.len() > 4096
                || expected_target.root_package.len() > 200
                || expected_target.class_name.is_empty()
                || expected_target.class_name.len() > 1024
                || (![-1, 2].contains(&expected_target.window_type)
                    && expected_target.window_id != expected_window.id)
                || (expected_target.window_type == -1
                    && expected_target.root_package != expected_window.package_name)
                || expected_window.display_id != 0
                || canonical_positive(&expected_window.capture_end_uptime_ms).is_none()
                || expected_window.package_name.is_empty()
                || expected_window.package_name.len() > 200
                || !expected_window
                    .package_name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_')
                || expected_target.window_id < 0
                || ![-1, 1, 2, 3].contains(&expected_target.window_type)
                || expected_target.package_name.is_empty()
                || expected_target.package_name.len() > 200
                || !expected_target
                    .package_name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_')
                || expected_target.bounds.len() > 64
                || !expected_target
                    .bounds
                    .bytes()
                    .all(|b| b.is_ascii_digit() || b"[],-".contains(&b))
                || expected_target.bounds.is_empty()
                || expected_target.resource.len() > 1024
                || expected_target.text.len() > 4096 =>
            {
                return Err("invalid gesture authority".into());
            }
            _ => {}
        }
        let point = |x: u16, y: u16| x < 4096 && y < 4096;
        let valid = match self {
            #[cfg(feature = "emulator-driver")]
            Self::QnxStock {
                boot_id,
                candidate_signature,
                product_public_root,
            } => {
                canonical_boot(boot_id)
                    && candidate_signature.len() == 128
                    && candidate_signature
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                    && product_public_root.len() <= 4096
                    && !product_public_root.chars().any(char::is_control)
                    && Path::new(product_public_root).is_absolute()
            }
            Self::LauncherPageObserve { request_id } => launcher_page::hash(request_id),
            Self::InstallAcceptance {
                transaction_id,
                manifest_sha256,
                attempt_token,
                boot_id,
                reboot_count,
                ..
            } => {
                [transaction_id, manifest_sha256, attempt_token]
                    .iter()
                    .all(|value| canonical_hash(value))
                    && canonical_boot(boot_id)
                    && *reboot_count == 1
            }
            Self::FaultWindow {
                boot_id,
                manifest_sha256,
                generation_id,
                catalog_sha256,
                target_pid,
                target_starttime,
                ..
            } => {
                canonical_boot(boot_id)
                    && [manifest_sha256, generation_id, catalog_sha256]
                        .iter()
                        .all(|value| canonical_hash(value))
                    && *target_pid > 0
                    && canonical_positive(target_starttime).is_some()
            }
            Self::Tap { x, y, .. } | Self::TboxBurst { x, y, .. } => point(*x, *y),
            Self::Swipe {
                x1,
                y1,
                x2,
                y2,
                milliseconds,
                ..
            }
            | Self::Drag {
                x1,
                y1,
                x2,
                y2,
                milliseconds,
                ..
            } => point(*x1, *y1) && point(*x2, *y2) && (100..=2000).contains(milliseconds),
            Self::Text { value } => {
                !value.is_empty()
                    && value.len() <= 128
                    && value
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b" .,:/_-".contains(&b))
            }
            Self::Screenshot {
                output,
                display,
                voyemu_capture,
            } => {
                voyemu_capture
                    .as_ref()
                    .is_none_or(|context| *display == Display::Secondary && context.valid())
                    && Path::new(output).is_absolute()
                    && output.ends_with(".png")
                    && !output.chars().any(char::is_control)
            }
            Self::InstallFixture { apk, package } => {
                Path::new(apk).is_absolute()
                    && !apk.chars().any(char::is_control)
                    && fixture_identity(package).is_some_and(|fixture| {
                        apk.ends_with(fixture.basename)
                            && Path::new(apk).file_name()
                                == Some(std::ffi::OsStr::new(fixture.basename))
                    })
            }
            Self::RemoveFixture { package } => fixture_identity(package).is_some(),
            #[cfg(feature = "emulator-driver")]
            Self::OwnerLogExport { boot_id, directory } => {
                canonical_boot(boot_id) && owner_log::directory_name(directory)
            }
            Self::Snapshot
            | Self::AnrServerStack {}
            | Self::FixtureClassification {}
            | Self::PackageInventory {} => window_snapshot_script().is_ok(),
            _ => true,
        };
        if valid {
            if matches!(
                self,
                Self::Tap { .. } | Self::TboxBurst { .. } | Self::Swipe { .. } | Self::Drag { .. }
            ) {
                window_snapshot_script()?;
                let args = self.args();
                let script = args.last().ok_or("missing gesture command")?;
                if script.len() > OBSERVATION_INPUT_LIMIT {
                    return Err("gesture script exceeds bounded observation input".into());
                }
            }
            Ok(())
        } else {
            Err("invalid bounded emulator acceptance input".into())
        }
    }

    pub(crate) fn args(&self) -> Vec<String> {
        let words = |v: &[&str]| v.iter().map(|s| (*s).to_string()).collect();
        match self {
            Self::InstallAcceptance { transaction_id, manifest_sha256, attempt_token, boot_id, reboot_count, decision } => {
                #[derive(serde::Serialize)]
                #[serde(rename_all = "camelCase")]
                struct Frame<'a> { schema_version: u8, transaction_id: &'a str, manifest_sha256: &'a str, attempt_token: &'a str, boot_id: &'a str, reboot_count: u8, decision: InstallDecision }
                let frame = Frame { schema_version: 1, transaction_id, manifest_sha256, attempt_token, boot_id, reboot_count: *reboot_count, decision: *decision };
                vec!["shell".into(), "-T".into(), "/data/voboost/voboost-inject".into(), "--emulator-install-acceptance".into(), format!("'{}'", serde_json::to_string(&frame).expect("bounded typed frame"))]
            }
            Self::FaultWindow {kind, boot_id, manifest_sha256, generation_id, catalog_sha256, target_pid, target_starttime} => vec![
                "shell".into(), "-T".into(), "/data/voboost/voboost-inject".into(), "--emulator-diagnostic".into(),
                kind.name().into(), boot_id.clone(), manifest_sha256.clone(), generation_id.clone(), catalog_sha256.clone(),
                target_pid.to_string(), target_starttime.clone(),
            ],
            Self::Snapshot => vec![
                "shell".into(),
                "-T".into(),
                "sh".into(),
                "-c".into(),
                window_snapshot_script().expect("validated embedded observation input"),
            ],
            Self::AnrServerStack {} => vec![
                "shell".into(), "-T".into(), "sh".into(), "-c".into(),
                window_snapshot_script().expect("validated embedded observation input")
                    .replace("ru.voboost.installer.observation.Main;;", "ru.voboost.installer.observation.Main anr-server-stack;;")
                    .replace("helper) exec app_process", "helper) VOBOOST_ANR_TARGET_PID=\"$(pidof com.pateonavi.naviapp)\" VOBOOST_ANR_LAUNCHER_PID=\"$(pidof com.qinggan.app.launcher)\" exec app_process")
                    .replace("helper) record=child.identity gate=start; ulimit -f 16384;;", "helper) record=child.identity gate=start; ulimit -f 4096;;"),
            ],
            Self::FixtureClassification {} => vec![
                "shell".into(), "-T".into(), "sh".into(), "-c".into(),
                window_snapshot_script().expect("validated embedded observation input")
                    .replace("ru.voboost.installer.observation.Main;;", "ru.voboost.installer.observation.Main fixture-classification;;"),
            ],
            Self::PackageInventory {} => vec![
                "shell".into(), "-T".into(), "sh".into(), "-c".into(),
                window_snapshot_script().expect("validated embedded observation input")
                    .replace("ru.voboost.installer.observation.Main;;", "ru.voboost.installer.observation.Main package-inventory;;"),
            ],
            Self::ObserveSettingsUninstall {} | Self::UninstallNormal {} => panic!("coordinator-only acceptance action"),
            #[cfg(feature = "emulator-driver")]
            Self::QnxStock { .. } => panic!("coordinator-only acceptance action"),
            Self::PackageList {} => words(&["shell", "-T", "sh", "-c", PACKAGE_LIST]),
            Self::Inspect => words(&["exec-out", "sh", "-c", INSPECT]),
            Self::BootObservation {} => words(&["shell", "-T", "sh", "-c", BOOT_OBSERVATION]),
            #[cfg(feature = "emulator-driver")]
            Self::AndroidStock {} | Self::AndroidStockAfterReboot {} => panic!("coordinator-only acceptance action"),
            Self::LocaleObservation {} => words(&["shell", "-T", "sh", "-c", LOCALE_OBSERVATION]),
            Self::LauncherPageObserve { request_id } => vec!["shell".into(), "-T".into(), "/data/voboost/voboost-inject".into(), "--observe-launcher-page".into(), request_id.clone()],
            Self::ResidentStatus {} => words(&["shell", "-T", "sh", "-c", RESIDENT_STATUS]),
            Self::OpenPrimaryLauncher {} => words(&[
                "shell", "am", "start", "-W", "--display", "0", "-n",
                "com.qinggan.app.launcher/.activity.MainActivity",
            ]),
            Self::OpenSettings {} => words(&[
                "shell",
                "am",
                "start",
                "--display",
                "0",
                "-n",
                "com.qinggan.app.setting/.activity.MainActivity",
            ]),
            Self::OpenVehicleSettings {} => words(&[
                "shell",
                "am",
                "start",
                "--display",
                "0",
                "-n",
                "com.qinggan.app.vehiclesetting/.CarSettingActivity",
            ]),
            Self::OpenNavigation {} => words(&[
                "shell",
                "am",
                "start",
                "--display",
                "0",
                "-n",
                "com.pateonavi.naviapp/com.pateo.lightnavi.activity.NaviAutoActivity",
            ]),
            Self::SecondaryCaptureProof {} => { let mut args = words(&["shell", "-T", "sh", "-c"]); args.push(secondary_capture_proof_script()); args },
            Self::OpenSecondaryLauncher {} => words(&["shell", "-T", "sh", "-c", OPEN_SECONDARY_LAUNCHER]),
            Self::FixtureState => words(&["shell", "-T", "sh", "-c", FIXTURE_STATE]),
            #[cfg(feature = "emulator-driver")]
            Self::MediaFixtureAdmission {} => Vec::new(),
            Self::Screenshot { display: Display::Primary, .. } => words(&["exec-out", "screencap", "-p"]),
            Self::Screenshot { display: Display::Secondary, .. } => words(&["exec-out", "screencap", "-d", "1", "-p"]),
            Self::Tap { x, y, expected_window, expected_target } | Self::TboxBurst { x, y, expected_window, expected_target } =>
                gesture_args(if matches!(self, Self::TboxBurst { .. }) { "burst" } else { "tap" }, expected_window, expected_target, [*x, *y, *x, *y, 0]),
            Self::Swipe { x1, y1, x2, y2, milliseconds, expected_window, expected_target }
            | Self::Drag { x1, y1, x2, y2, milliseconds, expected_window, expected_target } =>
                gesture_args(if matches!(self, Self::Drag { .. }) { "drag" } else { "swipe" }, expected_window, expected_target, [*x1, *y1, *x2, *y2, *milliseconds]),
            Self::Key { key } => words(&[
                "shell",
                "input",
                "keyevent",
                match key {
                    Key::Wake => "224",
                    Key::Sleep => "223",
                    Key::Home => "3",
                    Key::Back => "4",
                    Key::Enter => "66",
                    Key::Delete => "67",
                },
            ]),
            Self::Text { value } => vec![
                "shell".into(),
                "input".into(),
                "text".into(),
                value.replace(' ', "%s"),
            ],
            Self::Reboot => words(&["reboot"]),
            Self::InstallFixture { .. } => Vec::new(),
            Self::RemoveFixture { package } => words(&["shell", "-T", "pm", "uninstall", package]),
            #[cfg(feature = "emulator-driver")]
            Self::OwnerLogExport { .. } => words(&["shell", "-T", "/data/voboost/voboost-daemon", "--logs"]),
        }
    }
}

fn gesture_args(
    kind: &str,
    window: &ExpectedWindow,
    target: &ExpectedTarget,
    points: [u16; 5],
) -> Vec<String> {
    use base64ct::{Base64, Encoding};
    let words = [
        kind.to_string(),
        window.id.to_string(),
        Base64::encode_string(window.package_name.as_bytes()),
        window.capture_end_uptime_ms.clone(),
        window.display_id.to_string(),
        target.bounds.clone(),
        Base64::encode_string(target.resource.as_bytes()),
        Base64::encode_string(target.text.as_bytes()),
        Base64::encode_string(target.package_name.as_bytes()),
        target.window_id.to_string(),
        target.window_type.to_string(),
        points[0].to_string(),
        points[1].to_string(),
        points[2].to_string(),
        points[3].to_string(),
        points[4].to_string(),
        if kind == "burst" { "5" } else { "1" }.into(),
        window.window_type.to_string(),
        window.bounds.clone(),
        Base64::encode_string(window.title.as_bytes()),
        target.window_bounds.clone(),
        Base64::encode_string(target.window_title.as_bytes()),
        Base64::encode_string(target.root_package.as_bytes()),
        Base64::encode_string(target.class_name.as_bytes()),
    ];
    let args = words
        .iter()
        .map(|word| {
            // These arguments are inside the helper launch script's outer single quotes.
            // Preserve inner shell quotes (including empty words) through both shells.
            format!("'{}'", word.replace('\'', "'\"'\"'")).replace('\'', "'\"'\"'")
        })
        .collect::<Vec<_>>()
        .join(" ");
    let script = window_snapshot_script()
        .expect("validated observation helper")
        .replace(
            "ru.voboost.installer.observation.Main;;",
            &format!("ru.voboost.installer.observation.Main {args};;"),
        );
    vec![
        "shell".into(),
        "-T".into(),
        "sh".into(),
        "-c".into(),
        script.replace("cat \"$d/snapshot.xml\"", "printf 'gesture-complete-v1\\n'"),
    ]
}

fn install_acceptance_body(request: &Request, body: &str) -> Result<(), String> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Receipt {
        schema_version: u8,
        transaction_id: String,
        manifest_sha256: String,
        attempt_token: String,
        boot_id: String,
        reboot_count: u8,
        decision: InstallDecision,
        state: String,
        expires_monotonic_ms: String,
    }
    if body.len() > 2048 {
        return Err("install acceptance receipt exceeds bound".into());
    }
    let receipt: Receipt =
        serde_json::from_str(body).map_err(|_| "invalid install acceptance receipt")?;
    let Request::InstallAcceptance {
        transaction_id,
        manifest_sha256,
        attempt_token,
        boot_id,
        reboot_count,
        decision,
    } = request
    else {
        return Err("wrong acceptance request".into());
    };
    if receipt.schema_version != 1
        || receipt.transaction_id != *transaction_id
        || receipt.manifest_sha256 != *manifest_sha256
        || receipt.attempt_token != *attempt_token
        || receipt.boot_id != *boot_id
        || receipt.reboot_count != *reboot_count
        || receipt.decision != *decision
        || canonical_positive(&receipt.expires_monotonic_ms).is_none()
        || !matches!(receipt.state.as_str(), "waiting" | "accepted" | "rejected")
        || (*decision == InstallDecision::Accept && receipt.state != "accepted")
        || (*decision == InstallDecision::Reject && receipt.state != "rejected")
    {
        return Err("install acceptance receipt identity/state differs".into());
    }
    Ok(())
}

fn canonical_positive(value: &str) -> Option<u64> {
    let number = value.parse::<u64>().ok()?;
    (number > 0 && number.to_string() == value).then_some(number)
}

fn canonical_hash(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn canonical_boot(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)
            }
        })
}

#[derive(Clone, Debug, Deserialize, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FaultBody {
    schema_version: u8,
    phase: String,
    kind: FaultKind,
    token: String,
    boot_id: String,
    release_identity: String,
    manifest_sha256: String,
    generation_id: String,
    catalog_sha256: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    owner_writer_id: Option<String>,
    owner_pid: i32,
    owner_starttime: String,
    daemon_pid: i32,
    daemon_starttime: String,
    target_pid: i32,
    target_starttime: String,
    started_monotonic_ms: String,
    expires_monotonic_ms: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    cleanup: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
}

fn fault_body(request: &Request, line: &str, phase: &str) -> Result<FaultBody, String> {
    let Request::FaultWindow {
        kind,
        boot_id,
        manifest_sha256,
        generation_id,
        catalog_sha256,
        target_pid,
        target_starttime,
    } = request
    else {
        return Err("fault receipt requires a diagnostic request".into());
    };
    let body: FaultBody = serde_json::from_str(line).map_err(|_| "invalid diagnostic receipt")?;
    let started =
        canonical_positive(&body.started_monotonic_ms).ok_or("diagnostic start missing")?;
    let expires =
        canonical_positive(&body.expires_monotonic_ms).ok_or("diagnostic deadline missing")?;
    if body.schema_version != 1
        || body.phase != phase
        || body.kind != *kind
        || !canonical_hash(&body.token)
        || body.boot_id != *boot_id
        || body.manifest_sha256 != *manifest_sha256
        || body.generation_id != *generation_id
        || body.catalog_sha256 != *catalog_sha256
        || body.target_pid != *target_pid
        || body.target_starttime != *target_starttime
        || match kind {
            FaultKind::NativeStateReadUnavailable | FaultKind::NativeStateWriteUnavailable => {
                !body.owner_writer_id.as_ref().is_some_and(|id| {
                    id.len() == 32
                        && id
                            .bytes()
                            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                })
            }
            _ => body.owner_writer_id.is_some(),
        }
        || body.owner_pid <= 0
        || body.daemon_pid <= 0
        || body.owner_pid == body.daemon_pid
        || canonical_positive(&body.owner_starttime).is_none()
        || canonical_positive(&body.daemon_starttime).is_none()
        || started.checked_add(90_000) != Some(expires)
        || body.release_identity.is_empty()
        || body.release_identity.len() > 128
        || if phase == "armed" {
            body.cleanup.is_some() || body.reason.is_some()
        } else {
            body.cleanup != Some(true) || !matches!(body.reason.as_deref(), Some("eof" | "expired"))
        }
    {
        return Err("diagnostic receipt authority differs".into());
    }
    Ok(body)
}

#[derive(Clone, Debug, Deserialize, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NativeOutageReceipt {
    kind: String,
    token: String,
    boot_id: String,
    generation_id: String,
    catalog_sha256: String,
    owner_writer_id: String,
    owner_pid: i32,
    owner_starttime: u64,
    target_pid: i32,
    target_starttime: u64,
    deadline_monotonic_ms: u64,
    observed_monotonic_ms: u64,
    reads: u64,
    dropped_reads: u64,
    writes: u64,
    failed_writes: u64,
    wait_state_steps: u64,
    recovered_values: u64,
    recovered_value: Option<bool>,
    lease_revision: Option<u64>,
    stopped: bool,
    released: bool,
    closed: bool,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NativeOutageEnvelope {
    schema_version: u8,
    phase: String,
    receipt: NativeOutageReceipt,
}

struct NativeOutageStream {
    request: Request,
    serial: String,
    armed: Option<FaultBody>,
    previous: Option<NativeOutageReceipt>,
    terminal: Option<FaultBody>,
    terminal_receipt: bool,
    released: bool,
    count: usize,
}
impl NativeOutageStream {
    fn new(request: Request, serial: String) -> Self {
        Self {
            request,
            serial,
            armed: None,
            previous: None,
            terminal: None,
            terminal_receipt: false,
            released: false,
            count: 0,
        }
    }
    fn line(&mut self, line: &str) -> Result<(), String> {
        self.count += 1;
        if self.count > 16 || self.terminal.is_some() {
            return Err("native outage stream limit or trailing output".into());
        }
        if self.armed.is_none() {
            let arm = fault_body(&self.request, line, "armed")?;
            self.emit("armed", &arm)?;
            self.armed = Some(arm);
            return Ok(());
        }
        let phase = serde_json::from_str::<serde_json::Value>(line)
            .map_err(|_| "invalid native outage envelope")?
            .get("phase")
            .and_then(serde_json::Value::as_str)
            .ok_or("native outage phase missing")?
            .to_owned();
        if phase == "closed" {
            if !self.terminal_receipt {
                return Err("native owner terminal missing".into());
            }
            let closed = fault_body(&self.request, line, "closed")?;
            let mut prior = self.armed.clone().ok_or("native arm missing")?;
            prior.phase = "closed".into();
            prior.cleanup = closed.cleanup;
            prior.reason = closed.reason.clone();
            if prior != closed || closed.reason.as_deref() != Some("eof") {
                return Err("native cleanup differs".into());
            }
            self.terminal = Some(closed);
            return Ok(());
        }
        let value: NativeOutageEnvelope =
            serde_json::from_str(line).map_err(|_| "invalid native owner receipt")?;
        let arm = self.armed.as_ref().ok_or("native arm missing")?;
        let r = &value.receipt;
        if value.schema_version != 1
            || !matches!(phase.as_str(), "snapshot" | "released" | "native-closed")
            || value.phase != phase
            || self.terminal_receipt
            || r.kind != arm.kind.name()
            || r.token != arm.token
            || r.boot_id != arm.boot_id
            || r.generation_id != arm.generation_id
            || r.catalog_sha256 != arm.catalog_sha256
            || Some(&r.owner_writer_id) != arm.owner_writer_id.as_ref()
            || r.owner_pid <= 1
            || r.owner_starttime == 0
            || r.target_pid != arm.target_pid
            || Some(r.target_starttime) != canonical_positive(&arm.target_starttime)
            || Some(r.deadline_monotonic_ms) != canonical_positive(&arm.expires_monotonic_ms)
            || r.observed_monotonic_ms
                < canonical_positive(&arm.started_monotonic_ms).ok_or("native start missing")?
            || r.observed_monotonic_ms >= r.deadline_monotonic_ms
            || r.dropped_reads > r.reads
            || r.failed_writes > r.writes
            || r.recovered_values == 0 && r.recovered_value.is_some()
            || r.recovered_values > 0 && r.recovered_value.is_none()
            || r.lease_revision == Some(0)
            || !r.released && r.recovered_values > 0
            || r.closed && !r.released
            || r.kind == "native-state-read-unavailable" && r.failed_writes > 0
            || r.kind == "native-state-write-unavailable" && r.dropped_reads > 0
        {
            return Err("native owner receipt authority differs".into());
        }
        if let Some(p) = &self.previous {
            if r.owner_pid != p.owner_pid
                || r.owner_starttime != p.owner_starttime
                || r.observed_monotonic_ms < p.observed_monotonic_ms
                || r.reads < p.reads
                || r.dropped_reads < p.dropped_reads
                || r.writes < p.writes
                || r.failed_writes < p.failed_writes
                || r.wait_state_steps < p.wait_state_steps
                || r.recovered_values < p.recovered_values
                || p.closed
                || p.released && !r.released
            {
                return Err("native owner receipt regressed".into());
            }
        }
        match phase.as_str() {
            "snapshot" if !r.closed && (!r.released || self.released) => (),
            "released" if !self.released && r.released && !r.closed => self.released = true,
            "native-closed" if self.released && r.released && r.closed => {
                self.terminal_receipt = true
            }
            _ => return Err("native owner receipt order differs".into()),
        }
        self.emit(&phase, r)?;
        self.previous = Some(r.clone());
        Ok(())
    }
    fn emit<T: serde::Serialize>(&self, phase: &str, body: &T) -> Result<(), String> {
        let value = json!({"schemaVersion":1,"serial":self.serial,"phase":phase,"body":body});
        let mut stdout = std::io::stdout().lock();
        writeln!(stdout, "{value}")
            .and_then(|()| stdout.flush())
            .map_err(|_| "native outage output failed".into())
    }
}

fn fault_terminal(request: &Request, output: &str) -> Result<FaultBody, String> {
    let lines: Vec<_> = output.lines().collect();
    if lines.len() != 2 || !output.ends_with('\n') {
        return Err("diagnostic stream is incomplete".into());
    }
    let armed = fault_body(request, lines[0], "armed")?;
    let terminal = fault_body(request, lines[1], "closed")?;
    let mut same = terminal.clone();
    same.phase = "armed".into();
    same.cleanup = None;
    same.reason = None;
    if same != armed {
        return Err("diagnostic terminal identity changed".into());
    }
    Ok(terminal)
}

pub(crate) const IDENTITY: &str = "test \"$(getprop ro.kernel.qemu)\" = 1 && test \"$(getenforce)\" = Enforcing && printf 'voboost-emulator-enforcing-v1\\n'";
const FIXTURE_PACKAGE: &str = "ru.voboost.tests.launcherfixture";
const FIXTURE_INVENTORY_PREFIX: &str = "fixture-inventory-v1\nbootId=";
const FIXTURE_INVENTORY_LIMIT: usize = FIXTURE_INVENTORY_PREFIX.len() + 37 + 4096;

// The existing mutation coordinator supplies uid 0; this operation never changes su or policy.
const FIXTURE_STATE: &str = r#"set -eu
check() { test "$(getprop ro.kernel.qemu)" = 1 && test "$(id -u)" = 0 && test "$(getenforce)" = Enforcing && test "$(getprop sys.boot_completed)" = 1; }
check || exit 73
before=$(head -c 37 /proc/sys/kernel/random/boot_id)
printf 'fixture-inventory-v1\nbootId=%s\n' "$before"
cmd package list packages --user 0 ru.voboost.tests.launcherfixture || exit 73
check && test "$(head -c 37 /proc/sys/kernel/random/boot_id)" = "$before" || exit 73
"#;

fn fixture_classification_body(result: &adb::BinaryCommandResult) -> Result<String, String> {
    let invalid = || "bounded fixture classification unavailable or invalid".to_string();
    if !result.success
        || result.exit_code != Some(0)
        || result.stdout.len() > 512
        || result.stderr.len() > 8192
    {
        return Err(invalid());
    }
    let body = std::str::from_utf8(&result.stdout).map_err(|_| invalid())?;
    let lines: Vec<_> = body.lines().collect();
    if !body.ends_with('\n')
        || body.contains('\r')
        || lines.len() < 4
        || lines[0] != "fixture-classification-v1"
        || lines[1]
            .strip_prefix("bootId=")
            .is_none_or(|id| !canonical_boot(id))
        || lines[2] != "package=ru.voboost.tests.launcherfixture"
    {
        return Err(invalid());
    }
    if lines[3] == "state=absent" && lines.len() == 4 {
        return Ok(body.to_string());
    }
    if lines.len() != 8 || lines[3] != "state=present" {
        return Err(invalid());
    }
    let decimal = |prefix: &str, line: &str| -> Option<u32> {
        let value = line.strip_prefix(prefix)?;
        let parsed = value.parse::<u32>().ok()?;
        (parsed.to_string() == value).then_some(parsed)
    };
    let uid = decimal("uid=", lines[4]).ok_or_else(invalid)?;
    let flags = decimal("flags=", lines[5]).ok_or_else(invalid)?;
    if uid >= 100000
        || lines[6] != format!("system={}", flags & 1 != 0)
        || lines[7] != format!("updatedSystem={}", flags & 128 != 0)
    {
        return Err(invalid());
    }
    Ok(body.to_string())
}

const PACKAGE_LIST: &str = r#"set -eu
check() { test "$(getprop ro.kernel.qemu)" = 1 && test "$(id -u)" = 0 && test "$(getenforce)" = Enforcing && test "$(getprop sys.boot_completed)" = 1; }
check || exit 73
before=$(head -c 37 /proc/sys/kernel/random/boot_id)
inventory=$(cmd package list packages --user 0) || exit 73
test "${#inventory}" -le 524288 && test -n "$inventory" || exit 73
check && test "$(head -c 37 /proc/sys/kernel/random/boot_id)" = "$before" || exit 73
printf 'bootId=%s\npackage-list-v1\n%s\nend\n' "$before" "$inventory"
"#;

fn package_list_body(result: &adb::BinaryCommandResult) -> Result<String, String> {
    let invalid = || "bounded system package list unavailable or invalid".to_string();
    if !result.success
        || result.exit_code != Some(0)
        || result.stdout.len() > 524416
        || !result.stderr.is_empty()
    {
        return Err(invalid());
    }
    let body = std::str::from_utf8(&result.stdout).map_err(|_| invalid())?;
    let lines: Vec<_> = body.lines().collect();
    if !body.ends_with('\n')
        || body.contains('\r')
        || lines.len() < 4
        || lines.len() > 8195
        || lines[0]
            .strip_prefix("bootId=")
            .is_none_or(|id| !canonical_boot(id))
        || lines[1] != "package-list-v1"
        || lines.last() != Some(&"end")
    {
        return Err(invalid());
    }
    let mut packages = std::collections::HashSet::new();
    for row in &lines[2..lines.len() - 1] {
        let package = row.strip_prefix("package:").ok_or_else(invalid)?;
        if package.is_empty()
            || (package != "android" && !package.contains('.'))
            || !package
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'.')
            || !packages.insert(package)
        {
            return Err(invalid());
        }
    }
    Ok(body.to_string())
}

fn package_inventory_body(result: &adb::BinaryCommandResult) -> Result<String, String> {
    let invalid = || "bounded package inventory unavailable or invalid".to_string();
    if !result.success
        || result.exit_code != Some(0)
        || result.stdout.len() > 4 * 1024 * 1024 + 128
        || result.stderr.len() > 8192
    {
        return Err(invalid());
    }
    let body = std::str::from_utf8(&result.stdout).map_err(|_| invalid())?;
    let lines: Vec<_> = body.lines().collect();
    if !body.ends_with('\n')
        || body.contains('\r')
        || lines.len() < 4
        || lines.len() > 65539
        || lines[0]
            .strip_prefix("bootId=")
            .is_none_or(|id| !canonical_boot(id))
        || lines[1] != "package-inventory-v1"
        || lines.last() != Some(&"end")
    {
        return Err(invalid());
    }
    let mut previous = "";
    for row in &lines[2..lines.len() - 1] {
        let (package, process) = row.split_once('\t').ok_or_else(invalid)?;
        if *row <= previous
            || package.is_empty()
            || process.is_empty()
            || process.len() > 200
            || (package != "android" && !package.contains('.'))
            || !package
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'.')
            || !process
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_.:-".contains(&c))
        {
            return Err(invalid());
        }
        previous = row;
    }
    Ok(body.to_string())
}

fn fixture_state_body(result: &adb::BinaryCommandResult) -> Result<String, String> {
    if !result.success
        || result.exit_code != Some(0)
        || !result.stderr.is_empty()
        || result.stdout.len() > FIXTURE_INVENTORY_LIMIT
    {
        return Err("bounded package-manager fixture observation failed".into());
    }
    let body =
        std::str::from_utf8(&result.stdout).map_err(|_| "fixture observation is not UTF-8")?;
    let invalid = "fixture observation framing differs";
    let (boot, rows) = body
        .strip_prefix(FIXTURE_INVENTORY_PREFIX)
        .and_then(|inventory| inventory.split_once('\n'))
        .filter(|(boot, _)| canonical_boot(boot))
        .ok_or(invalid)?;
    if !body.ends_with('\n') {
        return Err(invalid.into());
    }

    let mut packages = std::collections::HashSet::new();
    for row in rows.split_terminator('\n') {
        let package = row.strip_prefix("package:").ok_or(invalid)?;
        if !package.contains(FIXTURE_PACKAGE)
            || !package.split('.').all(|part| {
                !part.is_empty() && part.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
            })
            || !packages.insert(package)
        {
            return Err(invalid.into());
        }
    }
    let state = if packages.contains(FIXTURE_PACKAGE) {
        "present"
    } else {
        "absent"
    };
    Ok(format!(
        "fixture-state-v1\nbootId={boot}\npackage={FIXTURE_PACKAGE}\nstate={state}\n"
    ))
}

const LOCALE_OBSERVATION: &str = r#"set -eu
check() { test "$(getprop ro.kernel.qemu)" = 1 && test "$(id -u)" = 0 && test "$(getenforce)" = Enforcing && test "$(getprop sys.boot_completed)" = 1; }
check || exit 73
before=$(head -c 37 /proc/sys/kernel/random/boot_id)
configuration=$(am get-config) || exit 73
test "${#configuration}" -le 8192 || exit 73
check && test "$(head -c 37 /proc/sys/kernel/random/boot_id)" = "$before" || exit 73
printf 'locale-observation-v1\nbootId=%s\n%s\n' "$before" "$configuration"
"#;

const OPEN_SECONDARY_LAUNCHER: &str = r#"set -eu
check() { test "$(getprop ro.kernel.qemu)" = 1 && test "$(id -u)" = 0 && test "$(getenforce)" = Enforcing && test "$(getprop sys.boot_completed)" = 1; }
check || exit 73
boot=$(head -c 37 /proc/sys/kernel/random/boot_id)
am start -W --display 1 -n com.qinggan.app.launcher/com.qinggan.secondlauncher.activity.AllAppActivity >/dev/null || exit 73
pid=$(pidof com.qinggan.app.launcher)
case "$pid" in ''|0|*[!0-9]*) exit 73;; esac
identity() {
  test "$(head -c 256 /proc/$pid/cmdline | tr '\000' '\n')" = com.qinggan.app.launcher || exit 73
  record=$(cat /proc/$pid/stat) || exit 73
  printf '%s\n' "$record" | sed 's/.*) //' | awk '{print $20}'
}
start=$(identity)
case "$start" in ''|0|*[!0-9]*) exit 73;; esac
attempt=0
while :; do
  check && test "$(head -c 37 /proc/sys/kernel/random/boot_id)" = "$boot" || exit 73
  windows=$(dumpsys window windows | head -c 262145)
  test "${#windows}" -le 262144 || exit 73
  if proof=$(printf '%s\n' "$windows" | awk -v pid="$pid" '
    function finish() { if (target && display && surface && screen && owner == pid) { found++; proof=token } }
    /^[[:space:]]*Window #[0-9]+ Window\{/ { finish(); target=($0 ~ / u0 com[.]qinggan[.]app[.]launcher\/com[.]qinggan[.]secondlauncher[.]activity[.]AllAppActivity\}:/); display=0; surface=0; screen=0; owner=""; token=$0; sub(/^.*Window\{/, "", token); sub(/ .*/, "", token) }
    target && /mSession=Session\{/ { owner=$0; sub(/^.*mSession=Session\{[^ ]+ /, "", owner); sub(/:.*/, "", owner) }
    target && /mDisplayId=1([ ;]|$)/ { display=1 }
    target && /mHasSurface=true/ { surface=1 }
    target && /isOnScreen=true/ { screen=1 }
    END { finish(); if (found == 1) print proof; exit (found != 1) }
  '); then break; fi
  attempt=$((attempt+1)); test "$attempt" -lt 30 || exit 73
  sleep 0.2
done
check && test "$(head -c 37 /proc/sys/kernel/random/boot_id)" = "$boot" || exit 73
test "$(identity)" = "$start" && test "$(pidof com.qinggan.app.launcher)" = "$pid" || exit 73
case "$proof" in ''|*[!0-9a-f]*) exit 73;; esac
printf 'bootId=%s\npid=%s\nstarttime=%s\nwindowToken=%s\ndisplayId=1\ncomponent=com.qinggan.app.launcher/com.qinggan.secondlauncher.activity.AllAppActivity\nvisible=true\nenforcing=Enforcing\n' "$boot" "$pid" "$start" "$proof"
"#;

pub(crate) const GUARD: &str = "test \"$(getprop ro.kernel.qemu)\" = 1 && test \"$(getenforce)\" = Enforcing && test \"$(id -u)\" = 0 && printf 'voboost-emulator-enforcing-root-v1\\n'";
fn snapshot_operation(sdk: &str) -> Result<AdbOperation, String> {
    let value = sdk
        .strip_suffix('\n')
        .ok_or("emulator SDK observation is not canonical")?;
    let parsed = value
        .parse::<u32>()
        .map_err(|_| "emulator SDK observation is invalid")?;
    if value != parsed.to_string() || !(1..=100).contains(&parsed) {
        return Err("emulator SDK observation is unsupported".into());
    }
    Ok(if parsed == 28 || parsed == 30 {
        AdbOperation::EmulatorCheck(Request::Snapshot)
    } else {
        AdbOperation::EmulatorLegacySnapshot
    })
}

// Script bytes travel through bounded stdin, never through platform argv.
pub(crate) const OBSERVATION_INPUT_LIMIT: usize = 128 * 1024;

pub(crate) fn observation_input(operation: &AdbOperation) -> Result<Option<Vec<u8>>, String> {
    let AdbOperation::EmulatorCheck(request) = operation else {
        return Ok(None);
    };
    if !matches!(
        request,
        Request::Snapshot
            | Request::FixtureClassification {}
            | Request::PackageInventory {}
            | Request::AnrServerStack {}
            | Request::Tap { .. }
            | Request::TboxBurst { .. }
            | Request::Swipe { .. }
            | Request::Drag { .. }
    ) {
        return Ok(None);
    }
    request.validate()?;
    let mut script = request.args().pop().ok_or("missing observation script")?;
    // Never let child commands consume the shell's script input stream.
    script.push('\n');
    if script.len() > OBSERVATION_INPUT_LIMIT {
        return Err("observation input exceeds bound".into());
    }
    Ok(Some(script.into_bytes()))
}

fn window_snapshot_script() -> Result<String, String> {
    use base64ct::{Base64, Encoding};
    use sha2::{Digest, Sha256};
    let bytes = include_bytes!(concat!(env!("OUT_DIR"), "/helper.jar"));
    let provenance: serde_json::Value =
        serde_json::from_slice(include_bytes!(concat!(env!("OUT_DIR"), "/provenance.json")))
            .map_err(|_| "embedded observation provenance is invalid")?;
    let digest = hex::encode(Sha256::digest(bytes));
    if provenance["schema"] != 1
        || provenance["minApi"] != 28
        || provenance["compileApi"] != 34
        || provenance["entrypoint"] != "ru.voboost.installer.observation.Main"
        || provenance["size"].as_u64() != Some(bytes.len() as u64)
        || provenance["sha256"] != digest
    {
        return Err("embedded observation provenance differs".into());
    }
    if digest != env!("VOBOOST_OBSERVATION_SHA256") || bytes.len() > 32 * 1024 {
        return Err("embedded observation helper identity or size differs".into());
    }
    let compact = include_str!("ui_snapshot.sh")
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n");
    let script = compact
        .replace("__HELPER_BASE64__", &Base64::encode_string(bytes))
        .replace("__HELPER_SIZE__", &bytes.len().to_string())
        .replace("__HELPER_SHA256__", &digest);
    if script.len() > OBSERVATION_INPUT_LIMIT {
        return Err("embedded observation script exceeds bounded input".into());
    }
    Ok(script)
}

// Legacy SDKs retain the exact identity-guarded null-root recovery contract.
pub(crate) const UI_SNAPSHOT: &str = r#"umask 077
stage=reserve
d=$(mktemp -d /data/local/tmp/voboost-ui.XXXXXXXX) || { printf 'ui-capture stage=reserve exit=71\n' >&2; exit 71; }
dump_status=not-run
attempt=1
# Recovery context is deliberately limited to the observed OEM window grammar.
context() {
    test "$(getprop ro.kernel.qemu)" = 1 && test "$(getenforce)" = Enforcing && test "$(id -u)" = 0 || return 1
    boot=$(cat /proc/sys/kernel/random/boot_id) || return 1
    printf '%s\n' "$boot" | grep -Eq '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$' || return 1
    dumpsys window windows >"$d/window" 2>/dev/null || return 1
    test "$(wc -c <"$d/window")" -le 262144 || return 1
    focus=$(sed -n 's/^  mCurrentFocus=\(Window{[0-9a-f][0-9a-f]* u0 com[.]qinggan[.]app[.]setting\/com[.]qinggan[.]app[.]setting[.]activity[.]MainActivity}\)$/\1/p' "$d/window")
    test -n "$focus" && test "$(printf '%s\n' "$focus" | wc -l)" -eq 1 || return 1
    owner=$(awk -v focus="$focus" '
        /^  Window #[0-9]+ Window\{/ { matched = index($0, focus ":") > 0 }
        matched && /mSession=Session\{/ {
            line=$0; sub(/^.*mSession=Session\{[0-9a-f]+ /, "", line)
            sub(/:.*$/, "", line); print line
        }' "$d/window")
    case "$owner" in ''|*[!0-9]*) return 1;; esac
    test "$(pidof com.qinggan.app.setting)" = "$owner" || return 1
    test "$(cat /proc/$owner/cmdline | tr '\000' '\n')" = com.qinggan.app.setting || return 1
    stat=$(cat /proc/$owner/stat) || return 1
    test "${stat%% *}" = "$owner" || return 1
    # Field 22 follows the final comm closing parenthesis, even with spaces or ).
    rest=${stat##*) }
    test "$rest" != "$stat" || return 1
    start=$(printf '%s\n' "$rest" | awk 'NF >= 20 {print $20}')
    case "$start" in ''|*[!0-9]*) return 1;; esac
    printf '%s|%s|%s|%s\n' "$boot" "$focus" "$owner" "$start"
}
log_attempt() {
    printf 'ui-capture attempt=%s stage=%s exit=%s dump_exit=%s xml_type=%s xml_bytes=%s\n' "$1" "$5" "$6" "$2" "$3" "$4" >&2
    if test -f "$d/log.$1" && test ! -L "$d/log.$1"; then
        printf 'ui-capture dump_log_bytes=%s retained_limit=4096\n' "$(wc -c <"$d/log.$1" | tr -d '[:space:]')" >&2
        head -c 4096 "$d/log.$1" | sed "s@$d@[private-ui-dir]@g" >&2
        printf '\n' >&2
    fi
}
finish() {
    capture_status=$?
    trap - EXIT HUP INT TERM
    xml_type=missing
    xml_bytes=0
    if test -L "$d/ui.xml"; then xml_type=symlink
    elif test -f "$d/ui.xml"; then xml_type=regular; xml_bytes=$(wc -c <"$d/ui.xml" | tr -d '[:space:]')
    elif test -e "$d/ui.xml"; then xml_type=other; fi
    printf 'ui-capture stage=%s exit=%s dump_exit=%s xml_type=%s xml_bytes=%s\n' "$stage" "$capture_status" "$dump_status" "$xml_type" "$xml_bytes" >&2
    if test "$attempt" = 2; then log_attempt 1 0 missing 0 xml-file 73; fi
    log_attempt "$attempt" "$dump_status" "$xml_type" "$xml_bytes" "$stage" "$capture_status"
    rm -f "$d/ui.xml" "$d/log.1" "$d/log.2" "$d/window"
    rmdir "$d"
    exit "$capture_status"
}
trap finish EXIT
trap 'exit 74' HUP INT TERM
before=$(context 2>/dev/null) || before=
while :; do
    stage=dump
    uiautomator dump "$d/ui.xml" >"$d/log.$attempt" 2>&1
    dump_status=$?
    test "$dump_status" = 0 || exit 72
    stage=xml-file
    if test -f "$d/ui.xml" && test ! -L "$d/ui.xml"; then break; fi
    # No generic retry: exact 58-byte observed diagnostic and absent XML only.
    test "$attempt" = 1 && test ! -e "$d/ui.xml" && test ! -L "$d/ui.xml" && test -n "$before" || exit 73
    test "$(wc -c <"$d/log.1")" -eq 58 && test "$(cat "$d/log.1")" = 'ERROR: null root node returned by UiTestAutomationBridge.' || exit 73
    stage=recovery-context
    after=$(context 2>/dev/null) && test "$after" = "$before" || exit 75
    attempt=2
done
if test "$attempt" = 2; then
    stage=recovery-context
    after=$(context 2>/dev/null) && test "$after" = "$before" || exit 75
fi
stage=read
cat "$d/ui.xml"
exit $?"#;

// Only source-owned tool diagnostics are retained; hierarchy bytes are metadata only.
fn diagnostic_epoch(value: &str) -> Option<(u64, u32)> {
    let (seconds, fraction) = value.split_once('.')?;
    if seconds.is_empty()
        || seconds.len() > 12
        || !seconds.bytes().all(|b| b.is_ascii_digit())
        || !matches!(fraction.len(), 6 | 9)
        || !fraction.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let nanos = fraction.parse::<u32>().ok()? * if fraction.len() == 6 { 1000 } else { 1 };
    Some((seconds.parse().ok()?, nanos))
}

pub(crate) fn snapshot_diagnostic(text: &str) -> String {
    let window = text.lines().find_map(|line| {
        let fields: Vec<_> = line
            .strip_prefix("ui-capture native-window ")?
            .split_whitespace()
            .collect();
        if fields.len() != 4 {
            return None;
        }
        let pid = fields[0].strip_prefix("pid=")?.parse::<u32>().ok()?;
        let mut start = diagnostic_epoch(fields[1].strip_prefix("start=")?)?;
        let end = diagnostic_epoch(fields[2].strip_prefix("end=")?)?;
        // logcat -v usec truncates nanoseconds. Compare at that stated precision.
        start.1 = start.1 / 1000 * 1000;
        (pid > 0 && start <= end).then_some((pid, start, end))
    });
    let mut retained = String::new();
    let mut xml_omitted = false;
    for line in text.lines() {
        let xml = [
            "<?xml",
            "<hierarchy",
            "<ui-snapshot",
            "<display",
            "<window",
            "<node ",
            "</node",
            "</hierarchy",
        ]
        .iter()
        .any(|token| line.contains(token));
        if xml {
            xml_omitted = true;
            continue;
        }
        if let Some(native) = line.strip_prefix("ui-native ") {
            let fields: Vec<_> = native.split_whitespace().collect();
            let accepted = window.is_some_and(|(pid, start, end)| {
                fields.len() >= 5
                    && fields[1].parse::<u32>().ok() == Some(pid)
                    && diagnostic_epoch(fields[0]).is_some_and(|at| start <= at && at <= end)
                    && matches!(
                        fields[4].trim_end_matches(':'),
                        "AndroidRuntime"
                            | "art"
                            | "vm-printf"
                            | "UiAutomation"
                            | "AccessibilityInteractionClient"
                    )
            });
            if !accepted {
                continue;
            }
        } else if line.contains('<') && !line.contains("<init>") && !line.contains("<clinit>") {
            xml_omitted = true;
            continue;
        }
        retained.push_str(line);
        retained.push('\n');
        if retained.len() >= 4096 {
            break;
        }
    }
    if !text.ends_with('\n') && retained.ends_with('\n') {
        retained.pop();
    }
    if xml_omitted {
        retained.push_str("[hierarchy content omitted]");
    }
    retained
        .chars()
        .flat_map(char::escape_default)
        .take(4096)
        .collect()
}

pub(crate) fn snapshot_metadata(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let utf8 = match std::str::from_utf8(bytes) {
        Ok(_) => "valid".to_string(),
        Err(error) => format!("invalid-at-{}", error.valid_up_to()),
    };
    let body = std::str::from_utf8(bytes).ok();
    format!(
        "bytes={} sha256={} utf8={utf8} xml_prefix={} hierarchy_suffix={}",
        bytes.len(),
        hex::encode(Sha256::digest(bytes)),
        body.is_some_and(|body| body.trim_start().starts_with("<?xml")),
        body.is_some_and(|body| body.trim_end().ends_with("</hierarchy>")),
    )
}

fn snapshot_has_platform_root(body: &str, sdk: &str) -> bool {
    let prefix = format!("<ui-snapshot schema=\"voboost-ui-windows-v1\" sdk=\"{sdk}\" scope=\"default-display\" scope-basis=\"aosp{sdk}-default-window-observer\"");
    body.trim_start()
        .strip_prefix("<?xml")
        .and_then(|xml| xml.split_once("?>"))
        .is_some_and(|(_, root)| root.trim_start().starts_with(&prefix))
}

fn snapshot_body(result: &adb::BinaryCommandResult) -> Result<&str, String> {
    let body = std::str::from_utf8(&result.stdout);
    let envelope = body.as_ref().is_ok_and(|body| {
        body.trim_start().starts_with("<?xml")
            && (body.trim_end().ends_with("</hierarchy>")
                || ((snapshot_has_platform_root(body, "28")
                    || snapshot_has_platform_root(body, "30"))
                    && body.trim_end().ends_with("</ui-snapshot>")))
    });
    // shell_v2 must keep this source-owned terminal proof off stdout.
    // A legacy merged-stream fallback cannot satisfy separate stderr admission.
    let terminal = format!(
        "ui-capture stage=read exit=0 {}_exit=0 xml_type=regular xml_bytes={}",
        if body
            .as_ref()
            .is_ok_and(|body| body.trim_end().ends_with("</ui-snapshot>"))
        {
            "helper"
        } else {
            "dump"
        },
        result.stdout.len()
    );
    let separated = result.stderr.lines().next() == Some(terminal.as_str());
    if result.success && envelope && separated {
        return Ok(body.unwrap());
    }
    let reason = if !result.success {
        "process-failed"
    } else if body.is_err() {
        "invalid-utf8"
    } else if !envelope {
        "incomplete-hierarchy"
    } else {
        "separate-stderr-proof-missing"
    };
    // A non-XML stdout can contain UiAutomator's actual failure diagnostic.
    let stdout = if result.stdout.contains(&b'<') {
        "[XML content omitted]".into()
    } else {
        snapshot_diagnostic(&String::from_utf8_lossy(&result.stdout))
    };
    Err(format!(
        "UI capture failed: reason={reason} exit={:?} {}; stdout={stdout}; stderr={}",
        result.exit_code,
        snapshot_metadata(&result.stdout),
        snapshot_diagnostic(&result.stderr)
    ))
}

fn snapshot_matches_observed_sdk(
    result: &adb::BinaryCommandResult,
    sdk: &str,
) -> Result<(), String> {
    if sdk == "28\n" || sdk == "30\n" {
        let value = sdk.trim_end();
        if !snapshot_has_platform_root(snapshot_body(result)?, value) {
            return Err("UI capture platform differs from observed SDK".into());
        }
    }
    Ok(())
}

// Recovery evidence is part of the CLI contract, independent of log filtering.
fn snapshot_receipt(
    serial: &str,
    result: &adb::BinaryCommandResult,
    stderr: &mut impl Write,
) -> Result<serde_json::Value, String> {
    let body = snapshot_body(result)?;
    if result.stderr.lines().any(|line| {
        line == "ui-capture attempt=1 stage=xml-file exit=73 dump_exit=0 xml_type=missing xml_bytes=0"
    }) && result.stderr.lines().any(|line| {
        line.starts_with("ui-capture attempt=2 stage=read exit=0 dump_exit=0 xml_type=regular xml_bytes=")
    }) {
        // Only source-owned metadata and the exact recognized diagnostic are public.
        writeln!(stderr, "ui-capture recovered attempt=1 stage=xml-file exit=73 dump_exit=0 xml_type=missing xml_bytes=0 diagnostic=ERROR: null root node returned by UiTestAutomationBridge.; attempt=2 stage=read exit=0 dump_exit=0 xml_type=regular xml_bytes={}; context=boot-pid-starttime-focus-unchanged emulator=1 uid=0 enforcing=Enforcing", result.stdout.len())
            .map_err(|_| "UI recovery evidence could not be retained on stderr".to_string())?;
    }
    Ok(json!({"schemaVersion":1,"serial":serial,"body":body}))
}

// Read one trusted descriptor without invoking native or Android service diagnostics.
// Beta1 signed inventory has 52 finite catalog targets; per-row S details are bounded at 8 KiB.
const RESIDENT_STATUS_BYTES: usize = 1024 * 1024;
const RESIDENT_STATUS_ENVELOPE_BYTES: usize = RESIDENT_STATUS_BYTES + 256;

const RESIDENT_STATUS: &str = concat!(
    include_str!("../retained_runtime.sh"),
    r#"LC_ALL=C; export LC_ALL; stage=guard; trap 'code=$?; if test "$code" -ne 0; then printf "resident-status stage=%s exit=%s\n" "$stage" "$code" >&2; fi' EXIT; test "$(getprop ro.kernel.qemu)" = 1 && test "$(id -u)" = 0 && test "$(getenforce)" = Enforcing && test "$(getprop sys.boot_completed)" = 1 || exit 73; boot=$(head -c 37 /proc/sys/kernel/random/boot_id) || exit 73; root=/data/voboost; file=$root/status.json; stage=open-inode; runtime_open 1048576 || exit 73; stage=bounded-read; status=$(head -c 1048577 <&3 && printf '.') || exit 73; status=${status%.}; test "${#status}" = "$size" || exit 73; confirm=$(head -c 1048577 /proc/$$/fd/3 && printf '.') || exit 73; test "$confirm" = "$status." || exit 73; runtime_confirm || exit 73; exec 3<&-; stage=boot-fence; after=$(head -c 37 /proc/sys/kernel/random/boot_id) || exit 73; test "$boot" = "$after" && test "$(getenforce)" = Enforcing && test "$(getprop sys.boot_completed)" = 1 || exit 73; printf 'bootCompleted=1\nbootId=%s\nenforcing=Enforcing\nbootIdAfter=%s\nresident-status:\n/data/voboost/status.json\n%s\n' "$boot" "$after" "$status""#
);

fn resident_status_body(result: &adb::BinaryCommandResult) -> Result<String, String> {
    if !result.success || result.exit_code != Some(0) || !result.stderr.is_empty() {
        let stderr: String = result.stderr.chars().take(1024).collect();
        return Err(format!(
            "resident status capture failed: exit={:?}; stderr_bytes={}; stderr={stderr}",
            result.exit_code,
            result.stderr.len()
        ));
    }
    let body = std::str::from_utf8(&result.stdout).map_err(|_| "resident status is not UTF-8")?;
    if body.len() > RESIDENT_STATUS_ENVELOPE_BYTES {
        return Err("resident status byte envelope differs".into());
    }
    let mut lines = body.splitn(7, '\n');
    if lines.next() != Some("bootCompleted=1") {
        return Err("resident status boot is incomplete".into());
    }
    let boot = lines
        .next()
        .and_then(|line| line.strip_prefix("bootId="))
        .ok_or("resident status boot missing")?;
    // Reuse the mandatory UUID validator without changing its accepted contract.
    validate_boot_observation(&format!(
        "bootCompleted=1\nbootId={boot}\nenforcing=Enforcing\noperation:\n"
    ))?;
    if lines.next() != Some("enforcing=Enforcing")
        || lines.next() != Some(format!("bootIdAfter={boot}").as_str())
        || lines.next() != Some("resident-status:")
        || lines.next() != Some("/data/voboost/status.json")
    {
        return Err("resident status same-boot envelope differs".into());
    }
    let status = lines
        .next()
        .and_then(|value| value.strip_suffix('\n'))
        .ok_or("resident status section incomplete")?;
    if status.is_empty() || status.len() > RESIDENT_STATUS_BYTES || !status.ends_with('\n') {
        return Err("resident status document envelope differs".into());
    }
    crate::product_core::validate_unique_json_object(status.as_bytes())?;
    Ok(body.to_owned())
}

// Mandatory reads have a fixed byte budget and no service/forensic dependencies.
const BOOT_OBSERVATION: &str = r#"test "$(getprop ro.kernel.qemu)" = 1 || { printf 'boot-observation guard failed: identity\n' >&2; exit 73; }; test "$(id -u)" = 0 || { printf 'boot-observation guard failed: root\n' >&2; exit 73; }; printf 'bootCompleted='; getprop sys.boot_completed || exit 73; printf 'bootId='; head -c 37 /proc/sys/kernel/random/boot_id || exit 73; printf 'enforcing='; getenforce || exit 73; printf 'operation:\n'; if test -L /data/voboost/operation.json; then exit 73; elif test -e /data/voboost/operation.json; then test -f /data/voboost/operation.json && head -c 16385 /data/voboost/operation.json || exit 73; fi"#;

fn validate_secondary_launcher(body: &str) -> Result<(), String> {
    let boot = body
        .strip_prefix("bootId=")
        .and_then(|s| s.split_once('\n'))
        .ok_or("secondary launcher boot receipt missing")?;
    let mut identity = boot.1.splitn(4, '\n');
    for prefix in ["pid=", "starttime="] {
        let value = identity
            .next()
            .and_then(|s| s.strip_prefix(prefix))
            .ok_or("secondary launcher process receipt missing")?;
        if value.is_empty()
            || value.starts_with('0')
            || value.len() > 20
            || !value.bytes().all(|b| b.is_ascii_digit())
        {
            return Err("secondary launcher process receipt differs".into());
        }
    }
    let token = identity
        .next()
        .and_then(|s| s.strip_prefix("windowToken="))
        .ok_or("secondary launcher window receipt missing")?;
    if token.is_empty()
        || token.len() > 16
        || !token
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err("secondary launcher window receipt differs".into());
    }
    let suffix = identity
        .next()
        .ok_or("secondary launcher window receipt incomplete")?;
    if boot.0.len() != 36 || !boot.0.bytes().enumerate().all(|(i, b)| {
        if matches!(i, 8 | 13 | 18 | 23) { b == b'-' } else { b.is_ascii_digit() || (b'a'..=b'f').contains(&b) }
    }) || suffix != "displayId=1\ncomponent=com.qinggan.app.launcher/com.qinggan.secondlauncher.activity.AllAppActivity\nvisible=true\nenforcing=Enforcing\n" {
        return Err("secondary launcher identity receipt differs".into());
    }
    Ok(())
}

fn validate_boot_observation(body: &str) -> Result<(), String> {
    if body.len() > 16640 {
        return Err("boot observation byte envelope differs".into());
    }
    let mut lines = body.splitn(5, '\n');
    if !matches!(
        lines.next(),
        Some("bootCompleted=" | "bootCompleted=0" | "bootCompleted=1")
    ) {
        return Err("boot completion observation malformed".into());
    }
    let boot = lines
        .next()
        .and_then(|s| s.strip_prefix("bootId="))
        .ok_or("boot identity observation missing")?;
    if boot.len() != 36
        || !boot.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_digit() || (b'a'..=b'f').contains(&b)
            }
        })
    {
        return Err("boot identity observation malformed".into());
    }
    if !matches!(
        lines.next(),
        Some("enforcing=Enforcing" | "enforcing=Permissive")
    ) || lines.next() != Some("operation:")
    {
        return Err("boot Enforcing observation malformed".into());
    }
    let operation = lines.next().ok_or("boot operation envelope missing")?;
    if !operation.is_empty() {
        crate::device_core::active_operation(operation.as_bytes())?;
    }
    Ok(())
}

fn boot_observation_failure(result: &adb::BinaryCommandResult) -> String {
    let stdout_kind = if result.stdout.is_empty() {
        "empty"
    } else if result.stdout.starts_with(b"bootCompleted=") {
        "boot-prefix"
    } else if result.stdout.starts_with(b"error:") || result.stdout.starts_with(b"adb:") {
        "transport-diagnostic"
    } else if std::str::from_utf8(&result.stdout).is_err() {
        "invalid-utf8"
    } else {
        "unrecognized"
    };
    // Only exact source-owned or fixed transport messages may be public.
    // Unknown output may contain argv, operation documents or capability tokens.
    let stderr = match result.stderr.as_str() {
        "" => "[empty]",
        "error: closed\n" => "error: closed",
        "error: device offline\n" | "adb: device offline\n" => "error: device offline",
        "error: no devices/emulators found\n" => "error: no devices/emulators found",
        "boot-observation guard failed: identity\n" => "boot-observation guard failed: identity",
        "boot-observation guard failed: root\n" => "boot-observation guard failed: root",
        _ => "[unrecognized stderr omitted]",
    };
    format!("boot-observation process failed: exit={:?} stdout_bytes={} stdout_kind={stdout_kind} stderr_bytes={} stdout_sha256={} stderr_sha256={} stderr={stderr}", result.exit_code, result.stdout.len(), result.stderr.len(), hex::encode(Sha256::digest(&result.stdout)), hex::encode(Sha256::digest(result.stderr.as_bytes())))
}

fn boot_observation_body(
    result: &adb::BinaryCommandResult,
    stderr: &mut impl Write,
) -> Result<String, String> {
    if !result.success {
        if result.exit_code == Some(73)
            && result.stdout.is_empty()
            && result.stderr.as_bytes() == b"boot-observation guard failed: root\n"
        {
            writeln!(stderr, "boot-observation failure reason=guard-root remote_exit=73 stdout_bytes=0 stderr_bytes=36")
                .map_err(|_| "boot guard diagnostic write failed".to_string())?;
            return Err("boot observation guard rejected: root".into());
        }
        return Err(boot_observation_failure(result));
    }
    let body =
        String::from_utf8(result.stdout.clone()).map_err(|_| "emulator capture is not UTF-8")?;
    validate_boot_observation_with_diagnostic(&body, stderr)?;
    Ok(body)
}

fn validate_boot_observation_with_diagnostic(
    body: &str,
    stderr: &mut impl Write,
) -> Result<(), String> {
    let error = match validate_boot_observation(body) {
        Ok(()) => return Ok(()),
        Err(error) => error,
    };
    let bytes = body.as_bytes();
    let newline = bytes.iter().position(|byte| *byte == b'\n');
    let first = &bytes[..newline.unwrap_or(bytes.len())];
    let sample = &first[..first.len().min(64)];
    writeln!(stderr, "boot-observation rejected stdout_bytes={} first_line_bytes={} first_line_lf={} expected_prefix={} sample_bytes={} sample_truncated={} sample_cr={} sample_nul={} sample_esc={} sample_non_ascii={}",
        bytes.len(), first.len(), newline.is_some(), first.starts_with(b"bootCompleted="),
        sample.len(), first.len() > sample.len(),
        sample.iter().filter(|byte| **byte == b'\r').count(),
        sample.iter().filter(|byte| **byte == 0).count(),
        sample.iter().filter(|byte| **byte == 0x1b).count(),
        sample.iter().filter(|byte| !byte.is_ascii()).count())
        .map_err(|_| "boot rejection diagnostic write failed".to_string())?;
    Err(error)
}

const INSPECT: &str = concat!(
    "id -Z; printf 'bootCompleted='; getprop sys.boot_completed; printf 'bootId='; cat /proc/sys/kernel/random/boot_id; printf 'enforcing='; getenforce; printf '\\nprocesses:\\n'; ps -A -o PID,NAME | awk 'NR==1 || $2 ~ /^voboost/ || $2 ~ /^ru[.]voboost/'; printf '\\ncontexts:\\n'; for p in /data/local/tmp /data/voboost /data/voboost/voboost-install /data/voboost/voboost-selinux /data/voboost/voboost-daemon /data/voboost/voboost-inject /system/bin/secilc /vendor/etc/selinux /vendor/etc/selinux/precompiled_sepolicy /vendor/etc/selinux/precompiled_sepolicy.plat_and_mapping.sha256 /sys/fs/selinux/policyvers /sys/fs/selinux/policy; do if test -e \"$p\"; then ls -ldZ \"$p\"; fi; done; printf '\\nboot-policy-inputs:\\n'; for p in /sys/fs/selinux/policyvers /vendor/etc/selinux/plat_sepolicy_vers.txt /system/etc/selinux/plat_and_mapping_sepolicy.cil.sha256 /system/etc/selinux/plat_sepolicy_and_mapping.sha256; do printf '%s\\n' \"$p\"; if test -e \"$p\"; then ls -ldZ \"$p\"; head -c 512 \"$p\" 2>&1; printf '\\n'; fi; done; printf '\\nmounts:\\n'; cat /proc/mounts; printf '\\noperation:\\n'; if test -f /data/voboost/operation.json; then cat /data/voboost/operation.json; fi; printf '\\nplan:\\n'; if test -f /data/voboost/agents.json; then cat /data/voboost/agents.json; fi; printf '\\nselinux-denials:\\n'; dmesg 2>/dev/null | grep 'avc:' | tail -100",
    r#"; printf '\nnative-uninstall-diag:\n'; for p in /data/voboost/recovery/*; do n=${p##*/}; case $n in *[!0-9a-f]*|'') continue;; esac; test ${#n} = 64 && test -d "$p" && test ! -L "$p" || continue; printf '%s\n' "$n"; for f in diag.log failure.txt; do if test -f "$p/$f" && test ! -L "$p/$f"; then tail -24 "$p/$f" 2>&1; fi; done; done"#,
    r#"; printf '\ndata-parent-and-residue:\n'; ls -ldZ /data /data/voboost 2>&1; ls -laZ /data/voboost 2>&1; printf '\nraw-kernel-tail:\n'; dmesg 2>&1 | tail -32"#,
    r#"; printf '\nresident-status:\n'; for p in /data/voboost/status.json /data/voboost/uninstall/policy.meta.json; do if test -f "$p" && test ! -L "$p"; then printf '%s\n' "$p"; if test "$p" = /data/voboost/status.json; then head -c 1048577 "$p" 2>&1; else head -c 16384 "$p" 2>&1; fi; printf '\n'; fi; done"#,
    r#"; printf '\noem-agent-targets:\n'; for p in com.qinggan.systemservice com.qinggan.app.qgime com.qinggan.app.launcher com.qinggan.app.vehiclesetting; do printf '%s\n' "$p"; pm path "$p" 2>&1; done; "#,
    include_str!("inspect-oem-processes.sh"),
    include_str!("inspect-current-process-identities.sh"),
    r#"printf '\nandroid-art-fatal-context:\n'; printf 'retention=latest-512-filtered-rows; partial-prefix=possible; correlate-pid-and-boot\n'; logcat -b main -b system -d -t 512 'art:F' 'libc:F' '*:S' 2>&1 | tail -c 16384; printf '\nandroid-foreground-transitions:\n'; printf 'retention=latest-1024-filtered-rows; boot-correlate; system-and-event-buffers\n'; logcat -b main -b system -d -v threadtime -t 1024 'ActivityManager:I' 'ActivityTaskManager:I' 'AndroidRuntime:E' 'InputDispatcher:W' '*:S' 2>&1 | tail -c 32768; logcat -b events -d -v threadtime -t 1024 'am_create_activity:I' 'am_resume_activity:I' 'am_pause_activity:I' 'am_finish_activity:I' 'am_crash:I' 'am_proc_died:I' 'wm_task_moved:I' '*:S' 2>&1 | tail -c 32768; printf '\nandroid-crash-tail:\n'; logcat -b crash -d -t 512 2>&1 | head -c 262144"#,
    r#"; printf '\nprofile-inputs:\n'; for p in ro.product.board ro.board.platform ro.hardware ro.build.product_3rdparty ro.build.product ro.product.device ro.product.locale persist.sys.qg.powertrain; do printf '%s=' "$p"; getprop "$p"; done; printf '\nroot-vehicle-profile:\n'; if test -f /data/voboost/vehicle.json && test ! -L /data/voboost/vehicle.json; then head -c 4096 /data/voboost/vehicle.json; printf '\n'; fi"#,
    r#"; printf '\nactivity-focus:\n'; dumpsys activity activities | grep -E 'mResumedActivity|mFocusedActivity|mDisplayId|Display #|com.qinggan.app.setting' | tail -80; printf '\nwindow-focus:\n'; dumpsys window windows | grep -E 'mCurrentFocus|mFocusedApp|mDisplayId|com.qinggan.app.setting|isOnScreen|mViewVisibility' | tail -120"#,
    r#"; printf '\nandroid-boot-errors:\n'; logcat -b main -b system -d -t 128 '*:E' 2>&1; printf '\ndisplay-power:\n'; dumpsys power | grep -E 'mWakefulness=|Display Power|mInteractive=|mScreenBrightness' | head -16"#,
    r#"; printf '\ncritical-thread-state:\n'; for name in com.qinggan.app.launcher com.qinggan.systemservice com.qinggan.app.setting; do printf 'target=%s\n' "$name"; pid=$(pidof "$name"); case "$pid" in ''|*[!0-9]*) printf 'unavailable: no single pid\n'; continue;; esac; test "$(head -c 128 /proc/$pid/cmdline | tr '\000' '\n')" = "$name" || { printf 'unavailable: identity differs\n'; continue; }; grep -E '^(Name|State|TracerPid|Uid|Threads|SigPnd|ShdPnd):' /proc/$pid/status 2>&1; printf 'main-native-stack:\n'; head -c 8192 /proc/$pid/task/$pid/stack 2>&1; printf '\ncritical-library-maps:\n'; grep -E '(/system/lib64/(libart|libc|libdl|libandroidfw|libandroid_runtime)[.]so|/system/bin/linker64|/data/voboost/lib(implant|lsplant)[^ ]*[.]so|\[stack\])$' /proc/$pid/maps 2>&1 | head -c 16384; printf '\nprocess-maps:\n'; head -c 65536 /proc/$pid/maps 2>&1; printf '\n'; count=0; for task in /proc/$pid/task/[0-9]*; do test -d "$task" || continue; count=$((count+1)); test "$count" -le 48 || break; printf 'tid=%s ' "${task##*/}"; head -c 64 "$task/comm" 2>&1; grep -E '^(State|TracerPid):' "$task/status" 2>&1; printf 'wchan='; head -c 128 "$task/wchan" 2>&1; printf '\n'; done; done"#,
    r#"; printf '\ninstall-handoff:\n'; for property in init.svc.voboost-install init.svc.voboost-daemon init.svc.voboost-inject init.svc_debug_pid.voboost-install; do printf '%s=' "$property"; getprop "$property"; done; for dir in /data/voboost/recovery/*; do name=${dir##*/}; case $name in *[!0-9a-f]*|'') continue;; esac; test ${#name} = 64 && test -d "$dir" && test ! -L "$dir" || continue; printf 'transaction=%s\n' "$name"; for name in generation-ack.json install-journal.json; do if test -f "$dir/$name" && test ! -L "$dir/$name"; then printf '%s\n' "$name"; head -c 4096 "$dir/$name" 2>&1; printf '\n'; fi; done; done"#,
    r#"; printf '\nbinder-kernel-errors:\n'; dmesg 2>&1 | grep -E 'binder|BR_FAILED_REPLY|bad transaction stack' | tail -64; printf '\nbinder-failed-transactions:\n'; for file in /sys/kernel/debug/binder/failed_transaction_log /dev/binderfs/binder_logs/failed_transaction_log; do if test -r "$file"; then printf '%s\n' "$file"; head -c 16384 "$file"; fi; done"#,
    r#"; printf '\nbinder-pending-transactions:\n'; for file in /sys/kernel/debug/binder/transactions /dev/binderfs/binder_logs/transactions; do if test -r "$file"; then printf '%s\n' "$file"; head -c 24576 "$file"; fi; done; pid=$(pidof com.qinggan.app.launcher); case "$pid" in ''|*[!0-9]*) printf 'launcher-binder-proc unavailable\n';; *) for file in /sys/kernel/debug/binder/proc/$pid /dev/binderfs/binder_logs/proc/$pid; do if test -r "$file"; then printf '%s\n' "$file"; head -c 24576 "$file"; fi; done;; esac"#,
    include_str!("anr-inspect.sh"),
    "true",
    include_str!("home-art-inspect.sh"),
    r#"printf '\naccessibility-state:\n'; printf 'retention=first-65536-bytes; dumpsys-timeout-seconds=2; helper-service-visible-only-while-connected\n'; dumpsys -t 2 accessibility 2>&1 | head -c 65536; printf '\n'"#
);

fn emulator_serial(value: &str) -> bool {
    crate::device_core::emulator_serial(value)
}

pub(crate) async fn run(
    app: AppHandle,
    request_path: std::path::PathBuf,
    requested: Option<String>,
) -> ! {
    let result = execute(&app, &request_path, requested).await;
    match result {
        Ok(value) => {
            println!("{value}");
            std::process::exit(0);
        }
        Err(error) => {
            crate::utils::logger::error(&format!("Emulator acceptance failed: {error}"));
            std::process::exit(1);
        }
    }
}

pub(crate) async fn admit_install_acceptance(
    app: &AppHandle,
    serial: &DeviceSerial,
) -> Result<(), String> {
    if !emulator_serial(serial.as_str())
        || checked(app, serial, AdbOperation::EmulatorIdentity).await?
            != "voboost-emulator-enforcing-v1\n"
    {
        return Err("install acceptance requires canonical emulator and Enforcing".into());
    }
    Ok(())
}

async fn checked(
    app: &AppHandle,
    serial: &DeviceSerial,
    operation: AdbOperation,
) -> Result<String, String> {
    let result = adb::execute_operation(app.clone(), operation, Some(serial.clone())).await?;
    if !result.success {
        return Err(format!(
            "emulator operation failed ({:?}): {}",
            result.exit_code, result.stderr
        ));
    }
    Ok(result.stdout)
}

fn read_input(path: &Path, maximum: u64) -> Result<Vec<u8>, String> {
    let metadata = std::fs::symlink_metadata(path).map_err(|_| "acceptance input missing")?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Err("unsafe acceptance input type".into());
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    }
    let file = options
        .open(path)
        .map_err(|_| "cannot retain acceptance input")?;
    if !file
        .metadata()
        .map_err(|_| "cannot inspect retained input")?
        .is_file()
    {
        return Err("unsafe retained acceptance input".into());
    }
    let mut bytes = Vec::new();
    file.take(maximum + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "cannot read acceptance input")?;
    if bytes.is_empty() || bytes.len() as u64 > maximum {
        return Err("acceptance input byte envelope differs".into());
    }
    Ok(bytes)
}

async fn settings_uninstall_ready<F, Fut>(mut execute: F) -> Result<(), String>
where
    F: FnMut(AdbOperation) -> Fut,
    Fut: std::future::Future<Output = Result<String, String>>,
{
    execute(AdbOperation::WaitForDevice).await?;
    if execute(AdbOperation::EmulatorGuard).await? != "voboost-emulator-enforcing-root-v1\n" {
        return Err("Settings uninstall observation requires existing root and Enforcing".into());
    }
    Ok(())
}

async fn execute(
    app: &AppHandle,
    path: &Path,
    requested: Option<String>,
) -> Result<serde_json::Value, String> {
    let requested = requested
        .filter(|s| emulator_serial(s))
        .ok_or("acceptance requires one explicit canonical emulator serial")?;
    let metadata = std::fs::symlink_metadata(path).map_err(|_| "acceptance request is missing")?;
    if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.len() > 64 * 1024 {
        return Err("unsafe acceptance request file".into());
    }
    let request: Request = serde_json::from_slice(&read_input(path, 64 * 1024)?)
        .map_err(|e| format!("invalid acceptance request: {e}"))?;
    request.validate()?;
    let serial = if let Some(wait) = request.exact_transport_wait() {
        let serial = DeviceSerial::parse(requested)?;
        checked(app, &serial, wait).await?;
        serial
    } else {
        cli_runner::selected_device(app, Some(requested)).await?
    };
    // Closed captures never provision root or change a running writer's lease.
    // BootObservation checks existing root itself and reports real enforcement;
    // all other requests still require the Enforcing attestations below.
    let prepares_device = request.prepares_device();
    let _lease = if prepares_device {
        Some(cli_runner::acquire_device_lock(app, &serial)?)
    } else {
        None
    };
    if request.requires_enforcing()
        && checked(app, &serial, AdbOperation::EmulatorIdentity).await?
            != "voboost-emulator-enforcing-v1\n"
    {
        return Err("emulator identity/Enforcing attestation differs before root".into());
    }
    if prepares_device {
        checked(app, &serial, AdbOperation::Root).await?;
        checked(app, &serial, AdbOperation::WaitForDevice).await?;
    }
    if request.requires_enforcing()
        && checked(app, &serial, AdbOperation::EmulatorGuard).await?
            != "voboost-emulator-enforcing-root-v1\n"
    {
        return Err("emulator root/Enforcing attestation differs".into());
    }
    #[cfg(feature = "emulator-driver")]
    if let Request::OwnerLogExport { boot_id, directory } = &request {
        let archive = owner_log::capture(app, &serial, &request, path, directory, boot_id).await?;
        return Ok(json!({"schemaVersion":1,"serial":serial.as_str(),"body":archive}));
    }
    if request.media_fixture_admission() {
        return Ok(
            json!({"schemaVersion":1,"serial":serial.as_str(),"body":"voboost-media-fixture-admission-v1\n"}),
        );
    }
    if request.native_state_outage() {
        let stream = std::sync::Arc::new(std::sync::Mutex::new(NativeOutageStream::new(
            request.clone(),
            serial.as_str().to_string(),
        )));
        let observer = std::sync::Arc::clone(&stream);
        let result = adb::execute_native_state_outage(
            app.clone(),
            request.clone(),
            serial.clone(),
            move |line| {
                observer
                    .lock()
                    .map_err(|_| "native outage stream lock unavailable")?
                    .line(line)
            },
        )
        .await?;
        if !result.success || result.exit_code != Some(0) || !result.stderr.is_empty() {
            return Err(format!(
                "native outage failed exit={:?}: {}",
                result.exit_code,
                result.stderr.chars().take(1024).collect::<String>()
            ));
        }
        let terminal = stream
            .lock()
            .map_err(|_| "native outage stream lock unavailable")?
            .terminal
            .clone()
            .ok_or("native outage terminal missing")?;
        return Ok(
            json!({"schemaVersion":1,"serial":serial.as_str(),"phase":"closed","body":terminal}),
        );
    }
    if matches!(request, Request::FaultWindow { .. }) {
        let armed_request = request.clone();
        let armed_serial = serial.as_str().to_string();
        let result =
            adb::execute_fault_window(app.clone(), request.clone(), serial.clone(), move |line| {
                let body = fault_body(&armed_request, line, "armed")?;
                let value =
                    json!({"schemaVersion":1,"serial":armed_serial,"phase":"armed","body":body});
                let mut stdout = std::io::stdout().lock();
                writeln!(stdout, "{value}")
                    .and_then(|()| stdout.flush())
                    .map_err(|_| "diagnostic armed output failed".to_string())
            })
            .await?;
        if !result.success || result.exit_code != Some(0) || !result.stderr.is_empty() {
            return Err(format!(
                "diagnostic window failed exit={:?}: {}",
                result.exit_code,
                result.stderr.chars().take(1024).collect::<String>()
            ));
        }
        let terminal = fault_terminal(&request, &result.stdout)?;
        return Ok(
            json!({"schemaVersion":1,"serial":serial.as_str(),"phase":"closed","body":terminal}),
        );
    }
    if matches!(request, Request::UninstallNormal {}) {
        #[cfg(feature = "emulator-driver")]
        let uninstall = crate::driver_uninstall(&serial).await?;
        #[cfg(not(feature = "emulator-driver"))]
        let uninstall = super::device_workflow::uninstall_normal(app, &serial).await?;
        return Ok(json!({"schemaVersion":1,"serial":serial.as_str(),"uninstall":uninstall}));
    }
    #[cfg(feature = "emulator-driver")]
    if let Request::QnxStock {
        boot_id,
        candidate_signature,
        product_public_root,
    } = &request
    {
        #[cfg(all(target_os = "macos", voboost_native_adb))]
        return qnx_stock::observe(
            app,
            &serial,
            boot_id,
            candidate_signature,
            product_public_root,
        )
        .await;
        #[cfg(not(all(target_os = "macos", voboost_native_adb)))]
        {
            let _ = (boot_id, candidate_signature, product_public_root);
            return Err(
                "QNX stock observation requires the native macOS installer transport".into(),
            );
        }
    }
    #[cfg(feature = "emulator-driver")]
    if matches!(request, Request::AndroidStock {} | Request::AndroidStockAfterReboot {}) {
        return android_stock::observe(
            app,
            &serial,
            matches!(request, Request::AndroidStockAfterReboot {}),
        )
        .await;
    }
    if matches!(request, Request::ObserveSettingsUninstall {}) {
        let before = checked(app, &serial, AdbOperation::ReadBootId).await?;
        let authority = checked(app, &serial, AdbOperation::ReadPolicySidecarBackup).await?;
        let mut proof = crate::policy_recovery::parse(authority.as_bytes())?
            .and_then(|plan| plan.boot_policy())
            .ok_or("Settings observer requires committed pristine policy authority")?;
        let inventory = checked(app, &serial, AdbOperation::ReadBootPolicyInputs).await?;
        proof.capture_cil(inventory.as_bytes())?;
        eprintln!("settings-uninstall-observer-armed-v1");
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(600);
        loop {
            if let Ok(current) = checked(app, &serial, AdbOperation::ReadBootId).await {
                if current != before
                    && checked(app, &serial, AdbOperation::WaitBootCompleted)
                        .await
                        .is_ok_and(|ready| ready == current)
                {
                    break;
                }
            }
            if tokio::time::Instant::now() >= deadline {
                return Err("Settings uninstall new-boot deadline expired".into());
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
        settings_uninstall_ready(|operation| checked(app, &serial, operation)).await?;
        let output = checked(
            app,
            &serial,
            AdbOperation::ObserveBootPolicyUninstallAbsence(proof),
        )
        .await?;
        let receipt =
            crate::device_core::uninstall_absence_after_boot(output.as_bytes(), before.trim())?;
        return Ok(
            json!({"schemaVersion":1,"serial":serial.as_str(),"bootIdBefore":before.trim(),"absence":receipt,"enforcing":true}),
        );
    }
    if let Request::Screenshot {
        output,
        display: Display::Secondary,
        voyemu_capture: Some(context),
    } = &request
    {
        return screenshot_voyemu(app, &serial, context, output).await;
    }
    if let Request::InstallFixture { apk, package } = &request {
        let bytes = read_input(Path::new(apk), 1024 * 1024)?;
        let fixture = FixtureInstall::validate(bytes, package)?;
        let result = adb::install_emulator_fixture(app, &serial, fixture).await?;
        if !result.success {
            return Err(format!(
                "emulator fixture installation failed ({:?}): {}{}",
                result.exit_code,
                result.stderr,
                String::from_utf8_lossy(&result.stdout)
            ));
        }
        let body = String::from_utf8(result.stdout).map_err(|_| "fixture receipt is not UTF-8")?;
        return Ok(json!({"schemaVersion":1,"serial":serial.as_str(),"body":body}));
    }
    if matches!(request, Request::Reboot) {
        let before = checked(app, &serial, AdbOperation::ReadBootId).await?;
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(600);
        checked(app, &serial, AdbOperation::Reboot).await?;
        checked(app, &serial, AdbOperation::WaitForDevice).await?;
        let after = loop {
            if let Ok(current) = checked(app, &serial, AdbOperation::ReadBootId).await {
                if current != before
                    && checked(app, &serial, AdbOperation::WaitBootCompleted)
                        .await
                        .is_ok_and(|ready| ready == current)
                {
                    break current;
                }
            }
            if tokio::time::Instant::now() >= deadline {
                return Err("emulator boot completion deadline expired".into());
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        };
        checked(app, &serial, AdbOperation::Root).await?;
        checked(app, &serial, AdbOperation::WaitForDevice).await?;
        checked(app, &serial, AdbOperation::EmulatorGuard).await?;
        return Ok(
            json!({"schemaVersion":1,"serial":serial.as_str(),"bootIdBefore":before.trim(),"bootIdAfter":after.trim(),"enforcing":true}),
        );
    }
    let launcher_boot = if matches!(
        request,
        Request::LauncherPageObserve { .. }
            | Request::FixtureClassification {}
            | Request::PackageInventory {}
            | Request::PackageList {}
    ) {
        Some(checked(app, &serial, AdbOperation::ReadBootId).await?)
    } else {
        None
    };
    if matches!(
        request,
        Request::Screenshot { .. }
            | Request::Snapshot
            | Request::Inspect
            | Request::AnrServerStack {}
            | Request::BootObservation {}
            | Request::LocaleObservation {}
            | Request::FixtureState
            | Request::FixtureClassification {}
            | Request::PackageInventory {}
            | Request::PackageList {}
            | Request::ResidentStatus {}
            | Request::LauncherPageObserve { .. }
    ) {
        let observed_sdk = if matches!(request, Request::Snapshot) {
            Some(checked(app, &serial, AdbOperation::EmulatorSdk).await?)
        } else {
            None
        };
        let operation = if let Some(sdk) = observed_sdk.as_deref() {
            snapshot_operation(sdk)?
        } else {
            AdbOperation::EmulatorCheck(request.clone())
        };
        let result = adb::execute_binary_operation(
            app.clone(),
            operation,
            serial.clone(),
            if matches!(request, Request::LauncherPageObserve { .. }) {
                16384
            } else if matches!(request, Request::ResidentStatus {}) {
                RESIDENT_STATUS_ENVELOPE_BYTES
            } else if matches!(request, Request::FixtureClassification {}) {
                8192
            } else if matches!(request, Request::FixtureState) {
                FIXTURE_INVENTORY_LIMIT
            } else if matches!(request, Request::BootObservation {}) {
                16640
            } else {
                8 * 1024 * 1024
            },
        )
        .await?;
        if matches!(request, Request::Snapshot) {
            if checked(app, &serial, AdbOperation::EmulatorGuard).await?
                != "voboost-emulator-enforcing-root-v1\n"
            {
                return Err("emulator root/Enforcing attestation differs after UI capture".into());
            }
            let sdk = observed_sdk.as_deref().expect("snapshot SDK was observed");
            snapshot_matches_observed_sdk(&result, sdk)?;
            return snapshot_receipt(serial.as_str(), &result, &mut std::io::stderr());
        }
        if matches!(request, Request::AnrServerStack {})
            && checked(app, &serial, AdbOperation::EmulatorGuard).await?
                != "voboost-emulator-enforcing-root-v1\n"
        {
            return Err("emulator root/Enforcing attestation differs after ANR diagnostic".into());
        }
        if let Request::LauncherPageObserve { request_id } = &request {
            let receipt = launcher_page::receipt(&result, request_id)?;
            if checked(app, &serial, AdbOperation::EmulatorGuard).await?
                != "voboost-emulator-enforcing-root-v1\n"
            {
                return Err(
                    "emulator root/Enforcing attestation differs after launcher page observation"
                        .into(),
                );
            }
            let boot = checked(app, &serial, AdbOperation::ReadBootId).await?;
            if receipt["bootId"].as_str() != Some(boot.trim())
                || launcher_boot.as_deref().map(str::trim) != Some(boot.trim())
            {
                return Err("launcher page boot binding differs".into());
            }
            return Ok(
                json!({"schemaVersion":1,"serial":serial.as_str(),"body":String::from_utf8(result.stdout).map_err(|_| "invalid launcher page UTF-8")?}),
            );
        }
        if matches!(request, Request::ResidentStatus {}) {
            let body = resident_status_body(&result)?;
            return Ok(json!({"schemaVersion":1,"serial":serial.as_str(),"body":body}));
        }
        if matches!(request, Request::BootObservation {}) {
            let body = boot_observation_body(&result, &mut std::io::stderr())?;
            return Ok(json!({"schemaVersion":1,"serial":serial.as_str(),"body":body}));
        }
        if matches!(request, Request::PackageList {}) {
            let body = package_list_body(&result)?;
            let after = checked(app, &serial, AdbOperation::ReadBootId).await?;
            if launcher_boot.as_deref().map(str::trim) != Some(after.trim())
                || body
                    .lines()
                    .next()
                    .and_then(|line| line.strip_prefix("bootId="))
                    != Some(after.trim())
                || checked(app, &serial, AdbOperation::EmulatorGuard).await?
                    != "voboost-emulator-enforcing-root-v1\n"
            {
                return Err("package list boot/root/Enforcing binding differs".into());
            }
            return Ok(json!({"schemaVersion":1,"serial":serial.as_str(),"body":body}));
        }
        if matches!(request, Request::PackageInventory {}) {
            let body = package_inventory_body(&result)?;
            let after = checked(app, &serial, AdbOperation::ReadBootId).await?;
            if launcher_boot.as_deref().map(str::trim) != Some(after.trim())
                || body
                    .lines()
                    .next()
                    .and_then(|line| line.strip_prefix("bootId="))
                    != Some(after.trim())
                || checked(app, &serial, AdbOperation::EmulatorGuard).await?
                    != "voboost-emulator-enforcing-root-v1\n"
            {
                return Err("package inventory boot/root/Enforcing binding differs".into());
            }
            return Ok(json!({"schemaVersion":1,"serial":serial.as_str(),"body":body}));
        }
        if matches!(request, Request::FixtureClassification {}) {
            let body = fixture_classification_body(&result)?;
            let after = checked(app, &serial, AdbOperation::ReadBootId).await?;
            if launcher_boot.as_deref().map(str::trim) != Some(after.trim())
                || body
                    .lines()
                    .nth(1)
                    .and_then(|line| line.strip_prefix("bootId="))
                    != Some(after.trim())
                || checked(app, &serial, AdbOperation::EmulatorGuard).await?
                    != "voboost-emulator-enforcing-root-v1\n"
            {
                return Err("fixture classification boot/root/Enforcing binding differs".into());
            }
            return Ok(json!({"schemaVersion":1,"serial":serial.as_str(),"body":body}));
        }
        if matches!(request, Request::FixtureState) {
            let body = fixture_state_body(&result)?;
            return Ok(json!({"schemaVersion":1,"serial":serial.as_str(),"body":body}));
        }
        if matches!(request, Request::LocaleObservation {}) {
            if !result.success || result.stdout.len() > 8448 {
                return Err("bounded Android locale observation failed".into());
            }
            let body = String::from_utf8(result.stdout)
                .map_err(|_| "Android locale observation is not UTF-8")?;
            if !body.starts_with("locale-observation-v1\nbootId=")
                || !body.lines().any(|line| line.starts_with("config: "))
            {
                return Err("Android configuration locale is unavailable".into());
            }
            return Ok(json!({"schemaVersion":1,"serial":serial.as_str(),"body":body}));
        }
        if let Request::Screenshot { display, .. } = &request {
            if !result.success || !result.stdout.starts_with(b"\x89PNG\r\n\x1a\n") {
                return Err(screenshot_failure(*display, &result));
            }
        }
        if !result.success {
            return Err(format!("emulator capture failed: {}", result.stderr));
        }
        if let Request::Screenshot { output, .. } = &request {
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            options
                .open(output)
                .map_err(|_| "screenshot output already exists or is unavailable")?
                .write_all(&result.stdout)
                .map_err(|_| "cannot save screenshot")?;
            return Ok(json!({"schemaVersion":1,"serial":serial.as_str(),"png":output}));
        }
        let body = String::from_utf8(result.stdout).map_err(|_| "emulator capture is not UTF-8")?;
        match request {
            Request::Inspect
                if !body.starts_with("context=u:r:")
                    || !body.contains("\nenforcing=Enforcing\n")
                    || !body.contains("\nprocesses:\n") =>
            {
                return Err(format!(
                    "emulator diagnostics did not return an attested complete body: {}",
                    body.chars().take(4096).collect::<String>()
                ));
            }
            _ => {}
        }
        return Ok(json!({"schemaVersion":1,"serial":serial.as_str(),"body":body}));
    }
    // The resident relay may still be finishing its boot-2 startup work when
    // the driver's first acceptance poll arrives; the closed device CLI then
    // reports "acceptance relay not ready" within its own 3-second bound and
    // exits 73. The host-side transport preserves only that exit status (the
    // device diagnostic stays in the device log), so the retry trigger must
    // be the status, not the message text. The acceptance lease is 15
    // minutes, so a bounded same-request retry here (never a new attempt
    // token or decision) closes that startup race without weakening any
    // fence: every retry revalidates the receipt, the socket authority and
    // the exact request identity on the device.
    let acceptance = matches!(request, Request::InstallAcceptance { .. });
    let body = if acceptance {
        const RELAY_NOT_READY_EXIT: i32 = 73;
        const RELAY_RETRY_BUDGET: std::time::Duration = std::time::Duration::from_secs(120);
        const RELAY_RETRY_PAUSE: std::time::Duration = std::time::Duration::from_secs(2);
        let started = std::time::Instant::now();
        let mut attempts = 0u32;
        loop {
            attempts += 1;
            match checked(app, &serial, AdbOperation::EmulatorCheck(request.clone())).await {
                Ok(body) => break body,
                Err(error) if error.contains(&format!("({:?})", Some(RELAY_NOT_READY_EXIT))) => {
                    if started.elapsed() >= RELAY_RETRY_BUDGET {
                        return Err(format!("{error}; relay retry attempts={attempts}"));
                    }
                    tokio::time::sleep(RELAY_RETRY_PAUSE).await;
                }
                Err(error) => return Err(error),
            }
        }
    } else {
        checked(app, &serial, AdbOperation::EmulatorCheck(request.clone())).await?
    };
    if matches!(request, Request::OpenSecondaryLauncher {}) {
        if checked(app, &serial, AdbOperation::EmulatorGuard).await?
            != "voboost-emulator-enforcing-root-v1\n"
        {
            return Err(
                "emulator root/Enforcing attestation differs after secondary launcher open".into(),
            );
        }
        validate_secondary_launcher(&body)?;
    }
    if matches!(request, Request::InstallAcceptance { .. }) {
        install_acceptance_body(&request, &body)?;
    }
    Ok(json!({"schemaVersion":1,"serial":serial.as_str(),"body":body}))
}

#[cfg(test)]
mod tests {
    #[cfg(feature = "emulator-driver")]
    #[test]
    fn owner_log_request_is_read_only_and_takes_one_local_directory_name() {
        let mut body = json!({"action":"owner-log-export", "bootId":"12345678-1234-1234-1234-123456789abc", "directory":"logs-17"});
        let request: Request = serde_json::from_value(body.clone()).unwrap();
        assert!(request.validate().is_ok());
        assert!(request.requires_enforcing());
        assert!(!request.prepares_device());
        assert_eq!(request.args(), ["shell", "-T", "/data/voboost/voboost-daemon", "--logs"]);
        for invalid in ["../logs-17", "/logs-17", "logs-17/current", "logs-0", "logs-01"] {
            body["directory"] = invalid.into();
            assert!(serde_json::from_value::<Request>(body.clone()).unwrap().validate().is_err());
        }
        body["directory"] = "logs-17".into();
        body["bootId"] = "foreign".into();
        assert!(serde_json::from_value::<Request>(body).unwrap().validate().is_err());
    }

    #[cfg(feature = "emulator-driver")]
    #[test]
    fn frequent_read_observations_wait_for_the_exact_adb_transport() {
        for action in ["boot-observation", "locale-observation"] {
            let request: Request = serde_json::from_value(json!({"action": action})).unwrap();
            assert!(matches!(
                request.exact_transport_wait(),
                Some(AdbOperation::WaitForDevice)
            ));
        }
        for action in ["inspect", "open-settings", "reboot", "uninstall-normal"] {
            let request: Request = serde_json::from_value(json!({"action": action})).unwrap();
            assert!(request.exact_transport_wait().is_none(), "{action}");
        }
    }

    #[test]
    fn android_stock_actions_are_closed_and_host_only() {
        for action in ["android-stock", "android-stock-after-reboot"] {
            let plain = serde_json::from_value::<Request>(json!({"action": action}));
            #[cfg(feature = "emulator-driver")]
            {
                let request = plain.unwrap();
                assert!(request.requires_enforcing());
                assert!(!request.prepares_device());
                assert!(request.observes_writer());
            }
            #[cfg(not(feature = "emulator-driver"))]
            assert!(plain.is_err());
            for extra in ["bootId", "policy", "root"] {
                let mut body = json!({"action": action});
                body[extra] = true.into();
                assert!(serde_json::from_value::<Request>(body).is_err());
            }
        }
    }

    #[test]
    fn snapshot_sdk_and_scope_basis_are_matched() {
        let nested = "<?xml?><fake><ui-snapshot schema=\"voboost-ui-windows-v1\" sdk=\"30\" scope=\"default-display\" scope-basis=\"aosp30-default-window-observer\"></ui-snapshot>";
        assert!(!snapshot_has_platform_root(nested, "30"));
        for (sdk, basis, accepted) in [
            (28, "aosp28-default-window-observer", true),
            (30, "aosp30-default-window-observer", true),
            (28, "aosp30-default-window-observer", false),
            (30, "aosp28-default-window-observer", false),
            (29, "aosp30-default-window-observer", false),
        ] {
            let body = format!("<?xml version=\"1.0\"?><ui-snapshot schema=\"voboost-ui-windows-v1\" sdk=\"{sdk}\" scope=\"default-display\" scope-basis=\"{basis}\"></ui-snapshot>");
            let result = adb::BinaryCommandResult {
                success: true,
                exit_code: Some(0),
                stdout: body.as_bytes().to_vec(),
                stderr: format!(
                    "ui-capture stage=read exit=0 helper_exit=0 xml_type=regular xml_bytes={}\n",
                    body.len()
                ),
            };
            assert_eq!(
                snapshot_body(&result).is_ok(),
                accepted,
                "sdk={sdk} basis={basis}"
            );
            if accepted {
                assert!(snapshot_matches_observed_sdk(&result, &format!("{sdk}\n")).is_ok());
                let other = if sdk == 28 { "30\n" } else { "28\n" };
                assert!(snapshot_matches_observed_sdk(&result, other).is_err());
            }
        }
    }

    #[test]
    fn normal_uninstall_is_a_closed_enforcing_mutation() {
        let request: super::Request =
            serde_json::from_str(r#"{"action":"uninstall-normal"}"#).unwrap();
        assert!(request.validate().is_ok());
        assert!(!request.observes_writer());
        assert_eq!(
            request.prepares_device(),
            !cfg!(feature = "emulator-driver")
        );
        assert!(request.requires_enforcing());
        assert!(std::panic::catch_unwind(|| request.args()).is_err());
        for extra in ["path", "command", "allowEmergency"] {
            let mut value = serde_json::json!({"action":"uninstall-normal"});
            value[extra] = true.into();
            assert!(serde_json::from_value::<super::Request>(value).is_err());
        }
    }

    use super::*;
    #[test]
    fn actual_voyemu_receipt_rejects_changed_display_runtime_hash_and_malformed_png() {
        use sha2::{Digest, Sha256};
        let context = screenshot_context();
        let png = hex::decode("89504e470d0a1a0a0000000d49484452000000010000000108060000001f15c4890000000d49444154789c63f8cfc0f01f00050001ff89993d1d0000000049454e44ae426082").unwrap();
        assert_eq!(png_dimensions(&png).unwrap(), (1, 1));
        let path = Path::new("/project/screen.png");
        let report = json!({"schema":1,"command":"screenshot","profile":context.profile,
            "ok":true,"changed":false,"stage":"screenshot","code":"OK","report":{
                "profile":context.profile,"displayId":1,"width":1,"height":1,
                "pngPath":"/project/screen.png","pngSha256":hex::encode(Sha256::digest(&png)),
                "runtime":{"pid":42,"port":5562},"timestampUs":"123456",
                "capturedAt":"2026-10-12T20:00:00.000Z","rotation":0}});
        assert!(
            verify_voyemu_receipt(&serde_json::to_vec(&report).unwrap(), &context, path, &png)
                .is_ok()
        );
        for (field, value) in [
            ("displayId", json!(0)),
            ("width", json!(2)),
            ("pngSha256", json!("a".repeat(64))),
            ("timestampUs", json!("bad")),
        ] {
            let mut forged = report.clone();
            forged["report"][field] = value;
            assert!(verify_voyemu_receipt(
                &serde_json::to_vec(&forged).unwrap(),
                &context,
                path,
                &png
            )
            .is_err());
        }
        let mut forged = report.clone();
        forged["report"]["runtime"]["pid"] = json!(43);
        assert!(
            verify_voyemu_receipt(&serde_json::to_vec(&forged).unwrap(), &context, path, &png)
                .is_err()
        );
        let mut corrupt = png.clone();
        corrupt[20] ^= 1;
        assert!(png_dimensions(&corrupt).is_err());
        assert!(png_dimensions(&png[..png.len() - 1]).is_err());
        let mut trailing = png.clone();
        trailing.push(0);
        assert!(png_dimensions(&trailing).is_err());
    }

    fn screenshot_context() -> VoyemuCapture {
        VoyemuCapture {
            root: "/project/voyemu".into(),
            node: "/tools/node".into(),
            profile: "free-09-chinese-20260106-6.0.3".into(),
            runtime_pid: 42,
            runtime_port: 5562,
            node_sha256: "a".repeat(64),
            cli_sha256: "b".repeat(64),
        }
    }

    #[test]
    fn voyemu_screenshot_context_is_closed_secondary_only_and_argv_fixed() {
        let context = screenshot_context();
        assert!(context.valid());
        assert_eq!(
            context.arguments(Path::new("/project/private/screen.png")),
            vec![
                "/project/voyemu/src/cli.ts",
                "--root",
                "/project/voyemu",
                "--json",
                "screenshot",
                "free-09-chinese-20260106-6.0.3",
                "--display",
                "secondary",
                "--output",
                "/project/private/screen.png"
            ]
        );
        let request = json!({"action":"screenshot","output":"/project/out.png","display":"secondary",
            "voyemuCapture":{"root":context.root,"node":context.node,"profile":context.profile,
            "runtimePid":42,"runtimePort":5562,"nodeSha256":"a".repeat(64),"cliSha256":"b".repeat(64)}});
        let parsed: Request = serde_json::from_value(request.clone()).unwrap();
        assert!(parsed.validate().is_ok());
        let mut primary = request.clone();
        primary["display"] = json!("primary");
        assert!(serde_json::from_value::<Request>(primary)
            .unwrap()
            .validate()
            .is_err());
        for (field, value) in [
            ("runtimePort", json!(5563)),
            ("runtimePid", json!(0)),
            ("root", json!("relative")),
            ("profile", json!("../foreign")),
            ("nodeSha256", json!("A".repeat(64))),
        ] {
            let mut forged = request.clone();
            forged["voyemuCapture"][field] = value;
            assert!(serde_json::from_value::<Request>(forged)
                .unwrap()
                .validate()
                .is_err());
        }
        let mut extra = request;
        extra["voyemuCapture"]["args"] = json!(["shell"]);
        assert!(serde_json::from_value::<Request>(extra).is_err());
    }

    #[test]
    fn secondary_capture_proof_uses_same_window_authority_without_launching() {
        let script = secondary_capture_proof_script();
        assert!(!script.contains("am start"));
        for required in [
            "mDisplayId=1",
            "mHasSurface=true",
            "isOnScreen=true",
            "windowToken=%s",
            "pid=%s",
            "starttime=%s",
            "bootId=%s",
            "getenforce",
            "id -u",
        ] {
            assert!(script.contains(required));
        }
        let request = Request::SecondaryCaptureProof {};
        assert!(request.observes_writer());
        assert_eq!(request.args(), vec!["shell", "-T", "sh", "-c", &script]);
    }

    #[test]
    fn screenshot_failure_preserves_bounded_diagnostics_without_stdout() {
        let result = adb::BinaryCommandResult {
            success: true,
            exit_code: Some(0),
            stdout: b"private-raw-capture".to_vec(),
            stderr: format!("Unable to get handle for display 1\n{}", "x".repeat(600)),
        };
        let message = screenshot_failure(Display::Secondary, &result);
        let value: serde_json::Value = serde_json::from_str(
            message
                .strip_prefix("emulator screenshot failed: ")
                .unwrap(),
        )
        .unwrap();
        assert_eq!(value["display"], "secondary");
        assert_eq!(value["exitCode"], 0);
        assert_eq!(value["success"], true);
        assert_eq!(value["stdoutBytes"], 19);
        assert_eq!(value["stdoutSha256"].as_str().unwrap().len(), 64);
        assert_eq!(value["stderrSha256"].as_str().unwrap().len(), 64);
        assert_eq!(
            value["stderrPreview"].as_str().unwrap().chars().count(),
            512
        );
        assert_eq!(value["stderrPreviewTruncated"], true);
        assert!(!message.contains("private-raw-capture"));
        assert!(!message.contains('\n'));
    }

    #[test]
    fn screenshot_failure_keeps_process_failure_and_unicode_preview() {
        let result = adb::BinaryCommandResult {
            success: false,
            exit_code: Some(1),
            stdout: Vec::new(),
            stderr: "д".repeat(513),
        };
        let message = screenshot_failure(Display::Primary, &result);
        let value: serde_json::Value = serde_json::from_str(
            message
                .strip_prefix("emulator screenshot failed: ")
                .unwrap(),
        )
        .unwrap();
        assert_eq!(value["display"], "primary");
        assert_eq!(value["exitCode"], 1);
        assert_eq!(value["success"], false);
        assert_eq!(value["stdoutBytes"], 0);
        assert_eq!(value["stderrBytes"], 1026);
        assert_eq!(
            value["stderrPreview"].as_str().unwrap().chars().count(),
            512
        );
        assert_eq!(value["stderrPreviewTruncated"], true);
    }

    #[cfg(unix)]
    #[test]
    fn secondary_launcher_actual_shell_rejects_foreign_authority_and_windows() {
        let mock = r#"
getprop() { case "$1" in ro.kernel.qemu) if test "$CASE" = emulator; then echo 0; else echo 1; fi;; sys.boot_completed) if test "$CASE" = incomplete; then echo 0; else echo 1; fi;; esac; }
id() { if test "$CASE" = root; then echo 2000; else echo 0; fi; }
getenforce() { if test "$CASE" = permissive; then echo Permissive; else echo Enforcing; fi; }
head() { if test "$*" = '-c 37 /proc/sys/kernel/random/boot_id'; then if test "$CASE" = changed && test "${launched-}" = 1; then echo 22345678-1234-1234-1234-123456789abc; else echo 12345678-1234-1234-1234-123456789abc; fi; elif test "$*" = '-c 256 /proc/4321/cmdline'; then printf 'com.qinggan.app.launcher\000'; else command head "$@"; fi; }
pidof() { echo 4321; }
cat() { if test "$1" = /proc/4321/stat; then printf '4321 (com.qinggan.app.launcher) S'; i=0; while test "$i" -lt 18; do printf ' 0'; i=$((i+1)); done; printf ' 98765\n'; else command cat "$@"; fi; }
am() { test "$*" = 'start -W --display 1 -n com.qinggan.app.launcher/com.qinggan.secondlauncher.activity.AllAppActivity' || exit 99; case "$CASE" in emulator|root|permissive|incomplete) exit 99;; esac; launched=1; test "$CASE" != failed; }
dumpsys() { printf '%s\n' "$WINDOW"; }
sleep() { :; }
"#;
        let window = "  Window #7 Window{abcd u0 com.qinggan.app.launcher/com.qinggan.secondlauncher.activity.AllAppActivity}:\n    mDisplayId=1 stackId=3 mSession=Session{foo 4321:1000}\n    mHasSurface=true\n    isOnScreen=true\n";
        for case in [
            "valid",
            "emulator",
            "root",
            "permissive",
            "incomplete",
            "changed",
            "failed",
            "display",
            "surface",
            "screen",
            "component",
            "foreign-window",
        ] {
            let windows = match case {
                "display" => window.replace("mDisplayId=1", "mDisplayId=0"),
                "surface" => window.replace("mHasSurface=true", "mHasSurface=false"),
                "screen" => window.replace("isOnScreen=true", "isOnScreen=false"),
                "component" => window.replace("AllAppActivity", "ForeignActivity"),
                "foreign-window" => format!("{}  Window #8 Window{{foreign u0 foreign/Foreign}}:\n    mDisplayId=1\n    mHasSurface=true\n    isOnScreen=true\n", window.replace("mDisplayId=1", "mDisplayId=0")),
                _ => window.to_string(),
            };
            let result = std::process::Command::new("/bin/sh")
                .args(["-c", &format!("{mock}\n{OPEN_SECONDARY_LAUNCHER}")])
                .env("CASE", case)
                .env("WINDOW", windows)
                .output()
                .unwrap();
            if case == "valid" {
                assert!(result.status.success(), "{case}: {:?}", result.stderr);
                validate_secondary_launcher(std::str::from_utf8(&result.stdout).unwrap()).unwrap();
            } else {
                assert_eq!(
                    result.status.code(),
                    Some(73),
                    "{case}: {:?}",
                    result.stderr
                );
                assert!(result.stdout.is_empty(), "{case}");
            }
        }
    }

    #[test]
    fn secondary_launcher_is_closed_root_guarded_and_boot_fenced() {
        let request: Request =
            serde_json::from_str(r#"{"action":"open-secondary-launcher"}"#).unwrap();
        request.validate().unwrap();
        assert!(!request.observes_writer());
        assert!(request.requires_enforcing());
        assert_eq!(&request.args()[..4], ["shell", "-T", "sh", "-c"]);
        assert_eq!(request.args()[4], OPEN_SECONDARY_LAUNCHER);
        for field in ["display", "component", "shell", "command", "x", "output"] {
            let forged = format!(r#"{{"action":"open-secondary-launcher","{field}":"foreign"}}"#);
            assert!(serde_json::from_str::<Request>(&forged).is_err());
        }
        let valid = "bootId=12345678-1234-1234-1234-123456789abc\npid=4321\nstarttime=98765\nwindowToken=abcd\ndisplayId=1\ncomponent=com.qinggan.app.launcher/com.qinggan.secondlauncher.activity.AllAppActivity\nvisible=true\nenforcing=Enforcing\n";
        validate_secondary_launcher(valid).unwrap();
        for forged in [
            valid.replace("displayId=1", "displayId=0"),
            valid.replace("pid=4321", "pid=0"),
            valid.replace("starttime=98765", "starttime=098765"),
            valid.replace("windowToken=abcd", "windowToken=foreign"),
            valid.replace("windowToken=abcd\n", ""),
            valid.replace("visible=true", "visible=false"),
            valid.replace("Enforcing", "Permissive"),
            valid.replace("AllAppActivity", "ForeignActivity"),
            valid.replace("12345678-", "invalid--"),
            format!("{valid}extra\n"),
        ] {
            assert!(validate_secondary_launcher(&forged).is_err());
        }
    }

    fn window() -> ExpectedWindow {
        ExpectedWindow {
            id: 1,
            window_type: 1,
            bounds: "[0,0][1920,720]".into(),
            title: "".into(),
            package_name: "com.qinggan.app.setting".into(),
            capture_end_uptime_ms: "1".into(),
            display_id: 0,
        }
    }
    fn target() -> ExpectedTarget {
        ExpectedTarget {
            window_id: 1,
            window_type: 1,
            package_name: "com.qinggan.app.setting".into(),
            bounds: "[0,0][100,100]".into(),
            resource: "tab".into(),
            text: "Voboost".into(),
            window_bounds: "[0,0][1920,720]".into(),
            window_title: "".into(),
            root_package: "com.qinggan.app.setting".into(),
            class_name: "android.widget.TextView".into(),
        }
    }

    #[test]
    fn oem_vendor_disclaimer_request_is_tap_only_and_exact() {
        let owner = "com.qinggan.app.vehiclesetting";
        let value = json!({"action":"tap","x":10,"y":10,"expectedWindow":{"id":1,"windowType":-1,"packageName":owner,"bounds":"[0,0][1920,720]","title":"","captureEndUptimeMs":"1","displayId":0},"expectedTarget":{"windowId":1,"windowType":-1,"packageName":owner,"rootPackage":owner,"className":"android.widget.Button","resource":"com.qinggan.app.vehiclesetting:id/disclaimer_agree","text":"Yes","bounds":"[0,0][100,100]","windowBounds":"[0,0][1920,720]","windowTitle":""}});
        let request: Request = serde_json::from_value(value.clone()).unwrap();
        request.validate().unwrap();
        assert!(request.vendor_agree());
        for (field, changed) in [
            ("resource", json!("wrong")),
            ("packageName", json!("foreign.pkg")),
            ("rootPackage", json!("foreign.pkg")),
            ("className", json!("android.widget.TextView")),
            ("windowId", json!(9)),
            ("windowType", json!(1)),
        ] {
            let mut invalid = value.clone();
            invalid["expectedTarget"][field] = changed;
            assert!(
                serde_json::from_value::<Request>(invalid)
                    .unwrap()
                    .validate()
                    .is_err(),
                "{field}"
            );
        }
        let mut swipe = value;
        swipe["action"] = json!("swipe");
        swipe.as_object_mut().unwrap().remove("x");
        swipe.as_object_mut().unwrap().remove("y");
        for (field, value) in [
            ("x1", 10),
            ("y1", 10),
            ("x2", 20),
            ("y2", 20),
            ("milliseconds", 100),
        ] {
            swipe[field] = json!(value);
        }
        assert!(serde_json::from_value::<Request>(swipe)
            .unwrap()
            .validate()
            .is_err());
    }

    #[test]
    fn product_install_acceptance_fixture_deserializes_and_adds_only_native_schema() {
        let value: serde_json::Value =
            serde_json::from_str(include_str!("fixtures/install-acceptance-cli.json")).unwrap();
        let request: Request = serde_json::from_value(value.clone()).unwrap();
        request.validate().unwrap();
        let args = request.args();
        let frame: serde_json::Value = serde_json::from_str(args[4].trim_matches('\'')).unwrap();
        let mut expected = value.clone();
        expected.as_object_mut().unwrap().remove("action");
        expected["schemaVersion"] = json!(1);
        assert_eq!(frame, expected);
        for field in ["schemaVersion", "foreign"] {
            let mut leaked = value.clone();
            leaked[field] = json!(1);
            assert!(
                serde_json::from_value::<Request>(leaked).is_err(),
                "{field}"
            );
        }
    }

    #[test]
    fn install_acceptance_is_strict_and_correlates_every_receipt_field() {
        let value = json!({"action":"install-acceptance","transactionId":"a".repeat(64),"manifestSha256":"b".repeat(64),"attemptToken":"c".repeat(64),"bootId":"12345678-1234-1234-1234-123456789abc","rebootCount":1,"decision":"accept"});
        let request: Request = serde_json::from_value(value.clone()).unwrap();
        request.validate().unwrap();
        assert!(request.observes_writer());
        assert_eq!(
            &request.args()[..4],
            [
                "shell",
                "-T",
                "/data/voboost/voboost-inject",
                "--emulator-install-acceptance"
            ]
        );
        let mut receipt = value.clone();
        receipt.as_object_mut().unwrap().remove("action");
        receipt["schemaVersion"] = json!(1);
        receipt["state"] = json!("accepted");
        receipt["expiresMonotonicMs"] = json!("180001");
        install_acceptance_body(&request, &receipt.to_string()).unwrap();
        for (key, replacement) in [
            ("transactionId", json!("d".repeat(64))),
            ("bootId", json!("22345678-1234-1234-1234-123456789abc")),
            ("state", json!("waiting")),
            ("expiresMonotonicMs", json!("01")),
            ("foreign", json!(true)),
        ] {
            let mut foreign = receipt.clone();
            foreign[key] = replacement;
            assert!(
                install_acceptance_body(&request, &foreign.to_string()).is_err(),
                "{key}"
            );
        }
        for (key, replacement) in [
            ("rebootCount", json!(2)),
            ("attemptToken", json!("A".repeat(64))),
            ("decision", json!("release")),
        ] {
            let mut foreign = value.clone();
            foreign[key] = replacement;
            assert!(serde_json::from_value::<Request>(foreign)
                .map_or(true, |request| request.validate().is_err()));
        }
    }

    #[test]
    fn fault_window_is_closed_and_uses_only_fixed_daemon_arguments() {
        let value = json!({"action":"fault-window","kind":"vehicle-state-reply-loss",
            "bootId":"12345678-1234-1234-1234-123456789abc","manifestSha256":"a".repeat(64),
            "generationId":"b".repeat(64),"catalogSha256":"c".repeat(64),
            "targetPid":42,"targetStarttime":"123"});
        let request: Request = serde_json::from_value(value.clone()).unwrap();
        request.validate().unwrap();
        assert!(request.observes_writer());
        assert!(request.requires_enforcing());
        assert_eq!(
            request.args(),
            [
                "shell",
                "-T",
                "/data/voboost/voboost-inject",
                "--emulator-diagnostic",
                "vehicle-state-reply-loss",
                "12345678-1234-1234-1234-123456789abc",
                &"a".repeat(64),
                &"b".repeat(64),
                &"c".repeat(64),
                "42",
                "123"
            ]
        );
        for field in [
            "shell", "path", "process", "source", "key", "duration", "pass",
        ] {
            let mut bad = value.clone();
            bad[field] = "foreign".into();
            assert!(serde_json::from_value::<Request>(bad).is_err());
        }
        for (field, input) in [
            ("kind", "arbitrary"),
            ("bootId", "foreign"),
            ("manifestSha256", "A"),
            ("generationId", "../generation"),
            ("catalogSha256", ""),
            ("targetStarttime", "01"),
            ("targetStarttime", "0"),
        ] {
            let mut bad = value.clone();
            bad[field] = input.into();
            assert!(serde_json::from_value::<Request>(bad).map_or(true, |v| v.validate().is_err()));
        }
        for input in [0, -1] {
            let mut bad = value.clone();
            bad["targetPid"] = input.into();
            assert!(serde_json::from_value::<Request>(bad)
                .unwrap()
                .validate()
                .is_err());
        }
        let body = json!({"schemaVersion":1,"phase":"armed","kind":"vehicle-state-reply-loss",
            "token":"d".repeat(64),"bootId":value["bootId"],"releaseIdentity":"1.0.0-beta1",
            "manifestSha256":value["manifestSha256"],"generationId":value["generationId"],
            "catalogSha256":value["catalogSha256"],"ownerPid":123,"ownerStarttime":"456",
            "daemonPid":124,"daemonStarttime":"457","targetPid":42,"targetStarttime":"123",
            "startedMonotonicMs":"100","expiresMonotonicMs":"90100"});
        let mut closed = body.clone();
        closed["phase"] = "closed".into();
        closed["cleanup"] = true.into();
        closed["reason"] = "eof".into();
        let stream = format!("{body}\n{closed}\n");
        assert_eq!(
            fault_terminal(&request, &stream).unwrap().cleanup,
            Some(true)
        );
        for field in [
            "token",
            "bootId",
            "manifestSha256",
            "generationId",
            "catalogSha256",
            "targetStarttime",
        ] {
            let mut bad = closed.clone();
            bad[field] = "foreign".into();
            assert!(fault_terminal(&request, &format!("{body}\n{bad}\n")).is_err());
        }
        closed["cleanup"] = false.into();
        assert!(fault_terminal(&request, &format!("{body}\n{closed}\n")).is_err());
        assert!(fault_terminal(&request, &format!("{body}\n")).is_err());
    }
    #[test]
    fn native_outage_stream_rejects_foreign_owner_stale_counters_and_unknown_cleanup() {
        let request: Request = serde_json::from_value(json!({"action":"fault-window","kind":"native-state-read-unavailable",
            "bootId":"12345678-1234-1234-1234-123456789abc","manifestSha256":"a".repeat(64),
            "generationId":"b".repeat(64),"catalogSha256":"c".repeat(64),"targetPid":42,"targetStarttime":"123"})).unwrap();
        let armed = json!({"schemaVersion":1,"phase":"armed","kind":"native-state-read-unavailable","token":"d".repeat(64),
            "bootId":"12345678-1234-1234-1234-123456789abc","releaseIdentity":"1.0.0-beta1","manifestSha256":"a".repeat(64),
            "generationId":"b".repeat(64),"catalogSha256":"c".repeat(64),"ownerWriterId":"e".repeat(32),
            "ownerPid":123,"ownerStarttime":"456","daemonPid":124,"daemonStarttime":"457","targetPid":42,"targetStarttime":"123",
            "startedMonotonicMs":"100","expiresMonotonicMs":"90100"});
        let snapshot = json!({"schemaVersion":1,"phase":"snapshot","receipt":{
            "kind":"native-state-read-unavailable","token":"d".repeat(64),"bootId":"12345678-1234-1234-1234-123456789abc",
            "generationId":"b".repeat(64),"catalogSha256":"c".repeat(64),"ownerWriterId":"e".repeat(32),
            "ownerPid":125,"ownerStarttime":458,"targetPid":42,"targetStarttime":123,"deadlineMonotonicMs":90100,
            "observedMonotonicMs":200,"reads":2,"droppedReads":2,"writes":0,"failedWrites":0,"waitStateSteps":2,
            "recoveredValues":0,"recoveredValue":null,"leaseRevision":7,"stopped":false,"released":false,"closed":false}});
        for field in [
            "token",
            "generationId",
            "ownerWriterId",
            "targetPid",
            "targetStarttime",
            "ownerStarttime",
        ] {
            let mut stream = NativeOutageStream::new(request.clone(), "emulator-5588".into());
            stream.line(&armed.to_string()).unwrap();
            let mut wrong = snapshot.clone();
            wrong["receipt"][field] = json!("foreign");
            assert!(stream.line(&wrong.to_string()).is_err(), "{field}");
        }
        let mut stream = NativeOutageStream::new(request.clone(), "emulator-5588".into());
        stream.line(&armed.to_string()).unwrap();
        stream.line(&snapshot.to_string()).unwrap();
        let mut stale = snapshot.clone();
        stale["receipt"]["reads"] = json!(1);
        assert!(stream.line(&stale.to_string()).is_err());
        let mut unknown = armed.clone();
        unknown["phase"] = json!("closed");
        unknown["cleanup"] = json!(true);
        unknown["reason"] = json!("eof");
        assert!(stream.line(&unknown.to_string()).is_err());
        let mut good = NativeOutageStream::new(request, "emulator-5588".into());
        good.line(&armed.to_string()).unwrap();
        good.line(&snapshot.to_string()).unwrap();
        let mut released = snapshot.clone();
        released["phase"] = json!("released");
        released["receipt"]["released"] = json!(true);
        released["receipt"]["observedMonotonicMs"] = json!(201);
        good.line(&released.to_string()).unwrap();
        let mut terminal = released.clone();
        terminal["phase"] = json!("native-closed");
        terminal["receipt"]["closed"] = json!(true);
        terminal["receipt"]["observedMonotonicMs"] = json!(202);
        good.line(&terminal.to_string()).unwrap();
        good.line(&unknown.to_string()).unwrap();
        assert!(good.terminal.is_some());
    }

    #[cfg(unix)]
    #[test]
    fn native_startup_diagnostics_keep_cause_and_reject_foreign_records() {
        let text = "ui-capture native-window pid=42 start=1700000000.100000000 end=1700000000.900000000 reader_exit=0\nui-native 1700000000.500000 42 42 E AndroidRuntime: NoClassDefFoundError at <clinit>\nui-native 1700000000.500000 42 42 I vm-printf: bad startup option\nui-native 1700000000.500000 99 99 E AndroidRuntime: foreign-pid\nui-native 1700000000.000000 42 42 E AndroidRuntime: old-generation\nui-native 1700000001.000000 42 42 E AndroidRuntime: reused-pid\nui-native 1700000000.500000 42 42 W UiAutomation: Error while setting AccessibilityServiceInfo\nui-native 1700000000.500000 42 42 E AccessibilityInteractionClient: Error while calling remote getWindows\nui-native 1700000000.500000 99 99 E AccessibilityInteractionClient: foreign-client\nui-native 1700000001.000000 42 42 W UiAutomation: late-service\nui-native 1700000000.500000 42 42 E OtherTag: foreign-tag\nui-native 1700000000.500000 42 42 E art: <hierarchy private=secret>";
        let kept = snapshot_diagnostic(text);
        assert!(
            kept.contains("NoClassDefFoundError at <clinit>")
                && kept.contains("bad startup option")
                && kept.contains("Error while setting AccessibilityServiceInfo")
                && kept.contains("Error while calling remote getWindows")
        );
        for excluded in [
            "foreign-pid",
            "old-generation",
            "reused-pid",
            "foreign-tag",
            "foreign-client",
            "late-service",
            "private=secret",
        ] {
            assert!(!kept.contains(excluded));
        }
        assert!(snapshot_diagnostic(&"x".repeat(10000)).len() <= 4096);
    }

    #[cfg(unix)]
    #[test]
    fn accessibility_inspection_executes_fixed_timeout_and_output_bound() {
        use std::os::unix::fs::PermissionsExt;
        let fixture = freeze_fixture(b"host fixture").unwrap();
        let directory = &fixture.directory;
        let dumpsys = directory.join("dumpsys");
        std::fs::write(&dumpsys, "#!/bin/sh\n[ \"$#\" = 3 ] && [ \"$1\" = -t ] && [ \"$2\" = 2 ] && [ \"$3\" = accessibility ] || exit 91\nhead -c 70000 /dev/zero | tr \"\\000\" A\n").unwrap();
        std::fs::set_permissions(&dumpsys, std::fs::Permissions::from_mode(0o700)).unwrap();
        let script = INSPECT
            .split(r#"printf '\naccessibility-state:\n';"#)
            .nth(1)
            .unwrap();
        let result = std::process::Command::new("/bin/sh")
            .args(["-c", script])
            .env(
                "PATH",
                format!("{}:{}", directory.display(), std::env::var("PATH").unwrap()),
            )
            .output()
            .unwrap();
        assert!(result.status.success());
        let (header, bytes) = result
            .stdout
            .split_at(result.stdout.iter().position(|b| *b == b'\n').unwrap() + 1);
        assert_eq!(header, b"retention=first-65536-bytes; dumpsys-timeout-seconds=2; helper-service-visible-only-while-connected\n");
        assert_eq!(bytes.len(), 65537);
        assert!(bytes[..65536].iter().all(|b| *b == b'A'));
        assert_eq!(bytes[65536], b'\n');
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn snapshot_routes_observed_sdk28_and_30_to_multiwindow_without_downgrade() {
        assert_eq!(
            snapshot_operation("28\n").unwrap(),
            AdbOperation::EmulatorCheck(Request::Snapshot)
        );
        assert_eq!(
            snapshot_operation("30\n").unwrap(),
            AdbOperation::EmulatorCheck(Request::Snapshot)
        );
        for invalid in ["28", "028\n", "28x\n", "0\n", "101\n", "28\n30\n"] {
            assert!(snapshot_operation(invalid).is_err());
        }
        assert_eq!(
            AdbOperation::EmulatorSdk.adb_args(),
            ["shell", "getprop", "ro.build.version.sdk"]
        );
        assert_eq!(
            AdbOperation::EmulatorLegacySnapshot.adb_args(),
            ["shell", "-T", "sh", "-c", UI_SNAPSHOT]
        );
    }

    #[test]
    fn retained_launcher_gesture_and_maximum_selectors_use_bounded_stdin() {
        let fixture = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../observation/fixtures/gesture-launcher-v1.json"
        ));
        let mut value: serde_json::Value = serde_json::from_str(fixture).unwrap();
        for maximum in [false, true] {
            if maximum {
                value["expectedWindow"]["title"] = "t".repeat(4096).into();
                value["expectedWindow"]["packageName"] = "p".repeat(200).into();
                value["expectedWindow"]["captureEndUptimeMs"] = u64::MAX.to_string().into();
                value["expectedTarget"]["windowTitle"] = "t".repeat(4096).into();
                value["expectedTarget"]["text"] = "x".repeat(4096).into();
                value["expectedTarget"]["resource"] = "r".repeat(1024).into();
                value["expectedTarget"]["className"] = "c".repeat(1024).into();
                for field in ["packageName", "rootPackage"] {
                    value["expectedTarget"][field] = "p".repeat(200).into();
                }
                for field in ["bounds", "windowBounds"] {
                    value["expectedTarget"][field] = "1".repeat(64).into();
                }
                value["expectedWindow"]["bounds"] = "1".repeat(64).into();
            }
            let request: Request = serde_json::from_value(value.clone()).unwrap();
            request.validate().unwrap();
            let input = observation_input(&AdbOperation::EmulatorCheck(request))
                .unwrap()
                .unwrap();
            assert!(input.len() <= OBSERVATION_INPUT_LIMIT);
            assert!(input.ends_with(b"\n"));
            assert!(String::from_utf8(input).unwrap().contains("</dev/null"));
        }
        assert!(
            observation_input(&AdbOperation::EmulatorCheck(Request::Inspect))
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn window_snapshot_embeds_only_fixed_verified_inputs() {
        let script = window_snapshot_script().unwrap();
        assert!(script.len() < 60_000 && !script.contains("__HELPER_"));
        assert!(script.contains(env!("VOBOOST_OBSERVATION_SHA256")));
        assert!(script.contains("exec app_process -Xnodex2oat -Xnoimage-dex2oat -Xnorelocate /system/bin ru.voboost.installer.observation.Main"));
        assert!(script.contains("test ! -w /system/framework"));
        assert!(script.contains("current\" = \"$child_start"));
        assert!(!script.contains("rm -rf") && !script.contains("ANDROID_DATA="));
        let diagnostic = snapshot_diagnostic(
            "ui-observation stage=wrapper-connect reason=linkage kind=java.lang.NoClassDefFoundError windows=0 nodes=0\n<hierarchy secret='redacted'>",
        );
        assert!(diagnostic.contains("reason=linkage") && !diagnostic.contains("secret="));
        let body = include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../observation/fixtures/windows-v1.xml"
        ));
        let mut result = adb::BinaryCommandResult {
            success: true,
            exit_code: Some(0),
            stdout: body.to_vec(),
            stderr: format!(
                "ui-capture stage=read exit=0 helper_exit=0 xml_type=regular xml_bytes={}\n",
                body.len()
            ),
        };
        let receipt = snapshot_receipt("emulator-5562", &result, &mut Vec::new()).unwrap();
        assert_eq!(receipt["schemaVersion"], 1);
        assert_eq!(receipt["body"].as_str().unwrap().as_bytes(), body);
        result.stderr = result.stderr.replace("helper_exit=0", "dump_exit=0");
        assert!(snapshot_body(&result).is_err());
    }

    #[test]
    fn snapshot_settings_null_root_recovery_is_identity_guarded() {
        use std::os::unix::fs::PermissionsExt;
        struct CaptureFixture(FixtureSnapshot);
        impl Drop for CaptureFixture {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0.directory);
            }
        }
        let fixture = CaptureFixture(freeze_fixture(b"host fixture").unwrap());
        let root = &fixture.0.directory;
        let scripts = [
            (
                "mktemp",
                "#!/bin/sh\nexec /usr/bin/mktemp -d \"$CAPTURE_ROOT/capture.XXXXXXXX\"\n",
            ),
            (
                "getprop",
                r#"#!/bin/sh
n=0; test ! -f "$CAPTURE_ROOT/context-count" || n=$(/bin/cat "$CAPTURE_ROOT/context-count")
if test "$CAPTURE_FIXTURE" = qemu-drift && test "$n" -ge 1; then echo 0; else echo 1; fi
"#,
            ),
            (
                "id",
                r#"#!/bin/sh
n=0; test ! -f "$CAPTURE_ROOT/context-count" || n=$(/bin/cat "$CAPTURE_ROOT/context-count")
if test "$CAPTURE_FIXTURE" = uid-drift && test "$n" -ge 1; then echo 2000; else echo 0; fi
"#,
            ),
            ("pidof", "#!/bin/sh\nprintf '5921\\n'\n"),
            (
                "getenforce",
                r#"#!/bin/sh
n=0; test ! -f "$CAPTURE_ROOT/context-count" || n=$(/bin/cat "$CAPTURE_ROOT/context-count")
if test "$CAPTURE_FIXTURE" = permissive && test "$n" -ge 1; then echo Permissive; else echo Enforcing; fi
"#,
            ),
            (
                "dumpsys",
                r#"#!/bin/sh
n=0; test ! -f "$CAPTURE_ROOT/context-count" || n=$(/bin/cat "$CAPTURE_ROOT/context-count")
n=$((n+1)); echo "$n" >"$CAPTURE_ROOT/context-count"
test "$CAPTURE_FIXTURE" != context-tool-failure || test "$n" = 1 || exit 1
window=c852c93; owner=5921; activity=com.qinggan.app.setting/com.qinggan.app.setting.activity.MainActivity
if test "$CAPTURE_FIXTURE" = other-package; then activity=com.other/.MainActivity; fi
if test "$CAPTURE_FIXTURE" = focus-drift && test "$n" -ge 2; then window=123abcd; fi
if test "$CAPTURE_FIXTURE" = pid-drift && test "$n" -ge 2; then owner=5922; fi
printf '  Window #7 Window{%s u0 %s}:\n    mDisplayId=0 stackId=2 mSession=Session{94d664 %s:1000} mClient=x\n  mCurrentFocus=Window{%s u0 %s}\n' "$window" "$activity" "$owner" "$window" "$activity"
"#,
            ),
            (
                "cat",
                r#"#!/bin/sh
n=0; test ! -f "$CAPTURE_ROOT/context-count" || n=$(/bin/cat "$CAPTURE_ROOT/context-count")
case "$1" in
 /proc/sys/kernel/random/boot_id)
  if test "$CAPTURE_FIXTURE" = boot-drift && test "$n" -ge 1; then echo cc6dbf5e-1afc-425d-aaa1-fed76b726ab9
  else echo cc6dbf5e-1afc-425d-aaa1-fed76b726ab8; fi;;
 /proc/5921/cmdline) printf 'com.qinggan.app.setting\000';;
 /proc/5921/stat)
  start=98765
  if test "$CAPTURE_FIXTURE" = start-drift && test "$n" -ge 2; then start=98766; fi
  if test "$CAPTURE_FIXTURE" = post-success-drift && test "$n" -ge 3; then start=98766; fi
  printf '5921 (setting comm ) spaces) S 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 %s 0\n' "$start";;
 *) exec /bin/cat "$@";;
esac
"#,
            ),
            (
                "uiautomator",
                r#"#!/bin/sh
n=0; test ! -f "$CAPTURE_ROOT/attempt-count" || n=$(/bin/cat "$CAPTURE_ROOT/attempt-count")
n=$((n+1)); echo "$n" >"$CAPTURE_ROOT/attempt-count"
test "$1" = dump && test "$#" = 2 || exit 90
if test "$n" = 1 || test "$CAPTURE_FIXTURE" = second-null; then
 case "$CAPTURE_FIXTURE" in
  wrong-log) echo 'ERROR: other null root'; exit 0;;
  missing) exit 0;;
  dump-failure) echo 'ERROR: null root node returned by UiTestAutomationBridge.'; exit 1;;
 esac
 echo 'ERROR: null root node returned by UiTestAutomationBridge.'; exit 0
fi
case "$CAPTURE_FIXTURE" in
 second-tool-failure) echo 'ERROR: could not get idle state.'; exit 1;;
 malformed) printf '<?xml?><hierarchy><node' >"$2";;
 *) printf '<?xml version="1.0"?><hierarchy><node/></hierarchy>' >"$2";;
esac
printf 'UI hierarchy dumped to: %s\n' "$2"
"#,
            ),
        ];
        for (name, script) in scripts {
            let path = root.join(name);
            std::fs::write(&path, script).unwrap();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        for name in ["am", "input", "su", "setenforce"] {
            let path = root.join(name);
            std::fs::write(
                &path,
                "#!/bin/sh\necho forbidden >\"$CAPTURE_ROOT/mutation\"\nexit 99\n",
            )
            .unwrap();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        for (case, attempts, success) in [
            ("recover", 2, true),
            ("second-null", 2, false),
            ("second-tool-failure", 2, false),
            ("malformed", 2, false),
            ("post-success-drift", 2, false),
            ("boot-drift", 1, false),
            ("pid-drift", 1, false),
            ("start-drift", 1, false),
            ("focus-drift", 1, false),
            ("permissive", 1, false),
            ("qemu-drift", 1, false),
            ("uid-drift", 1, false),
            ("context-tool-failure", 1, false),
            ("other-package", 1, false),
            ("wrong-log", 1, false),
            ("missing", 1, false),
            ("dump-failure", 1, false),
        ] {
            for name in ["context-count", "attempt-count"] {
                let _ = std::fs::remove_file(root.join(name));
            }
            let output = std::process::Command::new("/bin/sh")
                .args(["-c", UI_SNAPSHOT])
                .env("PATH", format!("{}:/usr/bin:/bin", root.display()))
                .env("CAPTURE_ROOT", root)
                .env("CAPTURE_FIXTURE", case)
                .output()
                .unwrap();
            assert_eq!(
                std::fs::read_to_string(root.join("attempt-count"))
                    .unwrap()
                    .trim(),
                attempts.to_string(),
                "{case}"
            );
            let result = adb::BinaryCommandResult {
                success: output.status.success(),
                exit_code: output.status.code(),
                stdout: output.stdout,
                stderr: String::from_utf8(output.stderr).unwrap(),
            };
            assert_eq!(
                snapshot_body(&result).is_ok(),
                success,
                "{case}: {}",
                result.stderr
            );
            assert!(result.stderr.contains("ui-capture attempt=1"), "{case}");
            if attempts == 2 {
                assert!(result.stderr.contains("ui-capture attempt=2"), "{case}");
                assert!(result
                    .stderr
                    .contains("ERROR: null root node returned by UiTestAutomationBridge."));
            }
            assert!(!result.stderr.contains(&root.display().to_string()));
            assert!(!root.join("mutation").exists(), "{case}");
            if success {
                let mut public_stderr = Vec::new();
                let receipt =
                    snapshot_receipt("emulator-5562", &result, &mut public_stderr).unwrap();
                let public_stderr = String::from_utf8(public_stderr).unwrap();
                assert!(public_stderr.contains("attempt=1 stage=xml-file exit=73 dump_exit=0 xml_type=missing xml_bytes=0 diagnostic=ERROR: null root node returned by UiTestAutomationBridge."));
                assert!(public_stderr.contains("attempt=2 stage=read exit=0"));
                assert!(public_stderr.contains("context=boot-pid-starttime-focus-unchanged emulator=1 uid=0 enforcing=Enforcing"));
                assert!(public_stderr.len() < 512);
                assert!(!public_stderr.contains('<'));
                assert!(!public_stderr.contains(&root.display().to_string()));
                assert_eq!(receipt["schemaVersion"], 1);
                assert_eq!(receipt["body"], snapshot_body(&result).unwrap());
                assert_eq!(
                    snapshot_body(&result).unwrap(),
                    "<?xml version=\"1.0\"?><hierarchy><node/></hierarchy>"
                );
            } else if case != "malformed" {
                assert!(result.stdout.is_empty(), "{case}");
            }
            assert!(!std::fs::read_dir(root).unwrap().any(|entry| {
                entry
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with("capture.")
            }));
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn snapshot_producer_retains_bounded_failure_evidence() {
        use std::os::unix::fs::PermissionsExt;
        struct CaptureFixture(FixtureSnapshot);
        impl Drop for CaptureFixture {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0.directory);
            }
        }
        let fixture = CaptureFixture(freeze_fixture(b"host fixture").unwrap());
        let root = &fixture.0.directory;
        let mktemp = root.join("mktemp");
        std::fs::write(
            &mktemp,
            "#!/bin/sh\nexec /usr/bin/mktemp -d \"$CAPTURE_ROOT/capture.XXXXXXXX\"\n",
        )
        .unwrap();
        let tool = root.join("uiautomator");
        std::fs::write(
            &tool,
            r#"#!/bin/sh
case "$CAPTURE_FIXTURE" in
 idle) echo 'ERROR: could not get idle state.'; exit 1;;
 null-root) echo 'ERROR: null root node returned by UiTestAutomationBridge.'; exit 0;;
 missing) echo 'UI hierarchy dumped to:' "$2"; exit 0;;
 symlink) ln -s "$CAPTURE_ROOT/fixture.apk" "$2";;
 partial) printf '\342\202' >"$2";;
 truncated) printf '<?xml version="1.0"?><hierarchy><node text="PRIVATE"' >"$2";;
 overflow) { printf '<?xml?><hierarchy>'; head -c 8388608 /dev/zero | tr '\000' x; printf '</hierarchy>'; } >"$2";;
 log-overflow) head -c 8192 /dev/zero | tr '\000' x; exit 1;;
 xml-log) echo '<?xml version="1.0"?><hierarchy><node text="PRIVATE"/></hierarchy>'; exit 1;;
 valid) printf '<?xml version="1.0"?><hierarchy><node text="PRIVATE"/></hierarchy>' >"$2";;
esac
printf 'UI hierarchy dumped to: %s\n' "$2"
"#,
        )
        .unwrap();
        for path in [&mktemp, &tool] {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let path = format!("{}:/usr/bin:/bin", root.display());
        for (case, exit, marker) in [
            ("idle", 72, "could not get idle state"),
            ("null-root", 73, "null root node"),
            ("missing", 73, "dump_exit=0 xml_type=missing"),
            ("symlink", 73, "xml_type=symlink"),
            ("partial", 0, "invalid-utf8"),
            ("truncated", 0, "incomplete-hierarchy"),
            ("log-overflow", 72, "dump_log_bytes=8192"),
            ("xml-log", 72, "hierarchy content omitted"),
            ("overflow", 0, "exceeds its bound"),
            ("valid", 0, ""),
        ] {
            let output = std::process::Command::new("/bin/sh")
                .args(["-c", UI_SNAPSHOT])
                .env("PATH", &path)
                .env("CAPTURE_ROOT", root)
                .env("CAPTURE_FIXTURE", case)
                .output()
                .unwrap();
            assert_eq!(output.status.code(), Some(exit), "{case}");
            let result = adb::BinaryCommandResult {
                success: output.status.success(),
                exit_code: output.status.code(),
                stdout: output.stdout,
                stderr: String::from_utf8(output.stderr).unwrap(),
            };
            if case == "overflow" {
                let error = adb::read_bounded_binary(result.stdout.as_slice(), 8 * 1024 * 1024)
                    .await
                    .unwrap_err();
                assert!(error.contains(marker));
                assert!(error.contains("bytes=8388638 limit=8388608 sha256="));
                assert!(!error.contains("<hierarchy>"));
                assert!(result.stderr.contains("xml_bytes=8388638"));
            } else if case == "valid" {
                assert_eq!(
                    snapshot_body(&result).unwrap(),
                    "<?xml version=\"1.0\"?><hierarchy><node text=\"PRIVATE\"/></hierarchy>"
                );
            } else {
                let error = snapshot_body(&result).unwrap_err();
                assert!(error.contains(marker), "{case}: {error}");
                assert!(error.contains("sha256="));
                assert!(error.len() < 9000);
                assert!(!error.contains("PRIVATE"));
                assert!(!error.contains(&root.to_string_lossy().to_string()));
                assert!(error.contains("ui-capture stage="));
                assert!(error.contains(&format!("exit=Some({exit})")));
            }
            assert!(
                !std::fs::read_dir(root).unwrap().any(|entry| entry
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with("capture.")),
                "private capture directory leaked"
            );
        }
        std::fs::remove_file(mktemp).unwrap();
        std::fs::remove_file(tool).unwrap();
        for stdout in [b"".as_slice(), b"ERROR: null root node", b"<?xml", b"\xff"] {
            let result = adb::BinaryCommandResult {
                success: true,
                exit_code: Some(0),
                stdout: stdout.to_vec(),
                stderr: "dump_exit=0".into(),
            };
            assert!(snapshot_body(&result).unwrap_err().contains("dump_exit=0"));
        }
        let result = adb::BinaryCommandResult {
            success: true,
            exit_code: Some(0),
            stdout: b" \n<?xml?><hierarchy></hierarchy>\n ".to_vec(),
            stderr: format!(
                "ui-capture stage=read exit=0 dump_exit=0 xml_type=regular xml_bytes={}\n",
                b" \n<?xml?><hierarchy></hierarchy>\n ".len()
            ),
        };
        assert_eq!(snapshot_body(&result).unwrap().as_bytes(), result.stdout);
        let merged = adb::BinaryCommandResult {
            success: true,
            exit_code: Some(0),
            stdout: b"<?xml?><hierarchy>ui-capture stage=read</hierarchy>".to_vec(),
            stderr: String::new(),
        };
        assert!(snapshot_body(&merged)
            .unwrap_err()
            .contains("separate-stderr-proof-missing"));
        let wrong_count = adb::BinaryCommandResult {
            stderr: "ui-capture stage=read exit=0 dump_exit=0 xml_type=regular xml_bytes=1\n"
                .into(),
            ..result
        };
        assert!(snapshot_body(&wrong_count).is_err());
        assert_eq!(snapshot_diagnostic("a\x1b\nb"), "a\\u{1b}\\nb");
        assert!(snapshot_diagnostic(&"x".repeat(10000)).len() <= 4096);
    }

    #[test]
    fn boot_failure_retains_terminal_metadata_without_disclosing_output() {
        for (exit, stdout, stderr, classification, message) in [
            (Some(1), b"".as_slice(), "", "empty", "[empty]"),
            (
                Some(73),
                b"bootCompleted=1\noperation: private".as_slice(),
                "",
                "boot-prefix",
                "[empty]",
            ),
            (
                Some(1),
                b"error: private-argv".as_slice(),
                "error: closed\n",
                "transport-diagnostic",
                "error: closed",
            ),
            (
                None,
                b"\xff".as_slice(),
                "error: device offline\n",
                "invalid-utf8",
                "error: device offline",
            ),
            (
                Some(73),
                b"".as_slice(),
                "boot-observation guard failed: root\n",
                "empty",
                "boot-observation guard failed: root",
            ),
        ] {
            let result = adb::BinaryCommandResult {
                success: false,
                exit_code: exit,
                stdout: stdout.to_vec(),
                stderr: stderr.into(),
            };
            let error = boot_observation_failure(&result);
            assert!(error.contains(&format!("exit={exit:?}")));
            assert!(error.contains(&format!("stdout_bytes={}", stdout.len())));
            assert!(error.contains(&format!("stdout_kind={classification}")));
            assert!(error.contains(&format!("stderr_bytes={}", stderr.len())));
            assert!(error.contains(&format!(
                "stdout_sha256={}",
                hex::encode(Sha256::digest(stdout))
            )));
            assert!(error.contains(&format!(
                "stderr_sha256={}",
                hex::encode(Sha256::digest(stderr.as_bytes()))
            )));
            assert!(error.ends_with(message));
            assert!(!error.contains("private"));
        }
        let token = "a".repeat(64);
        let unknown = format!(
            "argv=/private/path attemptToken={token}\x1b[31m\r\n{}",
            "secret".repeat(1000)
        );
        let result = adb::BinaryCommandResult {
            success: false,
            exit_code: Some(1),
            stdout: unknown.as_bytes().to_vec(),
            stderr: unknown,
        };
        let error = boot_observation_failure(&result);
        assert!(error.len() < 512);
        assert!(error.ends_with("[unrecognized stderr omitted]"));
        assert!(
            !error.contains(&token)
                && !error.contains("private/path")
                && !error.contains("secret")
                && !error.contains('\x1b')
        );
    }

    #[test]
    fn boot_offline_diagnostic_is_exact_and_does_not_disclose_unknown_output() {
        for raw in ["adb: device offline\n", "error: device offline\n"] {
            let result = adb::BinaryCommandResult {
                success: false,
                exit_code: Some(1),
                stdout: vec![],
                stderr: raw.into(),
            };
            let message = boot_observation_failure(&result);
            assert!(message.ends_with("stderr=error: device offline"));
            assert!(message.contains(&format!("stderr_bytes={}", raw.len())));
            assert!(message.contains(&format!(
                "stderr_sha256={}",
                hex::encode(Sha256::digest(raw.as_bytes()))
            )));
        }
        for raw in [
            "adb: device offline\nsecret=private",
            "error: device offline secret=private\n",
            "adb: device offline",
            "ADB: device offline\n",
        ] {
            let result = adb::BinaryCommandResult {
                success: false,
                exit_code: Some(1),
                stdout: vec![],
                stderr: raw.into(),
            };
            let message = boot_observation_failure(&result);
            assert!(message.ends_with("stderr=[unrecognized stderr omitted]"));
            assert!(!message.contains("device offline"));
            assert!(!message.contains("private"));
        }
    }

    #[test]
    fn boot_observation_result_keeps_exact_root_rejection_terminal_and_bounded() {
        for (success, exit_code, stdout, stderr, root) in [
            (
                false,
                Some(73),
                b"".as_slice(),
                "boot-observation guard failed: root\n",
                true,
            ),
            (
                false,
                Some(73),
                b"".as_slice(),
                "boot-observation guard failed: identity\n",
                false,
            ),
            (
                true,
                Some(0),
                b"".as_slice(),
                "boot-observation guard failed: root\n",
                false,
            ),
            (
                false,
                Some(1),
                b"".as_slice(),
                "boot-observation guard failed: root\n",
                false,
            ),
            (
                false,
                Some(73),
                b"foreign".as_slice(),
                "boot-observation guard failed: root\n",
                false,
            ),
            (
                false,
                Some(73),
                b"".as_slice(),
                "boot-observation guard failed: root\r\n",
                false,
            ),
            (
                false,
                Some(73),
                b"".as_slice(),
                "foreign-private-sentinel\n",
                false,
            ),
            (false, Some(1), b"".as_slice(), "error: closed\n", false),
        ] {
            let result = adb::BinaryCommandResult {
                success,
                exit_code,
                stdout: stdout.into(),
                stderr: stderr.into(),
            };
            let mut diagnostic = Vec::new();
            let error = boot_observation_body(&result, &mut diagnostic).unwrap_err();
            if root {
                assert_eq!(error, "boot observation guard rejected: root");
                assert_eq!(diagnostic, b"boot-observation failure reason=guard-root remote_exit=73 stdout_bytes=0 stderr_bytes=36\n");
            } else {
                assert!(!error.contains("guard rejected: root"));
                assert!(!String::from_utf8_lossy(&diagnostic).contains("reason=guard-root"));
                if !success {
                    assert_eq!(error, boot_observation_failure(&result));
                }
            }
        }
        let valid = adb::BinaryCommandResult { success: true, exit_code: Some(0), stdout: b"bootCompleted=1\nbootId=11111111-1111-1111-1111-111111111111\nenforcing=Enforcing\noperation:\n".to_vec(), stderr: String::new() };
        let mut diagnostic = Vec::new();
        assert_eq!(
            boot_observation_body(&valid, &mut diagnostic)
                .unwrap()
                .as_bytes(),
            valid.stdout
        );
        assert!(diagnostic.is_empty());
        struct FailedWriter;
        impl Write for FailedWriter {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::Error::other("fixture"))
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let root = adb::BinaryCommandResult {
            success: false,
            exit_code: Some(73),
            stdout: Vec::new(),
            stderr: "boot-observation guard failed: root\n".into(),
        };
        assert_eq!(
            boot_observation_body(&root, &mut FailedWriter).unwrap_err(),
            "boot guard diagnostic write failed"
        );
    }

    /// Compile-on-demand path of a test fixture helper (tests/fixtures/*.c).
    /// Each helper compiles once per test-binary run into a pid-tagged build
    /// directory; the caller receives the executable path to embed in shell
    /// fixture scripts.
    #[cfg(unix)]
    fn fixture_helper_path(name: &str) -> std::path::PathBuf {
        let manifest = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let directory = manifest.join("build/tests/fixture-helpers");
        std::fs::create_dir_all(&directory).unwrap();
        let binary = directory.join(name);
        let source = manifest.join("tests/fixtures").join(format!("{name}.c"));
        let stale = match (
            std::fs::metadata(&binary).and_then(|compiled| compiled.modified()),
            std::fs::metadata(&source).and_then(|origin| origin.modified()),
        ) {
            (Ok(compiled), Ok(origin)) => compiled < origin,
            _ => true,
        };
        if stale {
            let status = std::process::Command::new("xcrun")
                .args(["cc", "-std=c11", "-Wall", "-Wextra", "-Werror"])
                .arg(&source)
                .arg("-o")
                .arg(&binary)
                .status()
                .expect("C toolchain required for fixture helpers");
            assert!(status.success());
        }
        binary
    }

    #[cfg(unix)]
    #[test]
    fn resident_status_retains_only_the_trusted_inode_across_atomic_publication() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let root = std::env::temp_dir().join(format!("resident-rename-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let directory = root.join("data");
        std::fs::create_dir(&directory).unwrap();
        std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o755)).unwrap();
        let file = directory.join("status.json");
        let next = directory.join(".status.tmp");
        let marker = root.join("read-marker");
        let old = b"{\"state\":\"ready\"}\n";
        let new = b"{\"state\":\"other\"}\n";
        for observe in [false, true] {
            for case in [
                "rename",
                "before-open",
                "before-foreign",
                "before-unbound",
                "before-mode",
                "before-symlink",
                "mode",
                "hardlink",
                "content",
                "truncation",
                "growth",
            ] {
                std::fs::write(&file, old).unwrap();
                std::fs::write(&next, new).unwrap();
                for path in [&file, &next] {
                    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o644)).unwrap();
                }
                let third = root.join("third-status");
                std::fs::write(&third, b"{\"state\":\"third\"}\n").unwrap();
                std::fs::set_permissions(&third, std::fs::Permissions::from_mode(0o644)).unwrap();
                let victim = root.join("victim");
                std::fs::write(&victim, new).unwrap();
                if case == "before-mode" {
                    std::fs::set_permissions(&next, std::fs::Permissions::from_mode(0o666))
                        .unwrap();
                }
                if case == "before-symlink" {
                    std::fs::remove_file(&next).unwrap();
                    std::os::unix::fs::symlink(&victim, &next).unwrap();
                }
                let original_inode = std::fs::metadata(&file).unwrap().ino();
                let script = (if observe {
                    crate::observe_core::SCRIPT
                } else {
                    RESIDENT_STATUS
                })
                .replace(
                    "root=/data/voboost;",
                    &format!("root={};", directory.display()),
                )
                .replace(
                    "root=/data/voboost\n",
                    &format!("root={}\n", directory.display()),
                )
                .replace("/system/bin/stat", "stat")
                .replace("/proc/$$/fd/3", "/dev/fd/3")
                .replace("test \"$attempt\" -lt 3", "test \"$attempt\" -lt 1");
                // Translate Android stat format, uid/gid and proc-fd access
                // semantics through the compiled fixture helpers: real host
                // descriptors for inode/size/mode/link count, modelled uid.
                let fixture = format!(
                    r#"
getprop() {{ printf '1\n'; }}
id() {{ printf '0\n'; }}
getenforce() {{ printf 'Enforcing\n'; }}
stat() {{
    if test '{case}' = before-unbound && test -e '{marker}' && test "$*" = '-c %u:%g:%a:%h -- {file}'; then mv '{root}/third-status' '{file}'; fi
    uid=0
    if test '{case}' = before-foreign && test -e '{marker}' && test "$*" != '-c %u:%g:%a -- {root}/data'; then uid=2000; fi
    result=0; '{stat}' "$@" "$uid" || result=$?
    case '{case}' in before-*) if test ! -e '{marker}' && test "$*" = '-c %d:%i:%s:%u:%g:%a:%h -- {file}'; then : > '{marker}'; mv '{next}' '{file}'; fi;; esac
    return "$result"
}}
head() {{
    if test "$*" = '-c 37 /proc/sys/kernel/random/boot_id'; then printf '11111111-1111-1111-1111-111111111111\n'; return; fi
    if test "$3" = /dev/fd/3; then
        '{read}' 3 "$2" || return
    else command head "$@" || return; fi
    if test ! -e '{marker}'; then
        : > '{marker}'
        case '{case}' in
            rename) mv '{next}' '{file}';;
            mode) chmod 666 '{file}';;
            hardlink) ln '{file}' '{root}/foreign-link';;
            content) printf '%s\n' '{{"state":"other"}}' > '{file}';;
            truncation) : > '{file}';;
            growth) printf '%s' 'extra' >> '{file}';;
        esac
    fi
}}
{script}
"#,
                    case = case,
                    stat = fixture_helper_path("fixture_stat").display(),
                    read = fixture_helper_path("fixture_read").display(),
                    file = file.display(),
                    next = next.display(),
                    marker = marker.display(),
                    root = root.display()
                );
                let output = std::process::Command::new("/bin/sh")
                    .args(["-c", &fixture])
                    .output()
                    .unwrap();
                let result = adb::BinaryCommandResult {
                    success: output.status.success(),
                    exit_code: output.status.code(),
                    stdout: output.stdout,
                    stderr: String::from_utf8(output.stderr).unwrap(),
                };
                if observe {
                    let value =
                        crate::observe_core::parse(std::str::from_utf8(&result.stdout).unwrap())
                            .unwrap_or_else(|error| {
                                panic!(
                                    "{case}: {error}: {}: {}",
                                    String::from_utf8_lossy(&result.stdout),
                                    result.stderr
                                )
                            });
                    let runtime = &value["data"]["files"]["runtime"];
                    if matches!(case, "rename" | "before-open") {
                        assert_eq!(runtime["status"], "present", "{case}: {value}");
                        assert_eq!(
                            runtime["data"]["state"],
                            if case == "rename" { "ready" } else { "other" }
                        );
                    } else {
                        assert_eq!(runtime["status"], "unavailable", "{case}: {value}");
                    }
                } else if matches!(case, "rename" | "before-open") {
                    let body = resident_status_body(&result).unwrap();
                    let captured = if case == "rename" { "ready" } else { "other" };
                    assert!(body.ends_with(&format!("{{\"state\":\"{captured}\"}}\n\n")));
                    assert_eq!(std::fs::read(&file).unwrap(), new);
                    assert_ne!(std::fs::metadata(&file).unwrap().ino(), original_inode);
                } else {
                    assert!(resident_status_body(&result).is_err(), "{case}");
                }
                assert_eq!(std::fs::read(&victim).unwrap(), new);
                if std::fs::symlink_metadata(&file)
                    .unwrap()
                    .file_type()
                    .is_symlink()
                {
                    std::fs::remove_file(&file).unwrap();
                }
                if marker.exists() {
                    std::fs::remove_file(&marker).unwrap();
                }
                if root.join("foreign-link").exists() {
                    std::fs::remove_file(root.join("foreign-link")).unwrap();
                }
            }
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn primary_launcher_open_is_closed_and_fixed() {
        let request: Request =
            serde_json::from_str(r#"{"action":"open-primary-launcher"}"#).unwrap();
        let expected = [
            "shell",
            "am",
            "start",
            "-W",
            "--display",
            "0",
            "-n",
            "com.qinggan.app.launcher/.activity.MainActivity",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(request.args(), expected);
        assert!(request.requires_enforcing());
        assert!(!request.observes_writer());
        for field in ["component", "display", "command", "arguments"] {
            let forged = format!(r#"{{"action":"open-primary-launcher","{field}":"foreign"}}"#);
            assert!(serde_json::from_str::<Request>(&forged).is_err());
        }
    }

    #[test]
    fn primary_ui_open_operations_do_not_follow_secondary_display_focus() {
        for (request, component) in [
            (
                Request::OpenSettings {},
                "com.qinggan.app.setting/.activity.MainActivity",
            ),
            (
                Request::OpenVehicleSettings {},
                "com.qinggan.app.vehiclesetting/.CarSettingActivity",
            ),
            (
                Request::OpenNavigation {},
                "com.pateonavi.naviapp/com.pateo.lightnavi.activity.NaviAutoActivity",
            ),
        ] {
            let expected: Vec<String> = ["shell", "am", "start", "--display", "0", "-n", component]
                .iter()
                .map(|word| word.to_string())
                .collect();
            assert_eq!(request.args(), expected);
        }
        assert!(
            serde_json::from_str::<Request>(r#"{"action":"open-settings","display":1}"#).is_err()
        );
    }

    #[test]
    fn resident_status_result_accepts_exact_document_budget_and_rejects_one_more_byte() {
        let prefix = "bootCompleted=1\nbootId=11111111-1111-1111-1111-111111111111\nenforcing=Enforcing\nbootIdAfter=11111111-1111-1111-1111-111111111111\nresident-status:\n/data/voboost/status.json\n";
        let result = |status: String| adb::BinaryCommandResult {
            success: true,
            exit_code: Some(0),
            stdout: format!("{prefix}{status}\n").into_bytes(),
            stderr: String::new(),
        };
        let boundary = format!(
            "{{\"padding\":\"{}\"}}\n",
            "x".repeat(RESIDENT_STATUS_BYTES - 15)
        );
        assert_eq!(boundary.len(), RESIDENT_STATUS_BYTES);
        assert!(resident_status_body(&result(boundary.clone())).is_ok());
        assert!(resident_status_body(&result(boundary.replace("padding", "paddingx"))).is_err());
        assert!(resident_status_body(&result(boundary[..boundary.len() - 3].to_string())).is_err());
        assert!(BOOT_OBSERVATION.contains("head -c 16385 /data/voboost/operation.json"));
        assert!(
            INSPECT.contains("if test \"$p\" = /data/voboost/status.json; then head -c 1048577")
        );
    }

    #[test]
    fn resident_status_failure_retains_bounded_stage_and_exit() {
        let result = adb::BinaryCommandResult {
            success: false,
            exit_code: Some(73),
            stdout: Vec::new(),
            stderr: format!(
                "resident-status stage=file-metadata exit=73\n{}",
                "x".repeat(4096)
            ),
        };
        let error = resident_status_body(&result).unwrap_err();
        assert!(error.contains("exit=Some(73)"));
        assert!(error.contains("stage=file-metadata"));
        assert!(error.len() < 1200);
        assert!(RESIDENT_STATUS.contains("stage=bounded-read"));
        assert!(RESIDENT_STATUS.contains("stage=boot-fence"));
    }

    #[test]
    fn resident_status_fixed_script_and_result_fail_closed() {
        let root = std::env::temp_dir().join(format!("resident-script-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let directory = root.join("data");
        std::fs::create_dir(&directory).unwrap();
        let file = directory.join("status.json");
        let status = "{\"schemaVersion\":1,\"details\":{\"b\":2,\"a\":1}}\n";
        std::fs::write(&file, status).unwrap();
        let original = std::fs::read(&file).unwrap();
        let counter = root.join("boot-count");
        let victim = root.join("victim");
        std::fs::write(&victim, &original).unwrap();
        for case in [
            "valid",
            "boundary",
            "boundaryplus",
            "truncated",
            "nonqemu",
            "nonroot",
            "permissive",
            "postpermissive",
            "postincomplete",
            "unavailable",
            "incomplete",
            "crossboot",
            "readfail",
            "statfail",
            "owner",
            "mode",
            "links",
            "filelink",
            "rootlink",
            "missing",
            "malformed",
            "duplicate",
            "nestedduplicate",
            "nul",
            "overflow",
        ] {
            std::fs::write(&counter, "0").unwrap();
            std::fs::write(
                &file,
                match case {
                    "boundary" => format!(
                        "{{\"padding\":\"{}\"}}\n",
                        "x".repeat(RESIDENT_STATUS_BYTES - 15)
                    )
                    .into_bytes(),
                    "boundaryplus" => format!(
                        "{{\"padding\":\"{}\"}}\n",
                        "x".repeat(RESIDENT_STATUS_BYTES - 14)
                    )
                    .into_bytes(),
                    "truncated" => b"{\"padding\":\"truncated\n".to_vec(),
                    "malformed" => "{\n".as_bytes().to_vec(),
                    "duplicate" => b"{\"a\":1,\"a\":2}\n".to_vec(),
                    "nestedduplicate" => b"{\"a\":{\"b\":1,\"b\":2}}\n".to_vec(),
                    "nul" => b"{\"a\":1\0}\n".to_vec(),
                    "overflow" => vec![b' '; RESIDENT_STATUS_BYTES + 1],
                    _ => original.clone(),
                },
            )
            .unwrap();
            let size = std::fs::metadata(&file).unwrap().len();
            if case == "filelink" {
                std::fs::remove_file(&file).unwrap();
                std::os::unix::fs::symlink(&victim, &file).unwrap();
            }
            if case == "rootlink" {
                std::fs::rename(&directory, root.join("real-data")).unwrap();
                std::os::unix::fs::symlink(root.join("real-data"), &directory).unwrap();
            }
            let script = RESIDENT_STATUS
                .replace(
                    "root=/data/voboost;",
                    &format!("root={};", directory.display()),
                )
                .replace("/proc/$$/fd/3", "/dev/fd/3");
            let fixture = format!(
                r#"
getprop() {{ case "$1" in ro.kernel.qemu) test '{case}' != nonqemu && printf '1\n';; sys.boot_completed) if test '{case}' = incomplete || {{ test '{case}' = postincomplete && test "$(cat '{counter}')" = 2; }}; then printf '0\n'; else printf '1\n'; fi;; *) return 99;; esac; }}
id() {{ if test '{case}' = nonroot; then printf '2000\n'; else printf '0\n'; fi; }}
getenforce() {{ test '{case}' != unavailable || return 1; if test '{case}' = permissive || {{ test '{case}' = postpermissive && test "$(cat '{counter}')" = 2; }}; then printf 'Permissive\n'; else printf 'Enforcing\n'; fi; }}
stat() {{ test '{case}' != statfail || return 1; case "$*" in *'%d:%i:%s:%u:%g:%a:%h'*) printf '1:2:{size}:0:0:644:1\n';; *'%d:%i:%s:%u:%g:%a'*) printf '1:2:{size}:0:0:644\n';; *' %h '*) printf '1\n';; *'%u:%g:%a:%h'*) case '{case}' in owner) printf '2000:0:644:1\n';; mode) printf '0:0:666:1\n';; links) printf '0:0:644:2\n';; *) printf '0:0:644:1\n';; esac;; *'%d:%i:%s:%u:%g:%a:%h'*) printf '1:2:{size}:0:0:644:1\n';; *'%u:%g:%a'*) printf '0:0:755\n';; *' %s '*) printf '{size}\n';; *) return 99;; esac; }}
head() {{ if command test "$*" = '-c 37 /proc/sys/kernel/random/boot_id'; then n=$(cat '{counter}'); n=$((n+1)); printf '%s' "$n" > '{counter}'; if command test '{case}' = crossboot && command test "$n" = 2; then printf '22222222-2222-2222-2222-222222222222\n'; else printf '11111111-1111-1111-1111-111111111111\n'; fi; else command test '{case}' != readfail || return 1; if command test "$*" = '-c 1048577 /dev/fd/3'; then '{read}' 3 1048577; else command head "$@"; fi; fi; }}
test() {{ case "$*" in '-f {file}') command test '{case}' != missing;; *) command test "$@";; esac; }}
{script}
"#,
                counter = counter.display(),
                read = fixture_helper_path("fixture_read").display(),
                file = file.display()
            );
            let output = std::process::Command::new("/bin/sh")
                .args(["-c", &fixture])
                .output()
                .unwrap();
            let result = adb::BinaryCommandResult {
                success: output.status.success(),
                exit_code: output.status.code(),
                stdout: output.stdout,
                stderr: String::from_utf8(output.stderr).unwrap(),
            };
            if case == "boundary" {
                let body = resident_status_body(&result).unwrap();
                assert!(body.len() > RESIDENT_STATUS_BYTES);
                assert!(body.len() <= RESIDENT_STATUS_ENVELOPE_BYTES);
            } else if case == "valid" {
                let body = resident_status_body(&result).unwrap();
                assert!(body.ends_with(&format!(
                    "resident-status:\n/data/voboost/status.json\n{status}\n"
                )));
                assert!(result.stderr.is_empty());
                for bad in [
                    body.replace("bootIdAfter=11111111", "bootIdAfter=22222222"),
                    body.replace("enforcing=Enforcing", "enforcing=Permissive"),
                    body.replace("bootCompleted=1", "bootCompleted=0"),
                    body.replace("bootId=11111111", "bootId=caller"),
                    body.trim_end().to_string(),
                ] {
                    let bad = adb::BinaryCommandResult {
                        stdout: bad.into_bytes(),
                        success: result.success,
                        exit_code: result.exit_code,
                        stderr: result.stderr.clone(),
                    };
                    assert!(resident_status_body(&bad).is_err());
                }
                for (success, exit_code, stderr) in [
                    (false, Some(73), ""),
                    (true, Some(0), "foreign"),
                    (true, None, ""),
                ] {
                    let bad = adb::BinaryCommandResult {
                        success,
                        exit_code,
                        stderr: stderr.into(),
                        stdout: result.stdout.clone(),
                    };
                    assert!(resident_status_body(&bad).is_err());
                }
            } else {
                assert!(resident_status_body(&result).is_err(), "{case}");
            }
            if case == "filelink" {
                assert!(std::fs::symlink_metadata(&file)
                    .unwrap()
                    .file_type()
                    .is_symlink());
                std::fs::remove_file(&file).unwrap();
                std::fs::write(&file, &original).unwrap();
            }
            if case == "rootlink" {
                assert!(std::fs::symlink_metadata(&directory)
                    .unwrap()
                    .file_type()
                    .is_symlink());
                std::fs::remove_file(&directory).unwrap();
                std::fs::rename(root.join("real-data"), &directory).unwrap();
            }
            assert_eq!(std::fs::read(&victim).unwrap(), original);
            assert_eq!(
                std::fs::metadata(&file).unwrap().len(),
                size,
                "{case} modified source"
            );
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn resident_status_request_is_closed() {
        let request: Request = serde_json::from_str(r#"{"action":"resident-status"}"#).unwrap();
        assert!(request.observes_writer());
        assert!(request.requires_enforcing());
        for field in ["path", "shell", "bootId", "command", "output"] {
            assert!(serde_json::from_value::<Request>(
                json!({"action":"resident-status",field:"x"})
            )
            .is_err());
        }
        assert_eq!(&request.args()[..4], ["shell", "-T", "sh", "-c"]);
    }

    #[test]
    fn boot_observation_reads_real_enforcement_only_on_an_existing_root_emulator() {
        let request: Request = serde_json::from_str(r#"{"action":"boot-observation"}"#).unwrap();
        let args = request.args();
        assert_eq!(&args[..4], ["shell", "-T", "sh", "-c"]);
        for (qemu, uid, enforcement, stage) in [
            ("1", "0", "Permissive", None),
            ("1", "0", "Enforcing", None),
            ("0", "0", "Enforcing", Some("identity")),
            ("1", "2000", "Permissive", Some("root")),
        ] {
            let fixture = format!(
                r#"getprop() {{ case "$1" in ro.kernel.qemu) echo '{qemu}';; sys.boot_completed) echo 1;; *) exit 99;; esac; }}
id() {{ command test "$1" = -u || exit 99; echo '{uid}'; }}
getenforce() {{ echo '{enforcement}'; }}
head() {{ command test "$*" = '-c 37 /proc/sys/kernel/random/boot_id' || exit 99; printf '11111111-1111-1111-1111-111111111111\n'; }}
test() {{ case "$*" in '-L /data/voboost/operation.json'|'-e /data/voboost/operation.json') return 1;; *) command test "$@";; esac; }}
{}
"#,
                args[4]
            );
            let result = std::process::Command::new("/bin/sh")
                .args(["-c", &fixture])
                .output()
                .unwrap();
            let body = String::from_utf8(result.stdout).unwrap();
            let stderr = String::from_utf8(result.stderr).unwrap();
            if let Some(stage) = stage {
                assert_eq!(result.status.code(), Some(73));
                assert_eq!(stderr, format!("boot-observation guard failed: {stage}\n"));
                assert!(body.is_empty());
            } else {
                assert!(result.status.success());
                assert!(stderr.is_empty());
                assert_eq!(
                    body,
                    format!(
                        "bootCompleted=1\nbootId=11111111-1111-1111-1111-111111111111\nenforcing={enforcement}\noperation:\n"
                    )
                );
                validate_boot_observation(&body).unwrap();
            }
        }
    }

    #[tokio::test]
    async fn settings_uninstall_ready_never_provisions_root_and_fails_closed() {
        for failure in [None, Some(0), Some(1), Some(2)] {
            let mut calls = Vec::new();
            let result = settings_uninstall_ready(|operation| {
                let index = calls.len();
                calls.push(match operation {
                    AdbOperation::WaitForDevice => "wait",
                    AdbOperation::EmulatorGuard => "existing-root-enforcing",
                    _ => panic!("read-only observer issued an unauthorized operation"),
                });
                std::future::ready(if failure == Some(index) {
                    Err("transport or guard unavailable".into())
                } else if failure == Some(2) {
                    Ok("different guard\n".into())
                } else {
                    Ok(if index == 1 {
                        "voboost-emulator-enforcing-root-v1\n"
                    } else {
                        ""
                    }
                    .into())
                })
            })
            .await;
            assert_eq!(result.is_ok(), failure.is_none());
            assert_eq!(
                calls,
                if failure == Some(0) {
                    vec!["wait"]
                } else {
                    vec!["wait", "existing-root-enforcing"]
                }
            );
        }
    }

    #[test]
    fn package_list_rejects_duplicate_and_partial_system_output() {
        let request: Request = serde_json::from_str(r#"{"action":"package-list"}"#).unwrap();
        assert!(request.observes_writer());
        assert!(request.requires_enforcing());
        assert!(request
            .args()
            .last()
            .unwrap()
            .contains("cmd package list packages --user 0"));
        let frame = "bootId=11111111-1111-1111-1111-111111111111\npackage-list-v1\npackage:android\npackage:com.example.app\nend\n";
        let result = |body: &str| adb::BinaryCommandResult {
            success: true,
            exit_code: Some(0),
            stdout: body.as_bytes().to_vec(),
            stderr: String::new(),
        };
        assert!(package_list_body(&result(frame)).is_ok());
        for bad in [
            frame.replace("end\n", ""),
            frame.replace("end\n", "package:android\nend\n"),
            frame.replace("package:android", "package:bad"),
        ] {
            assert!(package_list_body(&result(&bad)).is_err());
        }
    }

    #[test]
    fn package_inventory_rejects_partial_or_forged_frames() {
        let request: Request = serde_json::from_str(r#"{"action":"package-inventory"}"#).unwrap();
        assert!(request.observes_writer());
        assert!(request.requires_enforcing());
        assert!(request
            .args()
            .last()
            .unwrap()
            .contains("Main package-inventory;;"));
        let frame = "bootId=11111111-1111-1111-1111-111111111111\npackage-inventory-v1\ncom.example.app\tcom.example.app\nend\n";
        let result = |body: &str| adb::BinaryCommandResult {
            success: true,
            exit_code: Some(0),
            stdout: body.as_bytes().to_vec(),
            stderr: String::new(),
        };
        assert!(package_inventory_body(&result(frame)).is_ok());
        for bad in [
            frame.replace("end\n", ""),
            frame.replace("com.example.app\t", "bad\t"),
            frame.replace("end\n", "com.example.app\tcom.example.app\nend\n"),
            frame.replace("bootId=111", "bootId=zzz"),
        ] {
            assert!(package_inventory_body(&result(&bad)).is_err());
        }
    }

    #[test]
    fn fixture_state_distinguishes_package_manager_failure_from_absence() {
        let request: Request = serde_json::from_str(r#"{"action":"fixture-state"}"#).unwrap();
        assert!(request.observes_writer());
        assert!(request.requires_enforcing());
        assert_eq!(request.args(), ["shell", "-T", "sh", "-c", FIXTURE_STATE]);
        let guards = r#"getprop() { printf '1\n'; }; id() { printf '0\n'; }; getenforce() { printf 'Enforcing\n'; }; head() { printf '11111111-1111-1111-1111-111111111111\n'; }; "#;
        let unavailable_awk = r#"awk() { printf 'Segmentation fault\n' >&2; return 139; }; "#;
        for (command, expected) in [
            ("return 1", None),
            ("printf 'Error: service unavailable\\n'", None),
            ("printf 'package:ru.voboost.tests.launcherfixture\\n'; return 1", None),
            ("printf 'package:ru.voboost.tests.launcherfixture\\npackage:ru.voboost.tests.launcherfixture\\n'", None),
            ("printf 'package:ru.voboost.tests.launcherfixture\\nwarning\\n'", None),
            ("printf 'Warning: no user\\n' >&2", None),
            ("return 0", Some("absent")),
            ("printf 'package:ru.voboost.tests.launcherfixtureer\\n'", Some("absent")),
            ("printf 'package:ru.voboost.tests.launcherfixture\\n'", Some("present")),
        ] {
            let script = format!(
                "{guards}{unavailable_awk}cmd() {{ test \"$*\" = 'package list packages --user 0 ru.voboost.tests.launcherfixture' || return 1; {command}; }}; {FIXTURE_STATE}"
            );
            let result = std::process::Command::new("/bin/sh")
                .args(["-c", &script])
                .output()
                .unwrap();
            let observed = adb::BinaryCommandResult {
                success: result.status.success(),
                exit_code: result.status.code(),
                stdout: result.stdout,
                stderr: String::from_utf8(result.stderr).unwrap(),
            };
            let actual = fixture_state_body(&observed);
            if let Some(state) = expected {
                assert_eq!(
                    actual.expect("working PackageManager does not require awk"),
                    format!("fixture-state-v1\nbootId=11111111-1111-1111-1111-111111111111\npackage=ru.voboost.tests.launcherfixture\nstate={state}\n")
                );
            } else {
                assert!(actual.is_err(), "{command} unexpectedly returned {actual:?}");
            }
        }
    }

    #[test]
    fn fixture_classification_is_fixed_read_only_and_strict() {
        let request: Request =
            serde_json::from_str(r#"{"action":"fixture-classification"}"#).unwrap();
        assert!(request.observes_writer());
        assert!(request.requires_enforcing());
        assert!(serde_json::from_str::<Request>(
            r#"{"action":"fixture-classification","package":"foreign"}"#
        )
        .is_err());
        let input = observation_input(&AdbOperation::EmulatorCheck(request))
            .unwrap()
            .unwrap();
        assert!(String::from_utf8(input)
            .unwrap()
            .contains("Main fixture-classification;;"));
        let prefix = "fixture-classification-v1\nbootId=abcdefab-cdef-abcd-efab-cdefabcdefab\npackage=ru.voboost.tests.launcherfixture\nstate=";
        let present =
            format!("{prefix}present\nuid=10123\nflags=128\nsystem=false\nupdatedSystem=true\n");
        let absent = format!("{prefix}absent\n");
        for body in [&present, &absent] {
            let result = adb::BinaryCommandResult {
                success: true,
                exit_code: Some(0),
                stdout: body.as_bytes().to_vec(),
                stderr: String::new(),
            };
            assert_eq!(fixture_classification_body(&result).unwrap(), *body);
        }
        for body in [
            present.replace("10123", "100000"),
            present.replace("10123", "010123"),
            present.replace("flags=128", "flags=4294967296"),
            present.replace("system=false", "system=true"),
            present.replace('\n', "\r\n"),
            format!("{absent}\n"),
            absent.replace("launcherfixture", "foreign"),
            "error".into(),
        ] {
            let result = adb::BinaryCommandResult {
                success: true,
                exit_code: Some(0),
                stdout: body.into_bytes(),
                stderr: String::new(),
            };
            assert!(fixture_classification_body(&result).is_err());
        }
        for (success, exit_code) in [(false, Some(1)), (true, Some(1)), (true, None)] {
            let result = adb::BinaryCommandResult {
                success,
                exit_code,
                stdout: absent.as_bytes().to_vec(),
                stderr: String::new(),
            };
            assert!(fixture_classification_body(&result).is_err());
        }
    }

    #[test]
    fn fixture_state_rejects_failed_ambiguous_or_noncanonical_receipts() {
        let frame = "fixture-inventory-v1\nbootId=abcdefab-cdef-abcd-efab-cdefabcdefab\n";
        for body in [
            frame.trim_end().into(),
            frame.replace('\n', "\r\n"),
            frame.to_uppercase(),
            format!("{frame}\n"),
            format!("{frame}package:ru.voboost.tests.launcherfixture"),
            format!("{frame}package:ru.voboost.tests.launcherfixture uid:100000\n"),
            format!("{frame}package:ru.voboost.tests.launcherfixture..other\n"),
            format!("{frame}package:foreign.app\n"),
            format!("{frame}package:ru.voboost.tests.launcherfixture\0\n"),
            format!(
                "{frame}package:ru.voboost.tests.launcherfixture.{}\n",
                "x".repeat(4096)
            ),
            frame.replace("bootId=", "bootId=\0"),
        ] {
            let result = adb::BinaryCommandResult {
                success: true,
                exit_code: Some(0),
                stdout: body.into_bytes(),
                stderr: String::new(),
            };
            assert!(fixture_state_body(&result).is_err());
        }
        for (success, exit_code, stderr) in [
            (false, Some(1), ""),
            (true, Some(1), ""),
            (true, None, ""),
            (true, Some(0), "warning"),
        ] {
            let result = adb::BinaryCommandResult {
                success,
                exit_code,
                stdout: frame.as_bytes().to_vec(),
                stderr: stderr.into(),
            };
            assert!(fixture_state_body(&result).is_err());
        }
    }

    #[test]
    fn locale_observation_reads_binder_configuration_without_preparation_or_mutation() {
        let request: Request = serde_json::from_str(r#"{"action":"locale-observation"}"#).unwrap();
        assert!(request.observes_writer());
        assert!(request.requires_enforcing());
        assert_eq!(
            request.args(),
            ["shell", "-T", "sh", "-c", LOCALE_OBSERVATION]
        );
        for field in ["shell", "path", "arguments", "locale"] {
            assert!(serde_json::from_value::<Request>(
                json!({"action":"locale-observation",field:"x"})
            )
            .is_err());
        }
        let fixture = r#"getprop() { printf '1\n'; }; id() { printf '0\n'; }; head() { printf '11111111-1111-1111-1111-111111111111\n'; }; am() { printf 'config: en-rUS-ldltr-sw720dp\nabi: arm64-v8a\n'; }; "#;
        for (enforcement, success) in [("Enforcing", true), ("Permissive", false)] {
            let output = std::process::Command::new("/bin/sh").args(["-c", &format!("{fixture} getenforce() {{ printf '{enforcement}\\n'; }}; {LOCALE_OBSERVATION}")]).output().unwrap();
            assert_eq!(output.status.success(), success);
            if success {
                assert_eq!(String::from_utf8(output.stdout).unwrap(), "locale-observation-v1\nbootId=11111111-1111-1111-1111-111111111111\nconfig: en-rUS-ldltr-sw720dp\nabi: arm64-v8a\n");
            } else {
                assert_eq!(output.status.code(), Some(73));
                assert!(output.stdout.is_empty());
            }
        }
    }

    #[test]
    fn boot_observation_is_closed_bounded_and_validates_mandatory_durable_state() {
        let request: Request = serde_json::from_str(r#"{"action":"boot-observation"}"#).unwrap();
        assert_eq!(request, Request::BootObservation {});
        assert!(request.observes_writer());
        assert!(!request.requires_enforcing());
        assert_eq!(
            request.args(),
            ["shell", "-T", "sh", "-c", BOOT_OBSERVATION]
        );
        assert_eq!(
            AdbOperation::EmulatorCheck(request).deadline(),
            std::time::Duration::from_secs(20)
        );
        for field in ["shell", "path", "bootId", "transactionId"] {
            assert!(serde_json::from_value::<Request>(
                json!({"action":"boot-observation",field:"x"})
            )
            .is_err());
        }
        for optional in [
            "pm ", "logcat", "dumpsys", "dmesg", "pidof", "su ", "stack", "binder",
        ] {
            assert!(!BOOT_OBSERVATION.contains(optional));
        }
        let prefix = "bootCompleted=1\nbootId=11111111-1111-1111-1111-111111111111\nenforcing=Enforcing\noperation:\n";
        assert!(validate_boot_observation(prefix).is_ok());
        let operation = std::str::from_utf8(include_bytes!(
            "../../tests/fixtures/wire/operation-install-complete.json"
        ))
        .unwrap();
        assert!(validate_boot_observation(&format!("{prefix}{operation}")).is_ok());
        for bad in [
            prefix.replace("bootCompleted=1", "bootCompleted=2"),
            prefix.replace("Enforcing", "Disabled"),
            prefix.replace("11111111-1111-1111-1111-111111111111", "caller-boot"),
            format!("{prefix}{{}}\n"),
            format!("{prefix}{}", "x".repeat(16385)),
            format!(
                "{prefix}{}",
                operation.replace("\"schemaVersion\":1", "\"extra\":1,\"schemaVersion\":1")
            ),
        ] {
            assert!(validate_boot_observation(&bad).is_err());
        }
    }

    #[test]
    fn boot_observation_preserves_unset_completion_without_accepting_malformed_state() {
        let body = "bootCompleted=\nbootId=11111111-1111-1111-1111-111111111111\nenforcing=Enforcing\noperation:\n";
        assert!(validate_boot_observation(body).is_ok());
        let operation = std::str::from_utf8(include_bytes!(
            "../../tests/fixtures/wire/operation-install-complete.json"
        ))
        .unwrap();
        assert!(validate_boot_observation(&format!("{body}{operation}")).is_ok());
        for bad in [
            body.replace("bootCompleted=\n", "bootCompleted=2\n"),
            body.replace("bootCompleted=\n", "bootCompleted= \n"),
            body.replace("bootId=", "bootCompleted=1\nbootId="),
            body.replace("Enforcing", "Disabled"),
            body.trim_end().to_string(),
            format!("{body}{operation}{operation}"),
            format!(
                "{body}{}",
                operation.replace("\"schemaVersion\":1", "\"extra\":1,\"schemaVersion\":1")
            ),
        ] {
            assert!(validate_boot_observation(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn boot_rejection_diagnostic_is_bounded_content_free_and_fail_closed() {
        let prefix = "bootCompleted=1\nbootId=11111111-1111-1111-1111-111111111111\nenforcing=Enforcing\noperation:\n";
        for completion in ["", "0", "1"] {
            for enforcing in ["Enforcing", "Permissive"] {
                let body = prefix
                    .replace("bootCompleted=1", &format!("bootCompleted={completion}"))
                    .replace("Enforcing", enforcing);
                let mut stderr = Vec::new();
                assert!(validate_boot_observation_with_diagnostic(&body, &mut stderr).is_ok());
                assert!(stderr.is_empty());
            }
        }
        for body in [
            String::new(),
            prefix.replace("bootCompleted=1", "bootCompleted=2"),
            prefix.replace("bootCompleted=1", "private-prefix-sentinel\r\0\u{1b}Ж"),
            prefix.replace(
                "bootCompleted=1",
                &format!("{}Жprivate-prefix-sentinel", "a".repeat(63)),
            ),
            prefix.replace(
                "11111111-1111-1111-1111-111111111111",
                "private-uuid-sentinel",
            ),
            prefix.replace("Enforcing", "Disabled"),
            format!("{prefix}private-operation-sentinel"),
        ] {
            let expected = validate_boot_observation(&body).unwrap_err();
            let mut stderr = Vec::new();
            assert_eq!(
                validate_boot_observation_with_diagnostic(&body, &mut stderr),
                Err(expected)
            );
            let text = String::from_utf8(stderr).unwrap();
            assert!(text.starts_with("boot-observation rejected stdout_bytes="));
            assert_eq!(text.lines().count(), 1);
            assert!(text.len() <= 512);
            for secret in [
                "private-prefix-sentinel",
                "private-uuid-sentinel",
                "private-operation-sentinel",
                "11111111-1111-1111-1111-111111111111",
                "Ж",
            ] {
                assert!(!text.contains(secret));
            }
            if body.starts_with("private-prefix") {
                assert!(text.contains("sample_cr=1 sample_nul=1 sample_esc=1 sample_non_ascii=2"));
            }
            if body.starts_with(&"a".repeat(63)) {
                assert!(text.contains("sample_bytes=64 sample_truncated=true"));
            }
        }
        let mut stderr = Vec::new();
        assert!(validate_boot_observation_with_diagnostic("", &mut stderr).is_err());
        assert_eq!(String::from_utf8(stderr).unwrap(), "boot-observation rejected stdout_bytes=0 first_line_bytes=0 first_line_lf=false expected_prefix=false sample_bytes=0 sample_truncated=false sample_cr=0 sample_nul=0 sample_esc=0 sample_non_ascii=0\n");
        struct FailedWrite;
        impl Write for FailedWrite {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::Error::other("test writer unavailable"))
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        assert!(validate_boot_observation_with_diagnostic("", &mut FailedWrite).is_err());
    }

    #[test]
    fn active_writer_captures_do_not_prepare_root_or_acquire_its_lease() {
        for request in [
            Request::Inspect,
            Request::BootObservation {},
            Request::ResidentStatus {},
            Request::Snapshot,
            Request::Screenshot {
                output: "/tmp/new.png".into(),
                display: Display::Primary,
                voyemu_capture: None,
            },
            Request::ObserveSettingsUninstall {},
        ] {
            assert!(request.observes_writer());
            assert_eq!(
                request.requires_enforcing(),
                !matches!(request, Request::BootObservation {})
            );
        }
        for request in [
            Request::OpenSettings {},
            Request::Reboot,
            Request::Key { key: Key::Sleep },
            Request::Tap {
                x: 12,
                y: 24,
                expected_window: window(),
                expected_target: target(),
            },
            Request::InstallFixture {
                apk: "/owned/voboost-launcher-fixture.apk".into(),
                package: "ru.voboost.tests.launcherfixture".into(),
            },
        ] {
            assert!(!request.observes_writer());
            assert!(request.requires_enforcing());
        }
    }
    #[test]
    fn request_rejects_shell_overrides_and_unbounded_ui_inputs() {
        for value in [
            r#"{"action":"shell","command":"true"}"#,
            r#"{"action":"tap","x":1,"y":2,"command":"true"}"#,
        ] {
            assert!(serde_json::from_str::<Request>(value).is_err());
        }
        assert!(Request::Tap {
            x: 4096,
            y: 0,
            expected_window: window(),
            expected_target: target()
        }
        .validate()
        .is_err());
        assert!(Request::Text {
            value: "$(touch /x)".into()
        }
        .validate()
        .is_err());
        assert!(Request::RemoveFixture {
            package: "ru.voboost".into()
        }
        .validate()
        .is_err());
        assert!(Request::Swipe {
            x1: 0,
            y1: 0,
            x2: 1,
            y2: 1,
            milliseconds: 0,
            expected_window: window(),
            expected_target: target()
        }
        .validate()
        .is_err());
    }

    #[test]
    fn qnx_stock_observation_request_is_bounded_and_host_only() {
        let mut wire = json!({
            "action": "qnx-stock",
            "bootId": "11111111-1111-1111-1111-111111111111",
            "candidateSignature": "ab".repeat(64),
            "productPublicRoot": "/owned/product.pub"
        });
        let request = serde_json::from_value::<Request>(wire.clone());
        if !cfg!(feature = "emulator-driver") {
            assert!(request.is_err());
            return;
        }
        let request = request.unwrap();
        assert!(request.validate().is_ok());
        assert!(request.requires_enforcing());
        assert!(!request.prepares_device());

        for (field, value) in [
            ("bootId", json!("wrong-boot")),
            ("candidateSignature", json!("AB".repeat(64))),
            ("candidateSignature", json!("ab".repeat(32))),
            ("productPublicRoot", json!("relative.pub")),
        ] {
            let mut invalid = wire.clone();
            invalid[field] = value;
            assert!(serde_json::from_value::<Request>(invalid)
                .unwrap()
                .validate()
                .is_err());
        }
        wire["command"] = json!("true");
        assert!(serde_json::from_value::<Request>(wire).is_err());
    }
    #[test]
    fn settings_observer_rejects_supplied_proof_and_requires_a_new_boot() {
        assert!(serde_json::from_str::<Request>(
            r#"{"action":"observe-settings-uninstall","proof":true}"#
        )
        .is_err());
        assert!(serde_json::from_str::<Request>(
            r#"{"action":"observe-settings-uninstall","path":"/foreign"}"#
        )
        .is_err());
        assert!(Request::ObserveSettingsUninstall {}.validate().is_ok());
        assert!(std::panic::catch_unwind(|| Request::ObserveSettingsUninstall {}.args()).is_err());
        let bytes = include_bytes!("../../tests/fixtures/wire/uninstall-absence.json");
        let value: serde_json::Value = serde_json::from_slice(bytes).unwrap();
        let boot = value["bootId"].as_str().unwrap();
        assert!(crate::device_core::uninstall_absence_after_boot(bytes, boot).is_err());
        assert!(crate::device_core::uninstall_absence_after_boot(
            bytes,
            "01234567-89ab-cdef-0123-456789abcdef"
        )
        .is_ok());
    }

    #[test]
    fn secondary_screenshot_uses_fixed_display() {
        let output = if cfg!(windows) {
            "C:/capture.png"
        } else {
            "/capture.png"
        };
        for (value, display, args) in [
            (
                r#"{"action":"screenshot","output":"/capture.png"}"#,
                Display::Primary,
                vec!["exec-out", "screencap", "-p"],
            ),
            (
                r#"{"action":"screenshot","output":"/capture.png","display":"primary"}"#,
                Display::Primary,
                vec!["exec-out", "screencap", "-p"],
            ),
            (
                r#"{"action":"screenshot","output":"/capture.png","display":"secondary"}"#,
                Display::Secondary,
                vec!["exec-out", "screencap", "-d", "1", "-p"],
            ),
        ] {
            let request: Request =
                serde_json::from_str(&value.replace("/capture.png", output)).unwrap();
            assert_eq!(
                request,
                Request::Screenshot {
                    output: output.into(),
                    display,
                    voyemu_capture: None,
                }
            );
            request.validate().unwrap();
            let operation = AdbOperation::EmulatorCheck(request);
            assert_eq!(operation.adb_args(), args);
            assert_eq!(operation.id(), "emulator-check");
            assert_eq!(operation.deadline(), std::time::Duration::from_secs(180));
        }
        for value in [
            r#"{"action":"screenshot","output":"/capture.png","display":1}"#,
            r#"{"action":"screenshot","output":"/capture.png","display":null}"#,
            r#"{"action":"screenshot","output":"/capture.png","display":"1"}"#,
            r#"{"action":"screenshot","output":"/capture.png","display":"other"}"#,
            r#"{"action":"screenshot","output":"/capture.png","display":"secondary","display":"primary"}"#,
            r#"{"action":"screenshot","output":"/capture.png","display":"secondary","args":["-d","2"]}"#,
            r#"{"action":"screenshot","output":"/capture.png","display":"secondary","command":"true"}"#,
        ] {
            assert!(serde_json::from_str::<Request>(value).is_err(), "{value}");
        }
    }

    #[test]
    fn vehicle_settings_launch_is_fixed_and_rejects_caller_arguments() {
        let request = serde_json::from_str::<Request>(r#"{"action":"open-vehicle-settings"}"#)
            .expect("closed stock vehicle launch");
        assert!(request.validate().is_ok());
        assert!(!request.observes_writer());
        assert_eq!(
            request.args(),
            [
                "shell",
                "am",
                "start",
                "--display",
                "0",
                "-n",
                "com.qinggan.app.vehiclesetting/.CarSettingActivity"
            ]
        );
        for extra in [
            r#""component":"com.other/.Activity""#,
            r#""command":"true""#,
            r#""args":["--user","0"]"#,
            r#""intent":"com.other.ACTION""#,
            r#""output":"/tmp/x""#,
        ] {
            let value = format!(r#"{{"action":"open-vehicle-settings",{extra}}}"#);
            assert!(serde_json::from_str::<Request>(&value).is_err(), "{value}");
        }
    }

    #[test]
    fn navigation_launch_is_fixed_and_rejects_caller_arguments() {
        let request = serde_json::from_str::<Request>(r#"{"action":"open-navigation"}"#)
            .expect("closed stock navigation launch");
        assert!(request.validate().is_ok());
        assert!(!request.observes_writer());
        assert_eq!(
            request.args(),
            [
                "shell",
                "am",
                "start",
                "--display",
                "0",
                "-n",
                "com.pateonavi.naviapp/com.pateo.lightnavi.activity.NaviAutoActivity"
            ]
        );
        for extra in [
            r#""component":"com.other/.Activity""#,
            r#""command":"true""#,
            r#""args":["--user","0"]"#,
            r#""intent":"com.other.ACTION""#,
            r#""output":"/tmp/x""#,
        ] {
            let value = format!(r#"{{"action":"open-navigation",{extra}}}"#);
            assert!(serde_json::from_str::<Request>(&value).is_err(), "{value}");
        }
    }

    #[test]
    fn inspect_oem_inventory_has_complete_bounded_producer() {
        assert!(INSPECT.contains(include_str!("inspect-oem-processes.sh")));
        let source = include_str!("inspect-oem-processes.sh");
        assert!(source.contains("ps -A -o PID,NAME 2>&1"));
        assert!(source.contains("inventoryStatus=complete"));
        assert!(source.contains("inventoryEnd=complete"));
        assert!(source.contains("inventoryStatus=unavailable"));
        assert!(source.contains("-le 131072"));
    }

    #[cfg(unix)]
    #[test]
    fn nested_helper_shell_preserves_empty_gesture_arguments() {
        use base64ct::{Base64, Encoding};
        use std::os::unix::fs::PermissionsExt;
        let directory = std::env::temp_dir().join(format!("gesture-argv-{}", std::process::id()));
        std::fs::create_dir(&directory).unwrap();
        let executable = directory.join("app_process");
        std::fs::write(&executable, "#!/bin/sh\nprintf '%s\\0' \"$@\"\n").unwrap();
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
        for text in ["", "quoted '\" $(touch must-not-exist); русский"] {
            let mut expected_window = window();
            expected_window.title = String::new();
            let mut expected_target = target();
            expected_target.resource = String::new();
            expected_target.text = text.into();
            expected_target.window_title = String::new();
            let gesture = gesture_args(
                "tap",
                &expected_window,
                &expected_target,
                [12, 24, 12, 24, 0],
            );
            // Exercise the real generated inner launch branch through its outer shell.
            // Only app_process is stubbed; its NUL-separated argv is the evidence.
            let branch = gesture[4]
                .rsplit_once("case \"$VOBOOST_UI_MODE\" in\n")
                .expect("generated compact helper launch branch")
                .1
                .split_once("\n' </dev/null")
                .unwrap()
                .0;
            let command =
                format!("VOBOOST_UI_MODE=helper sh -c 'case \"$VOBOOST_UI_MODE\" in\n{branch}\n'");
            let path = format!("{}:{}", directory.display(), std::env::var("PATH").unwrap());
            let output = std::process::Command::new("sh")
                .env("PATH", path)
                .args(["-c", &command])
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            let arguments: Vec<&[u8]> = output.stdout.split(|byte| *byte == 0).collect();
            assert_eq!(arguments.last(), Some(&&b""[..]));
            assert_eq!(arguments.len(), 30); // five app_process words + 24 gesture words + terminator
            let words = &arguments[5..29];
            assert_eq!(words[0], b"tap");
            assert_eq!(words[6], b"");
            assert_eq!(words[7], Base64::encode_string(text.as_bytes()).as_bytes());
            assert_eq!(words[19], b"");
            assert_eq!(words[21], b"");
        }
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn every_action_uses_closed_arguments_and_requires_an_emulator() {
        assert!(emulator_serial("emulator-5562"));
        for id in ["vehicle-1", "emulator-05562", "emulator-5563", "emulator-0"] {
            assert!(!emulator_serial(id));
        }
        let gesture = Request::Tap {
            x: 12,
            y: 24,
            expected_window: window(),
            expected_target: target(),
        }
        .args();
        assert_eq!(&gesture[..4], ["shell", "-T", "sh", "-c"]);
        assert!(gesture[4].contains("ru.voboost.installer.observation.Main '\"'\"'tap'\"'\"'"));
        assert!(!gesture[4].contains("input tap"));
        assert_eq!(
            Request::Key { key: Key::Back }.args(),
            ["shell", "input", "keyevent", "4"]
        );
        assert_eq!(
            Request::Key { key: Key::Wake }.args(),
            ["shell", "input", "keyevent", "224"]
        );
        assert_eq!(
            Request::Key { key: Key::Sleep }.args(),
            ["shell", "input", "keyevent", "223"]
        );
        assert!(!GUARD.contains("setenforce"));
    }
}

#[cfg(all(test, unix))]
mod home_art_tests {
    use std::process::Command;

    #[test]
    fn native_state_input_has_independent_fixed_canbus_process_identity() {
        let script = include_str!("inspect-current-process-identities.sh");
        let line = script
            .lines()
            .find(|line| line.starts_with("for identity_name in "))
            .unwrap();
        let names: Vec<_> = line
            .strip_prefix("for identity_name in ")
            .unwrap()
            .strip_suffix("; do")
            .unwrap()
            .split_whitespace()
            .collect();
        assert!(
            names.contains(&"com.qinggan.canbus.service"),
            "native state input needs its own real /proc lifetime"
        );
        for owner in [
            "com.qinggan.app.setting",
            "com.qinggan.app.launcher",
            "com.qinggan.app.vehiclesetting",
            "com.qinggan.app.settingnewwork",
            "com.qinggan.systemui",
            "com.qinggan.bluetoothphone",
            "com.qinggan.media",
        ] {
            assert!(
                names.contains(&owner),
                "i18n owner needs its independently observed /proc lifetime: {owner}"
            );
        }

        assert_eq!(
            names.iter().collect::<std::collections::HashSet<_>>().len(),
            names.len()
        );
        assert!(script.contains("test \"$identity_cmd\" = \"$identity_name\""));
        assert!(script
            .contains("test \"$(identity_starttime \"$identity_pid\")\" = \"$identity_start\""));
        assert!(script.contains("$(getenforce)\" = Enforcing"));
    }

    #[test]
    fn complete_inspect_script_has_valid_shell_syntax() {
        let output = Command::new("/bin/sh")
            .args(["-n", "-c", super::INSPECT])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn inspect_home_art_chunk_preserves_order_errors_bounds_and_fixed_identity() {
        let source = include_str!("home-art-inspect.sh");
        assert!(super::INSPECT.contains(source));
        for forbidden in [
            "set-home-activity",
            "clear-preferred",
            "force-stop",
            "reboot",
            "setenforce",
            "chmod",
            "pm install",
        ] {
            assert!(!source.contains(forbidden), "{forbidden}");
        }
        let root = std::env::temp_dir().join(format!(
            "voboost-home-art-{}-{}",
            std::process::id(),
            getrandom::u64().unwrap()
        ));
        let preferences = root.join("data/system/users/0/package-restrictions.xml");
        std::fs::create_dir_all(preferences.parent().unwrap()).unwrap();
        std::fs::write(&preferences, "<package-restrictions><preferred-activities><item name=\"before\"/></preferred-activities><persistent-preferred-activities /><package name=\"private-sentinel\"/></package-restrictions>\n").unwrap();
        let library = root.join("system/lib64/libart.so");
        std::fs::create_dir_all(library.parent().unwrap()).unwrap();
        std::fs::write(&library, b"real host ART fixture\n").unwrap();
        let victim = root.join("private-victim");
        std::fs::write(&victim, b"private-library-sentinel").unwrap();
        let symlink = root.join("data/voboost/liblsplant-arm64-v8a.so");
        std::fs::create_dir_all(symlink.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&victim, symlink).unwrap();
        let script = source
            .replace("/data/system", "@DATA_SYSTEM@")
            .replace("/data", "@DATA@")
            .replace("/system", "@SYSTEM@")
            .replace("@DATA@", &format!("{}/data", root.display()))
            .replace("@SYSTEM@", &format!("{}/system", root.display()))
            .replace("@DATA_SYSTEM@", &format!("{}/data/system", root.display()));
        let stubs = format!(
            r#"
date() {{ printf 'fixed-time\n'; }}
dumpsys() {{ printf 'mHomeProcess: com.qinggan.app.launcher\nflags=[ SYSTEM ] uid=10001\n'; }}
logcat() {{ printf 'ActivityManager: Clearing package preferred activities from com.qinggan.app.launcher\nforeign-private-log\n'; }}
sha256sum() {{ shasum -a 256 "$@"; }}
cmd() {{
    case "$*" in
      'package query-activities --brief --user 0 -a android.intent.action.MAIN -c android.intent.category.HOME'|'package query-activities --brief --user 0 -a android.intent.action.MAIN -c android.intent.category.HOME -c android.intent.category.DEFAULT') printf 'com.qinggan.app.launcher/.Launcher\n';;
      'package resolve-activity --brief --user 0 -a android.intent.action.MAIN -c android.intent.category.HOME') printf '<preferred-activities>\n<item name="after"/>\n</preferred-activities>\n' > '{preferences}'; printf 'android/com.android.internal.app.ResolverActivity\n'; printf 'resolver-error-sentinel\n' >&2; return 42;;
      *) printf 'unexpected command\n' >&2; return 99;;
    esac
}}
"#,
            preferences = preferences.display()
        );
        let output = Command::new("/bin/sh")
            .arg("-c")
            .arg(format!("{stubs}\n: {script}"))
            .output()
            .unwrap();
        let body = String::from_utf8(output.stdout).unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.stderr.is_empty());
        let before = body
            .find("name=\"before\"")
            .unwrap_or_else(|| panic!("{body}"));
        let candidates = body.find("home-candidates timestamp=").unwrap();
        let resolver = body.find("home-verify-resolve timestamp=").unwrap();
        let after = body.find("name=\"after\"").unwrap();
        assert!(before < candidates && candidates < resolver && resolver < after);
        assert!(body.contains("stdout: android/com.android.internal.app.ResolverActivity"));
        assert!(body.contains("home-verify-resolve stderr:\nresolver-error-sentinel"));
        assert!(body.contains("home-verify-resolve exit=42"));
        for label in [
            "home-candidates",
            "home-default-candidates",
            "home-verify-resolve",
        ] {
            let identity = body
                .lines()
                .find(|line| line.starts_with(&format!("{label} child pid=")))
                .unwrap_or_else(|| panic!("missing command child identity: {body}"));
            let pid = identity
                .split("pid=")
                .nth(1)
                .unwrap()
                .split_whitespace()
                .next()
                .unwrap();
            assert!(pid.parse::<u32>().unwrap() > 0);
            assert!(identity.contains(" starttime="));
            assert!(identity.contains(" context="));
            assert!(identity.contains("identity=sample-before-wait-not-atomic"));
        }

        assert!(
            body.contains("Clearing package preferred activities from com.qinggan.app.launcher")
        );
        assert!(!body.contains("private-sentinel"));
        assert!(!body.contains("foreign-private-log"));
        assert!(!body.contains("private-library-sentinel"));
        use sha2::Digest;
        assert!(body.contains(&hex::encode(sha2::Sha256::digest(
            b"real host ART fixture\n"
        ))));
        assert_eq!(source.matches("/system/lib64/libart.so").count(), 1);
        assert_eq!(source.matches("/system/lib/libart.so").count(), 1);
        assert_eq!(
            source
                .matches("/data/voboost/liblsplant-arm64-v8a.so")
                .count(),
            1
        );
        assert_eq!(
            source
                .matches("/data/voboost/liblsplant-armeabi-v7a.so")
                .count(),
            1
        );
        let noisy = "dumpsys() { yes package-noise | head -c 100000; }; cmd() { yes stdout-noise | head -c 100000; yes stderr-noise | head -c 100000 >&2; return 43; };";
        let output = Command::new("/bin/sh")
            .arg("-c")
            .arg(format!("{stubs}\n{noisy}\n: {script}"))
            .output()
            .unwrap();
        assert!(output.stdout.len() < 110000, "{}", output.stdout.len());
        assert!(String::from_utf8_lossy(&output.stdout).contains("home-verify-resolve exit=43"));
        let denied = "awk() { printf 'preferences Permission denied\\n' >&2; return 13; }; sha256sum() { printf 'hash Permission denied\\n' >&2; return 77; };";
        let output = Command::new("/bin/sh")
            .arg("-c")
            .arg(format!("{stubs}\n{denied}\n: {script}"))
            .output()
            .unwrap();
        let body = String::from_utf8(output.stdout).unwrap();
        assert!(body.contains("preferences Permission denied"));
        assert!(body.contains("home-preferences-before-read exit=13"));
        assert!(body.contains("hash Permission denied"));
        assert!(body.contains("art-sha256 exit=77"));
        assert!(!body.contains(&hex::encode(sha2::Sha256::digest(
            b"private-library-sentinel"
        ))));
        assert_eq!(std::fs::read(victim).unwrap(), b"private-library-sentinel");
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(test)]
mod anr_server_tests {
    use super::*;
    #[test]
    fn closed_anr_request_rejects_parameters() {
        assert_eq!(
            serde_json::from_str::<Request>(r#"{"action":"anr-server-stack"}"#).unwrap(),
            Request::AnrServerStack {}
        );
        for input in [
            r#"{"action":"anr-server-stack","pid":2451}"#,
            r#"{"action":"anr-server-stack","path":"/data/anr/traces.txt"}"#,
            r#"{"action":"anr-server-stack","target":"system_server"}"#,
            r#"{"action":"anr-server-stack","command":"kill -3 1"}"#,
        ] {
            assert!(serde_json::from_str::<Request>(input).is_err());
        }
        assert!(!Request::AnrServerStack {}.observes_writer());
        assert!(Request::AnrServerStack {}.requires_enforcing());
    }
    #[test]
    fn anr_mode_reuses_guarded_stdin_lifecycle_and_exact_dispatch() {
        let script = observation_input(&AdbOperation::EmulatorCheck(Request::AnrServerStack {}))
            .unwrap()
            .unwrap();
        let script = String::from_utf8(script).unwrap();
        assert!(script.contains(
            "VOBOOST_ANR_TARGET_PID=\"$(pidof com.pateonavi.naviapp)\" VOBOOST_ANR_LAUNCHER_PID=\"$(pidof com.qinggan.app.launcher)\" exec app_process"
        ));
        assert_eq!(script.matches("Main anr-server-stack;;").count(), 1);
        assert!(script.contains("ulimit -f 4096"));
        for guard in [
            "guard || exit 70",
            "alive()",
            "stop()",
            "recover()",
            "server-trace.txt",
            "launcher-trace.txt",
            "gate_end=",
            "end=$((start+37000))",
            "</dev/null",
            "cache || exit 79",
        ] {
            assert!(script.contains(guard), "missing {guard}");
        }
        let syntax = std::process::Command::new("sh")
            .arg("-n")
            .arg("-c")
            .arg(&script)
            .status()
            .unwrap();
        assert!(syntax.success());
    }
}

#[cfg(test)]
mod startup155_compatibility_test {
    use super::*;
    #[test]
    fn actual_native_max_status_roundtrips_existing_resident_parser() {
        let status = include_str!("../../tests/fixtures/startup-max-status.json");
        assert!(status.len() > 400_000 && status.len() < RESIDENT_STATUS_BYTES);
        let boot = "11111111-1111-1111-1111-111111111111";
        let body = format!("bootCompleted=1\nbootId={boot}\nenforcing=Enforcing\nbootIdAfter={boot}\nresident-status:\n/data/voboost/status.json\n{status}\n");
        let result = adb::BinaryCommandResult {
            success: true,
            exit_code: Some(0),
            stdout: body.as_bytes().to_vec(),
            stderr: String::new(),
        };
        assert_eq!(resident_status_body(&result).unwrap(), body);
        let duplicate = status.replacen("{", "{\"duplicate\":0,\"duplicate\":1,", 1);
        let bad = adb::BinaryCommandResult {
            success: true,
            exit_code: Some(0),
            stdout: body.replace(status, &duplicate).into_bytes(),
            stderr: String::new(),
        };
        assert!(resident_status_body(&bad).is_err());
    }
}

#[cfg(test)]
mod launcher_page_tests {
    use super::*;
    #[test]
    fn launcher_page_closed_dispatch() {
        let nonce = "a".repeat(64);
        let input = format!(r#"{{"action":"launcher-page-observe","requestId":"{nonce}"}}"#);
        let request: Request = serde_json::from_str(&input).expect("closed launcher page action");
        request.validate().unwrap();
        assert!(request.observes_writer());
        assert!(request.requires_enforcing());
        assert_eq!(
            request.args(),
            [
                "shell",
                "-T",
                "/data/voboost/voboost-inject",
                "--observe-launcher-page",
                &nonce
            ]
        );
        for invalid in ["", "a", &"A".repeat(64), &"a".repeat(65), "$(id)"] {
            let input = serde_json::json!({"action":"launcher-page-observe","requestId":invalid});
            assert!(
                serde_json::from_value::<Request>(input).map_or(true, |r| r.validate().is_err())
            );
        }
        for extra in ["command", "args", "serial", "customAdbPath", "output"] {
            let mut input: serde_json::Value = serde_json::from_str(&input).unwrap();
            input[extra] = json!("injected");
            assert!(serde_json::from_value::<Request>(input).is_err());
        }
    }
}
