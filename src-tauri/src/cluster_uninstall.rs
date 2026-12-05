//! Host verification of the root-exported authority and native absence receipt.
use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Export {
    pub(crate) schema_version: u32,
    pub(crate) state: String,
    pub(crate) request: Option<Value>,
    pub(crate) qnx_public_key: Option<String>,
    pub(crate) pair_id: Option<String>,
    pub(crate) authority_epoch: Option<String>,
    pub(crate) release_manifest_sha256: Option<String>,
    pub(crate) catalog_sha256: Option<String>,
    /// Public delivery identity authenticated against retained desktop pairing.
    pub(crate) android_public_key: Option<String>,
    /// Original signed request, retained for recovery after Android cleanup.
    pub(crate) signed_request_hex: Option<String>,
}

#[derive(Clone, Eq, PartialEq)]
pub(crate) struct RecoveryCompletion {
    authority: Vec<u8>,
    receipt: Vec<u8>,
    report: Vec<u8>,
    transaction: String,
    boot: String,
    verify_restored_root: bool,
}

impl std::fmt::Debug for RecoveryCompletion {
    fn fmt(&self, output: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        output.write_str("RecoveryCompletion")
    }
}

impl RecoveryCompletion {
    pub(crate) fn authenticate(
        authority: &[u8],
        receipt: &[u8],
        report: &[u8],
        absence: &[u8],
        identity: &crate::cluster_pairing::Identity,
        android_key: &[u8; 32],
    ) -> Result<Self, String> {
        let export = Export::parse_recovery(authority, identity, android_key)?;
        export.verify_pending_absence(receipt)?;
        let operation = crate::operation_lifecycle::operation_report(report)?;
        let verify_restored_root = failed_root_remount_after_cleanup(&operation);
        if operation.operation != "uninstall"
            || operation.phase != "uninstall-absence-verify"
            || (operation.outcome != "reboot-required" && !verify_restored_root)
            || operation.installed_apk.is_some()
        {
            return Err("completed recovery lacks native uninstall boundary".into());
        }
        let boot = crate::device_core::android_cleanup_boot(absence, &operation.boot_id)?;
        Ok(Self {
            authority: authority.into(),
            receipt: receipt.into(),
            report: report.into(),
            transaction: operation.transaction_id,
            boot,
            verify_restored_root,
        })
    }

    pub(crate) fn matches_android_cleanup(&self, transaction: &str, boot: &str) -> bool {
        self.transaction == transaction && self.boot == boot
    }

    pub(crate) fn guard_script(&self) -> String {
        use base64ct::{Base64, Encoding};
        include_str!("commands/cluster-recovery-completion.sh")
            .replace("__AUTHORITY__", &Base64::encode_string(&self.authority))
            .replace("__RECEIPT__", &Base64::encode_string(&self.receipt))
            .replace("__REPORT__", &Base64::encode_string(&self.report))
            .replace("__TRANSACTION__", &self.transaction)
            .replace("__BOOT__", &self.boot)
            .replace(
                "__VERIFY_RESTORED_ROOT__",
                if self.verify_restored_root {
                    "recovery_root_read_only /proc/self/mountinfo"
                } else {
                    ":"
                },
            )
    }
}

// This legacy report was written after successful mutation but before the
// new boot could prove the root mount state. The error identifies the recovery
// path; only fresh absence evidence and the live device guard authorize cleanup.
const ROOT_REMOUNT_BUSY: &str = concat!(
    "uninstall.phase: protected mutation succeeded; RO restore failed: ",
    "remount fixed boundary /: Device or resource busy (os error 16); ",
    "pending RO recovery failed: remount fixed boundary /: Device or resource busy (os error 16)"
);

