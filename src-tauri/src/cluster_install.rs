//! Native bootstrap evidence. A signed pending receipt proves installation only;
//! daemon activation must be observed separately after the OEM startup hook runs.
use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const TRANSCRIPT: &[u8] = b"VOBOOST_DOMAIN_OPERATION_V2\0";
const MAX_RECEIPT: usize = 65_536;

pub(crate) struct InstallAuthority<'a> {
    pub(crate) qnx_public_key: &'a [u8; 32],
    pub(crate) pair_id: &'a str,
    pub(crate) authority_epoch: &'a str,
    pub(crate) challenge: &'a str,
    pub(crate) transaction_id: &'a str,
    pub(crate) release_manifest_sha256: &'a str,
    pub(crate) catalog_sha256: &'a str,
}

/// This value deliberately carries no runtime-ready or completed claim.
#[derive(Debug, Eq, PartialEq)]
pub(crate) struct InstalledPendingActivation {
    pub(crate) transaction_id: String,
    pub(crate) release_manifest_sha256: String,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PendingReport {
    schema_version: u32,
    domain: String,
    operation: String,
    phase: String,
    outcome: String,
    transaction_id: String,
    release_manifest_sha256: String,
    catalog_sha256: String,
    generation_id: Option<()>,
    desired_revision: u64,
    desired_sha256: String,
    boot_id: Option<()>,
    daemon_epoch: Option<()>,
    installed_evidence: Option<()>,
}
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PendingReceipt {
    schema_version: u32,
    pair_id: String,
    authority_epoch: String,
    challenge: String,
    report: PendingReport,
}
fn digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Verify the exact envelope emitted by cluster/native/src/install.rs::install.
/// Launch acknowledgement, PID existence, and unsigned JSON are never receipts.
pub(crate) fn verify_pending_install(
    envelope: &[u8],
    expected: &InstallAuthority<'_>,
) -> Result<InstalledPendingActivation, String> {
    let rejected = || "QNX signed pending installation receipt rejected".to_string();
    if envelope.len() < 69 || envelope.len() > MAX_RECEIPT {
        return Err(rejected());
    }
    let size = u32::from_be_bytes(envelope[..4].try_into().map_err(|_| rejected())?) as usize;
    if size.checked_add(68) != Some(envelope.len()) {
        return Err(rejected());
    }
    let bytes = &envelope[4..4 + size];
    let key = VerifyingKey::from_bytes(expected.qnx_public_key).map_err(|_| rejected())?;
    let signature = Signature::from_slice(&envelope[4 + size..]).map_err(|_| rejected())?;
    let mut transcript = TRANSCRIPT.to_vec();
    transcript.extend_from_slice(bytes);
    key.verify_strict(&transcript, &signature)
        .map_err(|_| rejected())?;
    let receipt: PendingReceipt = serde_json::from_slice(bytes).map_err(|_| rejected())?;
    let mut canonical = serde_json::to_vec(&receipt).map_err(|_| rejected())?;
    canonical.push(b'\n');
    let report = &receipt.report;
    if canonical != bytes
        || ![
            expected.pair_id,
            expected.authority_epoch,
            expected.challenge,
            expected.transaction_id,
            expected.release_manifest_sha256,
            expected.catalog_sha256,
        ]
        .iter()
        .all(|s| digest(s))
        || receipt.schema_version != 1
        || receipt.pair_id != expected.pair_id
        || receipt.authority_epoch != expected.authority_epoch
        || receipt.challenge != expected.challenge
        || report.schema_version != 2
        || report.domain != "cluster"
        || report.operation != "install"
        || report.phase != "install"
        || report.outcome != "pending"
        || report.transaction_id != expected.transaction_id
        || report.release_manifest_sha256 != expected.release_manifest_sha256
        || report.catalog_sha256 != expected.catalog_sha256
        || report.desired_revision != 0
        || report.desired_sha256 != hex::encode(Sha256::digest(b"[]\n"))
        || report.generation_id.is_some()
        || report.boot_id.is_some()
        || report.daemon_epoch.is_some()
        || report.installed_evidence.is_some()
    {
        return Err(rejected());
    }
    Ok(InstalledPendingActivation {
        transaction_id: report.transaction_id.clone(),
        release_manifest_sha256: report.release_manifest_sha256.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    fn receipt() -> PendingReceipt {
        PendingReceipt {
            schema_version: 1,
            pair_id: "a".repeat(64),
            authority_epoch: "b".repeat(64),
            challenge: "c".repeat(64),
            report: PendingReport {
                schema_version: 2,
                domain: "cluster".into(),
                operation: "install".into(),
                phase: "install".into(),
                outcome: "pending".into(),
                transaction_id: "d".repeat(64),
                release_manifest_sha256: "e".repeat(64),
                catalog_sha256: "f".repeat(64),
                generation_id: None,
                desired_revision: 0,
                desired_sha256: hex::encode(Sha256::digest(b"[]\n")),
                boot_id: None,
                daemon_epoch: None,
                installed_evidence: None,
            },
        }
    }
    fn sign(bytes: &[u8], signer: &SigningKey) -> Vec<u8> {
        let mut transcript = TRANSCRIPT.to_vec();
        transcript.extend_from_slice(bytes);
        let mut output = (bytes.len() as u32).to_be_bytes().to_vec();
        output.extend_from_slice(bytes);
        output.extend_from_slice(&signer.sign(&transcript).to_bytes());
        output
    }
    fn canonical(value: &PendingReceipt) -> Vec<u8> {
        let mut bytes = serde_json::to_vec(value).unwrap();
        bytes.push(b'\n');
        bytes
    }
    fn verify(envelope: &[u8]) -> Result<InstalledPendingActivation, String> {
        let fixture = receipt();
        verify_pending_install(
            envelope,
            &InstallAuthority {
                qnx_public_key: &SigningKey::from_bytes(&[17; 32]).verifying_key().to_bytes(),
                pair_id: &fixture.pair_id,
                authority_epoch: &fixture.authority_epoch,
                challenge: &fixture.challenge,
                transaction_id: &fixture.report.transaction_id,
                release_manifest_sha256: &fixture.report.release_manifest_sha256,
                catalog_sha256: &fixture.report.catalog_sha256,
            },
        )
    }
    #[test]
    fn accepts_correlated_signed_install_without_claiming_activation() {
        let result = verify(&sign(
            &canonical(&receipt()),
            &SigningKey::from_bytes(&[17; 32]),
        ))
        .unwrap();
        assert_eq!(result.transaction_id, "d".repeat(64));
    }
    #[test]
    fn rejects_wrong_authority_tampering_and_invalid_framing() {
        let signer = SigningKey::from_bytes(&[17; 32]);
        let good = sign(&canonical(&receipt()), &signer);
        assert!(verify(&sign(
            &canonical(&receipt()),
            &SigningKey::from_bytes(&[18; 32])
        ))
        .is_err());
        for index in [0, 8, good.len() - 1] {
            let mut bad = good.clone();
            bad[index] ^= 1;
            assert!(verify(&bad).is_err());
        }
        assert!(verify(&good[..good.len() - 1]).is_err());
        let mut trailing = good;
        trailing.push(0);
        assert!(verify(&trailing).is_err());
    }
    #[test]
    fn rejects_signed_stale_wrong_operation_and_completion_claims() {
        let signer = SigningKey::from_bytes(&[17; 32]);
        for mutate in [
            |v: &mut PendingReceipt| v.challenge = "1".repeat(64),
            |v: &mut PendingReceipt| v.pair_id = "1".repeat(64),
            |v: &mut PendingReceipt| v.authority_epoch = "1".repeat(64),
            |v: &mut PendingReceipt| v.report.transaction_id = "1".repeat(64),
            |v: &mut PendingReceipt| v.report.release_manifest_sha256 = "1".repeat(64),
            |v: &mut PendingReceipt| v.report.catalog_sha256 = "1".repeat(64),
            |v: &mut PendingReceipt| v.report.operation = "restore".into(),
            |v: &mut PendingReceipt| v.report.outcome = "completed".into(),
            |v: &mut PendingReceipt| v.report.desired_revision = 1,
            |v: &mut PendingReceipt| v.report.desired_sha256 = "1".repeat(64),
        ] {
            let mut value = receipt();
            mutate(&mut value);
            assert!(verify(&sign(&canonical(&value), &signer)).is_err());
        }
    }
    #[test]
    fn rejects_signed_noncanonical_missing_or_unknown_fields() {
        let signer = SigningKey::from_bytes(&[17; 32]);
        let good = String::from_utf8(canonical(&receipt())).unwrap();
        for bad in [
            good.trim_end().to_owned(),
            good.replacen('{', "{ ", 1),
            good.replacen('{', "{\"extra\":1,", 1),
            good.replace("\"bootId\":null,", ""),
            good.replace("\"bootId\":null", "\"bootId\":\"boot\""),
        ] {
            assert!(verify(&sign(bad.as_bytes(), &signer)).is_err());
        }
    }
}
