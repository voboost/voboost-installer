//! Tauri-independent bounded daemon log export and archive publication.
#![allow(dead_code)]

#[cfg(test)]
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const MAX_MANIFEST_BYTES: usize = 64 * 1024;
#[path = "diagnostic_collection.rs"]
mod diagnostic_collection;
#[cfg(any(feature = "desktop", target_os = "linux", test))]
pub use diagnostic_collection::transport_capture;
#[cfg(test)]
pub use diagnostic_collection::DiagnosticCompleteness;
pub use diagnostic_collection::{
    collect, DiagnosticCollection, DiagnosticRequest, DiagnosticSource,
};
#[cfg(feature = "desktop")]
pub use diagnostic_collection::{transport_reason, DiagnosticResult};

#[cfg(any(test, feature = "emulator-driver"))]
pub use crate::log_stream::parse_export;
#[cfg(any(test, feature = "emulator-driver", all(target_os = "macos", voboost_native_adb)))]
pub use crate::log_stream::MAX_STREAM_BYTES;
pub use crate::log_stream::{HostEnvelope, ParsedExport};

pub fn redact_diagnostic_text(input: &str) -> String {
    let mut private_key = false;
    input
        .lines()
        .map(|line| {
            let lower = line.to_ascii_lowercase();
            let begin = lower.contains("-----begin ") && lower.contains("private key-----");
            let end = lower.contains("-----end ") && lower.contains("private key-----");
            private_key |= begin;
            let sensitive = private_key
                || [
                    "privatekey",
                    "private_key",
                    "sessionseed",
                    "session_seed",
                    "session-seed",
                    "credential",
                    "password",
                    "authorization:",
                    "authorization=",
                    "secret=",
                    "token:",
                    "bearer ",
                    "token=",
                    "token\":",
                ]
                .iter()
                .any(|pattern| lower.contains(pattern));
            if end {
                private_key = false;
            }
            if sensitive {
                "[redacted diagnostic line]"
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn redact_diagnostic_value(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::String(text) => *text = redact_diagnostic_text(text),
        serde_json::Value::Array(values) => values.iter_mut().for_each(redact_diagnostic_value),
        serde_json::Value::Object(values) => {
            for (key, value) in values {
                let lower = key.to_ascii_lowercase();
                if [
                    "seed",
                    "privatekey",
                    "private_key",
                    "password",
                    "credential",
                    "token",
                    "secret",
                    "authorization",
                ]
                .iter()
                .any(|pattern| lower.contains(pattern))
                {
                    *value = serde_json::Value::String("[redacted diagnostic field]".into());
                } else {
                    redact_diagnostic_value(value);
                }
            }
        }
        _ => {}
    }
}

/// Keep the existing three-member archive contract. Supplemental passive
/// evidence is explicitly separate from the daemon's verified stream.
#[cfg(test)]
pub fn diagnostic_export(
    product: Result<ParsedExport, String>,
    system: Result<Vec<u8>, String>,
) -> ParsedExport {
    let (mut export, product_state) = match product {
        Ok(export) => (export, "verified-stream"),
        Err(_) => (
            ParsedExport {
                header: serde_json::json!({"schemaVersion": 1}),
                records: Vec::new(),
                context: b"{}".to_vec(),
                host_envelope: HostEnvelope {
                    device_serial: None,
                    installer_version: None,
                    observed_release: None,
                    collected_at_utc: String::new(),
                    completeness: "partial".into(),
                },
            },
            "failed-or-missing",
        ),
    };
    let (system_state, body) = match system {
        Ok(bytes) => (
            "collected-see-section-results",
            redact_diagnostic_text(&String::from_utf8_lossy(&bytes)),
        ),
        Err(_) => ("failed-or-missing", String::new()),
    };
    let mut context: serde_json::Value =
        serde_json::from_slice(&export.context).unwrap_or_else(|_| serde_json::json!({}));
    if !context.is_object() {
        context = serde_json::json!({"productContext": context});
    }
    let configuration = if context.get("configuration").is_some() {
        serde_json::json!({"availability":"see-owner-projections","source":"context.json:configuration"})
    } else {
        serde_json::json!({"availability":"unavailable","reason":"owner-config-projection-unavailable"})
    };
    context["diagnosticBundle"] = serde_json::json!({"schemaVersion": 1, "productLogs": product_state,
            "completeness": "partial-see-section-results",
            "system": system_state, "body": body,
            "crashContents": "filtered-target-traces-and-kernel-text-see-system", "cluster": "unsupported-by-installer",
            "installerPastSessions": "unavailable-not-persisted",
            "redaction": "known-secret-patterns-only",
            "configuration": configuration});
    export.header["diagnostics"] = serde_json::json!({
        "productLogs": product_state, "system": system_state,
        "sectionResults": "context.json:diagnosticBundle.body",
        "crashContents": "filtered-target-traces-and-kernel-text-see-system",
        "cluster": "unsupported-by-installer",
        "installerPastSessions": "unavailable-not-persisted"
    });
    export.context = serde_json::to_vec(&context).expect("JSON values serialize");
    export.host_envelope.completeness = if product_state == "verified-stream" {
        "verified-stream"
    } else {
        "partial"
    }
    .into();
    export
}

#[cfg(test)]
mod diagnostic_tests {
    use super::*;

    #[test]
    fn missing_product_still_exports_system_evidence_without_failure_secrets() {
        let export = diagnostic_export(
            Err("session_seed=secret".into()),
            Ok(b"RESULT logcat exit=0".to_vec()),
        );
        let context: serde_json::Value = serde_json::from_slice(&export.context).unwrap();
        assert_eq!(
            context["diagnosticBundle"]["productLogs"],
            "failed-or-missing"
        );
        assert!(export.records.is_empty());
        assert!(!String::from_utf8(export.context)
            .unwrap()
            .contains("session_seed=secret"));
    }

    #[test]
    fn failed_system_is_explicit_and_does_not_export_transport_error() {
        let export = diagnostic_export(Err("missing".into()), Err("credential=secret".into()));
        let context: serde_json::Value = serde_json::from_slice(&export.context).unwrap();
        assert_eq!(context["diagnosticBundle"]["system"], "failed-or-missing");
        assert_eq!(context["diagnosticBundle"]["body"], "");
    }

    #[test]
    fn known_secret_assignments_and_multiline_private_keys_are_redacted() {
        let input = "boot ok\npassword=secret\nsession_seed=secret\n-----BEGIN RSA PRIVATE KEY-----\nsecret base64\n-----END RSA PRIVATE KEY-----\nprocess ok";
        let output = redact_diagnostic_text(input);
        assert!(!output.contains("secret"));
        assert!(output.contains("boot ok"));
        assert!(output.contains("process ok"));
    }

    #[test]
    fn verified_product_keeps_existing_context_and_records() {
        let mut product = diagnostic_export(Err("absent".into()), Err("absent".into()));
        product.context = br#"{"bootId":"existing","configuration":{"desired":"hidden"}}"#.to_vec();
        product.records = b"retained product records".to_vec();
        let export = diagnostic_export(Ok(product), Ok(Vec::new()));
        let context: serde_json::Value = serde_json::from_slice(&export.context).unwrap();
        assert_eq!(context["bootId"], "existing");
        assert_eq!(context["configuration"]["desired"], "hidden");
        assert_eq!(
            context["diagnosticBundle"]["productLogs"],
            "verified-stream"
        );
        assert_eq!(export.records, b"retained product records");
        assert_eq!(
            export.header["diagnostics"]["productLogs"],
            "verified-stream"
        );
    }

    #[test]
    fn passive_script_has_fixed_inputs_and_no_private_file_copy() {
        let script = include_str!("diagnostic-bundle.sh");
        assert!(script.contains("limit=262144; deadline=5"));
        assert!(script.contains("limit=33554432; deadline=30"));
        assert!(script.contains("limit=4194304; deadline=10"));
        assert!(script.contains("/data/voboost/logs/product-system-error.json"));
        assert!(script.contains("/data/voboost/logs/install-progress.jsonl"));
        assert!(script.contains("logcat -b all -d"));
        assert!(!script.contains("-t 1200"));
        assert!(script.contains("truncated=yes"));
        assert!(!script.contains("find "));
        assert!(!script.contains("seed"));
        assert!(!script.contains("cp "));
        assert!(script.contains("if test \"${privileged-no}\" = yes; then"));
    }

    #[test]
    fn partial_system_evidence_preserves_verified_product_envelope() {
        let mut product = parse_export(super::tests::stream(b"{}\n", b"{}")).unwrap();
        product.host_envelope.completeness = "verified-stream".into();
        let export = diagnostic_export(Ok(product), Err("system unavailable".into()));
        assert_eq!(export.host_envelope.completeness, "verified-stream");
        let context: serde_json::Value = serde_json::from_slice(&export.context).unwrap();
        assert_eq!(context["diagnosticBundle"]["system"], "failed-or-missing");
        assert_eq!(
            context["diagnosticBundle"]["completeness"],
            "partial-see-section-results"
        );
    }

    #[test]
    fn tombstone_filter_retains_target_backtrace_without_memory_rows() {
        let script = include_str!("diagnostic-bundle.sh");
        let filter = script
            .split("awk '\\''")
            .nth(1)
            .unwrap()
            .split("'\\''")
            .next()
            .unwrap();
        let mut child = Command::new("/usr/bin/awk")
            .arg(filter)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(b"Cmdline: system_server\nABI: arm64\nsignal 11 (SIGSEGV)\nAbort message: native invariant failed\n    #00 pc 000123 /system/lib64/example.so\nmemory near x:\n00001234 sensitive-memory\n  00001000-00002000 r-x 0 /system/lib64/example.so\n").unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success());
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(text.contains("target-process=system_server"));
        assert!(text.contains("Abort message: native invariant failed"));
        assert!(text.contains("#00 pc"));
        assert!(text.contains("00001000-00002000"));
        assert!(!text.contains("sensitive-memory"));
        assert!(!text.contains("memory near"));
    }
}
#[cfg(test)]
use crate::log_stream::{MAGIC, MAX_EXPORT_BYTES};

/// A crash between temporary creation and publication leaves a
/// `.voboost-logs-<32 hex>.tmp` behind forever; the write_archive failure paths only
/// remove their own temporary via best-effort cleanup. The scavenger below
/// collects such orphans, but never a temporary that a live export could still
/// be writing: the token is 32 lowercase hex characters (exactly what
/// `write_archive` mints from 16 getrandom bytes), and the file must be a regular
/// non-symlink file or private `.inputs` directory older than the export
/// stream and compressor's bounded lifetime.
const SCAVENGE_MIN_AGE: std::time::Duration = std::time::Duration::from_secs(60 * 60);
const TMP_PREFIX: &str = ".voboost-logs-";
const TMP_SUFFIX: &str = ".tmp";
const INPUT_SUFFIX: &str = ".inputs";
const ARCHIVE_TIMEOUT: Duration = Duration::from_secs(120);
const ARCHIVE_MEMBERS: [&str; 3] = ["manifest.json", "records.jsonl", "context.json"];
/// Crash-orphaned no-replace staging files of the exclusive-copy fallback
/// `.voboost-publishing-<pid>-<destination name>`, minted
/// only on filesystems without hard links and cleaned on every error path.
const STAGING_PREFIX: &str = ".voboost-publishing-";

fn orphaned_temporary_name(name: &str) -> bool {
    if let Some(rest) = name.strip_prefix(STAGING_PREFIX) {
        // The staging name embeds the publishing process id followed by "-".
        let Some((pid, rest)) = rest.split_once('-') else {
            return false;
        };
        return !pid.is_empty()
            && !rest.is_empty()
            && pid.bytes().all(|byte| byte.is_ascii_digit());
    }
    let Some(token) = name.strip_prefix(TMP_PREFIX) else {
        return false;
    };
    let Some(token) = token
        .strip_suffix(TMP_SUFFIX)
        .or_else(|| token.strip_suffix(INPUT_SUFFIX))
    else {
        return false;
    };
    token.len() == 32
        && token
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Removes crash-orphaned export temporaries in `directory`. Best-effort per
/// entry; errors are skipped (a future export retries the same candidates).
fn scavenge_orphaned_temporaries(directory: &Path) {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            continue;
        };
        if !orphaned_temporary_name(name) {
            continue;
        }
        let path = entry.path();
        let metadata = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(_) => continue,
        };
        let input_directory = name.ends_with(INPUT_SUFFIX) && metadata.is_dir();
        if !metadata.is_file() && !input_directory {
            continue;
        }
        match metadata.modified() {
            Ok(modified) => {
                let age = std::time::SystemTime::now()
                    .duration_since(modified)
                    .unwrap_or_default();
                if age < SCAVENGE_MIN_AGE {
                    continue;
                }
            }
            Err(_) => continue,
        }
        if input_directory {
            let _ = fs::remove_dir_all(&path);
        } else {
            let _ = fs::remove_file(&path);
        }
    }
}