fn failed_root_remount_after_cleanup(report: &crate::operation_lifecycle::OperationReport) -> bool {
    report.outcome == "failed"
        && report.reboot_count > 0
        && report.error.as_ref().is_some_and(|error| {
            error.code == "uninstall-failed" && error.message == ROOT_REMOUNT_BUSY
        })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NotRequested {
    schema_version: u32,
    state: String,
    qnx_public_key: String,
    pair_id: String,
    authority_epoch: String,
}

#[cfg(test)]
pub(crate) fn recovery_completion_fixture(
) -> (RecoveryCompletion, Vec<u8>, Vec<u8>, Vec<u8>, String) {
    tests::completion_fixture()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};
    use serde_json::json;

    pub(super) fn completion_fixture() -> (RecoveryCompletion, Vec<u8>, Vec<u8>, Vec<u8>, String) {
        let (mut authority, receipt) = fixture();
        let request = typed_request(&authority);
        let key = SigningKey::from_bytes(&[8; 32]);
        authority.request = Some(serde_json::to_value(&request).unwrap());
        authority.android_public_key = Some(hex::encode(key.verifying_key().to_bytes()));
        authority.signed_request_hex = Some(hex::encode(request.sign(&key).unwrap()));
        authority.state = "pending".into();
        let identity = crate::cluster_pairing::Identity {
            qnx_public_key: authority.qnx_public_key.clone().unwrap(),
            pair_id: authority.pair_id.clone().unwrap(),
            authority_epoch: authority.authority_epoch.clone().unwrap(),
        };
        let report = crate::operation_lifecycle::OperationReport {
            schema_version: 1,
            operation: "uninstall".into(),
            transaction_id: "ab".repeat(32),
            journal: format!("recovery/{}/uninstall-journal.json", "ab".repeat(32)),
            phase: "uninstall-absence-verify".into(),
            outcome: "reboot-required".into(),
            reboot_count: 1,
            boot_id: "00000000-0000-0000-0000-000000000099".into(),
            status_sequence: crate::operation_lifecycle::status_sequence(
                "uninstall",
                "uninstall-absence-verify",
                "reboot-required",
            )
            .unwrap(),
            journal_sha256: "cd".repeat(32),
            error: None,
            installed_apk: None,
        };
        let mut report_bytes = serde_json::to_vec(&report).unwrap();
        report_bytes.push(b'\n');
        let absence = std::str::from_utf8(include_bytes!(
            "../tests/fixtures/wire/uninstall-absence.json"
        ))
        .unwrap()
        .replacen(
            "\"name\":\"root\",\"absent\":true",
            "\"name\":\"root\",\"absent\":false",
            1,
        )
        .into_bytes();
        let authority_bytes = serde_json::to_vec(&authority).unwrap();
        let proof = RecoveryCompletion::authenticate(
            &authority_bytes,
            &receipt,
            &report_bytes,
            &absence,
            &identity,
            &key.verifying_key().to_bytes(),
        )
        .unwrap();
        let current_boot = proof.boot.clone();
        assert!(proof.matches_android_cleanup(&report.transaction_id, &current_boot));
        assert!(!proof.matches_android_cleanup(&report.transaction_id, &report.boot_id));
        assert!(!proof.matches_android_cleanup(&"cc".repeat(32), &current_boot));

        let mut interrupted = report.clone();
        interrupted.outcome = "failed".into();
        interrupted.status_sequence = crate::operation_lifecycle::status_sequence(
            &interrupted.operation,
            &interrupted.phase,
            &interrupted.outcome,
        )
        .unwrap();
        interrupted.error = Some(crate::operation_lifecycle::DeviceError {
            code: "uninstall-failed".into(),
            message: ROOT_REMOUNT_BUSY.into(),
        });
        let authenticate_interrupted = |report: &crate::operation_lifecycle::OperationReport| {
            let mut bytes = serde_json::to_vec(report).unwrap();
            bytes.push(b'\n');
            RecoveryCompletion::authenticate(
                &authority_bytes,
                &receipt,
                &bytes,
                &absence,
                &identity,
                &key.verifying_key().to_bytes(),
            )
        };
        let resumed = authenticate_interrupted(&interrupted).unwrap();
        assert!(resumed.verify_restored_root);
        assert!(resumed
            .guard_script()
            .contains("recovery_root_read_only /proc/self/mountinfo || return 1"));
        interrupted.error.as_mut().unwrap().message = "protected mutation failed".into();
        assert!(authenticate_interrupted(&interrupted).is_err());
        for field in ["receipt", "authority", "boot", "report", "checks"] {
            let mut changed_authority = authority_bytes.clone();
            let mut changed_receipt = receipt.clone();
            let mut changed_report = report_bytes.clone();
            let mut changed_absence = absence.clone();
            match field {
                "receipt" => *changed_receipt.last_mut().unwrap() ^= 1,
                "authority" => {
                    let mut value = serde_json::to_value(&authority).unwrap();
                    value["request"]["challenge"] = json!("00".repeat(32));
                    changed_authority = serde_json::to_vec(&value).unwrap();
                }
                "boot" => {
                    changed_absence = String::from_utf8(changed_absence)
                        .unwrap()
                        .replace(&current_boot, &report.boot_id)
                        .into_bytes()
                }
                "report" => {
                    let mut value = report.clone();
                    value.phase = "uninstall-prepare".into();
                    changed_report = serde_json::to_vec(&value).unwrap();
                    changed_report.push(b'\n');
                }
                "checks" => {
                    changed_absence = String::from_utf8(changed_absence)
                        .unwrap()
                        .replace(
                            "\"name\":\"package\",\"absent\":true",
                            "\"name\":\"package\",\"absent\":false",
                        )
                        .into_bytes()
                }
                _ => unreachable!(),
            }
            assert!(
                RecoveryCompletion::authenticate(
                    &changed_authority,
                    &changed_receipt,
                    &changed_report,
                    &changed_absence,
                    &identity,
                    &key.verifying_key().to_bytes()
                )
                .is_err(),
                "{field}"
            );
        }
        (proof, authority_bytes, receipt, report_bytes, current_boot)
    }

    #[test]
    fn completed_recovery_requires_signed_qnx_and_new_clean_android_boot() {
        let _ = completion_fixture();
    }

    #[cfg(unix)]
    #[test]
    fn legacy_recovery_only_accepts_an_unambiguous_read_only_root() {
        use std::io::Write;
        use std::process::{Command, Stdio};

        let functions = include_str!("commands/cluster-recovery-completion.sh")
            .split_once("cache_reboot_proved() {")
            .unwrap()
            .0;
        let command = format!("{functions}\nrecovery_root_read_only /dev/stdin");
        let stock = "17 0 254:0 / / ro,relatime - ext4 /dev/root ro";
        for (mountinfo, accepted) in [
            (format!("{stock}\n"), true),
            (stock.replace("ro,relatime", "rw,relatime"), false),
            (stock.replace("/dev/root ro", "/dev/root rw"), false),
            (stock.replace("ext4 /dev/root", "overlay overlay"), false),
            (
                format!("{stock}\n18 17 0:1 / / rw - overlay overlay rw\n"),
                false,
            ),
            (String::new(), false),
        ] {
            let mut child = Command::new("sh")
                .args(["-c", &command])
                .stdin(Stdio::piped())
                .spawn()
                .unwrap();
            child
                .stdin
                .take()
                .unwrap()
                .write_all(mountinfo.as_bytes())
                .unwrap();
            assert_eq!(child.wait().unwrap().success(), accepted, "{mountinfo}");
        }
    }

    fn fixture() -> (Export, Vec<u8>) {
        let key = SigningKey::from_bytes(&[7; 32]);
        let digest = "01".repeat(32);
        let authority = Export::parse(&serde_json::to_vec(&json!({
            "schemaVersion":1,"state":"restored","request":{"transactionId":digest,"challenge":digest},
            "qnxPublicKey":hex::encode(key.verifying_key().as_bytes()),"pairId":digest,
            "authorityEpoch":digest,"releaseManifestSha256":digest,"catalogSha256":digest
        })).unwrap()).unwrap();
        let mut json = serde_json::to_vec(&json!({
            "schemaVersion":1,"pairId":digest,"authorityEpoch":digest,"challenge":digest,
            "report":{"schemaVersion":2,"domain":"cluster","operation":"uninstall","phase":"complete",
                "outcome":"completed","bootId":null,"daemonEpoch":null,"transactionId":digest,"releaseManifestSha256":digest,"catalogSha256":digest,
                "installedEvidence":{"kind":"qnx-absence","startup":{"path":"/scripts/startup_cluster.sh",
                    "originalSha256":digest,"restoredSha256":digest},"proofSha256":digest,
                    "checks":{"daemonProcessAbsent":true,"autostartRemoved":true,"nativePayloadAbsent":true,"persistentStateAbsent":true}}}
        })).unwrap();
        json.push(b'\n');
        let mut transcript = b"VOBOOST_DOMAIN_OPERATION_V2\0".to_vec();
        transcript.extend_from_slice(&json);
        let mut envelope = (json.len() as u32).to_be_bytes().to_vec();
        envelope.extend_from_slice(&json);
        envelope.extend_from_slice(&key.sign(&transcript).to_bytes());
        (authority, envelope)
    }

    #[test]
    fn only_absence_is_admitted_without_desktop_pairing() {
        let (present, _) = fixture();
        let provision = json!({
            "schemaVersion": 1, "state": "not-requested", "qnxPublicKey": "01".repeat(32),
            "pairId": "02".repeat(32), "authorityEpoch": "03".repeat(32),
        });
        let pending = json!({
            "schemaVersion": 1, "state": "pending", "qnxPublicKey": present.qnx_public_key,
            "pairId": present.pair_id, "authorityEpoch": present.authority_epoch,
            "releaseManifestSha256": present.release_manifest_sha256, "catalogSha256": present.catalog_sha256,
        });
        for value in [provision, pending] {
            assert_eq!(
                Export::parse_without_pairing(&serde_json::to_vec(&value).unwrap())
                    .err()
                    .as_deref(),
                Some("Cluster is installed but pairing for the selected device is unavailable")
            );
        }
        assert!(Export::parse_without_pairing(br#"{"schemaVersion":1,"state":"absent"}"#).is_ok());
        assert!(
            Export::parse_without_pairing(br#"{"schemaVersion":1,"state":"unknown"}"#).is_err()
        );
    }

    #[test]
    fn signed_absence_is_verified_without_destroying_authority() {
        let (authority, receipt) = fixture();
        authority.verify_receipt(&receipt).unwrap();
        assert_eq!(authority.state, "restored");
    }

    #[test]
    fn altered_signature_unrelated_challenge_and_pending_state_are_rejected() {
        let (mut authority, mut receipt) = fixture();
        authority.request.as_mut().unwrap()["challenge"] = Value::String("02".repeat(32));
        assert!(authority.verify_receipt(&receipt).is_err());
        let (mut authority, _) = fixture();
        authority.state = "pending".into();
        assert!(authority.verify_receipt(&receipt).is_err());
        let (authority, _) = fixture();
        *receipt.last_mut().unwrap() ^= 1;
        assert!(authority.verify_receipt(&receipt).is_err());
    }

    #[test]
    fn desktop_delivery_fields_decode_without_authorizing_removal() {
        let digest = "01".repeat(32);
        let mut value = json!({
            "schemaVersion":1,"state":"restored","request":{"transactionId":digest,"challenge":digest},
            "qnxPublicKey":digest,"pairId":digest,"authorityEpoch":digest,
            "releaseManifestSha256":digest,"catalogSha256":digest
        });
        // The settings actor omits both delivery fields, the desktop actor emits
        // them; one decoder has to accept either retained shape.
        assert!(Export::parse(&serde_json::to_vec(&value).unwrap()).is_ok());
        value["androidPublicKey"] = json!(digest);
        value["signedRequestHex"] = json!("0000");
        let desktop = Export::parse(&serde_json::to_vec(&value).unwrap()).unwrap();
        assert_eq!(desktop.android_public_key.as_deref(), Some(digest.as_str()));
        // Removal authority is the retained request, never these bytes.
        assert!(desktop.verify_receipt(b"not a receipt").is_err());
        value["androidPublicKey"] = json!("unsafe");
        value["signedRequestHex"] = Value::Null;
        assert!(Export::parse(&serde_json::to_vec(&value).unwrap()).is_ok());
    }

    #[test]
    fn absent_has_no_authority_and_invalid_state_fails_closed() {
        assert!(Export::parse(br#"{"schemaVersion":1,"state":"absent"}"#).is_ok());
        assert!(Export::parse(br#"{"schemaVersion":1,"state":"done"}"#).is_err());
        assert!(Export::parse(br#"{"schemaVersion":1,"state":"restored"}"#).is_err());
    }

    fn provision_identity() -> crate::cluster_pairing::Identity {
        crate::cluster_pairing::Identity {
            qnx_public_key: hex::encode(
                SigningKey::from_bytes(&[7; 32]).verifying_key().to_bytes(),
            ),
            pair_id: "01".repeat(32),
            authority_epoch: "02".repeat(32),
        }
    }

    fn not_requested() -> Value {
        let identity = provision_identity();
        json!({"schemaVersion":1,"state":"not-requested","qnxPublicKey":identity.qnx_public_key,
            "pairId":identity.pair_id,"authorityEpoch":identity.authority_epoch})
    }

    #[test]
    fn provision_observation_is_only_accepted_before_admission() {
        let bytes = serde_json::to_vec(&not_requested()).unwrap();
        let observation = Export::parse_before_admission(&bytes, &provision_identity()).unwrap();
        assert_eq!(observation.state, "not-requested");
        assert!(observation.request.is_none());
        assert!(observation.release_manifest_sha256.is_none());
        assert!(observation.catalog_sha256.is_none());
        assert!(Export::parse(&bytes).is_err());
        assert!(observation.uninstall_request().is_err());
        let (_, receipt) = fixture();
        assert!(observation.verify_receipt(&receipt).is_err());
        assert!(observation.verify_pending_absence(&receipt).is_err());
    }

    #[test]
    fn provision_observation_requires_exact_non_null_shape_and_retained_identity() {
        let identity = provision_identity();
        for field in ["qnxPublicKey", "pairId", "authorityEpoch"] {
            for replacement in [
                Value::Null,
                json!("03".repeat(32)),
                json!("unsafe"),
                json!(7),
            ] {
                let mut value = not_requested();
                value[field] = replacement;
                assert!(
                    Export::parse_before_admission(&serde_json::to_vec(&value).unwrap(), &identity)
                        .is_err(),
                    "{field}"
                );
            }
            let mut value = not_requested();
            value.as_object_mut().unwrap().remove(field);
            assert!(
                Export::parse_before_admission(&serde_json::to_vec(&value).unwrap(), &identity)
                    .is_err(),
                "missing {field}"
            );
        }
        for field in ["request", "releaseManifestSha256", "catalogSha256", "extra"] {
            let mut value = not_requested();
            value[field] = Value::Null;
            assert!(
                Export::parse_before_admission(&serde_json::to_vec(&value).unwrap(), &identity)
                    .is_err(),
                "extra {field}"
            );
        }
        for (field, replacement) in [("schemaVersion", json!(2)), ("state", json!("unknown"))] {
            let mut value = not_requested();
            value[field] = replacement;
            assert!(
                Export::parse_before_admission(&serde_json::to_vec(&value).unwrap(), &identity)
                    .is_err(),
                "{field}"
            );
        }
        for field in ["qnxPublicKey", "pairId", "authorityEpoch"] {
            let mut malformed_expected = identity.clone();
            match field {
                "qnxPublicKey" => malformed_expected.qnx_public_key = "unsafe".into(),
                "pairId" => malformed_expected.pair_id = "unsafe".into(),
                "authorityEpoch" => malformed_expected.authority_epoch = "unsafe".into(),
                _ => unreachable!(),
            }
            let mut value = not_requested();
            value[field] = json!("unsafe");
            assert!(Export::parse_before_admission(
                &serde_json::to_vec(&value).unwrap(),
                &malformed_expected
            )
            .is_err());
        }
        assert!(Export::parse_before_admission(b"not JSON", &provision_identity()).is_err());
    }

    #[test]
    fn removal_exports_require_the_original_retained_pairing() {
        let (authority, _) = fixture();
        let expected = crate::cluster_pairing::Identity {
            qnx_public_key: authority.qnx_public_key.clone().unwrap(),
            pair_id: authority.pair_id.clone().unwrap(),
            authority_epoch: authority.authority_epoch.clone().unwrap(),
        };
        for state in ["pending", "restored", "completed"] {
            let bytes = serde_json::to_vec(&json!({
                "schemaVersion":1,"state":state,"request":authority.request,
                "qnxPublicKey":authority.qnx_public_key,"pairId":authority.pair_id,
                "authorityEpoch":authority.authority_epoch,"releaseManifestSha256":authority.release_manifest_sha256,
                "catalogSha256":authority.catalog_sha256
            })).unwrap();
            assert_eq!(Export::parse(&bytes).unwrap().state, state);
            assert_eq!(
                Export::parse_before_admission(&bytes, &expected)
                    .unwrap()
                    .state,
                state
            );
            for field in ["qnxPublicKey", "pairId", "authorityEpoch"] {
                let mut foreign: Value = serde_json::from_slice(&bytes).unwrap();
                foreign[field] = json!("ab".repeat(32));
                assert!(
                    Export::parse_before_admission(
                        &serde_json::to_vec(&foreign).unwrap(),
                        &expected,
                    )
                    .is_err(),
                    "{state} {field}"
                );
            }
        }
        assert!(Export::parse_without_pairing(
            br#"{"schemaVersion":1,"state":"absent","pairId":"unexpected"}"#,
        )
        .is_err());
    }

    #[test]
    fn authentic_incomplete_or_unrelated_absence_is_not_admitted() {
        for (pointer, replacement) in [
            (
                "/report/releaseManifestSha256",
                Value::String("02".repeat(32)),
            ),
            (
                "/report/installedEvidence/checks/nativePayloadAbsent",
                Value::Bool(false),
            ),
            (
                "/report/installedEvidence/startup/restoredSha256",
                Value::String("02".repeat(32)),
            ),
        ] {
            let (authority, receipt) = fixture();
            let length = u32::from_be_bytes(receipt[..4].try_into().unwrap()) as usize;
            let mut json: Value = serde_json::from_slice(&receipt[4..4 + length]).unwrap();
            *json.pointer_mut(pointer).unwrap() = replacement;
            let mut bytes = serde_json::to_vec(&json).unwrap();
            bytes.push(b'\n');
            let mut transcript = b"VOBOOST_DOMAIN_OPERATION_V2\0".to_vec();
            transcript.extend_from_slice(&bytes);
            let mut envelope = (bytes.len() as u32).to_be_bytes().to_vec();
            envelope.extend_from_slice(&bytes);
            envelope.extend_from_slice(
                &SigningKey::from_bytes(&[7; 32])
                    .sign(&transcript)
                    .to_bytes(),
            );
            assert!(authority.verify_receipt(&envelope).is_err(), "{pointer}");
        }
    }
    fn typed_request(authority: &Export) -> voboost_contract_core::cluster::Request {
        voboost_contract_core::cluster::Request {
            global_locale: None,
            schema_version: 1,
            kind: voboost_contract_core::cluster::RequestKind::Uninstall,
            domain: voboost_contract_core::catalog::Domain::Cluster,
            pair_id: authority.pair_id.clone().unwrap(),
            authority_epoch: authority.authority_epoch.clone().unwrap(),
            transaction_id: authority.request_field("transactionId").unwrap().into(),
            challenge: authority.request_field("challenge").unwrap().into(),
            catalog_sha256: authority.catalog_sha256.clone().unwrap(),
            closure_sha256: "0".repeat(64),
            release_manifest_sha256: authority.release_manifest_sha256.clone(),
            files: None,
            desired_revision: Some(0),
            desired_sha256: Some(voboost_contract_core::cluster::desired_digest(&[]).unwrap()),
            agents: None,
        }
    }
    #[test]
    fn recovery_export_requires_signed_request_and_never_claims_completion() {
        let (mut authority, _) = fixture();
        let request = typed_request(&authority);
        let key = SigningKey::from_bytes(&[8; 32]);
        authority.request = Some(serde_json::to_value(&request).unwrap());
        authority.android_public_key = Some(hex::encode(key.verifying_key().as_bytes()));
        authority.signed_request_hex = Some(hex::encode(request.sign(&key).unwrap()));
        let identity = crate::cluster_pairing::Identity {
            qnx_public_key: authority.qnx_public_key.clone().unwrap(),
            pair_id: authority.pair_id.clone().unwrap(),
            authority_epoch: authority.authority_epoch.clone().unwrap(),
        };
        for state in ["pending", "restored", "completed"] {
            authority.state = state.into();
            let bytes = serde_json::to_vec(&authority).unwrap();
            let recovered =
                Export::parse_recovery(&bytes, &identity, &key.verifying_key().to_bytes()).unwrap();
            assert_eq!(recovered.state, "pending");
            assert_eq!(recovered.request, authority.request);
        }
        let bytes = serde_json::to_vec(&authority).unwrap();
        let mut foreign = identity.clone();
        foreign.pair_id = "ab".repeat(32);
        assert!(Export::parse_recovery(&bytes, &foreign, &key.verifying_key().to_bytes()).is_err());
        for (field, value) in [
            ("signedRequestHex", json!("00")),
            ("signedRequestHex", Value::Null),
            ("androidPublicKey", json!("00")),
            ("androidPublicKey", Value::Null),
        ] {
            let mut changed = serde_json::to_value(&authority).unwrap();
            changed[field] = value;
            assert!(
                Export::parse_recovery(
                    &serde_json::to_vec(&changed).unwrap(),
                    &identity,
                    &key.verifying_key().to_bytes()
                )
                .is_err(),
                "{field}"
            );
        }
        let mut changed = serde_json::to_value(&authority).unwrap();
        changed["request"]["challenge"] = json!("ab".repeat(32));
        assert!(Export::parse_recovery(
            &serde_json::to_vec(&changed).unwrap(),
            &identity,
            &key.verifying_key().to_bytes()
        )
        .is_err());
        assert!(Export::parse_recovery(
            &bytes,
            &identity,
            &SigningKey::from_bytes(&[9; 32]).verifying_key().to_bytes()
        )
        .is_err());
        let mut signed = request.sign(&key).unwrap();
        *signed.last_mut().unwrap() ^= 1;
        authority.signed_request_hex = Some(hex::encode(signed));
        assert!(Export::parse_recovery(
            &serde_json::to_vec(&authority).unwrap(),
            &identity,
            &key.verifying_key().to_bytes()
        )
        .is_err());
    }

    #[test]
    fn recovery_rejects_changed_request_even_when_transaction_and_challenge_match() {
        let (mut expected, _) = fixture();
        expected.request = Some(serde_json::to_value(typed_request(&expected)).unwrap());
        let mut changed = expected.clone();
        changed.request.as_mut().unwrap()["desiredRevision"] = json!(1);
        assert!(crate::cluster_bootstrap::same_recovery_authority(&expected, &expected).is_ok());
        assert!(crate::cluster_bootstrap::same_recovery_authority(&changed, &expected).is_err());
    }

    #[test]
    fn offline_pending_absence_requires_actual_original_signature_and_retained_request() {
        let (mut authority, bytes) = fixture();
        authority.request = Some(serde_json::to_value(typed_request(&authority)).unwrap());
        authority.state = "pending".into();
        assert!(authority.verify_receipt(&bytes).is_err());
        authority.verify_pending_absence(&bytes).unwrap();
        let mut forged = bytes.clone();
        *forged.last_mut().unwrap() ^= 1;
        assert!(authority.verify_pending_absence(&forged).is_err());
        authority.request.as_mut().unwrap()["challenge"] = Value::String("02".repeat(32));
        assert!(authority.verify_pending_absence(&bytes).is_err());
        assert_eq!(authority.state, "pending");
    }
    #[test]
    fn offline_preparation_uses_shared_signature_contract_and_never_unsigned_observation() {
        use voboost_contract_core::{catalog::Domain, domain_operation::*};
        let (mut authority, _) = fixture();
        let request = typed_request(&authority);
        authority.request = Some(serde_json::to_value(&request).unwrap());
        authority.state = "pending".into();
        let report = AuthenticatedReport {
            schema_version: 1,
            pair_id: request.pair_id.clone(),
            authority_epoch: request.authority_epoch.clone(),
            challenge: request.challenge.clone(),
            report: DomainOperationReport {
                schema_version: 2,
                domain: Domain::Cluster,
                operation: Operation::Uninstall,
                phase: Phase::Uninstall,
                outcome: Outcome::ReloadRequired,
                transaction_id: request.transaction_id.clone(),
                release_manifest_sha256: request.release_manifest_sha256.clone().unwrap(),
                catalog_sha256: request.catalog_sha256.clone(),
                generation_id: None,
                desired_revision: 0,
                desired_sha256: voboost_contract_core::cluster::desired_digest(&[]).unwrap(),
                boot_id: Some("original-boot".into()),
                daemon_epoch: Some("03".repeat(32)),
                installed_evidence: Some(InstalledEvidence::QnxRestored {
                    startup: AbsenceStartup {
                        path: "/scripts/startup_cluster.sh".into(),
                        original_sha256:
                            "c26b4913707a1e96933f48a07d6957857cc52853a7e405eb29b2adab9b84f47a"
                                .into(),
                        restored_sha256:
                            "c26b4913707a1e96933f48a07d6957857cc52853a7e405eb29b2adab9b84f47a"
                                .into(),
                    },
                    restore_fence_sha256: voboost_contract_core::hash(
                        &voboost_contract_core::ascii_json(&request.transaction_id).unwrap(),
                    ),
                    resident_restore: ResidentRestore::ReloadRequired,
                    reason: "reboot required".into(),
                }),
            },
        };
        let signed = report.sign(&SigningKey::from_bytes(&[7; 32])).unwrap();
        assert_eq!(
            authority.restored_from_preparation(&signed).unwrap().state,
            "restored"
        );
        assert_eq!(authority.state, "pending");
        let bad = report.sign(&SigningKey::from_bytes(&[8; 32])).unwrap();
        assert!(authority.restored_from_preparation(&bad).is_err());
        assert!(authority
            .restored_from_preparation(br#"{"state":"restored-managed"}"#)
            .is_err());
        for field in [
            "pairId",
            "authorityEpoch",
            "catalogSha256",
            "transactionId",
            "challenge",
        ] {
            let mut foreign = authority.clone();
            foreign.request.as_mut().unwrap()[field] = Value::String("05".repeat(32));
            assert!(
                foreign.restored_from_preparation(&signed).is_err(),
                "{field}"
            );
        }
    }
}

fn digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl Export {
    /// A retained file provides delivery inputs, never proof of QNX absence.
    pub(crate) fn parse_recovery(
        bytes: &[u8],
        expected: &crate::cluster_pairing::Identity,
        expected_android_key: &[u8; 32],
    ) -> Result<Self, String> {
        let mut export = Self::parse_before_admission(bytes, expected)?;
        if !matches!(export.state.as_str(), "pending" | "restored" | "completed") {
            return Err("retained recovery has no uninstall request".into());
        }
        let request = export.uninstall_request()?;
        let public_key: [u8; 32] = hex::decode(
            export
                .android_public_key
                .as_deref()
                .ok_or("retained Android public key absent")?,
        )
        .map_err(|_| "retained Android public key invalid")?
        .try_into()
        .map_err(|_| "retained Android public key length")?;
        if &public_key != expected_android_key {
            return Err("retained Android key differs from desktop pairing".into());
        }
        let public_key = VerifyingKey::from_bytes(&public_key)
            .map_err(|_| "retained Android public key invalid")?;
        let signed = hex::decode(
            export
                .signed_request_hex
                .as_deref()
                .ok_or("retained signed request absent")?,
        )
        .map_err(|_| "retained signed request invalid")?;
        let verified = voboost_contract_core::cluster::Request::verify(&signed, &public_key)?;
        if serde_json::to_value(&verified).map_err(|error| error.to_string())?
            != serde_json::to_value(&request).map_err(|error| error.to_string())?
        {
            return Err("retained signed request differs from recovery authority".into());
        }
        export.state = "pending".into();
        Ok(export)
    }

    /// This provision observation permits only a new Android admission. It is
    /// never an uninstall transaction, absence proof, or pairing retirement.
    pub(crate) fn parse_before_admission(
        bytes: &[u8],
        expected: &crate::cluster_pairing::Identity,
    ) -> Result<Self, String> {
        if bytes.len() > 65536 {
            return Err("Cluster uninstall export exceeds bound".into());
        }
        if let Ok(value) = serde_json::from_slice::<NotRequested>(bytes) {
            if value.schema_version != 1
                || value.state != "not-requested"
                || ![
                    value.qnx_public_key.as_str(),
                    value.pair_id.as_str(),
                    value.authority_epoch.as_str(),
                ]
                .into_iter()
                .all(digest)
                || value.qnx_public_key != expected.qnx_public_key
                || value.pair_id != expected.pair_id
                || value.authority_epoch != expected.authority_epoch
            {
                return Err("Cluster provision identity differs from retained pairing".into());
            }
            return Ok(Self {
                schema_version: value.schema_version,
                state: value.state,
                request: None,
                qnx_public_key: Some(value.qnx_public_key),
                pair_id: Some(value.pair_id),
                authority_epoch: Some(value.authority_epoch),
                release_manifest_sha256: None,
                catalog_sha256: None,
                android_public_key: None,
                signed_request_hex: None,
            });
        }
        let export = Self::parse(bytes)?;
        if export.state != "absent"
            && (export.qnx_public_key.as_deref() != Some(expected.qnx_public_key.as_str())
                || export.pair_id.as_deref() != Some(expected.pair_id.as_str())
                || export.authority_epoch.as_deref() != Some(expected.authority_epoch.as_str()))
        {
            return Err("Cluster removal identity differs from retained pairing".into());
        }
        Ok(export)
    }

    pub(crate) fn parse_without_pairing(bytes: &[u8]) -> Result<Self, String> {
        const MISSING: &str =
            "Cluster is installed but pairing for the selected device is unavailable";
        if bytes.len() <= 65536
            && serde_json::from_slice::<NotRequested>(bytes)
                .is_ok_and(|value| value.schema_version == 1 && value.state == "not-requested")
        {
            return Err(MISSING.into());
        }
        let export = Self::parse(bytes)?;
        if export.state != "absent" {
            return Err(MISSING.into());
        }
        Ok(export)
    }

    pub(crate) fn parse(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > 65536 {
            return Err("Cluster uninstall export exceeds bound".into());
        }
        let value: Self =
            serde_json::from_slice(bytes).map_err(|_| "Cluster uninstall export is invalid")?;
        if value.schema_version != 1
            || !matches!(
                value.state.as_str(),
                "absent" | "pending" | "restored" | "completed"
            )
        {
            return Err("Cluster uninstall export state is invalid".into());
        }
        if value.state == "absent" {
            if value.request.is_some()
                || value.qnx_public_key.is_some()
                || value.pair_id.is_some()
                || value.authority_epoch.is_some()
                || value.release_manifest_sha256.is_some()
                || value.catalog_sha256.is_some()
                || value.android_public_key.is_some()
                || value.signed_request_hex.is_some()
            {
                return Err("Cluster absence export contains retained authority".into());
            }
        } else {
            for field in [
                &value.qnx_public_key,
                &value.pair_id,
                &value.authority_epoch,
                &value.release_manifest_sha256,
                &value.catalog_sha256,
            ] {
                if !field.as_deref().is_some_and(digest) {
                    return Err("Cluster uninstall authority is incomplete".into());
                }
            }
        }
        Ok(value)
    }

    pub(crate) fn request_field(&self, field: &str) -> Result<&str, String> {
        self.request
            .as_ref()
            .and_then(|v| v.get(field))
            .and_then(Value::as_str)
            .filter(|v| digest(v))
            .ok_or_else(|| "Cluster uninstall request is incomplete".into())
    }

    pub(crate) fn uninstall_request(
        &self,
    ) -> Result<voboost_contract_core::cluster::Request, String> {
        let request: voboost_contract_core::cluster::Request = serde_json::from_value(
            self.request
                .clone()
                .ok_or("retained uninstall request absent")?,
        )
        .map_err(|_| "retained uninstall request invalid")?;
        request.validate()?;
        if request.kind != voboost_contract_core::cluster::RequestKind::Uninstall
            || Some(request.pair_id.as_str()) != self.pair_id.as_deref()
            || Some(request.authority_epoch.as_str()) != self.authority_epoch.as_deref()
            || request.release_manifest_sha256 != self.release_manifest_sha256
            || Some(request.catalog_sha256.as_str()) != self.catalog_sha256.as_deref()
        {
            return Err("retained uninstall request authority differs".into());
        }
        Ok(request)
    }
    pub(crate) fn restored_from_preparation(&self, bytes: &[u8]) -> Result<Self, String> {
        let request = self.uninstall_request()?;
        let key: [u8; 32] = hex::decode(self.qnx_public_key.as_deref().ok_or("native key absent")?)
            .map_err(|_| "native key invalid")?
            .try_into()
            .map_err(|_| "native key length")?;
        let key = VerifyingKey::from_bytes(&key).map_err(|_| "native key invalid")?;
        voboost_contract_core::domain_operation::verify_qnx_restoration(bytes, &key, &request)?;
        let mut restored = self.clone();
        restored.state = "restored".into();
        Ok(restored)
    }
    pub(crate) fn verify_pending_absence(&self, bytes: &[u8]) -> Result<(), String> {
        if self.state != "pending" {
            return Err("offline finalization lacks pending authority".into());
        }
        self.uninstall_request()?;
        let mut check = self.clone();
        check.state = "restored".into();
        check.verify_receipt(bytes)
    }

    pub(crate) fn verify_receipt(&self, bytes: &[u8]) -> Result<(), String> {
        let rejected = || "Cluster uninstall absence receipt rejected".to_string();
        if self.state != "restored" || bytes.len() < 69 || bytes.len() > 65536 {
            return Err(rejected());
        }
        let length = u32::from_be_bytes(bytes[..4].try_into().map_err(|_| rejected())?) as usize;
        if length.checked_add(68) != Some(bytes.len()) {
            return Err(rejected());
        }
        let key: [u8; 32] = hex::decode(self.qnx_public_key.as_deref().ok_or_else(rejected)?)
            .map_err(|_| rejected())?
            .try_into()
            .map_err(|_| rejected())?;
        let signature = Signature::from_slice(&bytes[4 + length..]).map_err(|_| rejected())?;
        let json = &bytes[4..4 + length];
        let mut transcript = b"VOBOOST_DOMAIN_OPERATION_V2\0".to_vec();
        transcript.extend_from_slice(json);
        VerifyingKey::from_bytes(&key)
            .map_err(|_| rejected())?
            .verify_strict(&transcript, &signature)
            .map_err(|_| rejected())?;
        let receipt: Value = serde_json::from_slice(json).map_err(|_| rejected())?;
        let report = &receipt["report"];
        let evidence = &report["installedEvidence"];
        if receipt["schemaVersion"] != 1
            || receipt["pairId"].as_str() != self.pair_id.as_deref()
            || receipt["authorityEpoch"].as_str() != self.authority_epoch.as_deref()
            || receipt["challenge"].as_str() != Some(self.request_field("challenge")?)
            || report["schemaVersion"] != 2
            || report["domain"] != "cluster"
            || report["operation"] != "uninstall"
            || report["phase"] != "complete"
            || report["outcome"] != "completed"
            || report["transactionId"].as_str() != Some(self.request_field("transactionId")?)
            || report["releaseManifestSha256"].as_str() != self.release_manifest_sha256.as_deref()
            || report["catalogSha256"].as_str() != self.catalog_sha256.as_deref()
            || evidence["kind"] != "qnx-absence"
            || evidence["startup"]["path"] != "/scripts/startup_cluster.sh"
            || evidence["startup"]["originalSha256"] != evidence["startup"]["restoredSha256"]
            || !evidence["startup"]["originalSha256"]
                .as_str()
                .is_some_and(digest)
            || !evidence["proofSha256"].as_str().is_some_and(digest)
            || [
                "daemonProcessAbsent",
                "autostartRemoved",
                "nativePayloadAbsent",
                "persistentStateAbsent",
            ]
            .iter()
            .any(|key| evidence["checks"][key] != true)
        {
            return Err(rejected());
        }
        // Root repeats canonical parsing and retained-request verification before
        // committing this receipt. Host verification never removes authority.
        Ok(())
    }
}
