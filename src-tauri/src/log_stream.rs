//! Canonical device log-stream consumer, independent of GUI and archive publication.
#[cfg(any(test, feature = "emulator-driver"))]
use serde::Deserialize;
use serde::Serialize;
#[cfg(any(test, feature = "emulator-driver"))]
use sha2::{Digest, Sha256};

#[cfg(any(test, feature = "emulator-driver"))]
pub(crate) const MAGIC: &[u8; 10] = b"VBOOSTLOG1";
pub(crate) const MAX_EXPORT_BYTES: usize = 400 * 1024 * 1024;
#[cfg(any(test, feature = "emulator-driver", all(target_os = "macos", voboost_native_adb)))]
const MAX_HEADER_BYTES: usize = 64 * 1024;
#[cfg(any(test, feature = "emulator-driver", all(target_os = "macos", voboost_native_adb)))]
pub const MAX_STREAM_BYTES: usize = MAX_EXPORT_BYTES + MAX_HEADER_BYTES + 55;

pub struct ParsedExport {
    pub header: serde_json::Value,
    pub records: Vec<u8>,
    pub context: Vec<u8>,
    /// Host-observed provenance recorded by the exporting installer itself:
    /// selected serial, installer version, observed product release, and a
    /// UTC collection timestamp. Device-supplied context stays in
    /// `context.json`; this envelope is what the host can vouch for.
    pub host_envelope: HostEnvelope,
}

/// Provenance the host observed at export time; `None` fields are explicit
/// "unavailable" markers so the archive never silently pretends it knows.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostEnvelope {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_serial: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub installer_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observed_release: Option<String>,
    pub collected_at_utc: String,
    pub completeness: String,
}

#[cfg(any(test, feature = "emulator-driver"))]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ExportHeader {
    schema_version: u8,
    records_length: usize,
    context_length: usize,
}

#[cfg(any(test, feature = "emulator-driver"))]
pub fn parse_export(mut bytes: Vec<u8>) -> Result<ParsedExport, String> {
    if bytes.len() > MAX_STREAM_BYTES {
        return Err("log export exceeds 400 MiB".into());
    }
    if bytes.len() < 55 || &bytes[..10] != MAGIC || bytes[10] != 1 {
        return Err("invalid VBOOSTLOG1 preamble".into());
    }
    let header_len = u32::from_be_bytes(bytes[11..15].try_into().unwrap()) as usize;
    let payload_len = u64::from_be_bytes(bytes[15..23].try_into().unwrap()) as usize;
    if header_len == 0
        || header_len > MAX_HEADER_BYTES
        || payload_len > MAX_EXPORT_BYTES
        || 55usize
            .checked_add(header_len)
            .and_then(|size| size.checked_add(payload_len))
            != Some(bytes.len())
    {
        return Err("invalid VBOOSTLOG1 lengths".into());
    }
    let payload_at = 55 + header_len;
    let payload = &bytes[payload_at..];
    if Sha256::digest(payload).as_slice() != &bytes[23..55] {
        return Err("VBOOSTLOG1 payload digest mismatch".into());
    }
    let typed: ExportHeader =
        serde_json::from_slice(&bytes[55..payload_at]).map_err(|_| "invalid VBOOSTLOG1 header")?;
    if typed.schema_version != 1
        || typed.records_length.checked_add(typed.context_length) != Some(payload.len())
    {
        return Err("VBOOSTLOG1 payload partition mismatch".into());
    }
    for line in payload[..typed.records_length]
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
    {
        serde_json::from_slice::<serde_json::Value>(line)
            .map_err(|_| "records.jsonl contains invalid JSON")?;
    }
    serde_json::from_slice::<serde_json::Value>(&payload[typed.records_length..])
        .map_err(|_| "context.json is invalid")?;
    let header =
        serde_json::from_slice(&bytes[55..payload_at]).map_err(|_| "invalid VBOOSTLOG1 header")?;
    let mut payload = bytes.split_off(payload_at);
    let context = payload.split_off(typed.records_length);
    // parse_export never invents provenance: the caller attaches what the
    // host actually observed right before publication (write_archive consumes it).
    // A default envelope marks everything unavailable; the desktop and CLI
    // adapters overwrite the fields they can honestly fill.
    Ok(ParsedExport {
        header,
        records: payload,
        context,
        host_envelope: HostEnvelope {
            device_serial: None,
            installer_version: None,
            observed_release: None,
            collected_at_utc: String::new(),
            completeness: "unavailable".to_string(),
        },
    })
}
