//! Shared collection policy. The adapters only execute closed operations.
use super::{redact_diagnostic_text, redact_diagnostic_value, HostEnvelope, ParsedExport};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DiagnosticSource {
    Identity,
    ActiveWriter,
    Logcat,
    AndroidState,
    OemProfile,
    Kernel,
    Operation,
    Status,
    InstallProgress,
    SystemError,
    DebugSegments,
    InfoSegments,
    ErrorSegments,
    AppBatches(Tier),
    QnxBatches(Tier),
    QnxDelivery,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Tier {
    Debug,
    Info,
    Error,
}

impl DiagnosticSource {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Identity => "identity",
            Self::ActiveWriter => "active-writer",
            Self::Logcat => "logcat",
            Self::AndroidState => "android-state",
            Self::OemProfile => "oem-profile",
            Self::Kernel => "kernel",
            Self::Operation => "operation",
            Self::Status => "status",
            Self::InstallProgress => "install-progress",
            Self::SystemError => "system-error",
            Self::DebugSegments => "segments-debug",
            Self::InfoSegments => "segments-info",
            Self::ErrorSegments => "segments-error",
            Self::AppBatches(Tier::Debug) => "app-batches-debug",
            Self::AppBatches(Tier::Info) => "app-batches-info",
            Self::AppBatches(Tier::Error) => "app-batches-error",
            Self::QnxBatches(Tier::Debug) => "qnx-batches-debug",
            Self::QnxBatches(Tier::Info) => "qnx-batches-info",
            Self::QnxBatches(Tier::Error) => "qnx-batches-error",
            Self::QnxDelivery => "qnx-delivery",
        }
    }

    pub fn adb_args(self) -> Vec<String> {
        let mut script = format!("diagnostic_source='{}';\n", self.name());
        if self == Self::OemProfile {
            script.push_str("diagnostic_oem_profile() {\n");
            script.push_str(crate::device_core::qnx_absence_profile::READ_PROPERTIES);
            script.push_str("\n}\n");
        }
        script.push_str(include_str!("diagnostic-read.sh"));
        vec![
            "shell".into(),
            "-T".into(),
            "sh".into(),
            "-c".into(),
            script,
        ]
    }

    pub const fn deadline(self) -> Duration {
        Duration::from_secs(match self {
            Self::Logcat => 35,
            Self::DebugSegments | Self::InfoSegments | Self::ErrorSegments => 45,
            Self::AppBatches(_) | Self::QnxBatches(_) => 60,
            _ => 15,
        })
    }

    pub const fn maximum(self) -> usize {
        match self {
            Self::Logcat => 32 * 1024 * 1024 + 128,
            Self::Kernel => 4 * 1024 * 1024 + 128,
            Self::DebugSegments
            | Self::InfoSegments
            | Self::ErrorSegments
            | Self::AppBatches(_)
            | Self::QnxBatches(_) => 130 * 1024 * 1024,
            Self::Status => 1024 * 1024 + 1024,
            _ => 256 * 1024 + 1024,
        }
    }

    fn private(self) -> bool {
        !matches!(
            self,
            Self::Identity | Self::Logcat | Self::AndroidState | Self::OemProfile | Self::Kernel
        )
    }

    fn canonical(self) -> bool {
        matches!(
            self,
            Self::DebugSegments
                | Self::InfoSegments
                | Self::ErrorSegments
                | Self::AppBatches(_)
                | Self::QnxBatches(_)
        )
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DiagnosticRequest {
    Read(DiagnosticSource),
    Wait,
    Root,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DiagnosticCompleteness {
    Complete,
    Partial,
    Failed,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticResult {
    pub path: String,
    pub completeness: DiagnosticCompleteness,
    pub issues: Vec<String>,
    pub installer_log_path: Option<String>,
}

impl DiagnosticResult {
    pub fn failure(&self) -> Option<String> {
        let state = match self.completeness {
            DiagnosticCompleteness::Complete => return None,
            DiagnosticCompleteness::Partial => "partial",
            DiagnosticCompleteness::Failed => "failed",
        };
        let local = self
            .installer_log_path
            .as_deref()
            .unwrap_or("context.json in the archive");
        Some(format!(
            "Diagnostics {state}. Installer log: {local}. {}",
            self.issues.join("; ")
        ))
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SourceResult {
    source: &'static str,
    status: &'static str,
    reason: String,
    boot_id: Option<String>,
    collected_at_utc: String,
    bytes: usize,
    #[serde(skip)]
    usable: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    errors: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    files: Vec<Value>,
    #[serde(skip_serializing_if = "Value::is_null")]
    evidence: Value,
}

impl SourceResult {
    fn new(source: DiagnosticSource) -> Self {
        Self {
            source: source.name(),
            status: "error",
            reason: String::new(),
            boot_id: None,
            collected_at_utc: chrono::Utc::now().to_rfc3339(),
            bytes: 0,
            usable: false,
            errors: Vec::new(),
            files: Vec::new(),
            evidence: Value::Null,
        }
    }

    fn error(&mut self, reason: &str) {
        self.status = "error";
        self.reason = reason.into();
    }
}

struct ReadFrame<'a> {
    boot: &'a str,
    uid: u32,
    body: &'a [u8],
    end: &'a str,
}

fn frame(bytes: &[u8]) -> Result<ReadFrame<'_>, &'static str> {
    let header_end = bytes
        .iter()
        .position(|byte| *byte == b'\n')
        .ok_or("incomplete-response")?;
    let header = std::str::from_utf8(&bytes[..header_end]).map_err(|_| "invalid-identity")?;
    let (boot, uid) = header
        .strip_prefix("BOOT ")
        .and_then(|header| header.split_once(" UID "))
        .ok_or("invalid-identity")?;
    if !valid_boot(boot) {
        return Err("invalid-boot-id");
    }
    let uid = uid.parse().map_err(|_| "invalid-shell-uid")?;
    let rest = &bytes[header_end + 1..];
    let tail = rest.strip_suffix(b"\n").and_then(|rest| {
        let at = rest.iter().rposition(|byte| *byte == b'\n')?;
        let end = std::str::from_utf8(rest[at + 1..].strip_prefix(b"END ")?).ok()?;
        Some((&rest[..at], end))
    });
    let (body, end) = tail.unwrap_or((rest, "incomplete-response"));
    Ok(ReadFrame {
        boot,
        uid,
        body,
        end,
    })
}

fn valid_boot(boot: &str) -> bool {
    boot.len() == 36
        && boot.bytes().enumerate().all(|(at, byte)| {
            if matches!(at, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
}

fn active_writer(body: &[u8]) -> Option<Value> {
    let mut fields = std::str::from_utf8(body).ok()?.split(' ');
    let pid = fields.next()?.parse::<u32>().ok().filter(|pid| *pid > 1)?;
    let start = fields
        .next()?
        .parse::<u64>()
        .ok()
        .filter(|start| *start > 0)?;
    let writer = fields.next()?;
    if fields.next().is_some()
        || writer.len() != 32
        || !writer
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return None;
    }
    Some(json!({"pid":pid,"starttime":start,"writerId":writer}))
}

fn known_reason(reason: &str) -> &str {
    match reason {
        "absent"
        | "permission-denied"
        | "metadata-unavailable"
        | "untrusted-metadata"
        | "size-limit"
        | "changed-during-read"
        | "retention-limit"
        | "incomplete-response"
        | "rooted-shell-required"
        | "batch-commit-invalid"
        | "batch-pending"
        | "output-limit" => reason,
        value
            if value
                .strip_prefix("exit-")
                .and_then(|code| code.parse::<u8>().ok())
                .is_some() =>
        {
            value
        }
        _ => "invalid-source-result",
    }
}

/// The ADB client can fail after delivering complete frames. Mark the
/// transport failure separately so collection can keep those frames.
pub fn transport_capture(mut bytes: Vec<u8>, error: &str) -> Result<Vec<u8>, String> {
    let reason = transport_reason(error);
    if !bytes.starts_with(b"BOOT ") {
        return Err(reason.into());
    }
    let prefix = format!("TRANSPORT {reason}\n");
    let mut capture = Vec::with_capacity(bytes.len() + prefix.len());
    capture.extend_from_slice(prefix.as_bytes());
    capture.append(&mut bytes);
    Ok(capture)
}

pub fn transport_reason(error: &str) -> &'static str {
    match error {
        "adb-disconnected" => return "adb-disconnected",
        "adb-deadline" => return "adb-deadline",
        "permission-denied" => return "permission-denied",
        "output-limit" => return "output-limit",
        _ => (),
    }
    let first = error.lines().next().unwrap_or_default();
    if matches!(
        first,
        "native ADB transport failed (status -3)"
            | "native ADB transport failed (status -8)"
            | "native ADB transport failed (status -9)"
            | "native ADB transport failed (status -12)"
            | "Selected device is not connected and authorized."
    ) {
        return "adb-disconnected";
    }
    let lower = error.to_ascii_lowercase();
    if [
        "device offline",
        "not found",
        "no devices",
        "disconnected",
        "closed",
        "transport error",
        "broken pipe",
    ]
    .iter()
    .any(|text| lower.contains(text))
    {
        "adb-disconnected"
    } else if lower.contains("timed out") || lower.contains("deadline") || lower.contains("timeout")
    {
        "adb-deadline"
    } else if lower.contains("permission denied") || lower.contains("operation not permitted") {
        "permission-denied"
    } else if lower.contains("production builds")
        || lower.contains("cannot run as root")
        || lower == "adbd-root-unavailable"
    {
        "adbd-root-unavailable"
    } else if lower.contains("output") && (lower.contains("limit") || lower.contains("exceed")) {
        "output-limit"
    } else {
        "adb-command-failed"
    }
}

pub struct DiagnosticCollection {
    export: ParsedExport,
    completeness: DiagnosticCompleteness,
    issues: Vec<String>,
    session: Value,
}

impl DiagnosticCollection {
    pub fn save(mut self, directory: &Path) -> Result<DiagnosticResult, String> {
        let path = super::write_archive(self.export, directory)?;
        let installer_log_path = if self.completeness == DiagnosticCompleteness::Failed {
            let log = path.with_extension("installer.jsonl");
            let result = (|| -> Result<(), String> {
                use std::io::Write;
                let mut file = super::private_file(&log)?;
                let written = (|| -> std::io::Result<()> {
                    if let Some(entries) = self.session.as_array() {
                        for entry in entries {
                            serde_json::to_writer(&mut file, entry)?;
                            file.write_all(b"\n")?;
                        }
                    }
                    file.sync_all()
                })();
                if written.is_err() {
                    let _ = std::fs::remove_file(&log);
                }
                written.map_err(|_| "cannot write installer session log".into())
            })();
            match result {
                Ok(()) => Some(log.to_string_lossy().into_owned()),
                Err(_) => {
                    self.issues
                        .push("installer session is available inside the archive".into());
                    None
                }
            }
        } else {
            None
        };
        Ok(DiagnosticResult {
            path: path.to_string_lossy().into_owned(),
            completeness: self.completeness,
            issues: self.issues,
            installer_log_path,
        })
    }
}

#[derive(Default)]
struct Evidence {
    sources: Vec<SourceResult>,
    records: Vec<u8>,
    // A v1 record lacks a writer ID. Include its timestamp so recycled v1
    // sequence values from an older writer are distinct.
    seen: HashMap<(String, u64, String), std::ops::Range<usize>>,
    boot_ids: BTreeSet<String>,
    qnx_records: usize,
    qnx_sessions: BTreeSet<(String, String)>,
    writers: HashMap<(String, String), u64>,
}

impl Evidence {
    fn record(
        &mut self,
        line: &[u8],
        file: &str,
        source: DiagnosticSource,
    ) -> Result<(), &'static str> {
        if line.len() >= 16 * 1024 {
            return Err("record-size-limit");
        }
        let mut record: Value = serde_json::from_slice(line).map_err(|_| "invalid-jsonl-record")?;
        let sequence = record["sequence"]
            .as_u64()
            .filter(|value| *value > 0)
            .ok_or("invalid-record-identity")?;
        let timestamp = record["timestamp"]
            .as_str()
            .filter(|time| time.len() <= 48 && chrono::DateTime::parse_from_rfc3339(time).is_ok())
            .ok_or("invalid-record-timestamp")?;
        let Some(level @ ("debug" | "info" | "error")) = record["level"].as_str() else {
            return Err("invalid-record-level");
        };
        let tier = match source {
            DiagnosticSource::InfoSegments => "info",
            DiagnosticSource::ErrorSegments => "error",
            _ => file
                .rsplit('/')
                .next()
                .unwrap_or("")
                .trim_end_matches(".jsonl"),
        };
        if (tier == "info" && level == "debug") || (tier == "error" && level != "error") {
            return Err("record-tier-mismatch");
        }
        let schema = record["schemaVersion"].as_u64();
        let expected_keys = match schema {
            Some(1) => 8,
            Some(2) => 10,
            _ => return Err("invalid-record-schema"),
        };
        if record.as_object().map_or(0, |fields| fields.len()) != expected_keys {
            return Err("invalid-record-fields");
        }
        let id = record["source"]["id"].as_str();
        if record["source"]
            .as_object()
            .map_or(0, |fields| fields.len())
            != 1 + usize::from(id.is_some())
        {
            return Err("invalid-record-source");
        }
        let qnx_session = match (record["source"]["kind"].as_str(), id) {
            (Some("daemon" | "app"), None) => None,
            (Some("agent"), Some(id))
                if !id.is_empty()
                    && id.len() <= 128
                    && id.bytes().all(|byte| {
                        byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.')
                    }) =>
            {
                None
            }
            (Some("qnx"), Some(id))
                if schema == Some(2)
                    && voboost_contract_core::cluster_log::valid_source_session(id) =>
            {
                Some(id.to_string())
            }
            _ => return Err("invalid-record-source"),
        };
        if !record["component"].is_string()
            || !record["message"].is_string()
            || !record["fields"]
                .as_object()
                .is_some_and(|fields| fields.values().all(Value::is_string))
        {
            return Err("invalid-record-fields");
        }
        let producer = match schema {
            Some(1) if !file.contains('/') => (String::new(), sequence, timestamp.to_string()),
            Some(2) => {
                let boot = record["bootId"]
                    .as_str()
                    .filter(|boot| valid_boot(boot))
                    .ok_or("invalid-record-identity")?;
                let writer = record["writerId"]
                    .as_str()
                    .filter(|writer| {
                        writer.len() == 32
                            && writer
                                .bytes()
                                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
                    })
                    .ok_or("invalid-record-identity")?;
                if !matches!(
                    source,
                    DiagnosticSource::AppBatches(_) | DiagnosticSource::QnxBatches(_)
                ) && file
                    .split_once('/')
                    .is_some_and(|(expected, _)| expected != writer)
                {
                    return Err("writer-mismatch");
                }
                (boot.to_string(), sequence, writer.to_string())
            }
            _ => return Err("invalid-record-schema"),
        };
        redact_diagnostic_value(&mut record);
        let line = serde_json::to_vec(&record).map_err(|_| "invalid-jsonl-record")?;
        if let Some(existing) = self.seen.get(&producer) {
            return if self.records[existing.clone()] == line {
                Ok(())
            } else {
                Err("divergent-record-identity")
            };
        }
        if self.records.len() + line.len() + 1 > crate::log_stream::MAX_EXPORT_BYTES {
            return Err("archive-record-limit");
        }
        let start = self.records.len();
        self.records.extend(line);
        if !producer.0.is_empty() {
            self.writers
                .entry((producer.0.clone(), producer.2.clone()))
                .and_modify(|old| *old = (*old).max(sequence))
                .or_insert(sequence);
        }
        if let Some(session) = qnx_session {
            self.qnx_records += 1;
            self.qnx_sessions.insert((producer.0.clone(), session));
        }
        self.seen.insert(producer, start..self.records.len());
        self.records.push(b'\n');
        Ok(())
    }

    fn capture(&mut self, source: DiagnosticSource, bytes: &[u8]) -> SourceResult {
        let mut result = SourceResult::new(source);
        let (bytes, transport) = if let Some(bytes) = bytes.strip_prefix(b"TRANSPORT ") {
            match bytes.iter().position(|byte| *byte == b'\n') {
                Some(at) => (&bytes[at + 1..], std::str::from_utf8(&bytes[..at]).ok()),
                None => (bytes, Some("adb-command-failed")),
            }
        } else {
            (bytes, None)
        };
        let read = match frame(bytes) {
            Ok(read) => read,
            Err(reason) => {
                result.error(reason);
                return result;
            }
        };
        result.boot_id = Some(read.boot.to_string());
        self.boot_ids.insert(read.boot.to_string());
        result.bytes = read.body.len();
        if source.private() && read.uid != 0 {
            result.error("rooted-shell-required");
            return result;
        }
        let end = if read.end == "incomplete-response"
            && bytes.len() >= source.maximum().saturating_sub(128)
        {
            "output-limit"
        } else {
            known_reason(read.end)
        };
        if matches!(read.end, "ok" | "exit-0") {
            result.status = if read.body.is_empty() && source != DiagnosticSource::Identity {
                "empty"
            } else {
                "collected"
            };
        } else if end == "absent" {
            result.status = "absent";
            result.reason = end.into();
        } else {
            result.error(
                if end.starts_with("exit-")
                    && read
                        .body
                        .windows(17)
                        .any(|window| window.eq_ignore_ascii_case(b"permission denied"))
                {
                    "permission-denied"
                } else {
                    end
                },
            );
        }
        if source == DiagnosticSource::Identity {
            result.evidence = json!({"uid": read.uid});
        } else if source == DiagnosticSource::ActiveWriter && result.status == "collected" {
            if let Some(writer) = active_writer(read.body) {
                result.evidence = writer;
            } else {
                result.error("invalid-writer-identity");
            }
        } else if source.private() {
            self.capture_files(source, read.body, &mut result);
        } else if !read.body.is_empty() {
            let text = redact_diagnostic_text(&String::from_utf8_lossy(read.body));
            result.usable = !end.starts_with("exit-") || end == "exit-0";
            result.evidence = Value::String(text);
        }
        if let Some(error) = transport {
            if result.status == "error" {
                result.errors.push(result.reason.clone());
            }
            result.error(transport_reason(error));
        }
        if result.reason.is_empty() {
            result.reason = match result.status {
                "absent" => "file-absent".into(),
                "empty" => "zero-bytes".into(),
                _ => String::new(),
            };
        }
        result
    }

    fn capture_files(
        &mut self,
        source: DiagnosticSource,
        mut body: &[u8],
        result: &mut SourceResult,
    ) {
        let mut collected = 0;
        let mut empty = 0;
        let mut absent = 0;
        result.bytes = 0;
        while !body.is_empty() {
            let Some(at) = body
                .iter()
                .position(|byte| *byte == b'\n')
                .filter(|at| *at <= 160)
            else {
                result.error("incomplete-file-header");
                break;
            };
            let Ok(header) = std::str::from_utf8(&body[..at]) else {
                result.error("invalid-file-header");
                break;
            };
            body = &body[at + 1..];
            let mut fields = header.split(' ');
            let (Some(kind), Some(name), Some(value), None) =
                (fields.next(), fields.next(), fields.next(), fields.next())
            else {
                result.error("invalid-file-header");
                break;
            };
            if name.is_empty()
                || !name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'/'))
            {
                result.error("invalid-file-name");
                break;
            }
            if kind == "ERROR" {
                let reason = known_reason(value);
                let status = if reason == "absent" && !source.canonical() {
                    "absent"
                } else {
                    "error"
                };
                result
                    .files
                    .push(json!({"name":name,"status":status,"reason":reason,"bytes":0}));
                if status == "absent" {
                    absent += 1;
                } else {
                    result.errors.push(format!("{name} ({reason})"));
                    result.error(reason);
                }
                continue;
            }
            let Some(length) = value
                .parse::<usize>()
                .ok()
                .filter(|size| kind == "FILE" && *size <= 8 * 1024 * 1024 && *size <= body.len())
            else {
                result.error("incomplete-file");
                break;
            };
            let (data, remainder) = body.split_at(length);
            // The last file marker shares the newline preceding END.
            let Some(next) = remainder.strip_prefix(b"\nFILE-END\n").or_else(|| {
                remainder
                    .strip_prefix(b"\nFILE-END")
                    .filter(|rest| rest.is_empty())
            }) else {
                result.error("incomplete-file");
                break;
            };
            body = next;
            result.bytes += length;
            let mut error = None;
            if length == 0 {
                empty += 1;
            } else if source.canonical() || source == DiagnosticSource::InstallProgress {
                let mut progress = Vec::new();
                for line in data.split_inclusive(|byte| *byte == b'\n') {
                    let Some(line) = line.strip_suffix(b"\n") else {
                        error = Some("incomplete-jsonl-record");
                        break;
                    };
                    if source.canonical() {
                        if let Err(reason) = self.record(line, name, source) {
                            error = Some(reason);
                        }
                    } else {
                        match serde_json::from_slice::<Value>(line) {
                            Ok(mut event) => {
                                redact_diagnostic_value(&mut event);
                                progress.push(event);
                            }
                            Err(_) => error = Some("invalid-jsonl-record"),
                        }
                    }
                }
                if source == DiagnosticSource::InstallProgress {
                    result.usable |= !progress.is_empty();
                    result.evidence = Value::Array(progress);
                }
                collected += 1;
            } else {
                match serde_json::from_slice::<Value>(data) {
                    Ok(Value::Object(mut fields)) => {
                        if source == DiagnosticSource::Status {
                            fields.retain(|key, _| {
                                matches!(
                                    key.as_str(),
                                    "schemaVersion"
                                        | "releaseIdentity"
                                        | "manifestSha256"
                                        | "generationId"
                                        | "catalogSha256"
                                        | "state"
                                        | "injectionAdmission"
                                        | "health"
                                        | "startupMode"
                                        | "publisher"
                                        | "killed"
                                        | "panic"
                                        | "cluster"
                                        | "clusterUnavailable"
                                        | "lastUnsafeNativeFailure"
                                        | "startupMilestones"
                                        | "processTrace"
                                        | "injections"
                                        | "executors"
                                        | "logContext"
                                )
                            });
                        }
                        if source == DiagnosticSource::QnxDelivery {
                            fields.retain(|key, _| {
                                matches!(
                                    key.as_str(),
                                    "schemaVersion"
                                        | "bootId"
                                        | "status"
                                        | "sourceSession"
                                        | "sequence"
                                        | "failureCategory"
                                        | "lastSuccessAt"
                                )
                            });
                            let failure_valid = fields.get("failureCategory").is_none_or(|value| {
                                fields.get("status").and_then(Value::as_str) == Some("unavailable")
                                    && matches!(
                                        value.as_str(),
                                        Some(
                                            "configuration"
                                                | "transport"
                                                | "timeout"
                                                | "protocol"
                                                | "storage"
                                        )
                                    )
                            });
                            let success_valid = fields.get("lastSuccessAt").is_none_or(|value| {
                                value.as_str().is_some_and(|time| {
                                    time.len() == 24
                                        && time.ends_with('Z')
                                        && chrono::DateTime::parse_from_rfc3339(time).is_ok()
                                })
                            });
                            // Do not retain arbitrary peer text in the evidence, even when invalid.
                            if !failure_valid {
                                fields.remove("failureCategory");
                            }
                            if !success_valid {
                                fields.remove("lastSuccessAt");
                            }
                            let position_valid =
                                match (fields.get("sourceSession"), fields.get("sequence")) {
                                    (None, None) => true,
                                    (Some(session), Some(sequence)) => session
                                        .as_str()
                                        .is_some_and(
                                        voboost_contract_core::cluster_log::valid_source_session,
                                    ) && sequence
                                        .as_u64()
                                        .is_some_and(|number| number > 0),
                                    _ => false,
                                };
                            if fields.get("schemaVersion").and_then(Value::as_u64) != Some(1)
                                || fields.get("bootId").and_then(Value::as_str)
                                    != result.boot_id.as_deref()
                                || !matches!(
                                    fields.get("status").and_then(Value::as_str),
                                    Some("connected" | "unavailable" | "unpaired")
                                )
                                || !position_valid
                                || !failure_valid
                                || !success_valid
                            {
                                error = Some("invalid-or-stale-delivery-state");
                            }
                        }
                        let mut value = Value::Object(fields);
                        redact_diagnostic_value(&mut value);
                        result.usable |= error.is_none();
                        result.evidence = value;
                        collected += 1;
                    }
                    _ => error = Some("invalid-json-object"),
                }
            }
            let status = if error.is_some() {
                "error"
            } else if length == 0 {
                "empty"
            } else {
                "collected"
            };
            result
                .files
                .push(json!({"name":name,"status":status,"reason":error,"bytes":length}));
            if let Some(reason) = error {
                result.errors.push(format!("{name} ({reason})"));
                result.error(reason);
            }
        }
        if result.status == "collected" && collected == 0 {
            result.status = if empty > 0 {
                "empty"
            } else if absent > 0 {
                "absent"
            } else {
                "empty"
            };
        }
    }
}

fn read(
    source: DiagnosticSource,
    evidence: &mut Evidence,
    call: &mut impl FnMut(DiagnosticRequest, Duration) -> Result<Vec<u8>, String>,
) -> SourceResult {
    let mut failures = Vec::new();
    for attempt in 0..2 {
        let mut result = match call(DiagnosticRequest::Read(source), source.deadline()) {
            Ok(bytes) => evidence.capture(source, &bytes),
            Err(error) => {
                let mut result = SourceResult::new(source);
                result.error(transport_reason(&error));
                result
            }
        };
        let retry = result.status == "error"
            && matches!(
                result.reason.as_str(),
                "adb-disconnected"
                    | "adb-deadline"
                    | "incomplete-response"
                    | "changed-during-read"
                    | "incomplete-file"
                    | "incomplete-jsonl-record"
            );
        if attempt == 0 && retry {
            match call(DiagnosticRequest::Wait, Duration::from_secs(12)) {
                Ok(_) => {
                    // Preserve complete observations from the interrupted
                    // attempt, even if the next shell sees a different boot.
                    failures.push(result.reason.clone());
                    if result.boot_id.is_some() {
                        evidence.sources.push(result);
                    }
                    continue;
                }
                Err(error) => result
                    .errors
                    .push(format!("reconnect ({})", transport_reason(&error))),
            }
        }
        result.errors.splice(0..0, failures);
        return result;
    }
    unreachable!()
}

pub fn collect(
    serial: Option<&str>,
    mut session: Value,
    selection_error: Option<&str>,
    mut execute: impl FnMut(DiagnosticRequest, Duration) -> Result<Vec<u8>, String>,
) -> DiagnosticCollection {
    redact_diagnostic_value(&mut session);
    let collected_at_utc = chrono::Utc::now().to_rfc3339();
    let started = Instant::now();
    let mut evidence = Evidence::default();
    let mut issues = Vec::new();
    let mut completed_device_reads = 0;
    let mut observed_writer =
        json!({"availability":"unavailable","reason":"rooted-writer-not-observed"});

    let mut call = |request, deadline: Duration| {
        let remaining = Duration::from_secs(240).saturating_sub(started.elapsed());
        if remaining.is_zero() {
            return Err("diagnostic collection deadline reached".into());
        }
        execute(request, deadline.min(remaining))
    };

    if let Some(error) = selection_error {
        issues.push(format!("device-selection ({})", transport_reason(error)));
    } else {
        let mut identity = read(DiagnosticSource::Identity, &mut evidence, &mut call);
        let mut rooted =
            identity.evidence["uid"].as_u64() == Some(0) && identity.status == "collected";
        let mut observed = vec![
            read(DiagnosticSource::Logcat, &mut evidence, &mut call),
            read(DiagnosticSource::AndroidState, &mut evidence, &mut call),
            read(DiagnosticSource::OemProfile, &mut evidence, &mut call),
        ];
        observed.insert(0, identity);
        if !rooted {
            let root_error = match call(DiagnosticRequest::Root, Duration::from_secs(10)) {
                Ok(bytes)
                    if transport_reason(&String::from_utf8_lossy(&bytes))
                        == "adbd-root-unavailable" =>
                {
                    Some("adbd-root-unavailable")
                }
                Err(error) => Some(transport_reason(&error)),
                _ => None,
            };
            let wait_error = call(DiagnosticRequest::Wait, Duration::from_secs(12)).err();
            identity = read(DiagnosticSource::Identity, &mut evidence, &mut call);
            rooted = identity.evidence["uid"].as_u64() == Some(0) && identity.status == "collected";
            if !rooted {
                identity.error(root_error.unwrap_or("rooted-shell-required"));
                if let Some(error) = wait_error {
                    identity
                        .errors
                        .push(format!("root reconnect ({})", transport_reason(&error)));
                }
            }
            observed.push(identity);
        }
        let before_writer =
            rooted.then(|| read(DiagnosticSource::ActiveWriter, &mut evidence, &mut call));
        observed.push(read(DiagnosticSource::Kernel, &mut evidence, &mut call));
        for source in [
            DiagnosticSource::Operation,
            DiagnosticSource::Status,
            DiagnosticSource::InstallProgress,
            DiagnosticSource::SystemError,
            DiagnosticSource::QnxDelivery,
            DiagnosticSource::DebugSegments,
            DiagnosticSource::InfoSegments,
            DiagnosticSource::ErrorSegments,
            DiagnosticSource::AppBatches(Tier::Debug),
            DiagnosticSource::AppBatches(Tier::Info),
            DiagnosticSource::AppBatches(Tier::Error),
            DiagnosticSource::QnxBatches(Tier::Debug),
            DiagnosticSource::QnxBatches(Tier::Info),
            DiagnosticSource::QnxBatches(Tier::Error),
        ] {
            if rooted {
                observed.push(read(source, &mut evidence, &mut call));
            } else {
                let mut result = SourceResult::new(source);
                result.error("rooted-shell-required");
                observed.push(result);
            }
        }
        if let Some(before) = before_writer {
            let after = read(DiagnosticSource::ActiveWriter, &mut evidence, &mut call);
            let stable = before.status == "collected"
                && after.status == "collected"
                && before.boot_id == after.boot_id
                && before.evidence == after.evidence;
            let head = after
                .boot_id
                .as_deref()
                .zip(after.evidence["writerId"].as_str())
                .and_then(|(boot, writer)| {
                    evidence
                        .writers
                        .get(&(boot.into(), writer.into()))
                        .map(|sequence| (boot, writer, sequence))
                });
            if let (true, Some((boot, writer, sequence))) = (stable, head) {
                observed_writer = json!({
                    "availability":"available", "bootId":boot, "writerId":writer, "highestObservedSequence":sequence,
                    "authority":"observed-open-android-segment"
                });
            }
            observed.insert(0, before);
            observed.push(after);
        }
        for result in &observed {
            if result.status == "error" {
                let details = if result.errors.is_empty() {
                    result.reason.clone()
                } else {
                    format!(
                        "{}: {}",
                        result.reason,
                        result
                            .errors
                            .iter()
                            .take(4)
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                };
                issues.push(format!("{} ({details})", result.source));
            }
        }
        evidence.sources.extend(observed);
        evidence
            .sources
            .sort_by(|a, b| a.collected_at_utc.cmp(&b.collected_at_utc));
        completed_device_reads = evidence
            .sources
            .iter()
            .filter(|result| result.usable)
            .count();
        if evidence.boot_ids.len() > 1 {
            issues.push("Android boot changed during collection".into());
        }
    }

    let delivery = evidence
        .sources
        .iter()
        .rev()
        .find(|source| source.source == "qnx-delivery")
        .filter(|source| {
            source.status == "collected"
                && source.evidence["schemaVersion"] == 1
                && source.evidence["bootId"].as_str() == source.boot_id.as_deref()
        })
        .map(|source| &source.evidence);
    let cluster_unsupported = evidence
        .sources
        .iter()
        .rev()
        .find(|entry| entry.source == "oem-profile" && entry.status == "collected")
        .and_then(|entry| entry.evidence.as_str())
        .and_then(|properties| {
            crate::device_core::qnx_absence_profile::inspect(
                serial.unwrap_or_default().into(),
                properties,
            )
            .ok()
        })
        .and_then(|inspection| inspection.cluster_applicability().ok())
        == Some(false);
    let cluster = match delivery.and_then(|value| value["status"].as_str()) {
        Some("connected")
            if delivery.is_some_and(|value| {
                value["bootId"]
                    .as_str()
                    .zip(value["sourceSession"].as_str())
                    .is_some_and(|(boot, session)| {
                        evidence
                            .qnx_sessions
                            .contains(&(boot.into(), session.into()))
                    })
            }) =>
        {
            "delivered"
        }
        Some("connected") if delivery.is_some_and(|value| value["sourceSession"].is_string()) => {
            "records-unavailable"
        }
        Some("connected") => "awaiting-records",
        _ if cluster_unsupported => "unsupported",
        Some("unavailable") => "unavailable",
        Some("unpaired") => "unpaired",
        Some("unsupported") => "unsupported",
        _ if evidence.qnx_records > 0 => "delivery-state-unavailable",
        _ => "unknown",
    };
    let completeness = if completed_device_reads == 0 && evidence.records.is_empty() {
        DiagnosticCompleteness::Failed
    } else if issues.is_empty() {
        DiagnosticCompleteness::Complete
    } else {
        DiagnosticCompleteness::Partial
    };
    let status = evidence.sources.iter().rev().find(|entry| {
        entry.source == "status"
            && entry.status == "collected"
            && entry.evidence["schemaVersion"] == 1
    });
    let mut context = json!({
        "schemaVersion":1,
        "logSource":"root-owned-segments",
        "observedLogSession":observed_writer,
        "diagnosticBundle":{
            "schemaVersion":1,
            "completeness":completeness,
            "sources":evidence.sources,
            "issues":issues,
            "bootIds":evidence.boot_ids,
            "cluster":{"status":cluster,"records":evidence.qnx_records,"delivery":delivery},
            "installerCurrentSession":session
        }
    });
    if let Some(status) = status {
        for field in ["releaseIdentity", "manifestSha256"] {
            if let Some(value) = status.evidence[field].as_str() {
                context[field] = value.into();
            }
        }
    }
    let records_length = evidence.records.len();
    DiagnosticCollection {
        export: ParsedExport {
            header: json!({"schemaVersion":1,"recordsLength":records_length,
                "diagnostics":{"completeness":completeness,"sources":"context.json:diagnosticBundle.sources"}}),
            records: evidence.records,
            context: serde_json::to_vec(&context).expect("JSON values serialize"),
            host_envelope: HostEnvelope {
                device_serial: serial.map(str::to_string),
                installer_version: Some(env!("VOBOOST_PRODUCT_VERSION").into()),
                observed_release: None,
                collected_at_utc,
                completeness: completeness_string(completeness).into(),
            },
        },
        completeness,
        issues,
        session,
    }
}

fn completeness_string(state: DiagnosticCompleteness) -> &'static str {
    match state {
        DiagnosticCompleteness::Complete => "complete",
        DiagnosticCompleteness::Partial => "partial",
        DiagnosticCompleteness::Failed => "failed",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOOT: &str = "00000000-0000-0000-0000-000000000001";
    const OTHER_BOOT: &str = "00000000-0000-0000-0000-000000000002";
    const WRITER: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const SESSION: &str = "qnx-session-1";

    fn response(boot: &str, uid: u32, body: &str, end: &str) -> Vec<u8> {
        format!("BOOT {boot} UID {uid}\n{body}\nEND {end}\n").into_bytes()
    }

    fn file(name: &str, contents: &str) -> String {
        format!("FILE {name} {}\n{contents}\nFILE-END\n", contents.len())
    }

    fn event(sequence: u64, message: &str) -> String {
        format!(
            "{}\n",
            json!({
                "schemaVersion":2, "bootId":BOOT, "writerId":WRITER, "sequence":sequence,
                "timestamp":"2026-11-09T10:00:00.000Z", "level":"error",
                "source":{"kind":"qnx","id":SESSION}, "component":"cluster", "message":message,
                "fields":{"credential":"do-not-export"}
            })
        )
    }

    #[test]
    fn qnx_delivery_exports_only_closed_failure_category_and_success_time() {
        let mut evidence = Evidence::default();
        let success = "2026-11-11T12:34:56.123Z";
        let state = json!({"schemaVersion":1,"bootId":BOOT,"status":"unavailable","failureCategory":"timeout","lastSuccessAt":success,"rawError":"credential=private"});
        let result = evidence.capture(
            DiagnosticSource::QnxDelivery,
            &response(
                BOOT,
                0,
                &file("qnx-delivery.json", &state.to_string()),
                "ok",
            ),
        );
        assert_eq!(result.status, "collected");
        assert_eq!(result.evidence["failureCategory"], "timeout");
        assert_eq!(result.evidence["lastSuccessAt"], success);
        assert!(result.evidence.get("rawError").is_none());

        for (key, value) in [
            ("failureCategory", "credential=private"),
            ("lastSuccessAt", "password=private"),
        ] {
            let mut invalid = state.clone();
            invalid[key] = json!(value);
            let result = evidence.capture(
                DiagnosticSource::QnxDelivery,
                &response(
                    BOOT,
                    0,
                    &file("qnx-delivery.json", &invalid.to_string()),
                    "ok",
                ),
            );
            assert_eq!(result.reason, "invalid-or-stale-delivery-state");
            assert!(result.evidence.get(key).is_none());
            assert!(!result.evidence.to_string().contains("private"));
        }
    }

    #[test]
    fn keeps_complete_qnx_records_deduplicates_tiers_and_preserves_torn_tail() {
        let mut evidence = Evidence::default();
        let row = event(1, "saved");
        let label = format!("{WRITER}/error-00000000000000000001.jsonl");
        let read = file(&label, &row);
        let first = evidence.capture(
            DiagnosticSource::ErrorSegments,
            &response(BOOT, 0, &read, "ok"),
        );
        assert_eq!(first.status, "collected");
        let read = file(
            &format!("{WRITER}/debug.jsonl"),
            &format!("{row}{{\"torn\":"),
        );
        let second = evidence.capture(
            DiagnosticSource::QnxBatches(Tier::Debug),
            &response(BOOT, 0, &read, "ok"),
        );
        assert_eq!(second.reason, "incomplete-jsonl-record");
        assert_eq!(evidence.qnx_records, 1);
        assert!(evidence
            .qnx_sessions
            .contains(&(BOOT.into(), SESSION.into())));
        let records = String::from_utf8(evidence.records.clone()).unwrap();
        assert_eq!(records.lines().count(), 1);
        assert!(!records.contains("do-not-export"));
        let conflicting = event(1, "different");
        let read = file(&label, &conflicting);
        let third = evidence.capture(
            DiagnosticSource::ErrorSegments,
            &response(BOOT, 0, &read, "ok"),
        );
        assert_eq!(third.reason, "divergent-record-identity");
    }

    #[test]
    fn distinguishes_absence_empty_and_denied_and_never_reads_private_data_without_root() {
        let mut evidence = Evidence::default();
        for (data, expected, reason) in [
            (file("operation.json", ""), "empty", "zero-bytes"),
            (
                "ERROR operation.json absent\n".into(),
                "absent",
                "file-absent",
            ),
            (
                "ERROR operation.json permission-denied\n".into(),
                "error",
                "permission-denied",
            ),
        ] {
            let result =
                evidence.capture(DiagnosticSource::Operation, &response(BOOT, 0, &data, "ok"));
            assert_eq!((result.status, result.reason.as_str()), (expected, reason));
        }
        let data = file("operation.json", "{}");
        let result = evidence.capture(
            DiagnosticSource::Operation,
            &response(BOOT, 2000, &data, "ok"),
        );
        assert_eq!(result.reason, "rooted-shell-required");
        assert!(result.evidence.is_null());
    }

    #[test]
    fn preserves_passive_evidence_across_new_boot_and_unavailable_root() {
        let mut requests = Vec::new();
        let collection = collect(Some("device"), json!([]), None, |request, _| {
            requests.push(request);
            match request {
                DiagnosticRequest::Read(DiagnosticSource::Identity) => {
                    let boot = if requests.contains(&DiagnosticRequest::Root) {
                        OTHER_BOOT
                    } else {
                        BOOT
                    };
                    Ok(response(boot, 2000, "", "ok"))
                }
                DiagnosticRequest::Read(DiagnosticSource::Logcat) => {
                    Ok(response(BOOT, 2000, "logcat", "exit-0"))
                }
                DiagnosticRequest::Read(
                    DiagnosticSource::AndroidState
                    | DiagnosticSource::OemProfile
                    | DiagnosticSource::Kernel,
                ) => Err("Permission denied".into()),
                DiagnosticRequest::Root => {
                    Ok(b"adbd cannot run as root in production builds".to_vec())
                }
                DiagnosticRequest::Wait => Ok(Vec::new()),
                _ => panic!("private operation admitted without root"),
            }
        });
        assert_eq!(collection.completeness, DiagnosticCompleteness::Partial);
        assert_eq!(
            requests[..5],
            [
                DiagnosticRequest::Read(DiagnosticSource::Identity),
                DiagnosticRequest::Read(DiagnosticSource::Logcat),
                DiagnosticRequest::Read(DiagnosticSource::AndroidState),
                DiagnosticRequest::Read(DiagnosticSource::OemProfile),
                DiagnosticRequest::Root,
            ]
        );
        let context: Value = serde_json::from_slice(&collection.export.context).unwrap();
        assert_eq!(
            context["diagnosticBundle"]["bootIds"],
            json!([BOOT, OTHER_BOOT])
        );
        let sources = context["diagnosticBundle"]["sources"].as_array().unwrap();
        let logcat = sources
            .iter()
            .find(|source| source["source"] == "logcat")
            .unwrap();
        assert_eq!(logcat["status"], "collected");
        assert_eq!(logcat["bootId"], BOOT);
        assert_eq!(logcat["evidence"], "logcat");
        assert_eq!(context["observedLogSession"]["availability"], "unavailable");
        assert!(collection.export.records.is_empty());
        assert!(collection
            .issues
            .iter()
            .any(|issue| issue.contains("adbd-root-unavailable")));
    }

    #[test]
    fn keeps_completed_frames_when_reconnect_fails() {
        let label = format!("{WRITER}/debug-00000000000000000001.jsonl");
        let wire = transport_capture(
            format!(
                "BOOT {BOOT} UID 0\n{}FILE partial 80\n{{",
                file(&label, &event(1, "retained"))
            )
            .into_bytes(),
            "native ADB transport failed (status -8)",
        )
        .unwrap();
        let mut evidence = Evidence::default();
        let result = read(
            DiagnosticSource::DebugSegments,
            &mut evidence,
            &mut |request, _| match request {
                DiagnosticRequest::Read(_) => Ok(wire.clone()),
                DiagnosticRequest::Wait => Err("wait timed out".into()),
                _ => unreachable!(),
            },
        );
        assert_eq!(result.reason, "adb-disconnected");
        assert_eq!(result.files[0]["status"], "collected");
        assert!(result
            .errors
            .iter()
            .any(|error| error.contains("adb-deadline")));
        assert_eq!(evidence.qnx_records, 1);
    }

    #[cfg(unix)]
    #[test]
    fn direct_reader_checks_opened_files_and_batch_markers_on_android() {
        use std::os::unix::fs::symlink;
        use std::process::Command;

        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!(
            ".diagnostic-shell-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                std::fs::remove_dir_all(&self.0).unwrap();
            }
        }
        let _cleanup = Cleanup(root.clone());
        let batch = root.join("logs/qnx-batches").join(WRITER);
        std::fs::create_dir_all(&batch).unwrap();
        let marker = batch.join("committed");
        let batch_file = batch.join("info.jsonl");
        let batch_row = event(1, "retained batch record");
        std::fs::write(&marker, WRITER).unwrap();
        std::fs::write(&batch_file, &batch_row).unwrap();
        let progress = root.join("logs/install-progress.jsonl");
        let secret = root.join("secret.jsonl");
        let row = "{\"phase\":\"apply\"}\n";
        let secret_row = "{\"marker\":\"private-data\"}\n";
        std::fs::write(&progress, row).unwrap();
        std::fs::write(&secret, secret_row).unwrap();
        let script =
            include_str!("diagnostic-read.sh").replace("/data/voboost", root.to_str().unwrap());
        let header = r#"
diagnostic_source=$DIAGNOSTIC_SOURCE
cat() { printf '%s\n' '00000000-0000-0000-0000-000000000001'; }
id() { printf '0\n'; }
timeout() { shift; "$@"; }
fixture_inode() {
  case $(uname -s) in
    Darwin) /usr/bin/stat -L -f '%i' "$1";;
    *) command stat -L -c '%i' "$1";;
  esac
}
readlink() {
  test "$1" = /proc/self/fd/0 || return 1
  actual=$(fixture_inode /dev/fd/0) || return 1
  for target in "$DIAGNOSTIC_OPEN_TARGET" "$DIAGNOSTIC_BATCH_MARKER"; do
    expected=$(fixture_inode "$target") || return 1
    if test "$actual" = "$expected"; then
      printf '%s\n' "$target"
      return
    fi
  done
  return 1
}
stat() {
  for path do :; done
  if test "$path" = /proc/self/fd/0; then
    path=$(readlink "$path") || return 1
  fi
  case "$path" in
    */committed) printf 'regular file|0:0:600:1|1:43|32\n';;
    */retired-info) printf 'No such file or directory\n' >&2; return 1;;
    */install-progress.jsonl|*/secret.jsonl|*/info.jsonl)
      printf 'regular file|0:0:600:1|1:42|%s\n' "$DIAGNOSTIC_FIXTURE_SIZE";;
    */logs|*/qnx-batches|*/qnx-batches/*) printf 'directory|0:0:700\n';;
    *) printf 'directory|0:0:755\n';;
  esac
}
"#;
        let run_in_shell = |shell: &str, source: DiagnosticSource, target: &Path, size: usize| {
            let result = Command::new(shell)
                .arg("-c")
                .arg(format!("{header}\n{script}"))
                .env("DIAGNOSTIC_SOURCE", source.name())
                .env("DIAGNOSTIC_BATCH_MARKER", &marker)
                .env("DIAGNOSTIC_OPEN_TARGET", target)
                .env("DIAGNOSTIC_FIXTURE_SIZE", size.to_string())
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            result.stdout
        };
        let run = |source: DiagnosticSource, target: &Path, size: usize| {
            let output = run_in_shell("/bin/sh", source, target, size);
            // Like Android's mksh, ksh treats an unquoted pipe as pattern alternation.
            if cfg!(target_os = "macos") && Path::new("/bin/ksh").is_file() {
                assert_eq!(run_in_shell("/bin/ksh", source, target, size), output);
            }
            output
        };
        let mut evidence = Evidence::default();
        let read = evidence.capture(
            DiagnosticSource::InstallProgress,
            &run(DiagnosticSource::InstallProgress, &progress, row.len()),
        );
        assert_eq!(read.status, "collected");
        assert_eq!(read.evidence[0]["phase"], "apply");
        std::fs::remove_file(&progress).unwrap();
        symlink(&secret, &progress).unwrap();
        let raw = run(DiagnosticSource::InstallProgress, &secret, secret_row.len());
        assert!(!String::from_utf8_lossy(&raw).contains("private-data"));
        let read = evidence.capture(DiagnosticSource::InstallProgress, &raw);
        assert_eq!(read.reason, "changed-during-read");
        assert_eq!(std::fs::read_to_string(secret).unwrap(), secret_row);
        assert_eq!(
            std::fs::read_link(progress).unwrap(),
            root.join("secret.jsonl")
        );

        let source = DiagnosticSource::QnxBatches(Tier::Info);
        let raw = run(source, &batch_file, batch_row.len());
        let read = evidence.capture(source, &raw);
        assert_eq!(read.status, "collected", "{:?}", read.errors);
        assert_eq!(evidence.qnx_records, 1);
        assert!(!String::from_utf8_lossy(&raw).contains("/committed"));
    }

    #[test]
    fn adb_writer_observation_never_claims_a_live_owner_watermark() {
        let collection = collect(
            Some("device"),
            json!([]),
            None,
            |request, _| match request {
                DiagnosticRequest::Read(DiagnosticSource::Identity) => {
                    Ok(response(BOOT, 0, "", "ok"))
                }
                DiagnosticRequest::Read(DiagnosticSource::ActiveWriter) => {
                    Ok(response(BOOT, 0, &format!("42 100 {WRITER}"), "ok"))
                }
                DiagnosticRequest::Read(DiagnosticSource::DebugSegments) => {
                    let name = format!("{WRITER}/debug-00000000000000000000.jsonl");
                    Ok(response(BOOT, 0, &file(&name, &event(7, "retained")), "ok"))
                }
                DiagnosticRequest::Read(source) if !source.private() => {
                    Ok(response(BOOT, 0, "evidence", "exit-0"))
                }
                DiagnosticRequest::Read(_) => Ok(response(BOOT, 0, "", "absent")),
                _ => panic!("already rooted shell did not need preparation"),
            },
        );
        let context: Value = serde_json::from_slice(&collection.export.context).unwrap();
        assert!(context.get("currentLogSession").is_none());
        let observed = &context["observedLogSession"];
        assert_eq!(observed["availability"], "available");
        assert_eq!(observed["authority"], "observed-open-android-segment");
        assert_eq!(observed["bootId"], BOOT);
        assert_eq!(observed["writerId"], WRITER);
        assert_eq!(observed["highestObservedSequence"], 7);
        assert!(observed.get("sequence").is_none());
    }

    #[test]
    fn clean_device_with_logcat_is_complete_and_disconnected_device_is_failed() {
        let clean = collect(
            Some("device"),
            json!([]),
            None,
            |request, _| match request {
                DiagnosticRequest::Read(DiagnosticSource::Identity) => {
                    Ok(response(BOOT, 0, "", "ok"))
                }
                DiagnosticRequest::Read(source) if !source.private() => {
                    Ok(response(BOOT, 0, "evidence", "exit-0"))
                }
                DiagnosticRequest::Read(_) => Ok(response(BOOT, 0, "", "absent")),
                _ => panic!("already rooted shell did not need preparation"),
            },
        );
        assert_eq!(clean.completeness, DiagnosticCompleteness::Complete);
        let failed = collect(
            None,
            json!([{"message":"host evidence"}]),
            Some("no devices"),
            |_, _| unreachable!(),
        );
        assert_eq!(failed.completeness, DiagnosticCompleteness::Failed);
    }
}