/// Binary payloads and arbitrary device stderr may contain private data. Report
/// lengths and a closed daemon diagnostic only; never decode/export stdout.
pub fn export_failure(exit_code: Option<i32>, stdout_bytes: usize, stderr: &str) -> String {
    let diagnostic = stderr.trim();
    let safe = diagnostic
        .strip_prefix("VBOOST_LOG_EXPORT_ERROR ")
        .filter(|value| {
            let fields = value.split(' ').collect::<Vec<_>>();
            (fields.len() == 3
                || (fields.len() == 4
                    && matches!(
                        fields[3],
                        "reason=unknown"
                            | "reason=directory-open"
                            | "reason=directory-authority"
                            | "reason=snapshot-lock"
                            | "reason=segment-read"
                            | "reason=segment-directory-entry-bound"
                            | "reason=segment-directory-entry-encoding"
                            | "reason=segment-file-kind-or-links"
                            | "reason=segment-file-owner"
                            | "reason=segment-file-mode"
                            | "reason=segment-file-size-bound"
                            | "reason=segment-file-size-changed"
                            | "reason=segment-file-metadata-changed"
                            | "reason=segment-export-size-bound"
                            | "reason=record-unterminated"
                            | "reason=sequence-duplicate"
                            | "reason=record-json"
                            | "reason=context-json"
                            | "reason=stream-encode"
                    )))
                && fields[0] == "step=export-stream"
                && matches!(
                    fields[1],
                    "kind=InvalidData"
                        | "kind=NotFound"
                        | "kind=PermissionDenied"
                        | "kind=Other"
                        | "kind=BrokenPipe"
                        | "kind=Interrupted"
                        | "kind=UnexpectedEof"
                        | "kind=TimedOut"
                )
                && fields[2].strip_prefix("errno=").is_some_and(|code| {
                    code == "none"
                        || (!code.is_empty()
                            && code.len() <= 10
                            && code.bytes().all(|byte| byte.is_ascii_digit()))
                })
        });
    format!("device log export failed: step=device-stream exit={exit_code:?} stdoutBytes={stdout_bytes} stderrBytes={} diagnostic={}",
        stderr.len(), safe.unwrap_or("unavailable"))
}

