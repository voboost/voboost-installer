//! Bounded metadata only. Never decode, normalize or print a signed payload.
use sha2::{Digest, Sha256};

pub(crate) const CLEAN_BOOT_REQUIRED: &str =
    "native uninstall requires independent new kernel boot and absent old RAM identity";
pub(crate) const SUPERVISOR_BOOT_REQUIRED: &str =
    "native uninstall requires independent new kernel boot after legacy supervisor restoration";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ReplyKind {
    NativeFailure,
    FramedEnvelope,
    MalformedFrame,
    TooShort,
    TooLarge,
}
#[derive(Debug, Eq, PartialEq)]
pub(crate) struct Summary {
    pub kind: ReplyKind,
    pub bytes: usize,
    pub header: Option<[u8; 4]>,
    pub expected_bytes: Option<u64>,
    pub native_reason: &'static str,
    pub native_reason_bytes: Option<usize>,
    pub native_reason_sha256: Option<[u8; 32]>,
}
/// Recognize the canonical native logger envelope without treating it as signed authority.
pub(crate) fn native_failure(bytes: &[u8]) -> Option<String> {
    if bytes.is_empty() || bytes.len() > 4096 {
        return None;
    }
    let value: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let record = value.as_object()?;
    let fields = [
        "schemaVersion",
        "sequence",
        "timestamp",
        "source",
        "level",
        "component",
        "message",
        "fields",
    ];
    if record.len() != fields.len()
        || fields.iter().any(|key| !record.contains_key(*key))
        || value["schemaVersion"] != 1
        || !value["sequence"].as_u64().is_some_and(|n| n > 0)
        || !value["timestamp"]
            .as_str()
            .is_some_and(|s| !s.is_empty() && s.len() <= 40)
        || value["source"]["kind"] != "qnx"
        || !value["source"]["id"]
            .as_str()
            .is_some_and(|id| id.starts_with("native:") && id.len() <= 64)
        || value["level"] != "error"
        || value["component"] != "native-entry"
        || !value["fields"].is_object()
    {
        return None;
    }
    let message = value["message"].as_str()?;
    if message.is_empty() || message.len() > 512 {
        return None;
    }
    Some(message.to_string())
}
fn reason(body: &[u8]) -> &'static str {
    // Fixed producer reasons only: paths, keys, arbitrary JSON and exception
    // details must never become a diagnostic suffix.
    if body.len() > 256 {
        return "unrecognized-native-error-redacted";
    }
    if body == SUPERVISOR_BOOT_REQUIRED.as_bytes() {
        return SUPERVISOR_BOOT_REQUIRED;
    }
    let body = body.strip_suffix(b"\n").unwrap_or(body);
    let body = body.strip_suffix(b"\r").unwrap_or(body);
    match body {
        body if body == CLEAN_BOOT_REQUIRED.as_bytes() => CLEAN_BOOT_REQUIRED,
        b"per-boot RAM object is not prepared" => "per-boot RAM object is not prepared",
        b"per-boot RAM object identity rejected" => "per-boot RAM object identity rejected",
        b"per-boot RAM object owner/mode/size rejected" => {
            "per-boot RAM object owner/mode/size rejected"
        }
        b"per-boot identity must use paired procnto RAM object" => {
            "per-boot identity must use paired procnto RAM object"
        }
        b"boot identity UTF8" => "boot identity UTF8",
        b"native filesystem file stat failed" => "native filesystem file stat failed",
        b"native filesystem member stat failed" => "native filesystem member stat failed",
        b"native filesystem read failed" => "native filesystem read failed",
        b"native filesystem EOF" => "native filesystem EOF",
        b"native recovery observation authority invalid" => {
            "native recovery observation authority invalid"
        }
        b"document byte envelope is invalid" => "document byte envelope is invalid",
        b"document is not canonical ordered JSON" => "document is not canonical ordered JSON",
        b"invalid durable generation pointer" => "invalid durable generation pointer",
        b"retained generation files missing" => "retained generation files missing",
        b"retained generation pointer mismatch" => "retained generation pointer mismatch",
        b"desired without generation" => "desired without generation",
        b"retained desired set" => "retained desired set",
        b"retained desired does not match durable floor" => {
            "retained desired does not match durable floor"
        }
        b"invalid desired revision/digest" => "invalid desired revision/digest",
        b"per-boot RAM object changed or incomplete" => "per-boot RAM object changed or incomplete",
        b"invalid per-boot RAM token" => "invalid per-boot RAM token",
        b"protected parent owner/mode rejected" => "protected parent owner/mode rejected",
        b"protected file identity rejected" => "protected file identity rejected",
        b"native filesystem file open failed" => "native filesystem file open failed",
        b"native recovery pairing differs" => "native recovery pairing differs",
        b"native recovery installation authority differs" => {
            "native recovery installation authority differs"
        }
        b"native recovery signed product differs" => "native recovery signed product differs",
        b"required artifact voboost-cluster-daemon is missing"
        | b"required artifact libvoboost-cluster-inject.so is missing"
        | b"unknown product artifact \"voboost-cluster\""
        | b"unknown product artifact \"libvoboost-cluster-implant.so\""
        | b"installed cluster artifact layout mixes old and new names" => {
            "unsupported installed QNX package layout"
        }
        b"native executable repair requires installed startup" => {
            "native executable repair requires installed startup"
        }
        b"native executable repair installation inventory differs" => {
            "native executable repair installation inventory differs"
        }
        b"native durable authority mismatch" => "native durable authority mismatch",
        b"QNX provisioned signer mismatch" => "QNX provisioned signer mismatch",
        b"local OEM compatibility identity rejected" => "local OEM compatibility identity rejected",
        b"request belongs to another paired authority" => {
            "request belongs to another paired authority"
        }
        b"offline restore request authority differs" => "offline restore request authority differs",
        b"signed envelope framing mismatch" => "signed envelope framing mismatch",
        b"signed envelope bound" => "signed envelope bound",
        b"device authority signature rejected" => "device authority signature rejected",
        b"native uninstall installation authority differs" => {
            "native uninstall installation authority differs"
        }
        b"native uninstall exact startup backup differs" => {
            "native uninstall exact startup backup differs"
        }
        b"native uninstall preparation readback differs" => {
            "native uninstall preparation readback differs"
        }
        b"native uninstall intent belongs to another request" => {
            "native uninstall intent belongs to another request"
        }
        _ => "unrecognized-native-error-redacted",
    }
}
pub(crate) fn classify(bytes: &[u8]) -> Summary {
    let header: Option<[u8; 4]> = bytes.get(..4).and_then(|value| value.try_into().ok());
    let expected_bytes = header.map(|value| u32::from_be_bytes(value) as u64 + 68);
    let native = native_failure(bytes);
    let kind = if native.is_some() {
        ReplyKind::NativeFailure
    } else if bytes.len() < 68 {
        ReplyKind::TooShort
    } else if bytes.len() > 65536 {
        ReplyKind::TooLarge
    } else if expected_bytes == Some(bytes.len() as u64) && header != Some([0; 4]) {
        ReplyKind::FramedEnvelope
    } else {
        ReplyKind::MalformedFrame
    };
    // Fingerprint only the recognized diagnostic message, never signed payload bytes.
    let native_body = native.as_deref().map(str::as_bytes);
    Summary {
        kind,
        bytes: bytes.len(),
        header,
        expected_bytes,
        native_reason: native_body.map(reason).unwrap_or("none"),
        native_reason_bytes: native_body.map(|body| body.len()),
        native_reason_sha256: native_body.map(|body| Sha256::digest(body).into()),
    }
}
impl Summary {
    pub fn safe_line(&self) -> String {
        let header = self
            .header
            .map(|value| {
                value
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect::<String>()
            })
            .unwrap_or_else(|| "unavailable".into());
        let expected = self
            .expected_bytes
            .map(|value| value.to_string())
            .unwrap_or_else(|| "unavailable".into());
        let reason_bytes = self
            .native_reason_bytes
            .map(|value| value.to_string())
            .unwrap_or_else(|| "unavailable".into());
        let reason_sha = self
            .native_reason_sha256
            .map(hex::encode)
            .unwrap_or_else(|| "unavailable".into());
        format!("step=restore-offline.receipt bytes={} kind={:?} headerHex={} framingExpectedBytes={} nativeReason={} nativeReasonBytes={} nativeReasonSha256={}", self.bytes, self.kind, header, expected, self.native_reason, reason_bytes, reason_sha)
    }
}
pub(crate) fn safe_verification_reason(error: &str) -> &'static str {
    match error {
        "signed envelope bound" => "signed envelope bound",
        "signed envelope framing mismatch" => "signed envelope framing mismatch",
        "device authority signature rejected" => "device authority signature rejected",
        "document byte envelope is invalid" => "document byte envelope is invalid",
        "document is not canonical ordered JSON" => "document is not canonical ordered JSON",
        "signed operation receipt is stale or unrelated" => {
            "signed operation receipt is stale or unrelated"
        }
        "QNX uninstall report is not correlated preparation" => {
            "QNX uninstall report is not correlated preparation"
        }
        "QNX uninstall lacks exact restore evidence" => {
            "QNX uninstall lacks exact restore evidence"
        }
        "QNX uninstall startup or fence differs" => "QNX uninstall startup or fence differs",
        _ => "verification rejected (details redacted)",
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn failure(message: &str) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({"schemaVersion":1,"sequence":1,"timestamp":"2026-10-28T00:00:00.000Z",
            "source":{"kind":"qnx","id":"native:1"},"level":"error","component":"native-entry","message":message,"fields":{}})).unwrap()
    }
    #[test]
    fn native_error_is_distinct_and_only_fixed_reasons_are_visible() {
        let bytes = failure("per-boot RAM object is not prepared");
        let summary = classify(&bytes);
        assert_eq!(summary.kind, ReplyKind::NativeFailure);
        assert!(summary
            .safe_line()
            .contains("per-boot RAM object is not prepared"));
        for body in [b"private-token=never-print".as_slice(), &[b'x'; 257]] {
            let bytes = failure(std::str::from_utf8(body).unwrap());
            let line = classify(&bytes).safe_line();
            assert!(!line.contains("private-token"));
            assert!(!line.contains("never-print"));
            assert!(line.contains("redacted"));
        }
    }
    #[test]
    fn binary_metadata_does_not_print_payload_or_change_bytes() {
        let mut bytes = 10u32.to_be_bytes().to_vec();
        bytes.extend_from_slice(b"privateXYZ");
        bytes.extend_from_slice(&[255; 64]);
        let original = bytes.clone();
        let summary = classify(&bytes);
        assert_eq!(summary.kind, ReplyKind::FramedEnvelope);
        assert_eq!(summary.expected_bytes, Some(78));
        assert!(summary.safe_line().contains("headerHex=0000000a"));
        assert!(!summary.safe_line().contains("privateXYZ"));
        assert_eq!(bytes, original);
        bytes.push(b'\n');
        assert_eq!(classify(&bytes).kind, ReplyKind::MalformedFrame);
        assert_eq!(classify(&[]).kind, ReplyKind::TooShort);
        assert_eq!(classify(&[0; 68]).kind, ReplyKind::MalformedFrame);
        assert_eq!(classify(&vec![0; 65537]).kind, ReplyKind::TooLarge);
    }
    #[test]
    fn native_error_fingerprint_is_body_only_and_line_ending_independent() {
        let expected = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        for ending in [b"".as_slice(), b"\n", b"\r\n"] {
            let bytes = [failure("abc"), ending.to_vec()].concat();
            let original = bytes.clone();
            let summary = classify(&bytes);
            assert_eq!(summary.native_reason_bytes, Some(3));
            assert_eq!(
                summary.native_reason_sha256.map(hex::encode).as_deref(),
                Some(expected)
            );
            assert!(summary.safe_line().contains("nativeReasonBytes=3"));
            assert!(summary.safe_line().contains(expected));
            assert_eq!(summary.native_reason, "unrecognized-native-error-redacted");
            assert_eq!(bytes, original);
        }
        let plain = classify(b"private arbitrary stdout");
        assert_eq!(plain.native_reason_bytes, None);
        assert_eq!(plain.native_reason_sha256, None);
        let mut frame = 3u32.to_be_bytes().to_vec();
        frame.extend_from_slice(b"abc");
        frame.extend_from_slice(&[0; 64]);
        assert_eq!(classify(&frame).native_reason_sha256, None);
    }
    #[test]
    fn clean_boot_requirement_is_an_exact_allowed_reason() {
        assert_eq!(
            classify(&failure(CLEAN_BOOT_REQUIRED)).native_reason,
            CLEAN_BOOT_REQUIRED
        );
        let extra = format!("{CLEAN_BOOT_REQUIRED} private details");
        assert_eq!(
            classify(&failure(&extra)).native_reason,
            "unrecognized-native-error-redacted"
        );
    }

    #[test]
    fn arbitrary_verifier_details_are_redacted() {
        assert_eq!(
            safe_verification_reason("parse JSON: secret=private"),
            "verification rejected (details redacted)"
        );
        assert_eq!(
            safe_verification_reason("device authority signature rejected"),
            "device authority signature rejected"
        );
    }
}
