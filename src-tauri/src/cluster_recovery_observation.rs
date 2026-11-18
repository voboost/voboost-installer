//! Bounded parsing of a pinned native helper observation, not a signed receipt.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum State {
    PartialOriginal,
    InstalledManaged,
    RestoredManaged,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Input<'a> {
    pub schema_version: u32,
    pub transaction_id: &'a str,
    pub challenge: &'a str,
    pub pair_id: &'a str,
    pub authority_epoch: &'a str,
    pub qnx_public_key: &'a str,
    pub release_manifest_sha256: &'a str,
    pub catalog_sha256: &'a str,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Report {
    schema_version: u32,
    kind: String,
    transaction_id: String,
    challenge: String,
    pair_id: String,
    authority_epoch: String,
    release_manifest_sha256: String,
    catalog_sha256: String,
    state: String,
}

pub(crate) fn parse(bytes: &[u8], expected: &Input<'_>) -> Result<State, String> {
    if bytes.len() > 4096 {
        return Err("native recovery observation exceeds bound".into());
    }
    let diagnostic = crate::cluster_bootstrap::helper_diagnostics::classify(bytes);
    if diagnostic.kind == crate::cluster_bootstrap::helper_diagnostics::ReplyKind::NativeFailure {
        return Err(format!(
            "QNX recovery observer failed: {}",
            diagnostic.native_reason
        ));
    }
    let report: Report = serde_json::from_slice(bytes).map_err(|error| {
        format!(
            "native recovery observation invalid (bytes={}, native={}, json={:?} at {}:{})",
            bytes.len(),
            safe_native_failure(bytes),
            error.classify(),
            error.line(),
            error.column()
        )
    })?;
    let mut canonical = serde_json::to_vec(&report).map_err(|e| e.to_string())?;
    canonical.push(b'\n');
    if canonical != bytes
        || report.schema_version != 1
        || report.kind != "bootstrap-recovery-observation"
        || report.transaction_id != expected.transaction_id
        || report.challenge != expected.challenge
        || report.pair_id != expected.pair_id
        || report.authority_epoch != expected.authority_epoch
        || report.release_manifest_sha256 != expected.release_manifest_sha256
        || report.catalog_sha256 != expected.catalog_sha256
    {
        return Err("native recovery observation authority differs".into());
    }
    match report.state.as_str() {
        "partial-original" => Ok(State::PartialOriginal),
        "installed-managed" => Ok(State::InstalledManaged),
        "restored-managed" => Ok(State::RestoredManaged),
        _ => Err("native recovery observation state invalid".into()),
    }
}

fn safe_native_failure(bytes: &[u8]) -> &'static str {
    let Some(reason) = std::str::from_utf8(bytes).ok().and_then(|text| {
        text.strip_prefix("Voboost native operation failed; no completion claimed: ")
    }) else {
        return "no recognized native error";
    };
    match reason.trim_end_matches(['\r', '\n']) {
        "protected parent owner/mode rejected" => "protected parent owner/mode rejected",
        "native recovery observation requires root" => "native recovery observation requires root",
        "native recovery observation authority invalid" => {
            "native recovery observation authority invalid"
        }
        "native recovery pairing differs" => "native recovery pairing differs",
        "native recovery partial startup differs" => "native recovery partial startup differs",
        "native recovery installation authority differs" => {
            "native recovery installation authority differs"
        }
        "native recovery signed product differs" => "native recovery signed product differs",
        "SetupRequired: exact603 identity unavailable" => "exact603 identity unavailable",
        "SetupRequired: exact603 identity owner/mode/type/length rejected" => {
            "exact603 identity protection differs"
        }
        "SetupRequired: exact603 recovery gauge differs" => "exact603 recovery gauge differs",
        _ => "unrecognized native error (redacted)",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_failures_are_bounded_and_unknown_details_are_redacted() {
        let prefix = "Voboost native operation failed; no completion claimed: ";
        assert_eq!(
            safe_native_failure(
                format!("{prefix}protected parent owner/mode rejected\n").as_bytes()
            ),
            "protected parent owner/mode rejected"
        );
        assert_eq!(
            safe_native_failure(format!("{prefix}secret=never-print-this\n").as_bytes()),
            "unrecognized native error (redacted)"
        );
        assert_eq!(
            safe_native_failure(b"private stdout payload"),
            "no recognized native error"
        );
    }

    #[test]
    fn rejects_foreign_challenge_product_unknown_state_and_fields() {
        let expected = Input {
            schema_version: 1,
            transaction_id: "tx",
            challenge: "challenge",
            pair_id: "pair",
            authority_epoch: "epoch",
            qnx_public_key: "key",
            release_manifest_sha256: "product",
            catalog_sha256: "catalog",
        };
        let native_failure = br#"{"schemaVersion":1,"sequence":1,"timestamp":"2026-11-10T16:10:48.000Z","source":{"kind":"qnx","id":"native:1234"},"level":"error","component":"native-entry","message":"unknown product artifact \"voboost-cluster\"","fields":{}}"#;
        assert_eq!(
            parse(native_failure, &expected).unwrap_err(),
            "QNX recovery observer failed: unsupported installed QNX package layout"
        );
        let mut report = Report {
            schema_version: 1,
            kind: "bootstrap-recovery-observation".into(),
            transaction_id: "tx".into(),
            challenge: "challenge".into(),
            pair_id: "pair".into(),
            authority_epoch: "epoch".into(),
            release_manifest_sha256: "product".into(),
            catalog_sha256: "catalog".into(),
            state: "partial-original".into(),
        };
        let bytes = |r: &Report| {
            let mut v = serde_json::to_vec(r).unwrap();
            v.push(b'\n');
            v
        };
        assert_eq!(
            parse(&bytes(&report), &expected).unwrap(),
            State::PartialOriginal
        );
        report.challenge = "foreign".into();
        assert!(parse(&bytes(&report), &expected).is_err());
        report.challenge = "challenge".into();
        report.release_manifest_sha256 = "foreign".into();
        assert!(parse(&bytes(&report), &expected).is_err());
        report.release_manifest_sha256 = "product".into();
        report.state = "absent".into();
        assert!(parse(&bytes(&report), &expected).is_err());
        report.state = "installed-managed".into();
        assert_eq!(
            parse(&bytes(&report), &expected).unwrap(),
            State::InstalledManaged
        );
        let mut value = serde_json::to_value(&report).unwrap();
        value["extra"] = true.into();
        assert!(parse(&serde_json::to_vec(&value).unwrap(), &expected).is_err());
    }
}