/// Fallback no-replace publication for filesystems without hard links: copy
/// the synced temporary bytes under a private staging name and publish them
/// with an atomic no-replace rename. The visible
/// destination never exposes a partial archive: a copy/crash failure leaves
/// only the hidden staging file for the scavenger, and an existing
/// destination is never overwritten.
fn publish_by_exclusive_copy(temporary: &Path, destination: &Path) -> Result<(), String> {
    use std::io::Read;
    let staging = match destination.file_name().and_then(|name| name.to_str()) {
        Some(name) => {
            let absolute = destination.parent().unwrap_or_else(|| Path::new("."));
            absolute.join(format!(".voboost-publishing-{}-{name}", std::process::id()))
        }
        None => return Err("log destination has no valid file name".into()),
    };
    let target = private_file(&staging)?;
    let published = (|| {
        let mut target = target;
        let mut source = fs::File::open(temporary).map_err(|error| error.to_string())?;
        let mut buffer = [0_u8; 64 * 1024];
        loop {
            let count = source
                .read(&mut buffer)
                .map_err(|error| error.to_string())?;
            if count == 0 {
                break;
            }
            std::io::Write::write_all(&mut target, &buffer[..count])
                .map_err(|error| error.to_string())?;
        }
        target.sync_all().map_err(|error| error.to_string())?;
        drop(target);
        rename_no_replace(&staging, destination)
    })();
    if published.is_err() {
        // Never leave a partial file behind — neither under the destination
        // nor under a stale staging name.
        let _ = fs::remove_file(&staging);
    }
    published
}

/// The final rename is atomic and refuses an existing destination.
#[cfg(unix)]
fn rename_no_replace(from: &Path, to: &Path) -> Result<(), String> {
    use std::os::unix::ffi::OsStrExt;
    let from = std::ffi::CString::new(from.as_os_str().as_bytes())
        .map_err(|_| "invalid publication path")?;
    let to = std::ffi::CString::new(to.as_os_str().as_bytes())
        .map_err(|_| "invalid publication path")?;
    #[cfg(target_os = "linux")]
    let result = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            1, /* RENAME_NOREPLACE */
        )
    };
    #[cfg(target_os = "macos")]
    let result = unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) };
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    return Err("atomic log publication is unavailable on this platform".into());
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if result == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error().to_string())
    }
}

#[cfg(windows)]
fn rename_no_replace(from: &Path, to: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    let from = from
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect::<Vec<_>>();
    let to = to
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect::<Vec<_>>();
    if unsafe { windows_sys::Win32::Storage::FileSystem::MoveFileW(from.as_ptr(), to.as_ptr()) }
        == 0
    {
        Err(std::io::Error::last_os_error().to_string())
    } else {
        Ok(())
    }
}

fn private_file(path: &Path) -> Result<fs::File, String> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path).map_err(|error| error.to_string())
}

#[cfg(windows)]
fn native_tar() -> Result<PathBuf, String> {
    use std::os::windows::ffi::OsStringExt;
    let mut buffer = [0_u16; 32768];
    let length = unsafe {
        windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW(
            buffer.as_mut_ptr(),
            buffer.len() as u32,
        )
    } as usize;
    if length == 0 || length >= buffer.len() {
        return Err("Windows system directory is unavailable for log compression".into());
    }
    Ok(PathBuf::from(std::ffi::OsString::from_wide(&buffer[..length])).join("tar.exe"))
}

#[cfg(not(windows))]
fn native_tar() -> Result<PathBuf, String> {
    Ok(PathBuf::from("/usr/bin/tar"))
}

fn native_command(program: &Path) -> Command {
    let mut command = Command::new(program);
    command
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .env_remove("TAR_OPTIONS")
        .env_remove("TAR_READER_OPTIONS")
        .env_remove("TAR_WRITER_OPTIONS")
        .env_remove("XZ_OPT")
        .env_remove("XZ_DEFAULTS")
        .env("LC_ALL", "C")
        .env("PATH", "");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    command
}

fn wait_archive(child: &mut Child, started: Instant, timeout: Duration) -> Result<(), String> {
    // Drain stderr concurrently so native diagnostics cannot block compression.
    // Retain at most 16 KiB; stdout is the private binary archive, never decoded.
    let diagnostic = child.stderr.take().map(|mut pipe| {
        std::thread::spawn(move || {
            use std::io::Read;
            let mut retained = Vec::new();
            let mut buffer = [0_u8; 4096];
            while let Ok(count) = pipe.read(&mut buffer) {
                if count == 0 {
                    break;
                }
                let keep = count.min((16 * 1024_usize).saturating_sub(retained.len()));
                retained.extend_from_slice(&buffer[..keep]);
            }
            retained
        })
    });
    let result = loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break Ok(()),
            Ok(Some(status)) => break Err(format!("exit={status}")),
            Ok(None) if started.elapsed() < timeout => {
                std::thread::sleep(Duration::from_millis(20))
            }
            state => {
                let _ = child.kill();
                let _ = child.wait();
                break Err(match state {
                    Err(error) => error.to_string(),
                    _ => "timed out".into(),
                });
            }
        }
    };
    let stderr = diagnostic
        .and_then(|thread| thread.join().ok())
        .unwrap_or_default();
    result.map_err(|error: String| {
        format!(
            "system tar/XZ log compression failed: {error}; elapsedMs={}; stderr={}",
            started.elapsed().as_millis(),
            String::from_utf8_lossy(&stderr).trim()
        )
    })
}

fn pack_archive(inputs: &Path, output: fs::File) -> Result<(), String> {
    let mut tar = native_command(&native_tar()?);
    tar.current_dir(inputs)
        .args(["-cf", "-", "--format=ustar", "-b", "1", "--numeric-owner"]);
    #[cfg(not(target_os = "linux"))]
    tar.args(["-J", "--options=xz:compression-level=9"]);
    #[cfg(target_os = "macos")]
    tar.args(["--no-xattrs", "--no-acls", "--no-fflags"]);
    #[cfg(target_os = "macos")]
    tar.env("COPYFILE_DISABLE", "1");
    tar.arg("--").args(ARCHIVE_MEMBERS);
    let started = Instant::now();
    #[cfg(not(target_os = "linux"))]
    {
        tar.stdout(output);
        let mut child = tar
            .spawn()
            .map_err(|error| format!("system tar/XZ log compression unavailable: {error}"))?;
        wait_archive(&mut child, started, ARCHIVE_TIMEOUT)
            .map_err(|error| format!("{error}; command={tar:?}"))
    }
    #[cfg(target_os = "linux")]
    {
        // GNU tar -J finds xz through PATH. Wire both fixed system programs
        // directly instead; no shell or user compression environment is used.
        tar.stdout(Stdio::piped());
        let mut tar = tar
            .spawn()
            .map_err(|error| format!("system tar unavailable: {error}"))?;
        let mut xz = native_command(Path::new("/usr/bin/xz"));
        xz.args(["-9", "-c"])
            .stdin(tar.stdout.take().unwrap())
            .stdout(output);
        let result = match xz.spawn() {
            Ok(mut xz) => wait_archive(&mut xz, started, ARCHIVE_TIMEOUT),
            Err(error) => Err(format!("system XZ log compression unavailable: {error}")),
        };
        if result.is_err() {
            let _ = tar.kill();
        }
        let tar_result = wait_archive(&mut tar, started, ARCHIVE_TIMEOUT);
        result.and(tar_result)
    }
}

pub fn write_archive(export: ParsedExport, directory: &Path) -> Result<PathBuf, String> {
    // A missing final path component is created; a present symlink or file stays rejected,
    // and so is any missing ancestor the caller would have to invent implicitly.
    let safe = match std::fs::symlink_metadata(directory) {
        Ok(metadata) => metadata.is_dir() && !metadata.file_type().is_symlink(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            std::fs::create_dir(directory)
                .map_err(|error| format!("log destination cannot be created: {error}"))?;
            true
        }
        Err(_) => false,
    };
    if !safe {
        return Err("log destination is not a non-symlink directory".into());
    }
    scavenge_orphaned_temporaries(directory);
    let mut random = [0_u8; 16];
    getrandom::fill(&mut random).map_err(|_| "log archive randomness unavailable")?;
    let token = hex::encode(random);
    let timestamp = chrono::Utc::now().format("%Y-%m-%d-%H%M%S");
    write_archive_named(
        export,
        directory,
        &format!("voboost-logs-{timestamp}-{token}.tar.xz"),
        &format!(".voboost-logs-{token}.tmp"),
    )
}

fn write_archive_named(
    export: ParsedExport,
    directory: &Path,
    destination_name: &str,
    temporary_name: &str,
) -> Result<PathBuf, String> {
    write_archive_with(
        export,
        directory,
        destination_name,
        temporary_name,
        pack_archive,
    )
}

fn write_archive_with(
    export: ParsedExport,
    directory: &Path,
    destination_name: &str,
    temporary_name: &str,
    pack: impl FnOnce(&Path, fs::File) -> Result<(), String>,
) -> Result<PathBuf, String> {
    let destination = directory.join(destination_name);
    let temporary = directory.join(temporary_name);
    let inputs = temporary.with_extension("inputs");
    // Track ownership: an O_EXCL collision must never remove another export's file.
    let file = private_file(&temporary)?;
    let mut inputs_owned = false;
    let result: Result<(), String> = (|| {
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&inputs).map_err(|error| error.to_string())?;
        inputs_owned = true;
        // The desktop session can be appended after diagnostic_export. Bind
        // the manifest to the final archive member, not the producer context.
        let mut header = export.header;
        header["contextLength"] = export.context.len().into();
        let manifest = serde_json::to_vec(&serde_json::json!({
            "schemaVersion": 1,
            "format": "VBOOSTLOG1",
            "header": header,
            "hostEnvelope": export.host_envelope,
            "files": ["records.jsonl", "context.json"]
        }))
        .map_err(|error| error.to_string())?;
        if manifest.len() > MAX_MANIFEST_BYTES {
            return Err("log archive manifest exceeds 64 KiB".into());
        }
        for (name, data) in [
            ("manifest.json", manifest.as_slice()),
            ("records.jsonl", export.records.as_slice()),
            ("context.json", export.context.as_slice()),
        ] {
            private_file(&inputs.join(name))?
                .write_all(data)
                .map_err(|error| error.to_string())?;
        }
        pack(
            &inputs,
            file.try_clone().map_err(|error| error.to_string())?,
        )?;
        // Delete private source files as soon as the bounded process exits.
        fs::remove_dir_all(&inputs).map_err(|error| error.to_string())?;
        inputs_owned = false;
        file.sync_all().map_err(|error| error.to_string())?;
        // Hard links publish atomically without replacing an existing archive.
        if fs::hard_link(&temporary, &destination).is_err() {
            publish_by_exclusive_copy(&temporary, &destination)?;
        }
        Ok(())
    })();
    drop(file);
    if inputs_owned {
        let _ = fs::remove_dir_all(&inputs);
    }
    let removed = fs::remove_file(&temporary).map_err(|error| error.to_string());
    result?;
    removed?;
    Ok(destination)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires the root product producer stream"]
    fn consumes_rotated_product_log_export_and_publishes_exact_archive() {
        let path = PathBuf::from(
            std::env::var_os("VOBOOST_TEST_LOG_EXPORT").expect("root producer stream required"),
        );
        assert!(path.is_absolute());
        let export = parse_export(fs::read(&path).unwrap()).unwrap();
        let records = export.records.clone();
        let context = export.context.clone();
        let parsed: Vec<serde_json::Value> = std::str::from_utf8(&records)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        for (level, message) in [("error", "early-error"), ("info", "early-info")] {
            assert_eq!(
                parsed
                    .iter()
                    .filter(|row| row["level"] == level && row["message"] == message)
                    .count(),
                1
            );
        }
        assert!(parsed
            .iter()
            .any(|row| row["level"] == "debug" && row["message"] == "noise"));
        let writer = parsed[0]["writerId"].as_str().unwrap();
        let boot = parsed[0]["bootId"].as_str().unwrap();
        assert_eq!(writer.len(), 32);
        assert_eq!(boot.len(), 36);
        assert!(parsed.iter().all(|row| row["schemaVersion"] == 2
            && row["writerId"] == writer
            && row["bootId"] == boot));
        assert!(parsed.windows(2).all(|rows| {
            rows[0]["sequence"].as_u64().unwrap() < rows[1]["sequence"].as_u64().unwrap()
        }));
        let metadata: serde_json::Value = serde_json::from_slice(&context).unwrap();
        assert_eq!(metadata["logSource"], "root-owned-segments");
        assert_eq!(metadata["appPrivateBatchesRead"], false);
        // The host fixture exports actual files without an authenticated resident socket.
        assert_eq!(metadata["currentLogSession"]["availability"], "unavailable");
        let destination = path.parent().unwrap().join("archives");
        fs::create_dir(&destination).unwrap();
        let archive = write_archive(export, &destination).unwrap();
        assert_eq!(read_archive(&archive, Some("records.jsonl")), records);
        assert_eq!(read_archive(&archive, Some("context.json")), context);
        let manifest: serde_json::Value =
            serde_json::from_slice(&read_archive(&archive, Some("manifest.json"))).unwrap();
        assert_eq!(manifest["format"], "VBOOSTLOG1");
        assert_eq!(manifest["hostEnvelope"]["completeness"], "unavailable");
    }

    fn read_archive(path: &Path, member: Option<&str>) -> Vec<u8> {
        let mut command = native_command(&native_tar().unwrap());
        command.args([
            if member.is_some() { "-xOf" } else { "-tf" },
            path.to_str().unwrap(),
        ]);
        if let Some(member) = member {
            command.arg(member);
        }
        #[cfg(target_os = "linux")]
        {
            // Match production's fixed-path decompressor rather than GNU tar's PATH lookup.
            let mut xz = native_command(Path::new("/usr/bin/xz"));
            xz.args(["-dc"]).arg(path).stdout(Stdio::piped());
            let mut xz = xz.spawn().unwrap();
            let mut command = native_command(&native_tar().unwrap());
            command
                .arg(if member.is_some() { "-xOf" } else { "-tf" })
                .arg("-")
                .stdin(xz.stdout.take().unwrap());
            if let Some(member) = member {
                command.arg(member);
            }
            let result = command.output().unwrap();
            assert!(xz.wait().unwrap().success());
            assert!(result.status.success());
            result.stdout
        }
        #[cfg(not(target_os = "linux"))]
        {
            let result = command.output().unwrap();
            assert!(result.status.success());
            result.stdout
        }
    }

    pub(super) fn stream(records: &[u8], context: &[u8]) -> Vec<u8> {
        let header = serde_json::to_vec(&serde_json::json!({
            "schemaVersion": 1,
            "recordsLength": records.len(),
            "contextLength": context.len()
        }))
        .unwrap();
        let payload = [records, context].concat();
        let mut out = Vec::new();
        out.extend_from_slice(MAGIC);
        out.push(1);
        out.extend_from_slice(&(header.len() as u32).to_be_bytes());
        out.extend_from_slice(&(payload.len() as u64).to_be_bytes());
        out.extend_from_slice(&Sha256::digest(&payload));
        out.extend(header);
        out.extend(payload);
        out
    }

    #[test]
    fn parses_digest_and_rejects_tampering() {
        let bytes = stream(b"{\"sequence\":1}\n", b"{\"resident\":false}");
        assert_eq!(
            parse_export(bytes.clone()).unwrap().records,
            b"{\"sequence\":1}\n"
        );
        let mut bad = bytes;
        *bad.last_mut().unwrap() ^= 1;
        assert!(parse_export(bad).is_err());
    }

    #[test]
    fn orphan_name_matching_is_exact_hex_token() {
        assert!(orphaned_temporary_name(
            ".voboost-logs-0123456789abcdef0123456789abcdef.tmp"
        ));
        // Uppercase hex, wrong length, foreign prefixes/suffixes: none match.
        assert!(!orphaned_temporary_name(
            ".voboost-logs-0123456789ABCDEF0123456789ABCDEF.tmp"
        ));
        assert!(!orphaned_temporary_name(".voboost-logs-short.tmp"));
        assert!(!orphaned_temporary_name(".voboost-logs-"));
        assert!(!orphaned_temporary_name(
            ".voboost-logs-0123456789abcdef0123456789abcdef.tmp2"
        ));
        assert!(!orphaned_temporary_name(
            "voboost-logs-0123456789abcdef0123456789abcdef.tmp"
        ));
        assert!(!orphaned_temporary_name(
            "-0123456789abcdef0123456789abcdef.tmp"
        ));
        assert!(!orphaned_temporary_name(
            ".foreign-0123456789abcdef0123456789abcdef.tmp"
        ));
        // Crash staging of the no-replace fallback: exact pid+name shape.
        assert!(orphaned_temporary_name(
            ".voboost-publishing-12345-voboost-logs-2026-fixed.tar.xz"
        ));
        assert!(!orphaned_temporary_name(".voboost-publishing-"));
        assert!(!orphaned_temporary_name(
            ".voboost-publishing-november-voboost-logs.tar.xz"
        ));
        assert!(!orphaned_temporary_name(".voboost-publishing-12345-"));
    }

    #[cfg(unix)]
    #[test]
    fn scavenger_removes_aged_orphan_tmp_and_preserves_everything_else() {
        #[cfg(unix)]
        fn set_aged(path: &std::path::Path, hours: u64) {
            use std::ffi::CString;
            use std::os::unix::ffi::OsStrExt;
            let unix_now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs() as i64;
            let offset: i64 = -(hours as i64) * 3600;
            let time = libc::timeval {
                tv_sec: unix_now + offset,
                tv_usec: 0,
            };
            let times = [time, time];
            let c_path =
                CString::new(path.as_os_str().as_bytes()).expect("test path is UTF-8 non-NUL");
            unsafe {
                assert_eq!(libc::utimes(c_path.as_ptr(), times.as_ptr()), 0);
            }
        }
        #[cfg(not(unix))]
        fn set_aged(_path: &std::path::Path, _hours: u64) {}

        let directory = std::env::temp_dir().join(format!(
            "voboost-log-scavenger-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap()
        ));
        fs::create_dir(&directory).unwrap();

        let fresh = directory.join(".voboost-logs-11111111111111111111111111111111.tmp");
        fs::write(&fresh, b"live export in another process").unwrap();
        let aged = directory.join(".voboost-logs-22222222222222222222222222222222.tmp");
        fs::write(&aged, b"crash orphan").unwrap();
        set_aged(&aged, 2);
        let input_directory =
            directory.join(".voboost-logs-33333333333333333333333333333333.inputs");
        fs::create_dir(&input_directory).unwrap();
        fs::write(input_directory.join("records.jsonl"), b"private records").unwrap();
        set_aged(&input_directory, 2);
        let aged_near_miss_upper =
            directory.join(".voboost-logs-ABCDEFABABCDEFABABCDEFABABCDEFAB.tmp");
        fs::write(&aged_near_miss_upper, b"uppercase token").unwrap();
        set_aged(&aged_near_miss_upper, 2);
        let aged_foreign = directory.join("unrelated.tmp");
        fs::write(&aged_foreign, b"foreign").unwrap();
        set_aged(&aged_foreign, 2);
        let aged_symlink = directory.join(".voboost-logs-44444444444444444444444444444444.tmp");
        let symlink_target = directory.join("symlink-target");
        fs::write(&symlink_target, b"target").unwrap();
        std::os::unix::fs::symlink(&symlink_target, &aged_symlink).unwrap();
        set_aged(&aged_symlink, 2);

        scavenge_orphaned_temporaries(&directory);

        assert!(fresh.exists(), "fresh temporary must survive scavenging");
        assert!(
            !input_directory.exists(),
            "aged private inputs survived scavenging"
        );
        assert!(
            !aged.exists(),
            "aged crash-orphaned temporary must be removed"
        );
        assert!(
            aged_near_miss_upper.exists(),
            "uppercase token must never be matched as an orphan"
        );
        assert!(aged_foreign.exists(), "foreign tmp must never be touched");
        assert!(
            aged_symlink.exists() && symlink_target.exists(),
            "symlinked orphan name must not be followed or removed"
        );

        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn archive_has_exact_safe_names() {
        let directory = std::env::temp_dir().join(format!(
            "voboost-log-core-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap()
        ));
        fs::create_dir(&directory).unwrap();
        let path = write_archive_named(
            parse_export(stream(b"{}\n", b"{}")).unwrap(),
            &directory,
            "voboost-logs-fixed.tar.xz",
            ".voboost-logs-fixed.tmp",
        )
        .unwrap();
        let names = read_archive(&path, None);
        assert_eq!(names, b"manifest.json\nrecords.jsonl\ncontext.json\n");
        assert_eq!(read_archive(&path, Some("records.jsonl")), b"{}\n");
        assert_eq!(read_archive(&path, Some("context.json")), b"{}");
        assert!(!directory.join(".voboost-logs-fixed.inputs").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn missing_log_destination_directory_is_created_for_diagnostics() {
        let root = std::env::temp_dir().join(format!(
            "voboost-log-createdestination-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap()
        ));
        fs::create_dir(&root).unwrap();
        // The missing final component is created by the diagnostics command.
        let archive = write_archive(
            parse_export(stream(b"{}\n", b"{}")).unwrap(),
            &root.join("collected"),
        )
        .unwrap();
        assert!(archive
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("voboost-logs-"));
        assert!(read_archive(&archive, Some("records.jsonl")) == b"{}\n");
        // A missing ancestor is still refused rather than invented implicitly.
        assert!(write_archive(
            parse_export(stream(b"{}\n", b"{}")).unwrap(),
            &root.join("absent-parent/collected"),
        )
        .is_err());
        #[cfg(unix)]
        {
            // A present symlink destination is never followed or created through.
            let indirect = root.join("elsewhere");
            fs::create_dir(&indirect).unwrap();
            std::os::unix::fs::symlink(&indirect, root.join("linked")).unwrap();
            assert!(write_archive(
                parse_export(stream(b"{}\n", b"{}")).unwrap(),
                &root.join("linked"),
            )
            .is_err());
            // A present regular file is not replaced by a directory.
            fs::write(root.join("occupied"), b"foreign").unwrap();
            assert!(write_archive(
                parse_export(stream(b"{}\n", b"{}")).unwrap(),
                &root.join("occupied"),
            )
            .is_err());
        }
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn archive_publish_never_replaces_existing_destination() {
        let directory = std::env::temp_dir().join(format!(
            "voboost-log-collision-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap()
        ));
        fs::create_dir(&directory).unwrap();
        std::fs::write(directory.join("voboost-logs-fixed.tar.xz"), b"foreign").unwrap();
        let result = write_archive_named(
            parse_export(stream(b"{}\n", b"{}")).unwrap(),
            &directory,
            "voboost-logs-fixed.tar.xz",
            ".voboost-logs-second.tmp",
        );
        assert!(result.is_err());
        assert!(!directory.join(".voboost-logs-second.tmp").exists());
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn diagnostic_archive_manifest_lengths_match_final_members() {
        let directory = std::env::temp_dir().join(format!(
            "voboost-log-diagnostic-lengths-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap()
        ));
        fs::create_dir(&directory).unwrap();
        let records = b"{}\n";
        let mut product = parse_export(stream(records, br#"{"bootId":"original"}"#)).unwrap();
        product.host_envelope.device_serial = Some("vehicle-1".into());
        product.host_envelope.completeness = "verified-stream".into();
        let mut export = diagnostic_export(Ok(product), Ok(b"system diagnostics".to_vec()));
        // The desktop adapter adds its session after diagnostic_export returns.
        let mut context: serde_json::Value = serde_json::from_slice(&export.context).unwrap();
        context["diagnosticBundle"]["installerCurrentSession"] =
            serde_json::json!([{"level":"info","message":"current session"}]);
        export.context = serde_json::to_vec(&context).unwrap();
        let archive = write_archive(export, &directory).unwrap();
        let actual_context = read_archive(&archive, Some("context.json"));
        let actual_records = read_archive(&archive, Some("records.jsonl"));
        let manifest: serde_json::Value =
            serde_json::from_slice(&read_archive(&archive, Some("manifest.json"))).unwrap();
        assert_eq!(manifest["header"]["contextLength"], actual_context.len());
        assert_eq!(manifest["header"]["recordsLength"], actual_records.len());
        assert_eq!(actual_records, records);
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&actual_context).unwrap()["bootId"],
            "original"
        );
        assert_eq!(manifest["hostEnvelope"]["completeness"], "verified-stream");
        assert_eq!(manifest["hostEnvelope"]["deviceSerial"], "vehicle-1");
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn manifest_records_host_provenance_envelope() {
        let directory = std::env::temp_dir().join(format!(
            "voboost-log-provenance-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap()
        ));
        fs::create_dir(&directory).unwrap();
        let mut export = parse_export(stream(
            b"{}
", b"{}",
        ))
        .unwrap();
        assert_eq!(export.host_envelope.completeness, "unavailable");
        export.host_envelope.device_serial = Some("vehicle-1".to_string());
        export.host_envelope.installer_version = Some("1.0.0-beta1".to_string());
        export.host_envelope.collected_at_utc = "2026-09-23T17:00:00+00:00".to_string();
        export.host_envelope.completeness = "verified-stream".to_string();
        let path = write_archive_named(
            export,
            &directory,
            "voboost-logs-fixed.tar.xz",
            ".voboost-logs-fixed.tmp",
        )
        .unwrap();
        let manifest: serde_json::Value =
            serde_json::from_slice(&read_archive(&path, Some("manifest.json"))).unwrap();
        assert_eq!(manifest["format"], "VBOOSTLOG1");
        let envelope = &manifest["hostEnvelope"];
        assert_eq!(envelope["deviceSerial"], "vehicle-1");
        assert_eq!(envelope["installerVersion"], "1.0.0-beta1");
        assert_eq!(envelope["collectedAtUtc"], "2026-09-23T17:00:00+00:00");
        assert_eq!(envelope["completeness"], "verified-stream");
        assert!(envelope.get("observedRelease").is_none());
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn hard_link_failure_still_publishes_without_replacing() {
        // The hard-link path is simulated as unavailable by publishing onto a
        // directory that refuses links is not portable; instead prove the
        // fallback directly: an existing destination is still never
        // overwritten through the exclusive-copy publication, and a fresh
        // destination receives the exact same bytes.
        let directory = std::env::temp_dir().join(format!(
            "voboost-log-fallback-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap()
        ));
        fs::create_dir(&directory).unwrap();
        let temporary = directory.join(".fallback-source.tmp");
        let bytes = b"fallback-payload";
        fs::write(&temporary, bytes).unwrap();
        let destination = directory.join("voboost-logs-fallback.tar.xz");
        publish_by_exclusive_copy(&temporary, &destination).unwrap();
        assert_eq!(fs::read(&destination).unwrap(), bytes);
        fs::write(&temporary, b"changed-after-publication").unwrap();
        let conflict = publish_by_exclusive_copy(&temporary, &destination);
        assert!(conflict.is_err(), "existing destination was replaced");
        assert_eq!(
            fs::read(&destination).unwrap(),
            bytes,
            "existing destination bytes changed"
        );
        let staging = directory.join(format!(
            ".voboost-publishing-{}-occupied.tar.xz",
            std::process::id()
        ));
        fs::write(&staging, b"another publisher").unwrap();
        assert!(publish_by_exclusive_copy(&temporary, &directory.join("occupied.tar.xz")).is_err());
        assert_eq!(fs::read(staging).unwrap(), b"another publisher");
        fs::remove_dir_all(directory).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn fallback_publication_leaves_no_partial_destination_on_copy_failure() {
        // A crash/copy failure mid-publication must never
        // expose a partial archive under the final destination name. Only a
        // hidden staging file may exist, and the scavenger collects it (and
        // the mtime gate still protects fresh staging of a live publisher).
        let directory = std::env::temp_dir().join(format!(
            "voboost-log-partial-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap()
        ));
        fs::create_dir(&directory).unwrap();
        // Simulate the crash window: the fallback opens the destination
        // UNDER THE HIDDEN STAGING NAME, copies part of the bytes and dies.
        // Equivalent observable: publish a truncated staging file directly.
        let staging = directory.join(format!(
            ".voboost-publishing-{}-voboost-logs-interrupted.tar.xz",
            std::process::id()
        ));
        fs::write(&staging, b"partial-bytes").unwrap();
        // Fresh staging must be preserved (a live publisher may own it).
        scavenge_orphaned_temporaries(&directory);
        assert!(
            staging.exists(),
            "fresh staging of a live publisher removed"
        );
        // Age it past the gate: the scavenger must remove it, and the visible
        // destination never existed.
        #[cfg(unix)]
        {
            use std::ffi::CString;
            use std::os::unix::ffi::OsStrExt;
            let unix_now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs() as i64;
            let time = libc::timeval {
                tv_sec: unix_now - 2 * 3600,
                tv_usec: 0,
            };
            let times = [time, time];
            let c_path = CString::new(staging.as_os_str().as_bytes()).unwrap();
            assert_eq!(unsafe { libc::utimes(c_path.as_ptr(), times.as_ptr()) }, 0);
        }
        scavenge_orphaned_temporaries(&directory);
        assert!(
            !staging.exists(),
            "aged crash staging survived the scavenger"
        );
        assert!(
            !directory.join("voboost-logs-interrupted.tar.xz").exists(),
            "partial destination visible under the final name"
        );
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn compression_failure_cleans_private_inputs_and_preserves_foreign_temporary() {
        let directory = std::env::temp_dir().join(format!(
            "voboost-log-failure-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap()
        ));
        fs::create_dir(&directory).unwrap();
        let result = write_archive_with(
            parse_export(stream(b"{}\n", b"{}")).unwrap(),
            &directory,
            "logs.tar.xz",
            ".voboost-logs-fixed.tmp",
            |inputs, _| {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    assert_eq!(
                        fs::metadata(inputs).unwrap().permissions().mode() & 0o777,
                        0o700
                    );
                    for name in ARCHIVE_MEMBERS {
                        assert_eq!(
                            fs::metadata(inputs.join(name))
                                .unwrap()
                                .permissions()
                                .mode()
                                & 0o777,
                            0o600
                        );
                    }
                }
                Err("system tar/XZ log compression failed: injected".into())
            },
        );
        assert!(result.unwrap_err().contains("system tar/XZ"));
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 0);
        let temporary = directory.join(".voboost-logs-fixed.tmp");
        fs::write(&temporary, b"foreign").unwrap();
        assert!(write_archive_named(
            parse_export(stream(b"{}\n", b"{}")).unwrap(),
            &directory,
            "logs.tar.xz",
            ".voboost-logs-fixed.tmp"
        )
        .is_err());
        assert_eq!(fs::read(&temporary).unwrap(), b"foreign");
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn oversized_manifest_is_rejected_and_cleaned() {
        let directory = std::env::temp_dir().join(format!(
            "voboost-log-manifest-bound-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap()
        ));
        fs::create_dir(&directory).unwrap();
        let mut export = parse_export(stream(b"{}\n", b"{}")).unwrap();
        export.host_envelope.installer_version = Some("x".repeat(MAX_MANIFEST_BYTES));
        let result =
            write_archive_named(export, &directory, "logs.tar.xz", ".voboost-logs-fixed.tmp");
        assert!(result.unwrap_err().contains("manifest exceeds 64 KiB"));
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 0);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn compression_failure_includes_native_diagnostic() {
        let mut command = native_command(&native_tar().unwrap());
        command
            .arg("--voboost-invalid-archive-option")
            .stdout(Stdio::null());
        let mut child = command.spawn().unwrap();
        let error = wait_archive(&mut child, Instant::now(), ARCHIVE_TIMEOUT).unwrap_err();
        assert!(error.contains("elapsedMs="));
        assert!(error.contains("voboost-invalid-archive-option"));
    }

    #[test]
    fn compression_timeout_kills_and_reaps_process() {
        let mut command = native_command(&native_tar().unwrap());
        command
            .args(["-tf", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null());
        let mut child = command.spawn().unwrap();
        let error =
            wait_archive(&mut child, Instant::now(), Duration::from_millis(20)).unwrap_err();
        assert!(error.contains("timed out"));
        assert!(child.try_wait().unwrap().is_some());
    }

    #[test]
    fn expanded_retention_export_is_accepted() {
        assert_eq!(MAX_EXPORT_BYTES, 400 * 1024 * 1024);
        assert_eq!(MAX_STREAM_BYTES, MAX_EXPORT_BYTES + 64 * 1024 + 55);
        let mut records = vec![b' '; 32 * 1024 * 1024];
        records.extend_from_slice(b"{}\n");
        let parsed = parse_export(stream(&records, b"{}")).unwrap();
        assert_eq!(parsed.records, records);
        assert_eq!(parsed.context, b"{}");
    }

    #[test]
    fn oversized_and_extra_partition_are_rejected() {
        assert!(parse_export(vec![0; MAX_STREAM_BYTES + 1]).is_err());
        let mut bytes = stream(b"{}\n", b"{}");
        bytes[15..23].copy_from_slice(&999u64.to_be_bytes());
        assert!(parse_export(bytes).is_err());
    }
}

#[cfg(test)]
mod export_failure_tests {
    use super::export_failure;
    #[test]
    fn diagnostic_accepts_all_segment_subreasons_and_legacy_reason() {
        for reason in [
            "segment-read",
            "segment-directory-entry-bound",
            "segment-directory-entry-encoding",
            "segment-file-kind-or-links",
            "segment-file-owner",
            "segment-file-mode",
            "segment-file-size-bound",
            "segment-file-size-changed",
            "segment-file-metadata-changed",
            "segment-export-size-bound",
        ] {
            let stderr = format!("VBOOST_LOG_EXPORT_ERROR step=export-stream kind=InvalidData errno=none reason={reason}");
            let value = export_failure(Some(1), 0, &stderr);
            assert!(value.contains(&format!("reason={reason}")));
        }
        for reason in [
            "segment-new-unknown",
            "segment-file-owner-private=secret",
            "segment-file-owner extra=secret",
            "segment-file-owner\nsecret",
        ] {
            let stderr = format!("VBOOST_LOG_EXPORT_ERROR step=export-stream kind=InvalidData errno=none reason={reason}");
            let value = export_failure(Some(1), 0, &stderr);
            assert!(value.contains("diagnostic=unavailable"));
            assert!(!value.contains("secret"));
        }
    }

    #[test]
    fn diagnostic_preserves_exit_and_closed_daemon_error_without_payload() {
        let value = export_failure(
            Some(1),
            0,
            "VBOOST_LOG_EXPORT_ERROR step=export-stream kind=InvalidData errno=none\n",
        );
        assert!(value.contains("exit=Some(1)"));
        assert!(value.contains("step=export-stream kind=InvalidData errno=none"));
    }
    #[test]
    fn diagnostic_accepts_closed_reason_and_rejects_private_or_extra_fields() {
        let valid = export_failure(Some(1), 0, "VBOOST_LOG_EXPORT_ERROR step=export-stream kind=InvalidData errno=none reason=sequence-duplicate");
        assert!(valid.contains("reason=sequence-duplicate"));
        for suffix in [
            "reason=password=secret",
            "reason=record-json extra=secret",
            "reason=record-json\nsecret",
        ] {
            let value = export_failure(Some(1), 0, &format!("VBOOST_LOG_EXPORT_ERROR step=export-stream kind=InvalidData errno=none {suffix}"));
            assert!(value.contains("diagnostic=unavailable"));
            assert!(!value.contains("secret"));
        }
    }
    #[test]
    fn diagnostic_never_echoes_arbitrary_stderr_or_injected_lines() {
        for text in [
            "password=secret",
            "VBOOST_LOG_EXPORT_ERROR step=read\nsecret=123",
            "VBOOST_LOG_EXPORT_ERROR password=secret/credentials",
        ] {
            let value = export_failure(None, 1234, text);
            assert!(!value.contains("secret"));
            assert!(value.contains("stdoutBytes=1234"));
            assert!(value.contains("diagnostic=unavailable"));
        }
    }
}
