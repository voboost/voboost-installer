//! Protected stock observation and offline Cluster recovery.
use crate::cluster_pairing::{self, PairingProfile, PreparedPairing};
use crate::product_core::{ArtifactRole, ArtifactSource, VerifiedProduct};
use serde::Serialize;
use std::path::Path;
use std::time::{Duration, Instant};
#[cfg(test)]
use voboost_contract_core::catalog::BuildIdentity;
use voboost_contract_core::{
    domain_operation::{QnxInstallAuthority, QnxInstallPending},
    qnx_install::QnxInstallStage as Stage,
};

#[path = "cluster_helper_diagnostics.rs"]
mod helper_diagnostics;

#[path = "cluster_recovery_observation.rs"]
mod recovery_observation;

#[path = "cluster_stock_observation.rs"]
#[cfg(any(
    test,
    all(feature = "desktop", target_os = "macos", voboost_native_adb)
))]
mod stock_observation;
#[cfg(all(feature = "emulator-driver", target_os = "macos", voboost_native_adb))]
pub(crate) use stock_observation::observe_stock_for_candidate;
#[cfg(all(feature = "desktop", target_os = "macos", voboost_native_adb))]
pub(crate) use stock_observation::{observe_stock, StockObservation};

#[cfg(test)]
const STARTUP_SHA: &str = "c26b4913707a1e96933f48a07d6957857cc52853a7e405eb29b2adab9b84f47a";
#[cfg(test)]
const GAUGE_SHA: &str = "e6891e977668d392e343296fd4adfcbb74268a7d1fa8c9b99f45a94e2d1da904";
#[cfg(test)]
const GAUGE_BUILD_ID: &str = "5bf6fa3c643e313cd450720bfbad7eb0";
use voboost_qconn::protected::MAX_BOOTSTRAP_ARTIFACT;

pub(crate) use voboost_qconn::bootstrap::Transport;
use voboost_qconn::bootstrap::{finish_install, retire_bootstrap_helper, verify_removed_stage};
#[cfg(test)]
use voboost_qconn::bootstrap::{publish_original_bootfile, verify_preparation};

fn verify_stage_runtime_config(stage: &Stage, config: &serde_json::Value) -> Result<(), String> {
    if config["root"] != stage.root
        || config["expectedExecutable"] != stage.expected_executable
        || config["expectedBuildIds"]
            != serde_json::to_value(&stage.expected_build_ids).map_err(|e| e.to_string())?
    {
        return Err("observed executable differs from retained transaction identity".into());
    }
    Ok(())
}

fn canonical(value: &impl Serialize) -> Result<Vec<u8>, String> {
    let mut bytes = serde_json::to_vec(value).map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    Ok(bytes)
}
fn nonce() -> Result<String, String> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|_| "bootstrap entropy unavailable")?;
    Ok(hex::encode(bytes))
}
fn artifact<S: ArtifactSource>(
    product: &VerifiedProduct<S>,
    name: &str,
) -> Result<Vec<u8>, String> {
    let (length, _) = product.identity(name)?;
    if length == 0 || length > MAX_BOOTSTRAP_ARTIFACT as u64 {
        return Err("QNX bootstrap artifact exceeds its bound".into());
    }
    let mut bytes = Vec::with_capacity(length as usize);
    product.copy_verified(name, &mut bytes)?;
    Ok(bytes)
}
// This command runs before pairing material exists. Retain only its bounded,
// explicitly marked native failure, never arbitrary launcher output.
fn check_prepare_output(bytes: &[u8], transaction: &str) -> Result<(), String> {
    if bytes.is_empty() {
        return Ok(());
    }
    if bytes.len() <= 16384 && serde_json::from_slice::<Stage>(bytes).is_ok() {
        return Stage::parse(bytes, transaction).map(|_| ());
    }
    if let Some(reason) = helper_diagnostics::native_failure(bytes) {
        if reason
            .bytes()
            .all(|byte| byte.is_ascii_graphic() || byte == b' ')
        {
            return Err(format!("QNX prepare-stage failed: {reason}"));
        }
    }
    Err("QNX prepare-stage returned unexpected diagnostic output".into())
}

fn validate_recovery_product(
    authority: &crate::cluster_uninstall::Export,
    product: &str,
    catalog: &str,
) -> Result<(), String> {
    if authority.state != "pending"
        || authority.request.as_ref().is_none_or(|request| {
            request["schemaVersion"] != 1
                || request["domain"] != "cluster"
                || request["kind"] != "uninstall"
        })
        || authority.release_manifest_sha256.as_deref() != Some(product)
        || authority.catalog_sha256.as_deref() != Some(catalog)
        || authority.request_field("releaseManifestSha256")? != product
        || authority.request_field("catalogSha256")? != catalog
        || authority.request_field("pairId")?
            != authority.pair_id.as_deref().ok_or("recovery pair absent")?
        || authority.request_field("authorityEpoch")?
            != authority
                .authority_epoch
                .as_deref()
                .ok_or("recovery epoch absent")?
    {
        return Err("Cluster recovery product or request authority differs".into());
    }
    authority.request_field("transactionId")?;
    authority.request_field("challenge")?;
    Ok(())
}

/// The verified helper checks the retained request identity against the fixed
/// native installation proof and signed installed bundle.
fn observe_recovery<H: ArtifactSource, T: Transport>(
    observer: &VerifiedProduct<H>,
    transport: &mut T,
    authority: &crate::cluster_uninstall::Export,
) -> Result<recovery_observation::State, String> {
    if observer.manifest.artifact("voboost-cluster-daemon")?.role != ArtifactRole::QnxDaemon {
        return Err("recovery observer helper role differs".into());
    }
    let transaction = nonce()?;
    let challenge = nonce()?;
    let input = recovery_observation::Input {
        schema_version: 1,
        transaction_id: &transaction,
        challenge: &challenge,
        pair_id: authority.pair_id.as_deref().ok_or("recovery pair absent")?,
        authority_epoch: authority
            .authority_epoch
            .as_deref()
            .ok_or("recovery epoch absent")?,
        qnx_public_key: authority
            .qnx_public_key
            .as_deref()
            .ok_or("recovery native key absent")?,
        release_manifest_sha256: authority
            .release_manifest_sha256
            .as_deref()
            .ok_or("recovery manifest absent")?,
        catalog_sha256: authority
            .catalog_sha256
            .as_deref()
            .ok_or("recovery catalog absent")?,
    };
    let helper = format!("/var/voboost-observe-{transaction}");
    let request = format!("/var/voboost-observe-{transaction}.json");
    let helper_bytes = artifact(observer, "voboost-cluster-daemon")?;
    let input_bytes = canonical(&input)?;
    transport.upload(&helper, &helper_bytes, 0o700)?;
    transport.upload(&request, &input_bytes, 0o600)?;
    let bytes = transport.launch_receipt(&helper, &[&helper, "observe-recover", &request])?;
    let state = recovery_observation::parse(&bytes, &input);
    for (path, expected) in [(&request, &input_bytes), (&helper, &helper_bytes)] {
        if transport.read(path, expected.len())? != *expected {
            return Err("QNX observer retirement content changed; retained".into());
        }
        transport.remove_owned_file(path)?;
        if !transport.probe_absent(path)? {
            return Err("QNX observer retirement absence not proved".into());
        }
    }
    state
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct OfflineRestoreInput<'a> {
    observation: recovery_observation::Input<'a>,
    request: String,
}
#[cfg(unix)]
fn sign_offline_request(
    path: &Path,
    request: &voboost_contract_core::cluster::Request,
) -> Result<Vec<u8>, String> {
    use std::io::Read;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(path)
        .map_err(|_| "retained Android signer unavailable")?;
    let before = file
        .metadata()
        .map_err(|_| "retained signer metadata unavailable")?;
    if !before.is_file()
        || before.uid() != unsafe { libc::geteuid() }
        || before.mode() & 0o7777 != 0o600
        || before.nlink() != 1
        || before.len() != 32
    {
        return Err("retained signer protection differs".into());
    }
    let mut seed = [0u8; 32];
    if file.read_exact(&mut seed).is_err() {
        seed.fill(0);
        return Err("retained signer read failed".into());
    }
    let after = file
        .metadata()
        .map_err(|_| "retained signer metadata unavailable")?;
    if before.dev() != after.dev()
        || before.ino() != after.ino()
        || before.len() != after.len()
        || before.mode() != after.mode()
        || before.nlink() != after.nlink()
        || before.mtime() != after.mtime()
        || before.mtime_nsec() != after.mtime_nsec()
        || before.ctime() != after.ctime()
        || before.ctime_nsec() != after.ctime_nsec()
    {
        seed.fill(0);
        return Err("retained signer changed".into());
    }
    let key = ed25519_dalek::SigningKey::from_bytes(&seed);
    seed.fill(0);
    request.sign(&key)
}
#[cfg(not(unix))]
fn sign_offline_request(
    _: &Path,
    _: &voboost_contract_core::cluster::Request,
) -> Result<Vec<u8>, String> {
    Err("retained signer protection unavailable on this host".into())
}
/// Only an authenticated product may supply predecessor bytes.
pub(crate) struct RecoveryHelperPredecessor(Vec<u8>);
impl RecoveryHelperPredecessor {
    pub(crate) fn verified<S: ArtifactSource>(
        product: &VerifiedProduct<S>,
    ) -> Result<Self, String> {
        if product.manifest.artifact("voboost-cluster-daemon")?.role != ArtifactRole::QnxDaemon {
            return Err("offline predecessor helper role differs".into());
        }
        Ok(Self(artifact(product, "voboost-cluster-daemon")?))
    }
}

struct OfflineMaterial {
    helper: String,
    path: String,
    helper_bytes: Vec<u8>,
    input_bytes: Vec<u8>,
}
fn offline_material<H: ArtifactSource>(
    observer: &VerifiedProduct<H>,
    profile: &PairingProfile,
    pairing_directory: &Path,
    authority: &crate::cluster_uninstall::Export,
) -> Result<OfflineMaterial, String> {
    let pairing = cluster_pairing::resume(profile, pairing_directory)?;
    if observer.manifest.artifact("voboost-cluster-daemon")?.role != ArtifactRole::QnxDaemon {
        return Err("offline observer helper role differs".into());
    }
    let request = authority.uninstall_request()?;
    let input = OfflineRestoreInput {
        observation: recovery_observation::Input {
            schema_version: 1,
            transaction_id: &request.transaction_id,
            challenge: &request.challenge,
            pair_id: &request.pair_id,
            authority_epoch: &request.authority_epoch,
            qnx_public_key: authority
                .qnx_public_key
                .as_deref()
                .ok_or("native key absent")?,
            release_manifest_sha256: authority
                .release_manifest_sha256
                .as_deref()
                .ok_or("product absent")?,
            catalog_sha256: &request.catalog_sha256,
        },
        request: hex::encode(sign_offline_request(
            &pairing.android_signing_seed,
            &request,
        )?),
    };
    let input_bytes = canonical(&input)?;
    if input_bytes.len() > 4096 {
        return Err("offline request exceeds protected bound".into());
    }
    let transaction = authority.request_field("transactionId")?;
    let helper = format!("/var/voboost-observe-{transaction}");
    let path = format!("/var/voboost-observe-{transaction}.json");
    let helper_bytes = artifact(observer, "voboost-cluster-daemon")?;
    Ok(OfflineMaterial {
        helper,
        path,
        helper_bytes,
        input_bytes,
    })
}
fn retire_offline<T: Transport>(
    transport: &mut T,
    material: &OfflineMaterial,
) -> Result<(), String> {
    for (path, expected) in [
        (&material.path, &material.input_bytes),
        (&material.helper, &material.helper_bytes),
    ] {
        if transport.probe_absent(path)? {
            continue;
        }
        if transport.read(path, expected.len())? != *expected {
            return Err("offline observer retirement content changed; retained".into());
        }
        transport.remove_owned_file(path)?;
        if !transport.probe_absent(path)? {
            return Err("offline observer retirement absence not proved".into());
        }
    }
    Ok(())
}
fn stage_offline<T: Transport>(
    transport: &mut T,
    material: &OfflineMaterial,
    predecessor: Option<&RecoveryHelperPredecessor>,
) -> Result<(), String> {
    let request_absent = transport.probe_absent(&material.path)?;
    if !request_absent
        && transport.read(&material.path, material.input_bytes.len())? != material.input_bytes
    {
        return Err("retained offline request differs; authority retained".into());
    }
    if transport.probe_absent(&material.helper)? {
        transport.upload(&material.helper, &material.helper_bytes, 0o700)?;
    } else {
        let previous = predecessor.map(|p| p.0.as_slice());
        let maximum = previous.map_or(material.helper_bytes.len(), |p| {
            p.len().max(material.helper_bytes.len())
        });
        let observed = transport.read(&material.helper, maximum)?;
        if observed != material.helper_bytes {
            if request_absent || previous != Some(observed.as_slice()) {
                return Err("retained offline helper differs; authority retained".into());
            }
            let staged = format!(
                "{}.{}",
                material.helper,
                voboost_contract_core::hash(&material.helper_bytes)
            );
            if transport.probe_absent(&staged)? {
                transport.upload(&staged, &material.helper_bytes, 0o700)?;
            }
            if transport.read(&staged, material.helper_bytes.len())? != material.helper_bytes {
                return Err("offline helper upgrade stage differs; authority retained".into());
            }
            if transport.read(&material.path, material.input_bytes.len())? != material.input_bytes
                || transport.read(&material.helper, maximum)? != observed
            {
                return Err("offline helper upgrade authority changed; retained".into());
            }
            transport.rename(&staged, &material.helper)?;
            if transport.read(&material.helper, material.helper_bytes.len())?
                != material.helper_bytes
            {
                return Err("offline helper upgrade readback differs; authority retained".into());
            }
            transport
                .recovery_progress("offline restore: authenticated predecessor helper upgraded");
        }
    }
    if request_absent {
        transport.upload(&material.path, &material.input_bytes, 0o600)?;
    }
    Ok(())
}

fn restore_offline<H: ArtifactSource, T: Transport>(
    observer: &VerifiedProduct<H>,
    predecessor: Option<&RecoveryHelperPredecessor>,
    transport: &mut T,
    profile: &PairingProfile,
    pairing_directory: &Path,
    authority: &crate::cluster_uninstall::Export,
) -> Result<crate::cluster_uninstall::Export, String> {
    transport.recovery_progress(
        "offline restore: verifying original authority and signing its retained request",
    );
    let material = offline_material(observer, profile, pairing_directory, authority)
        .map_err(|error| format!("Cluster restore-offline input preparation failed: {error}"))?;
    let OfflineMaterial { helper, path, .. } = &material;
    stage_offline(transport, &material, predecessor)?;
    transport.recovery_progress(
        "offline restore: helper staged; requesting signed native startup restoration",
    );
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut waiting_for_shutdown = false;
    let bytes = loop {
        if transport.cancelled() {
            return Err("Cluster offline restore cancelled; authority retained".into());
        }
        if Instant::now() >= deadline {
            return Err("Cluster native shutdown did not complete; authority retained".into());
        }
        let reply = transport
            .launch_receipt(&helper, &[&helper, "restore-offline", &path])
            .map_err(|_| {
                "Cluster restore-offline helper transport failed; authority retained".to_string()
            })?;
        if helper_diagnostics::native_failure(&reply).as_deref()
            != Some("native shutdown handoff deadline; authority retained")
        {
            break reply;
        }
        // The signed request remains unchanged. Re-entering its preflight after
        // the resident yields is idempotent; every returned receipt is still verified.
        if !waiting_for_shutdown {
            transport.recovery_progress("waiting for the native service to finish stopping");
            waiting_for_shutdown = true;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let summary = helper_diagnostics::classify(&bytes).safe_line();
    transport.recovery_diagnostic("DEBUG", &summary);
    transport.recovery_progress(
        "offline restore: helper response received; authenticating signed preparation",
    );
    let restored = authority
        .restored_from_preparation(&bytes)
        .map_err(|error| {
            let message = format!(
                "Cluster restore-offline signed preparation rejected: {}; {}",
                helper_diagnostics::safe_verification_reason(&error),
                summary
            );
            transport.recovery_diagnostic("ERROR", &message);
            message
        })?;
    transport.recovery_progress("offline restore: native signature and original request verified");
    retire_offline(transport, &material)?;
    Ok(restored)
}
pub(crate) fn same_recovery_authority(
    actual: &crate::cluster_uninstall::Export,
    expected: &crate::cluster_uninstall::Export,
) -> Result<(), String> {
    if actual.pair_id != expected.pair_id
        || actual.authority_epoch != expected.authority_epoch
        || actual.qnx_public_key != expected.qnx_public_key
        || actual.release_manifest_sha256 != expected.release_manifest_sha256
        || actual.catalog_sha256 != expected.catalog_sha256
        || actual.request != expected.request
        || actual.request_field("transactionId")? != expected.request_field("transactionId")?
        || actual.request_field("challenge")? != expected.request_field("challenge")?
    {
        return Err("Cluster recovery root authority changed; pairing retained".into());
    }
    Ok(())
}

/// One recovery operation, including actual native absence verification. Neither
/// a restart request nor a transport disconnect is returned as completed removal.
pub(crate) fn recover_uninstall<S: ArtifactSource, H: ArtifactSource, T: Transport>(
    packaged: &VerifiedProduct<S>,
    observer: &VerifiedProduct<H>,
    predecessor: Option<&RecoveryHelperPredecessor>,
    transport: &mut T,
    profile: &PairingProfile,
    pairing_directory: &Path,
    authority: &crate::cluster_uninstall::Export,
    provisional: Option<&[u8]>,
    provision_android: impl FnOnce(&PreparedPairing) -> Result<(), String>,
    mut export_android: impl FnMut() -> Result<crate::cluster_uninstall::Export, String>,
    retain_android: impl FnOnce(&[u8]) -> Result<(), String>,
    accept_android: impl FnOnce(&[u8]) -> Result<(), String>,
) -> Result<Vec<u8>, String> {
    use recovery_observation::State;
    if authority.state != "pending" {
        return Err("Cluster recovery requires a pending request".into());
    }
    let request = authority.uninstall_request()?;
    let (_, identity) = cluster_pairing::resume_with_identity(profile, pairing_directory)?;
    validate_recovery_pair(authority, &identity)?;
    // Only exact packaged bytes may complete a partial bootstrap. An installed
    // pair proves its original product on QNX and uses the verified observer.
    let original = (request.release_manifest_sha256.as_deref()
        == Some(packaged.install_transaction_id().as_str())
        && request.catalog_sha256 == packaged.identity("agents.json")?.1)
        .then_some(packaged);
    let original_finalizer = original
        .map(RecoveryHelperPredecessor::verified)
        .transpose()?;
    let finalizer_predecessor = predecessor.or(original_finalizer.as_ref());
    if let Some(receipt) = provisional {
        // Root already retained a genuine final receipt before a crash; native
        // root may now be absent. Never reopen or reconstruct it for observation.
        return finalize_uninstall_mode(
            observer,
            transport,
            authority,
            Some(receipt),
            retain_android,
            accept_android,
            true,
            finalizer_predecessor,
        );
    }
    let input = format!(
        "{}/input.json",
        finalization_directory(&request.transaction_id)
    );
    if finalization_file_present(transport, &input)? {
        let current = export_android()?;
        same_recovery_authority(&current, authority)?;
        let pending = match current.state.as_str() {
            "pending" => true,
            "restored" => false,
            _ => return Err("Cluster removal stage no longer matches root authority".into()),
        };
        return finalize_uninstall_mode(
            observer,
            transport,
            &current,
            None,
            retain_android,
            accept_android,
            pending,
            finalizer_predecessor,
        );
    }
    let state = observe_recovery(observer, transport, authority)?;
    match state {
        State::PartialOriginal => {
            let original = original.ok_or(
                "Interrupted Cluster bootstrap requires the exact original installer; pairing retained",
            )?;
            transport.recovery_progress(
                "original native startup observed; completing interrupted bootstrap",
            );
            install(
                original,
                transport,
                profile,
                pairing_directory,
                Some(authority),
                provision_android,
            )?;
            transport.recovery_progress("original bootstrap signed pending receipt verified");
            if observe_recovery(observer, transport, authority)? != State::InstalledManaged {
                return Err("Cluster recovery did not verify the installed native startup".into());
            }
            transport.recovery_progress("completed native installation independently verified");
        }
        State::InstalledManaged => transport.recovery_progress(
            "installed native startup observed; preserving original installation",
        ),
        State::RestoredManaged => transport.recovery_progress(
            "restored native startup observed; awaiting root restoration receipt",
        ),
    }
    let current = export_android()?;
    same_recovery_authority(&current, authority)?;
    let prepared = if state == State::RestoredManaged || current.state == "restored" {
        // Retire exact deterministic files from a lost preparation. Android may
        // have accepted the signed online preparation while the helper observed.
        let material = offline_material(observer, profile, pairing_directory, authority)?;
        retire_offline(transport, &material)?;
        None
    } else if current.state == "pending" {
        let restored = restore_offline(
            observer,
            predecessor,
            transport,
            profile,
            pairing_directory,
            authority,
        )?;
        transport.recovery_progress(
            "signed offline startup restoration verified; native reboot still required",
        );
        Some(restored)
    } else {
        return Err("Cluster recovery unexpected root state; pairing retained".into());
    };
    let current = export_android()?;
    same_recovery_authority(&current, authority)?;
    let receipt = if let Some(restored) = prepared.as_ref() {
        finalize_uninstall_mode(
            observer,
            transport,
            restored,
            None,
            retain_android,
            accept_android,
            false,
            finalizer_predecessor,
        )?
    } else if current.state == "restored" {
        finalize_uninstall_mode(
            observer,
            transport,
            &current,
            None,
            retain_android,
            accept_android,
            false,
            finalizer_predecessor,
        )?
    } else if current.state == "pending" {
        finalize_uninstall_mode(
            observer,
            transport,
            &current,
            None,
            retain_android,
            accept_android,
            true,
            finalizer_predecessor,
        )?
    } else {
        return Err("Cluster recovery unexpected root state; pairing retained".into());
    };
    transport.recovery_progress("signed new-boot absence verified and accepted by root");
    Ok(receipt)
}

fn validate_recovery_pair(
    authority: &crate::cluster_uninstall::Export,
    identity: &crate::cluster_pairing::Identity,
) -> Result<(), String> {
    if authority.qnx_public_key.as_deref() != Some(identity.qnx_public_key.as_str())
        || authority.pair_id.as_deref() != Some(identity.pair_id.as_str())
        || authority.authority_epoch.as_deref() != Some(identity.authority_epoch.as_str())
    {
        return Err("retained Android and native authority differ".into());
    }
    Ok(())
}

/// Resume interrupted bootstrap only with the complete original protected pairing.
/// Validate retained Android authority before any native bootstrap work.
fn validate_install_resume(
    authority: &crate::cluster_uninstall::Export,
    identity: &crate::cluster_pairing::Identity,
    product: &str,
    catalog: &str,
) -> Result<(), String> {
    validate_recovery_pair(authority, identity)?;
    if authority.state == "not-requested" {
        if authority.request.is_some()
            || authority.release_manifest_sha256.is_some()
            || authority.catalog_sha256.is_some()
        {
            return Err("Cluster provision observation contains removal authority".into());
        }
        Ok(())
    } else {
        validate_recovery_product(authority, product, catalog)
    }
}

fn read_stage_pairing_config(stage: &Stage, pairing: &PreparedPairing) -> Result<Vec<u8>, String> {
    let bytes = std::fs::read(&pairing.native_config)
        .map_err(|_| "cannot read protected pairing config")?;
    let config =
        serde_json::from_slice(&bytes).map_err(|_| "generated pairing config is invalid")?;
    verify_stage_runtime_config(stage, &config)?;
    Ok(bytes)
}

/// Android authority must be durably provisioned before native authority is uploaded.
fn install<S: ArtifactSource, T: Transport>(
    product: &VerifiedProduct<S>,
    transport: &mut T,
    profile: &PairingProfile,
    pairing_directory: &Path,
    recovery: Option<&crate::cluster_uninstall::Export>,
    provision_android: impl FnOnce(&PreparedPairing) -> Result<(), String>,
) -> Result<QnxInstallPending, String> {
    let retained = pairing_directory.exists();
    let retained_pairing = if retained {
        let (pairing, identity) =
            cluster_pairing::resume_with_identity(profile, pairing_directory)?;
        validate_install_resume(
            recovery.ok_or("retained Cluster pairing requires original Android authority")?,
            &identity,
            &product.install_transaction_id(),
            &product.identity("agents.json")?.1,
        )?;
        Some(pairing)
    } else {
        if recovery.is_some() {
            return Err("Cluster recovery lacks original host pairing".into());
        }
        None
    };
    let helper = product.manifest.artifact("voboost-cluster-daemon")?;
    if helper.role != ArtifactRole::QnxDaemon {
        return Err("signed native bootstrap helper role differs".into());
    }
    let transaction = nonce()?;
    let helper_bytes = artifact(product, "voboost-cluster-daemon")?;
    let (helper_path, stage) = voboost_qconn::bootstrap::prepare(
        transport,
        &transaction,
        &helper_bytes,
        retained,
        check_prepare_output,
    )?;
    let observed_profile = profile.with_observation(&stage)?;
    // Resume keeps the process identity recorded by the original pairing.
    let retained_pairing = retained_pairing
        .map(|pairing| read_stage_pairing_config(&stage, &pairing).map(|bytes| (pairing, bytes)))
        .transpose()?;
    // A failed transfer of signed release artifacts must not create host authority.
    transport.recovery_progress("transferring Cluster release artifacts");
    let mut names = vec!["voboost.json", "voboost.json.sig"];
    names.extend(
        product
            .manifest
            .artifacts
            .iter()
            .filter(|entry| {
                matches!(
                    entry.role,
                    ArtifactRole::QnxDaemon
                        | ArtifactRole::QnxInit
                        | ArtifactRole::QnxImplant
                        | ArtifactRole::QnxRuntime
                        | ArtifactRole::QnxAgentModule
                        | ArtifactRole::QnxResourcePack
                        | ArtifactRole::QnxResourceLedger
                        | ArtifactRole::AgentCatalog
                        | ArtifactRole::AgentCatalogSignature
                        | ArtifactRole::RestoreAuthorization
                        | ArtifactRole::RestoreSignature
                )
            })
            .map(|entry| entry.file.as_str()),
    );
    for name in names {
        transport.upload(
            &format!("{}/{name}", stage.source_directory),
            &artifact(product, name)?,
            0o600,
        )?;
    }
    let (pairing, config_bytes) = match retained_pairing {
        Some(retained) => retained,
        None => {
            transport.recovery_progress("creating Cluster pairing");
            let pairing = cluster_pairing::prepare(&observed_profile, pairing_directory)?;
            let bytes = read_stage_pairing_config(&stage, &pairing)?;
            (pairing, bytes)
        }
    };
    // Root uninstall retains this pairing before native authority can be uploaded.
    transport.recovery_progress("provisioning Cluster pairing on Android");
    with_android_authority(&pairing, provision_android, || {
        let config: serde_json::Value = serde_json::from_slice(&config_bytes)
            .map_err(|_| "generated pairing config is invalid")?;
        let field = |name: &str| -> Result<&str, String> {
            config
                .get(name)
                .and_then(|v| v.as_str())
                .ok_or_else(|| "generated pairing authority missing".into())
        };
        let public: [u8; 32] = hex::decode(field("qnxPublicKey")?)
            .map_err(|_| "generated native authority invalid")?
            .try_into()
            .map_err(|_| "generated native authority length invalid")?;
        let pair_id = field("pairId")?;
        let epoch = field("authorityEpoch")?;
        if let Some(authority) = recovery {
            if authority.pair_id.as_deref() != Some(pair_id)
                || authority.authority_epoch.as_deref() != Some(epoch)
                || authority.qnx_public_key.as_deref() != Some(field("qnxPublicKey")?)
            {
                return Err("retained Android and native recovery authority differ".into());
            }
        }
        let challenge = nonce()?;
        let product_sha = product.install_transaction_id();
        let (_, catalog_sha) = product.identity("agents.json")?;
        let applied = voboost_qconn::bootstrap::apply(
            transport,
            &stage,
            &QnxInstallAuthority {
                qnx_public_key: &public,
                pair_id,
                authority_epoch: epoch,
                challenge: &challenge,
                transaction_id: &transaction,
                release_manifest_sha256: &product_sha,
                catalog_sha256: &catalog_sha,
            },
            &config_bytes,
            retained,
            |name| {
                let path = match name {
                    "qnx-signing.seed" => &pairing.native_signing_seed,
                    "server.crt" => &pairing.native_server_certificate,
                    "server.key" => &pairing.native_server_private_key,
                    "client-ca.crt" => &pairing.native_client_ca,
                    _ => return Err("invalid native pairing member".into()),
                };
                std::fs::read(path)
                    .map_err(|_| "cannot read protected native pairing material".into())
            },
        )?;
        finish_install(transport, &helper_path, &transaction)?;
        retire_bootstrap_helper(transport, &helper_path, &helper_bytes)?;
        Ok(applied.pending)
    })
}

/// The remote operation cannot start until root has committed uninstall authority.
fn with_android_authority<A, R>(
    authority: &A,
    provision: impl FnOnce(&A) -> Result<(), String>,
    remote: impl FnOnce() -> Result<R, String>,
) -> Result<R, String> {
    provision(authority)?;
    remote()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FinalizeInput<'a> {
    schema_version: u32,
    bootfile: &'a str,
    transaction_id: &'a str,
    challenge: &'a str,
    receipt_file: &'a str,
}

/// Prepare only a private directory, then stage the verified signed product helper.
/// The native finalizer independently rejects the original kernel boot.
pub(crate) fn finalize_uninstall<S: ArtifactSource, T: Transport>(
    product: &VerifiedProduct<S>,
    transport: &mut T,
    authority: &crate::cluster_uninstall::Export,
    provisional: Option<&[u8]>,
    retain_android: impl FnOnce(&[u8]) -> Result<(), String>,
    accept_android: impl FnOnce(&[u8]) -> Result<(), String>,
) -> Result<Vec<u8>, String> {
    finalize_uninstall_mode(
        product,
        transport,
        authority,
        provisional,
        retain_android,
        accept_android,
        false,
        None,
    )
}
fn finalize_uninstall_mode<S: ArtifactSource, T: Transport>(
    product: &VerifiedProduct<S>,
    transport: &mut T,
    authority: &crate::cluster_uninstall::Export,
    provisional: Option<&[u8]>,
    retain_android: impl FnOnce(&[u8]) -> Result<(), String>,
    accept_android: impl FnOnce(&[u8]) -> Result<(), String>,
    pending: bool,
    predecessor: Option<&RecoveryHelperPredecessor>,
) -> Result<Vec<u8>, String> {
    if authority.state != if pending { "pending" } else { "restored" } {
        return Err("Cluster startup restoration is not verified".into());
    }
    let verify_receipt = |bytes: &[u8]| {
        if pending {
            authority.verify_pending_absence(bytes)
        } else {
            authority.verify_receipt(bytes)
        }
    };
    if product.manifest.artifact("voboost-cluster-daemon")?.role != ArtifactRole::QnxDaemon {
        return Err("native finalizer artifact role differs".into());
    }
    let transaction = authority.request_field("transactionId")?;
    let challenge = authority.request_field("challenge")?;
    let directory = finalization_directory(transaction);
    if let Some(receipt) = provisional {
        verify_receipt(receipt)?;
        if transport.probe_absent("/var/voboost")? && transport.probe_absent(&directory)? {
            accept_android(receipt)?;
            return Ok(receipt.to_vec());
        }
    }
    let helper = format!("{directory}/helper");
    let input = format!("{directory}/input.json");
    let receipt_path = format!("{directory}/receipt.bin");
    let input_bytes = canonical(&FinalizeInput {
        schema_version: 1,
        bootfile: "/var/voboost/boot.json",
        transaction_id: transaction,
        challenge,
        receipt_file: &receipt_path,
    })?;
    let helper_bytes = artifact(product, "voboost-cluster-daemon")?;
    let resumed = finalization_file_present(transport, &input)?;
    if resumed && transport.read(&input, input_bytes.len())? != input_bytes {
        return Err("Retained Cluster removal input differs".into());
    }
    if predecessor.is_some() && finalization_file_present(transport, &helper)? {
        stage_offline(
            transport,
            &OfflineMaterial {
                helper: helper.clone(),
                path: input.clone(),
                helper_bytes: helper_bytes.clone(),
                input_bytes: input_bytes.clone(),
            },
            predecessor,
        )?;
    }
    if resumed {
        if transport.read(&helper, helper_bytes.len())? != helper_bytes {
            return Err("Retained Cluster removal helper differs".into());
        }
    } else {
        prepare_finalization_directory(transport, transaction, &directory, &helper_bytes)?;
        publish_finalization_file(transport, &helper, &helper_bytes, 0o700, &nonce()?)?;
        publish_finalization_file(transport, &input, &input_bytes, 0o600, &nonce()?)?;
    }
    let receipt = finalization_receipt(
        transport,
        &helper,
        &input,
        resumed,
        |bytes| verify_receipt(bytes),
        Duration::from_secs(120),
    )?;
    retain_android(&receipt)?;
    accept_after_stage_removal(
        &receipt,
        || finish_or_absent(transport, transaction),
        accept_android,
    )?;
    Ok(receipt)
}

fn prepare_finalization_directory<T: Transport>(
    transport: &mut T,
    transaction: &str,
    directory: &str,
    helper_bytes: &[u8],
) -> Result<(), String> {
    // The current helper understands the journal written by the current
    // recovery path, even when the installed executable is an older version.
    let helper = format!("/var/voboost-observe-{transaction}");
    if transport.probe_absent(&helper)? {
        transport.upload(&helper, helper_bytes, 0o700)?;
    }
    if transport.read(&helper, helper_bytes.len())? != helper_bytes {
        return Err("native finalization preparation helper differs; retained".into());
    }
    let result = transport.launch_receipt(&helper, &[&helper, "prepare-remove", transaction]);
    if transport.read(&helper, helper_bytes.len())? != helper_bytes {
        return Err("native finalization preparation helper changed; retained".into());
    }
    transport.remove_owned_file(&helper)?;
    if !transport.probe_absent(&helper)? {
        return Err("native finalization preparation helper absence not proved".into());
    }
    let prepare = result?;
    let summary = helper_diagnostics::classify(&prepare);
    if summary.kind == helper_diagnostics::ReplyKind::NativeFailure {
        return Err(format!(
            "native finalization directory preparation failed: {}",
            summary.native_reason
        ));
    }
    let observed: serde_json::Value = serde_json::from_slice(&prepare)
        .map_err(|_| "native finalization directory observation invalid")?;
    if observed != serde_json::json!({"schemaVersion":1,"directory":directory}) {
        return Err("native finalization directory differs".into());
    }
    Ok(())
}

pub(crate) fn finish_or_absent<T: Transport>(
    transport: &mut T,
    transaction: &str,
) -> Result<(), String> {
    match finish_uninstall(transport, transaction) {
        Ok(()) => Ok(()),
        Err(error) => {
            let stage = format!("/var/voboost-finalize-{transaction}");
            if transport.probe_absent("/var/voboost").unwrap_or(false)
                && transport.probe_absent(&stage).unwrap_or(false)
            {
                Ok(())
            } else {
                Err(error)
            }
        }
    }
}

fn publish_finalization_file<T: Transport>(
    transport: &mut T,
    path: &str,
    bytes: &[u8],
    mode: u32,
    attempt: &str,
) -> Result<(), String> {
    match transport.read(path, bytes.len()) {
        Ok(existing) if existing == bytes => return Ok(()),
        Ok(_) => return Err("native finalization stage differs; retained for recovery".into()),
        Err(_) if transport.probe_absent(path)? => (),
        Err(_) => {
            return Err(
                "native finalization canonical file is unreadable; retained for recovery".into(),
            )
        }
    }
    let temporary = format!("{path}.attempt-{attempt}");
    transport.upload(&temporary, bytes, mode)?;
    if transport.read(&temporary, bytes.len())? != bytes {
        return Err("native finalization temporary readback differs".into());
    }
    match transport.read(path, bytes.len()) {
        Ok(existing) if existing == bytes => return Ok(()),
        Ok(_) => {
            return Err("native finalization canonical file changed; retained for recovery".into())
        }
        Err(_) if transport.probe_absent(path)? => (),
        Err(_) => {
            return Err(
                "native finalization canonical file is unreadable; retained for recovery".into(),
            )
        }
    }
    transport.rename(&temporary, path)?;
    if transport.read(path, bytes.len())? != bytes {
        return Err("native finalization published readback differs".into());
    }
    Ok(())
}

fn finalization_directory(transaction: &str) -> String {
    format!("/var/voboost-finalize-{transaction}")
}

fn finalization_file_present<T: Transport>(transport: &mut T, path: &str) -> Result<bool, String> {
    transport.probe_absent(path).map(|absent| !absent).map_err(|_| {
        "Cluster removal stage could not be read over QNX transport; run Uninstall again to continue".into()
    })
}

use helper_diagnostics::{CLEAN_BOOT_REQUIRED, SUPERVISOR_BOOT_REQUIRED};

fn request_finalization_reboot<T: Transport>(transport: &mut T) {
    transport.recovery_progress("requesting a clean QNX boot for removal");
    // Shutdown can sever its own channel. The independently verified signed
    // receipt still establishes a new boot.
    let diagnostic = match transport.dispatch_reboot() {
        Ok(()) => "step=finalization.reboot QNX shutdown launcher reached EOF",
        Err(_) => "step=finalization.reboot QNX shutdown launcher did not reach EOF",
    };
    transport.recovery_diagnostic("DEBUG", diagnostic);
}

fn finalization_receipt<T: Transport>(
    transport: &mut T,
    helper: &str,
    input: &str,
    resumed: bool,
    verify: impl Fn(&[u8]) -> Result<(), String>,
    timeout: Duration,
) -> Result<Vec<u8>, String> {
    if transport.cancelled() {
        return Err("Cluster removal cancelled; pairing retained".into());
    }
    let mut reboot_requested = !resumed;
    if reboot_requested {
        request_finalization_reboot(transport);
    }
    transport.recovery_progress("waiting for the signed QNX removal receipt");
    let mut deadline = Instant::now() + timeout;
    let mut supervisor_reboot_requested = false;
    let mut last_diagnostic = None;
    loop {
        if transport.cancelled() {
            return Err("Cluster removal cancelled; pairing retained".into());
        }
        let summary = match transport.launch_receipt(helper, &[helper, "uninstall", input]) {
            Ok(receipt) if verify(&receipt).is_ok() => {
                transport.recovery_diagnostic(
                    "DEBUG",
                    "step=finalization.receipt signed QNX absence verified",
                );
                return Ok(receipt);
            }
            Ok(receipt) => {
                let summary = helper_diagnostics::classify(&receipt);
                if summary.kind == helper_diagnostics::ReplyKind::FramedEnvelope {
                    return Err(
                        "Cluster removal received an invalid signed QNX receipt; pairing retained"
                            .into(),
                    );
                }
                if summary.kind == helper_diagnostics::ReplyKind::NativeFailure {
                    match helper_diagnostics::native_failure(&receipt).as_deref() {
                        Some(CLEAN_BOOT_REQUIRED)
                            if !reboot_requested && !supervisor_reboot_requested =>
                        {
                            reboot_requested = true;
                            request_finalization_reboot(transport);
                        }
                        Some(SUPERVISOR_BOOT_REQUIRED) if !supervisor_reboot_requested => {
                            supervisor_reboot_requested = true;
                            request_finalization_reboot(transport);
                            deadline = Instant::now() + timeout;
                        }
                        _ => {}
                    }
                }
                format!(
                    "kind={:?} nativeReason={}",
                    summary.kind, summary.native_reason
                )
            }
            Err(_) => "QNX transport unavailable".into(),
        };
        if last_diagnostic.as_ref() != Some(&summary) {
            transport.recovery_diagnostic("DEBUG", &format!("step=finalization.receipt {summary}"));
            last_diagnostic = Some(summary);
        }
        if Instant::now() >= deadline {
            return Err("Cluster removal is waiting for a signed QNX receipt; run Uninstall again to continue".into());
        }
        std::thread::sleep(
            Duration::from_millis(100).min(deadline.saturating_duration_since(Instant::now())),
        );
    }
}

fn accept_after_stage_removal(
    receipt: &[u8],
    remove_stage: impl FnOnce() -> Result<(), String>,
    accept: impl FnOnce(&[u8]) -> Result<(), String>,
) -> Result<(), String> {
    remove_stage()?;
    accept(receipt)
}

pub(crate) fn finish_uninstall<T: Transport>(
    transport: &mut T,
    transaction: &str,
) -> Result<(), String> {
    if transaction.len() != 64
        || !transaction
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err("Cluster removal cleanup transaction invalid".into());
    }
    let helper = format!("/var/voboost-finalize-{transaction}/helper");
    let bytes = transport.launch_receipt(&helper, &[&helper, "finish-remove", transaction])?;
    verify_removed_stage(&bytes, transaction)
}

#[cfg(all(feature = "desktop", target_os = "macos", voboost_native_adb))]
mod native {
    use super::*;
    use crate::adb::{
        StreamCompletion, StreamReader, StreamWriter, OPERATION_CANCELLED_OR_TIMED_OUT,
        STREAM_DEADLINE_EXCEEDED,
    };
    use crate::cluster_qconn::Qconn;
    use crate::commands::device_lock::{retain_serial_supervision, SerialSupervisionGuard};
    use crate::device_core::DeviceSerial;
    use std::path::PathBuf;
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };

    fn dispatch_qnx_reboot<R: std::io::Read, W: std::io::Write>(
        wire: &mut Qconn<R, W>,
        acknowledge: impl FnOnce(u32),
    ) -> Result<(), String> {
        wire.launch_pty_complete(
            "/bin/shutdown",
            &["/bin/shutdown", "-S", "reboot"],
            acknowledge,
        )
    }

    /// The serial has already passed the product's closed DeviceSerial parser.
    pub(crate) struct NativeTransport {
        serial: String,
        emulator: bool,
        keys: PathBuf,
        cancelled: Arc<AtomicBool>,
    }
    struct Channel {
        wire: Option<Qconn<StreamReader, StreamWriter>>,
        completion: Option<StreamCompletion>,
        supervision: Option<SerialSupervisionGuard>,
        watch_done: Arc<AtomicBool>,
        watcher: Option<std::thread::JoinHandle<()>>,
    }
    impl Channel {
        fn close(&mut self) -> Result<(), String> {
            if let Some(wire) = self.wire.take() {
                let (reader, writer) = wire.into_parts();
                drop(reader);
                drop(writer);
            } // Stream drop cancels the owned native channel.
            self.watch_done.store(true, Ordering::Release);
            if let Some(watcher) = self.watcher.take() {
                let _ = watcher.join();
            }
            let Some(completion) = self.completion.take() else {
                return Ok(());
            };
            let waited = completion.wait_terminal(Duration::from_secs(12));
            if completion.terminal_observed() {
                self.supervision.take();
                return Ok(());
            }
            // A timeout must not release the serial lock while native code is live.
            let supervision = self.supervision.take();
            std::thread::spawn(move || {
                let _retained = supervision;
                while !completion.terminal_observed() {
                    let _ = completion.wait_terminal(Duration::from_secs(12));
                    if !completion.terminal_observed() {
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
            });
            waited.and(Err(
                "native qconn shutdown was not observed; serial supervision retained".into(),
            ))
        }
    }
    impl Drop for Channel {
        fn drop(&mut self) {
            let _ = self.close();
        }
    }
    fn qconn_args(serial: &str, timeout: &str, emulator: bool) -> Vec<String> {
        let words = if emulator {
            vec![
                "-s",
                serial,
                "shell",
                "-T",
                "/system/bin/toybox",
                "nc",
                "-w",
                "5",
                "172.16.100.22",
                "8000",
            ]
        } else {
            vec![
                "-s",
                serial,
                "shell",
                "-T",
                "/sbin/busybox",
                "timeout",
                "-t",
                timeout,
                "/sbin/busybox",
                "nc",
                "-w",
                "1",
                "172.16.100.22",
                "8000",
            ]
        };
        words.into_iter().map(str::to_string).collect()
    }
    fn wait_for_qconn(
        deadline: std::time::Instant,
        cancelled: &AtomicBool,
        mut probe: impl FnMut(Duration) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut waiting = false;
        loop {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                return Err(
                    "Cluster network did not become ready; Android installation retained".into(),
                );
            }
            match probe(remaining.min(Duration::from_secs(5))) {
                Ok(()) => return Ok(()),
                Err(error)
                    if !cancelled.load(Ordering::Acquire)
                        && (error.contains("Network is unreachable")
                            || error.contains("No route to host")
                            || error.contains("Connection refused")
                            || error.contains("Connection timed out")
                            || matches!(
                                error.trim_end(),
                                "native ADB stream exited Some(1): nc: Timeout"
                                    | OPERATION_CANCELLED_OR_TIMED_OUT
                                    | STREAM_DEADLINE_EXCEEDED
                            )) =>
                {
                    // A probe's native channel has already stopped here. Only
                    // readiness gives its local deadline a fresh attempt.
                    if !waiting {
                        crate::utils::logger::log("INFO", "Waiting for the Cluster network");
                        waiting = true;
                    }
                    std::thread::sleep(
                        Duration::from_secs(1)
                            .min(deadline.saturating_duration_since(std::time::Instant::now())),
                    );
                }
                Err(error) => return Err(error),
            }
        }
    }

    impl NativeTransport {
        pub(crate) fn new(keys: &Path, serial: &DeviceSerial, cancelled: Arc<AtomicBool>) -> Self {
            let emulator = serial.emulator_console_port().is_some();
            Self {
                serial: serial.as_str().into(),
                emulator,
                keys: keys.into(),
                cancelled,
            }
        }
        pub(crate) fn wait_for_network(&mut self) -> Result<(), String> {
            let cancelled = Arc::clone(&self.cancelled);
            wait_for_qconn(
                std::time::Instant::now() + Duration::from_secs(120),
                &cancelled,
                |remaining| self.session(remaining, |wire| wire.begin_file()),
            )
        }

        fn session<T>(
            &mut self,
            deadline: Duration,
            operation: impl FnOnce(&mut Qconn<StreamReader, StreamWriter>) -> Result<T, String>,
        ) -> Result<T, String> {
            if self.cancelled.load(Ordering::Acquire) {
                return Err("QNX bootstrap cancelled".into());
            }
            let supervision = retain_serial_supervision(&self.serial);
            crate::adb::initialize(&self.keys)?;
            let cancel = Arc::new(AtomicBool::new(false));
            let timeout = (deadline.as_secs() + 2).to_string();
            let args = qconn_args(&self.serial, &timeout, self.emulator);
            let (reader, writer, completion) =
                crate::adb::open_stream(args, deadline, Arc::clone(&cancel))?;
            let watch_done = Arc::new(AtomicBool::new(false));
            let done = Arc::clone(&watch_done);
            let outer = Arc::clone(&self.cancelled);
            let watcher = std::thread::spawn(move || {
                while !done.load(Ordering::Acquire) {
                    if outer.load(Ordering::Acquire) {
                        cancel.store(true, Ordering::Release);
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
            });
            let mut channel = Channel {
                wire: Some(Qconn::new(reader, writer)),
                completion: Some(completion),
                supervision: Some(supervision),
                watch_done,
                watcher: Some(watcher),
            };
            let result = operation(channel.wire.as_mut().expect("owned qconn wire"));
            channel.close()?;
            result
        }
    }
    impl Transport for NativeTransport {
        fn recovery_progress(&mut self, phase: &'static str) {
            crate::utils::logger::log("INFO", &format!("Cluster recovery: {phase}"));
        }
        fn recovery_diagnostic(&mut self, level: &'static str, message: &str) {
            crate::utils::logger::log(level, message);
        }
        fn protect_bootstrap_staging(&mut self) -> Result<(), String> {
            // Fixed OEM utilities only. The native helper repeats the mount and
            // metadata checks on pinned descriptors before it uses authority.
            let readonly = voboost_qconn::install_staging::verify(|command, args| {
                self.launch_receipt(command, args)
            })?;
            if readonly {
                self.session(Duration::from_secs(5), |wire| {
                    wire.begin_file()?;
                    wire.probe_readonly_startup()
                })?;
            }
            Ok(())
        }
        fn remove_owned_file(&mut self, path: &str) -> Result<(), String> {
            self.session(Duration::from_secs(5), |wire| {
                wire.begin_file()?;
                wire.remove(path)
            })
        }
        fn probe_absent(&mut self, path: &str) -> Result<bool, String> {
            self.session(Duration::from_secs(5), |wire| {
                wire.begin_file()?;
                wire.probe_absent(path, voboost_qconn::protected::NOFOLLOW)
            })
        }
        fn rename(&mut self, from: &str, to: &str) -> Result<(), String> {
            self.session(Duration::from_secs(5), |wire| {
                wire.begin_file()?;
                wire.rename(from, to)
            })
        }
        fn cancelled(&self) -> bool {
            self.cancelled.load(Ordering::Acquire)
        }
        fn read(&mut self, path: &str, maximum: usize) -> Result<Vec<u8>, String> {
            self.session(Duration::from_secs(5), |wire| {
                wire.begin_file()?;
                voboost_qconn::protected::read_file(wire, path, maximum)
            })
        }
        fn read_boot_identity(&mut self, path: &str) -> Result<Vec<u8>, String> {
            self.session(Duration::from_secs(5), |wire| {
                wire.begin_file()?;
                voboost_qconn::protected::read_boot_identity(wire, path)
            })
        }
        fn upload(&mut self, path: &str, bytes: &[u8], mode: u32) -> Result<(), String> {
            self.session(Duration::from_secs(60), |wire| {
                wire.begin_file()?;
                voboost_qconn::protected::upload_file(
                    wire,
                    path,
                    bytes,
                    mode,
                    MAX_BOOTSTRAP_ARTIFACT,
                )
            })
        }
        fn launch(&mut self, executable: &str, argv: &[&str]) -> Result<(), String> {
            self.session(Duration::from_secs(10), |wire| {
                wire.launch_complete(executable, argv).map(|_| ())
            })
        }
        fn dispatch_reboot(&mut self) -> Result<(), String> {
            self.session(Duration::from_secs(10), |wire| {
                dispatch_qnx_reboot(wire, |_| {
                    crate::utils::logger::log(
                        "DEBUG",
                        "step=finalization.reboot QNX shutdown launch acknowledged",
                    );
                })
            })
        }
        fn launch_receipt(&mut self, executable: &str, argv: &[&str]) -> Result<Vec<u8>, String> {
            self.session(Duration::from_secs(30), |wire| {
                wire.launch_receipt(executable, argv)
            })
        }
    }

    #[cfg(test)]
    mod logging_tests {
        use super::*;

        #[test]
        fn qconn_readiness_recovers_after_android_nc_timeout() {
            let mut probes = 0;
            let result = wait_for_qconn(
                std::time::Instant::now() + Duration::from_secs(10),
                &AtomicBool::new(false),
                |bound| {
                    assert!(bound <= Duration::from_secs(5));
                    probes += 1;
                    if probes == 1 {
                        return Err("native ADB stream exited Some(1): nc: Timeout".into());
                    }
                    Ok(())
                },
            );

            assert_eq!(result, Ok(()));
            assert_eq!(probes, 2);
        }

        #[test]
        fn qconn_readiness_recovers_after_owned_probe_deadline() {
            for failure in [
                "native ADB operation cancelled or timed out",
                "native ADB stream deadline exceeded",
            ] {
                let mut probes = 0;
                let result = wait_for_qconn(
                    std::time::Instant::now() + Duration::from_secs(10),
                    &AtomicBool::new(false),
                    |_| {
                        probes += 1;
                        if probes == 1 {
                            return Err(failure.into());
                        }
                        Ok(())
                    },
                );
                assert_eq!(result, Ok(()), "{failure}");
                assert_eq!(probes, 2);
            }
        }

        #[test]
        fn qconn_readiness_does_not_retry_after_explicit_cancellation() {
            let cancelled = AtomicBool::new(false);
            let mut probes = 0;
            let failure = "native ADB operation cancelled or timed out";
            let result = wait_for_qconn(
                std::time::Instant::now() + Duration::from_secs(10),
                &cancelled,
                |_| {
                    probes += 1;
                    cancelled.store(true, Ordering::Release);
                    Err(failure.into())
                },
            );
            assert_eq!(result, Err(failure.into()));
            assert_eq!(probes, 1);
        }

        #[test]
        fn qconn_readiness_does_not_retry_unknown_transport_or_protocol_errors() {
            for failure in [
                "native ADB stream exited Some(1): nc: Permission denied",
                "native ADB stream termination not observed before cleanup deadline",
                "QNX bootstrap response rejected: file service",
            ] {
                let mut probes = 0;
                let result = wait_for_qconn(
                    std::time::Instant::now() + Duration::from_secs(10),
                    &AtomicBool::new(false),
                    |_| {
                        probes += 1;
                        Err(failure.into())
                    },
                );
                assert_eq!(result, Err(failure.into()));
                assert_eq!(probes, 1);
            }
        }

        #[test]
        fn reboot_dispatch_uses_the_fixed_command_and_keeps_pty_until_eof() {
            use std::io::Cursor;

            let reply = b"QCONN\r\nOK\r\n<qconn-launcher> OK 123\r\nshutdown output";
            let mut wire = Qconn::new(Cursor::new(reply), Vec::new());
            let mut pid = None;
            dispatch_qnx_reboot(&mut wire, |value| pid = Some(value)).unwrap();
            assert_eq!(pid, Some(123));
            let (input, sent) = wire.into_parts();
            assert_eq!(input.position(), reply.len() as u64);
            assert_eq!(
                sent,
                b"service launcher\nstart /bin/shutdown /bin/shutdown -S reboot\n"
            );
        }

        #[test]
        fn selected_emulator_bootstrap_has_no_separate_acceptance_gate() {
            let serial = DeviceSerial::parse("emulator-5588".into()).unwrap();
            let transport = NativeTransport::new(
                Path::new("/unused-test-keys"),
                &serial,
                Arc::new(AtomicBool::new(false)),
            );
            assert_eq!(transport.serial, serial.as_str());
            assert!(transport.emulator);
            assert_eq!(
                qconn_args(&transport.serial, "32", transport.emulator)[4],
                "/system/bin/toybox"
            );
            let physical = NativeTransport::new(
                Path::new("/unused-test-keys"),
                &DeviceSerial::parse("1234567".into()).unwrap(),
                Arc::new(AtomicBool::new(false)),
            );
            assert!(!physical.emulator);
            assert_eq!(
                qconn_args(&physical.serial, "32", physical.emulator)[4],
                "/sbin/busybox"
            );
        }
        #[test]
        fn qconn_commands_preserve_physical_and_emulator_fixed_endpoints() {
            assert_eq!(
                qconn_args("physical", "32", false),
                [
                    "-s",
                    "physical",
                    "shell",
                    "-T",
                    "/sbin/busybox",
                    "timeout",
                    "-t",
                    "32",
                    "/sbin/busybox",
                    "nc",
                    "-w",
                    "1",
                    "172.16.100.22",
                    "8000"
                ]
            );
            assert_eq!(
                qconn_args("emulator-5588", "32", true),
                [
                    "-s",
                    "emulator-5588",
                    "shell",
                    "-T",
                    "/system/bin/toybox",
                    "nc",
                    "-w",
                    "5",
                    "172.16.100.22",
                    "8000"
                ]
            );
        }
        #[test]
        fn physical_native_transport_routes_progress_and_debug_to_the_existing_logger() {
            let mut transport = NativeTransport {
                serial: "logger-fixture-no-usb".into(),
                emulator: false,
                keys: PathBuf::new(),
                cancelled: Arc::new(AtomicBool::new(false)),
            };
            // These trait calls must not initialize ADB or open any transport.
            transport.recovery_progress("native-transport-wiring-progress-306");
            transport.recovery_diagnostic("DEBUG", "native-transport-wiring-debug-306");
            let entries = crate::utils::logger::get_log();
            assert!(entries.iter().any(|entry| entry.level == "info"
                && entry.message == "Cluster recovery: native-transport-wiring-progress-306"));
            assert!(entries.iter().any(|entry| entry.level == "debug"
                && entry.message == "native-transport-wiring-debug-306"));
        }
    }
}
#[cfg(all(feature = "desktop", target_os = "macos", voboost_native_adb))]
pub(crate) use native::NativeTransport;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_resume_accepts_only_same_provision_identity_without_removal_authority() {
        let identity = cluster_pairing::Identity {
            qnx_public_key: "01".repeat(32),
            pair_id: "02".repeat(32),
            authority_epoch: "03".repeat(32),
        };
        let bytes=serde_json::to_vec(&serde_json::json!({"schemaVersion":1,"state":"not-requested",
            "qnxPublicKey":identity.qnx_public_key,"pairId":identity.pair_id,"authorityEpoch":identity.authority_epoch})).unwrap();
        let authority =
            crate::cluster_uninstall::Export::parse_before_admission(&bytes, &identity).unwrap();
        validate_install_resume(&authority, &identity, &"04".repeat(32), &"05".repeat(32)).unwrap();
        assert!(authority.uninstall_request().is_err());
        let mut changed = authority.clone();
        changed.pair_id = Some("06".repeat(32));
        assert!(
            validate_install_resume(&changed, &identity, &"04".repeat(32), &"05".repeat(32))
                .is_err()
        );
        let mut changed = authority.clone();
        changed.request = Some(serde_json::json!({}));
        assert!(
            validate_install_resume(&changed, &identity, &"04".repeat(32), &"05".repeat(32))
                .is_err()
        );
        let mut changed = authority.clone();
        changed.release_manifest_sha256 = Some("04".repeat(32));
        assert!(
            validate_install_resume(&changed, &identity, &"04".repeat(32), &"05".repeat(32))
                .is_err()
        );
        let mut changed = authority;
        changed.state = "pending".into();
        assert!(
            validate_install_resume(&changed, &identity, &"04".repeat(32), &"05".repeat(32))
                .is_err()
        );
    }

    #[test]
    fn recovery_finalizer_upgrades_only_verified_original_and_keeps_request() {
        use std::collections::BTreeMap;
        struct Files {
            entries: BTreeMap<String, Vec<u8>>,
            renames: usize,
            reject_rename: bool,
        }
        impl Transport for Files {
            fn read(&mut self, path: &str, maximum: usize) -> Result<Vec<u8>, String> {
                let value = self.entries.get(path).ok_or("absent")?;
                if value.len() > maximum {
                    return Err("read exceeds bound".into());
                }
                Ok(value.clone())
            }
            fn probe_absent(&mut self, path: &str) -> Result<bool, String> {
                Ok(!self.entries.contains_key(path))
            }
            fn upload(&mut self, path: &str, bytes: &[u8], _: u32) -> Result<(), String> {
                if self.entries.contains_key(path) {
                    return Err("exclusive collision".into());
                }
                self.entries.insert(path.into(), bytes.to_vec());
                Ok(())
            }
            fn rename(&mut self, from: &str, to: &str) -> Result<(), String> {
                if self.reject_rename {
                    return Err("rename rejected".into());
                }
                let bytes = self.entries.remove(from).ok_or("stage absent")?;
                self.entries.insert(to.into(), bytes);
                self.renames += 1;
                Ok(())
            }
            fn launch(&mut self, _: &str, _: &[&str]) -> Result<(), String> {
                panic!("staging must not launch")
            }
            fn launch_receipt(&mut self, _: &str, _: &[&str]) -> Result<Vec<u8>, String> {
                panic!("staging must not launch")
            }
        }
        let material = OfflineMaterial {
            helper: "/var/voboost-finalize-originaltx/helper".into(),
            path: "/var/voboost-finalize-originaltx/input.json".into(),
            helper_bytes: b"verified observer308".to_vec(),
            input_bytes: b"original transaction and challenge".to_vec(),
        };
        let predecessor = RecoveryHelperPredecessor(b"verified original298".to_vec());
        let initial = BTreeMap::from([
            (material.helper.clone(), predecessor.0.clone()),
            (material.path.clone(), material.input_bytes.clone()),
            (
                "/var/voboost/boot.json".into(),
                b"original pair epoch keys product298".to_vec(),
            ),
        ]);
        for case in 0..5 {
            let mut files = Files {
                entries: initial.clone(),
                renames: 0,
                reject_rename: case == 4,
            };
            if case == 1 {
                files
                    .entries
                    .insert(material.helper.clone(), b"foreign helper".to_vec());
            }
            if case == 2 {
                files
                    .entries
                    .insert(material.path.clone(), b"foreign input".to_vec());
            }
            let result = stage_offline(
                &mut files,
                &material,
                if case == 3 { None } else { Some(&predecessor) },
            );
            assert_eq!(
                files.entries["/var/voboost/boot.json"],
                initial["/var/voboost/boot.json"]
            );
            if case == 0 {
                result.unwrap();
                assert_eq!(files.renames, 1);
                assert_eq!(files.entries[&material.helper], material.helper_bytes);
                assert_eq!(files.entries[&material.path], material.input_bytes);
            } else {
                assert!(result.is_err());
                assert_eq!(files.renames, 0);
                assert_ne!(files.entries[&material.helper], material.helper_bytes);
                if case == 4 {
                    files.reject_rename = false;
                    stage_offline(&mut files, &material, Some(&predecessor)).unwrap();
                    assert_eq!(files.entries[&material.helper], material.helper_bytes);
                }
            }
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn full_bootstrap_resumes_after_bootfile_commit_with_same_signed_authority() {
        use crate::product_core::{Abi, Activation, Artifact, DirectoryArtifactSource, Manifest};
        use ed25519_dalek::{Signer, SigningKey};
        use sha2::{Digest, Sha256};
        use std::fs;
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("bootstrap-resume-test-{}", nonce().unwrap()));
        use std::os::unix::fs::PermissionsExt;
        fs::create_dir(&root).unwrap();
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        let source = root.join("product");
        fs::create_dir(&source).unwrap();
        // Real inert KZBF bytes, matching the contract's tiny indexed pack fixture.
        fn word(bytes: &mut Vec<u8>, value: usize) {
            bytes.extend_from_slice(&(value as u32).to_le_bytes());
        }
        fn text(bytes: &mut Vec<u8>, value: &str) {
            bytes.extend_from_slice(value.as_bytes());
            bytes.push(0);
        }
        let mut payloads = vec![vec![0; 4]; 7];
        payloads[1].clear();
        word(&mut payloads[1], 1);
        text(&mut payloads[1], "Kanzi.ResourceDictionary");
        payloads[5].clear();
        word(&mut payloads[5], 2);
        text(&mut payloads[5], "title");
        text(&mut payloads[5], "res-text:///Value %1");
        payloads[6] = vec![0; 16];
        for value in [1, 0, 1] {
            word(&mut payloads[6], value);
        }
        let mut pack = b"KZBF".to_vec();
        for value in [3, 20] {
            word(&mut pack, value);
        }
        pack.extend_from_slice(b"voboost-localization");
        word(&mut pack, 7);
        for name in [
            "/$message_types",
            "/$metaclass_dictionary",
            "/$plugins",
            "/$property_dictionary",
            "/$property_types",
            "/$strings",
            "/Locales/voboost-ru-gauge",
        ] {
            text(&mut pack, name);
        }
        word(&mut pack, 7);
        let mut offset = (pack.len() + 7 * 24 + 3) & !3;
        for (index, bytes) in payloads.iter().enumerate() {
            for value in [
                index,
                if index == 6 { 0 } else { u32::MAX as usize },
                offset,
                bytes.len(),
                0,
                bytes.len(),
            ] {
                word(&mut pack, value);
            }
            offset = (offset + bytes.len() + 3) & !3;
        }
        for bytes in payloads {
            pack.resize((pack.len() + 3) & !3, 0);
            pack.extend_from_slice(&bytes);
        }
        let ledger = canonical(&serde_json::json!({
            "schemaVersion": 1, "owner": "i18n-ru", "targetProcess": "gauge",
            "format": "KZBF-v3-indexed", "locale": "voboost-ru-gauge",
            "compatibilitySchema": 1,
            "resources": [{"key": "title", "type": "string", "source": "en", "format": ["%1"]}],
            "expectedReadback": {"title": "res-text:///Value %1"},
            "engineAdmission": "unverified", "englishKeys": 1, "retainedRussian": 0,
            "englishFallback": 1, "translated": 0, "hanFallback": 0,
            "stockRussianCoversEnglish": false
        }))
        .unwrap();
        voboost_contract_core::resource_pack::inspect(&pack, &ledger).unwrap();
        let resources = std::collections::BTreeMap::from([
            ("qnx-resource-i18n-ru-gauge.kzb".to_string(), pack),
            ("qnx-resource-i18n-ru-gauge.json".to_string(), ledger),
        ]);
        let mut manifest = Manifest::parse(include_bytes!(
            "../../../voboost/release/fixtures/voboost/valid/minimal.json"
        ))
        .unwrap();
        for (role, name) in [
            (
                ArtifactRole::QnxResourcePack,
                "qnx-resource-i18n-ru-gauge.kzb",
            ),
            (
                ArtifactRole::QnxResourceLedger,
                "qnx-resource-i18n-ru-gauge.json",
            ),
        ] {
            manifest.artifacts.push(Artifact {
                role,
                file: name.into(),
                size: 1,
                sha256: "0".repeat(64),
                activation: Activation::AgentGeneration,
                package_name: None,
                version_code: None,
                certificate_sha256: None,
                abi: Some(Abi::QnxAarch64),
                resource: None,
            });
        }
        for artifact in &mut manifest.artifacts {
            let bytes = resources
                .get(&artifact.file)
                .cloned()
                .unwrap_or_else(|| format!("fixture:{}", artifact.file).into_bytes());
            fs::write(source.join(&artifact.file), &bytes).unwrap();
            artifact.size = bytes.len() as u64;
            artifact.sha256 = hex::encode(Sha256::digest(&bytes));
        }
        let manifest_bytes = canonical(&manifest).unwrap();
        let release_key = SigningKey::from_bytes(&[41; 32]);
        fs::write(source.join("voboost.json"), &manifest_bytes).unwrap();
        fs::write(
            source.join("voboost.json.sig"),
            release_key.sign(&manifest_bytes).to_bytes(),
        )
        .unwrap();
        let observer_source = root.join("observer");
        fs::create_dir(&observer_source).unwrap();
        for artifact in &manifest.artifacts {
            fs::write(
                observer_source.join(&artifact.file),
                fs::read(source.join(&artifact.file)).unwrap(),
            )
            .unwrap();
        }
        let observer_catalog = b"newer observer catalog fixture";
        fs::write(observer_source.join("agents.json"), observer_catalog).unwrap();
        let newer_helper = b"newer verified native helper fixture";
        fs::write(observer_source.join("voboost-cluster-daemon"), newer_helper).unwrap();
        let helper_entry = manifest
            .artifacts
            .iter_mut()
            .find(|a| a.file == "voboost-cluster-daemon")
            .unwrap();
        helper_entry.size = newer_helper.len() as u64;
        helper_entry.sha256 = hex::encode(Sha256::digest(newer_helper));
        let catalog_entry = manifest
            .artifacts
            .iter_mut()
            .find(|a| a.file == "agents.json")
            .unwrap();
        catalog_entry.size = observer_catalog.len() as u64;
        catalog_entry.sha256 = hex::encode(Sha256::digest(observer_catalog));
        manifest.release_identity = "1.0.0-beta2".into();
        let observer_manifest = canonical(&manifest).unwrap();
        fs::write(observer_source.join("voboost.json"), &observer_manifest).unwrap();
        fs::write(
            observer_source.join("voboost.json.sig"),
            release_key.sign(&observer_manifest).to_bytes(),
        )
        .unwrap();
        let observer = VerifiedProduct::open(
            DirectoryArtifactSource::new(observer_source).unwrap(),
            release_key.verifying_key().as_bytes(),
        )
        .unwrap();
        let product = VerifiedProduct::open(
            DirectoryArtifactSource::new(source).unwrap(),
            release_key.verifying_key().as_bytes(),
        )
        .unwrap();
        assert_ne!(
            observer.install_transaction_id(),
            product.install_transaction_id()
        );
        assert_ne!(
            observer.identity("agents.json").unwrap(),
            product.identity("agents.json").unwrap()
        );
        struct Fake {
            files: std::collections::BTreeMap<String, Vec<u8>>,
            interrupt: bool,
            interrupt_release_transfer: bool,
            lose_launch_ack: bool,
            product: String,
            catalog: String,
            install_count: usize,
            observed_build_id: String,
            phases: Vec<&'static str>,
            resources: std::collections::BTreeMap<String, Vec<u8>>,
            android_provisioned: std::rc::Rc<std::cell::Cell<bool>>,
        }
        impl Transport for Fake {
            fn protect_bootstrap_staging(&mut self) -> Result<(), String> {
                Ok(())
            }
            fn recovery_progress(&mut self, phase: &'static str) {
                self.phases.push(phase);
            }
            fn remove_owned_file(&mut self, path: &str) -> Result<(), String> {
                self.files
                    .remove(path)
                    .ok_or("owned file absent".into())
                    .map(|_| ())
            }
            fn probe_absent(&mut self, path: &str) -> Result<bool, String> {
                Ok(!self.files.contains_key(path))
            }
            fn read(&mut self, path: &str, _: usize) -> Result<Vec<u8>, String> {
                self.files.get(path).cloned().ok_or("absent".into())
            }
            fn upload(&mut self, path: &str, bytes: &[u8], mode: u32) -> Result<(), String> {
                if path.starts_with("/var/voboost-bootstrap-") {
                    assert_eq!(mode, 0o700);
                } else if path.starts_with("/var/") && !path.contains("/source/") {
                    assert!(
                        self.android_provisioned.get(),
                        "Android authority must precede native writes"
                    );
                }
                if path.contains("/source/") {
                    assert_eq!(mode, 0o600);
                    if self.interrupt_release_transfer && path.ends_with("/voboost.json") {
                        return Err("injected release transfer failure".into());
                    }
                }
                if path.ends_with("/qnx-signing.seed") && self.interrupt {
                    self.interrupt = false;
                    assert!(self.files.contains_key("/var/voboost/boot.json"));
                    return Err("injected interruption after bootfile commit".into());
                }
                if self.files.contains_key(path) {
                    return Err("exclusive upload collision".into());
                }
                self.files.insert(path.into(), bytes.to_vec());
                Ok(())
            }
            fn rename(&mut self, _: &str, _: &str) -> Result<(), String> {
                panic!("unexpected rename")
            }
            fn launch_receipt(&mut self, _: &str, argv: &[&str]) -> Result<Vec<u8>, String> {
                match argv[1] {
                    "observe-recover" | "repair-mode" => {
                        if argv[1] == "repair-mode" {
                            assert_eq!(self.install_count, 1);
                            self.files.insert("mode-repaired".into(), vec![1]);
                        }
                        let input: serde_json::Value =
                            serde_json::from_slice(&self.files[argv[2]]).unwrap();
                        if self.install_count != 0
                            && (input["releaseManifestSha256"] != self.product
                                || input["catalogSha256"] != self.catalog)
                        {
                            return Err("native recovery signed product differs".into());
                        }
                        let state = if self.install_count == 0 {
                            "partial-original"
                        } else {
                            "installed-managed"
                        };
                        Ok(format!("{{\"schemaVersion\":1,\"kind\":\"bootstrap-recovery-observation\",\"transactionId\":{},\"challenge\":{},\"pairId\":{},\"authorityEpoch\":{},\"releaseManifestSha256\":{},\"catalogSha256\":{},\"state\":\"{state}\"}}\n", input["transactionId"], input["challenge"], input["pairId"], input["authorityEpoch"], input["releaseManifestSha256"], input["catalogSha256"]).into_bytes())
                    }
                    "restore-offline" => {
                        let input: serde_json::Value =
                            serde_json::from_slice(&self.files[argv[2]]).unwrap();
                        let config: serde_json::Value =
                            serde_json::from_slice(&self.files["/var/voboost/boot.json"]).unwrap();
                        let key: [u8; 32] =
                            hex::decode(config["androidPublicKey"].as_str().unwrap())
                                .unwrap()
                                .try_into()
                                .unwrap();
                        let request = voboost_contract_core::cluster::Request::verify(
                            &hex::decode(input["request"].as_str().unwrap()).unwrap(),
                            &ed25519_dalek::VerifyingKey::from_bytes(&key).unwrap(),
                        )
                        .unwrap();
                        assert_eq!(
                            request.transaction_id,
                            input["observation"]["transactionId"]
                        );
                        assert_eq!(request.challenge, input["observation"]["challenge"]);
                        assert_eq!(
                            request.release_manifest_sha256.as_ref(),
                            Some(&self.product)
                        );
                        assert_eq!(request.catalog_sha256, self.catalog);
                        assert_eq!(
                            request.release_manifest_sha256.as_deref(),
                            input["observation"]["releaseManifestSha256"].as_str(),
                        );
                        assert_eq!(
                            request.catalog_sha256,
                            input["observation"]["catalogSha256"]
                        );
                        if self.files.remove("test-offline-handoff-busy").is_some() {
                            return Ok(serde_json::to_vec(&serde_json::json!({
                                "schemaVersion":1,"sequence":1,"timestamp":"2026-11-16T00:00:00Z",
                                "source":{"kind":"qnx","id":"native:1"},"level":"error",
                                "component":"native-entry","message":"native shutdown handoff deadline; authority retained",
                                "fields":{}
                            })).unwrap());
                        }
                        Ok(self.files["test-offline-preparation"].clone())
                    }
                    "prepare-stage" => {
                        let mut report = stage(argv[2]);
                        report.expected_build_ids[0].build_id = self.observed_build_id.clone();
                        report.existing_bootfile =
                            self.files.contains_key("/var/voboost/boot.json");
                        let bytes = canonical(&report)?;
                        self.files.insert(report.prepare_report_file, bytes.clone());
                        if self.lose_launch_ack {
                            Err("prepare receipt response disconnected".into())
                        } else {
                            Ok(bytes)
                        }
                    }
                    "finish-install" => Ok(format!(
                        "{{\"schemaVersion\":1,\"transactionId\":\"{}\",\"stageAbsent\":true}}",
                        argv[2]
                    )
                    .into_bytes()),
                    _ => panic!("unexpected native command"),
                }
            }
            fn dispatch_reboot(&mut self) -> Result<(), String> {
                assert!(self.files.contains_key("mode-repaired"));
                self.files.insert("restart-requested".into(), vec![1]);
                Err("simulated transport disconnect".into())
            }
            fn launch(&mut self, _: &str, argv: &[&str]) -> Result<(), String> {
                assert_eq!(argv[1], "install");
                let input = voboost_contract_core::qnx_install::QnxIntegration::parse(
                    &self.files[argv[2]],
                )?;
                for (name, expected) in &self.resources {
                    let path = format!("{}/{name}", input.source_directory);
                    assert_eq!(
                        self.files.get(&path),
                        Some(expected),
                        "signed resource bytes must be uploaded before native install: {name}"
                    );
                }
                self.install_count += 1;
                let config: serde_json::Value =
                    serde_json::from_slice(&self.files["/var/voboost/boot.json"]).unwrap();
                let seed_path = format!(
                    "{}/qnx-signing.seed",
                    input.provision_directory.as_deref().unwrap()
                );
                let seed: [u8; 32] = self.files[&seed_path].as_slice().try_into().unwrap();
                let signer = SigningKey::from_bytes(&seed);
                let pair = config["pairId"].as_str().unwrap();
                let epoch = config["authorityEpoch"].as_str().unwrap();
                let challenge = &input.challenge;
                let transaction = &input.transaction_id;
                let desired = hex::encode(Sha256::digest(b"[]\n"));
                // Exact canonical native envelope field order, signed by original authority.
                let bytes = format!("{{\"schemaVersion\":1,\"pairId\":\"{pair}\",\"authorityEpoch\":\"{epoch}\",\"challenge\":\"{challenge}\",\"report\":{{\"schemaVersion\":2,\"domain\":\"cluster\",\"operation\":\"install\",\"phase\":\"install\",\"outcome\":\"pending\",\"transactionId\":\"{transaction}\",\"releaseManifestSha256\":\"{}\",\"catalogSha256\":\"{}\",\"generationId\":null,\"desiredRevision\":0,\"desiredSha256\":\"{desired}\",\"bootId\":null,\"daemonEpoch\":null,\"installedEvidence\":null}}}}\n", self.product, self.catalog).into_bytes();
                let mut transcript = b"VOBOOST_DOMAIN_OPERATION_V2\0".to_vec();
                transcript.extend_from_slice(&bytes);
                let mut envelope = (bytes.len() as u32).to_be_bytes().to_vec();
                envelope.extend_from_slice(&bytes);
                envelope.extend_from_slice(&signer.sign(&transcript).to_bytes());
                self.files.insert(input.receipt_file, envelope);
                if self.lose_launch_ack {
                    Err("install launch response disconnected".into())
                } else {
                    Ok(())
                }
            }
        }
        let profile = PairingProfile {
            root: "/var/voboost".into(),
            expected_executable: "/usr/bin/gauge".into(),
            expected_build_ids: vec![BuildIdentity {
                path: "/usr/bin/gauge".into(),
                build_id: GAUGE_BUILD_ID.into(),
            }],
            profile: voboost_contract_core::qnx_pairing::Applicability {
                chip: None,
                vehicle: None,
                powertrain: None,
                market: None,
                qnx_version: None,
            },
            host: "172.16.100.22".into(),
            port: 4433,
            listen_address: "172.16.100.22".into(),
        };
        let pairing = root.join("pairing");
        let android_provisioned = std::rc::Rc::new(std::cell::Cell::new(false));
        let mut fake = Fake {
            files: Default::default(),
            interrupt: true,
            interrupt_release_transfer: false,
            lose_launch_ack: false,
            product: product.install_transaction_id(),
            catalog: product.identity("agents.json").unwrap().1,
            install_count: 0,
            observed_build_id: GAUGE_BUILD_ID.into(),
            phases: Vec::new(),
            resources,
            android_provisioned: android_provisioned.clone(),
        };
        let interrupted_pairing = root.join("interrupted-release-transfer");
        fake.interrupt_release_transfer = true;
        let error = install(
            &product,
            &mut fake,
            &profile,
            &interrupted_pairing,
            None,
            |_| panic!("failed artifact transfer must precede Android provisioning"),
        )
        .err()
        .unwrap();
        assert_eq!(error, "injected release transfer failure");
        assert!(!interrupted_pairing.exists());
        assert!(!fake.files.contains_key("/var/voboost/boot.json"));
        fake.interrupt_release_transfer = false;
        fake.files.clear();
        fake.phases.clear();

        let fresh_pairing = root.join("fresh-pairing");
        fake.interrupt = false;
        install(&product, &mut fake, &profile, &fresh_pairing, None, |_| {
            android_provisioned.set(true);
            Ok(())
        })
        .unwrap();
        let (retained, _) =
            cluster_pairing::resume_with_identity(&profile, &fresh_pairing).unwrap();
        assert_eq!(
            fs::read(retained.native_config).unwrap(),
            fake.files["/var/voboost/boot.json"]
        );
        fake.files.clear();
        fake.phases.clear();
        fake.install_count = 0;
        fake.interrupt = true;
        android_provisioned.set(false);

        let first = install(&product, &mut fake, &profile, &pairing, None, |_| {
            android_provisioned.set(true);
            Ok(())
        });
        assert_eq!(
            first.err().unwrap(),
            "injected interruption after bootfile commit"
        );
        assert_eq!(fake.install_count, 0);
        let original = fake.files["/var/voboost/boot.json"].clone();
        let config: serde_json::Value = serde_json::from_slice(&original).unwrap();
        let export = crate::cluster_uninstall::Export::parse(&serde_json::to_vec(&serde_json::json!({
            "schemaVersion":1,"state":"pending","pairId":config["pairId"],"authorityEpoch":config["authorityEpoch"],"qnxPublicKey":config["qnxPublicKey"],
            "releaseManifestSha256":fake.product,"catalogSha256":fake.catalog,
            "request":{"schemaVersion":1,"domain":"cluster","kind":"uninstall","pairId":config["pairId"],"authorityEpoch":config["authorityEpoch"],"releaseManifestSha256":fake.product,"catalogSha256":fake.catalog,"transactionId":"6".repeat(64),"challenge":"7".repeat(64),"closureSha256":"0".repeat(64),"desiredRevision":0,"desiredSha256":voboost_contract_core::cluster::desired_digest(&[]).unwrap()}
        })).unwrap()).unwrap();
        let files_before = fake.files.clone();
        let error = recover_uninstall(
            &observer,
            &observer,
            None,
            &mut fake,
            &profile,
            &pairing,
            &export,
            None,
            |_| panic!("different packaged product must not provision"),
            || panic!("different packaged product must not continue a partial bootstrap"),
            |_| panic!("partial bootstrap must not retain an absence receipt"),
            |_| panic!("partial bootstrap must not accept absence"),
        )
        .unwrap_err();
        assert!(error.contains("requires the exact original installer"));
        assert_eq!(fake.install_count, 0);
        assert_eq!(fake.files, files_before);
        android_provisioned.set(false);
        fake.observed_build_id = "aabbccdd".into();
        let changed_identity = install(
            &product,
            &mut fake,
            &profile,
            &pairing,
            Some(&export),
            |_| panic!("changed native identity must not provision Android authority"),
        );
        assert_eq!(
            changed_identity.err().unwrap(),
            "observed executable differs from retained transaction identity"
        );
        assert_eq!(
            fake.install_count, 0,
            "changed identity must not launch install"
        );
        assert!(!fake.files.keys().any(|path| path.contains("/provision/")));
        assert_eq!(fake.files["/var/voboost/boot.json"], original);
        assert_eq!(fs::read(pairing.join("config.json")).unwrap(), original);
        fake.observed_build_id = GAUGE_BUILD_ID.into();
        fake.lose_launch_ack = true;
        let result = install(
            &product,
            &mut fake,
            &profile,
            &pairing,
            Some(&export),
            |retained| {
                assert_eq!(fs::read(&retained.native_config).unwrap(), original);
                android_provisioned.set(true);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(result.release_manifest_sha256, fake.product);
        assert_eq!(fake.files["/var/voboost/boot.json"], original);
        assert_eq!(
            fake.install_count, 1,
            "lost launcher replies must not replay native install"
        );
        assert!(
            pairing.exists(),
            "recovery retains original authority for pending uninstall"
        );
        assert!(fake.phases.ends_with(&[
            "transferring Cluster release artifacts",
            "provisioning Cluster pairing on Android",
        ]));
        fake.phases.clear();
        let error = recover_uninstall(
            &observer,
            &observer,
            None,
            &mut fake,
            &profile,
            &pairing,
            &export,
            None,
            |_| panic!("installed native state must not reprovision"),
            || {
                crate::cluster_uninstall::Export::parse(&serde_json::to_vec(&serde_json::json!({
                "schemaVersion":1,"state":"restored","pairId":config["pairId"],
                "authorityEpoch":config["authorityEpoch"],"qnxPublicKey":config["qnxPublicKey"],
                "releaseManifestSha256":export.release_manifest_sha256,
                "catalogSha256":export.catalog_sha256,
                "request":{"transactionId":"6".repeat(64),"challenge":"8".repeat(64)}
            })).unwrap())
            },
            |_| panic!("foreign root authority must not retain a receipt"),
            |_| panic!("foreign root authority must not accept absence"),
        )
        .unwrap_err();
        assert!(error.contains("root authority changed"));
        assert_eq!(fake.install_count, 1, "lost ACK path must not reinstall");
        assert!(
            !fake.files.contains_key("restart-requested"),
            "foreign authority must fail before reboot"
        );
        assert_eq!(fake.phases.len(), 1);
        assert!(fake.phases[0].starts_with("installed native startup observed"));
        let mut online_restored = export.clone();
        online_restored.state = "restored".into();
        let mut exports = 0;
        let error = recover_uninstall(
            &observer,
            &observer,
            None,
            &mut fake,
            &profile,
            &pairing,
            &export,
            None,
            |_| panic!("installed native state must not reprovision"),
            || {
                exports += 1;
                if exports == 1 {
                    Ok(online_restored.clone())
                } else {
                    Err("fixture stopped before finalization".into())
                }
            },
            |_| panic!("fixture must stop before retaining a receipt"),
            |_| panic!("fixture must stop before accepting absence"),
        )
        .unwrap_err();
        assert_eq!(error, "fixture stopped before finalization");
        assert_eq!(exports, 2);
        assert_eq!(fake.install_count, 1);
        // Crash after native purge but before final import: signed provisional
        // resumes without reopening native boot.json or reconstructing pairing.
        use voboost_contract_core::{catalog::Domain, domain_operation::*};
        let pending = export.clone();
        let request = pending.uninstall_request().unwrap();
        let native_seed: [u8; 32] = fs::read(pairing.join("native/qnx-signing.seed"))
            .unwrap()
            .try_into()
            .unwrap();
        let signed = AuthenticatedReport {
            schema_version: 1,
            pair_id: request.pair_id.clone(),
            authority_epoch: request.authority_epoch.clone(),
            challenge: request.challenge.clone(),
            report: DomainOperationReport {
                schema_version: 2,
                domain: Domain::Cluster,
                operation: Operation::Uninstall,
                phase: Phase::Complete,
                outcome: Outcome::Completed,
                transaction_id: request.transaction_id.clone(),
                release_manifest_sha256: request.release_manifest_sha256.clone().unwrap(),
                catalog_sha256: request.catalog_sha256.clone(),
                generation_id: None,
                desired_revision: 0,
                desired_sha256: voboost_contract_core::cluster::desired_digest(&[]).unwrap(),
                boot_id: None,
                daemon_epoch: None,
                installed_evidence: Some(InstalledEvidence::QnxAbsence {
                    startup: AbsenceStartup {
                        path: "/scripts/startup_cluster.sh".into(),
                        original_sha256: STARTUP_SHA.into(),
                        restored_sha256: STARTUP_SHA.into(),
                    },
                    checks: AbsenceChecks {
                        daemon_process_absent: true,
                        autostart_removed: true,
                        native_payload_absent: true,
                        persistent_state_absent: true,
                    },
                    proof_sha256: "a".repeat(64),
                }),
            },
        }
        .sign(&ed25519_dalek::SigningKey::from_bytes(&native_seed))
        .unwrap();
        let mut accepted = false;
        // A signed newer helper must finalize the ORIGINAL request, not reopen
        // the old product helper which caused the original native failure.
        let final_directory = format!("/var/voboost-finalize-{}", request.transaction_id);
        let final_helper = format!("{final_directory}/helper");
        let final_input = format!("{final_directory}/input.json");
        let final_input_bytes = canonical(&FinalizeInput {
            schema_version: 1,
            bootfile: "/var/voboost/boot.json",
            transaction_id: &request.transaction_id,
            challenge: &request.challenge,
            receipt_file: &format!("{final_directory}/receipt.bin"),
        })
        .unwrap();
        let mut final_transport = FinalizationTransport {
            files: [
                (
                    final_helper.clone(),
                    artifact(&product, "voboost-cluster-daemon").unwrap(),
                ),
                (final_input.clone(), final_input_bytes.clone()),
            ]
            .into(),
            receipts: [
                native_finalization_error(CLEAN_BOOT_REQUIRED),
                native_finalization_error(SUPERVISOR_BOOT_REQUIRED),
                native_finalization_error(SUPERVISOR_BOOT_REQUIRED),
                signed.clone(),
                format!(
                    "{{\"schemaVersion\":1,\"transactionId\":\"{}\",\"stageAbsent\":true}}",
                    request.transaction_id
                )
                .into_bytes(),
            ]
            .into(),
            ..Default::default()
        };
        let verified_original_helper = RecoveryHelperPredecessor::verified(&product).unwrap();
        let finalized = finalize_uninstall_mode(
            &observer,
            &mut final_transport,
            &pending,
            None,
            |bytes| {
                assert_eq!(bytes, signed);
                Ok(())
            },
            |bytes| {
                assert_eq!(bytes, signed);
                Ok(())
            },
            true,
            Some(&verified_original_helper),
        )
        .unwrap();
        assert_eq!(finalized, signed);
        assert_eq!(
            final_transport.events,
            [
                "finalizer",
                "shutdown",
                "finalizer",
                "shutdown",
                "finalizer",
                "finalizer",
                "finalizer",
            ]
        );
        assert_eq!(final_transport.files[&final_helper], newer_helper);
        assert_eq!(final_transport.files[&final_input], final_input_bytes);
        assert_eq!(
            pending.release_manifest_sha256,
            export.release_manifest_sha256
        );
        // A separately verified executable predecessor may differ from the
        // original product, while the signed request remains original298.
        let supplied_predecessor =
            RecoveryHelperPredecessor(b"fixture-signed-predecessor308".to_vec());
        final_transport
            .files
            .insert(final_helper.clone(), supplied_predecessor.0.clone());
        final_transport.receipts = [
            signed.clone(),
            format!(
                "{{\"schemaVersion\":1,\"transactionId\":\"{}\",\"stageAbsent\":true}}",
                request.transaction_id
            )
            .into_bytes(),
        ]
        .into();
        final_transport.absence.push_back(Ok(false));
        let original_authority = pending.clone();
        let supplied_finalized = recover_uninstall(
            &product,
            &observer,
            Some(&supplied_predecessor),
            &mut final_transport,
            &profile,
            &pairing,
            &pending,
            Some(&signed),
            |_| panic!("retained receipt must not provision"),
            || panic!("retained receipt must not export"),
            |bytes| {
                assert_eq!(bytes, signed);
                Ok(())
            },
            |bytes| {
                assert_eq!(bytes, signed);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(supplied_finalized, signed);
        assert_eq!(final_transport.files[&final_helper], newer_helper);
        assert_eq!(final_transport.files[&final_input], final_input_bytes);
        assert_eq!(pending.pair_id, original_authority.pair_id);
        assert_eq!(pending.authority_epoch, original_authority.authority_epoch);
        assert_eq!(
            pending.release_manifest_sha256,
            original_authority.release_manifest_sha256
        );
        final_transport.receipts = [
            signed.clone(),
            format!(
                "{{\"schemaVersion\":1,\"transactionId\":\"{}\",\"stageAbsent\":true}}",
                request.transaction_id
            )
            .into_bytes(),
        ]
        .into();
        final_transport.events.clear();
        let resumed_finalized = recover_uninstall(
            &product,
            &observer,
            Some(&supplied_predecessor),
            &mut final_transport,
            &profile,
            &pairing,
            &pending,
            None,
            |_| panic!("retained finalizer must not reprovision"),
            || Ok(pending.clone()),
            |bytes| {
                assert_eq!(bytes, signed);
                Ok(())
            },
            |bytes| {
                assert_eq!(bytes, signed);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(resumed_finalized, signed);
        assert!(!final_transport.events.contains(&"shutdown"));

        let result = recover_uninstall(
            &observer,
            &observer,
            None,
            &mut fake,
            &profile,
            &pairing,
            &pending,
            Some(&signed),
            |_| panic!("provisional resume must not reprovision"),
            || panic!("provisional resume must not observe/export"),
            |_| panic!("already retained provisional must not be duplicated"),
            |bytes| {
                assert_eq!(bytes, signed);
                accepted = true;
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(result, signed);
        assert!(accepted);
        assert_eq!(pending.state, "pending");
        assert!(!fake.files.contains_key("restart-requested"));
        let key = ed25519_dalek::SigningKey::from_bytes(&native_seed);
        let mut preparation = AuthenticatedReport::verify(
            &signed,
            &key.verifying_key(),
            &request.pair_id,
            &request.authority_epoch,
            &request.challenge,
            &request.transaction_id,
            request.release_manifest_sha256.as_deref().unwrap(),
        )
        .unwrap();
        preparation.report.phase = Phase::Uninstall;
        preparation.report.outcome = Outcome::ReloadRequired;
        preparation.report.boot_id = Some("original-boot".into());
        preparation.report.daemon_epoch = Some("b".repeat(64));
        preparation.report.installed_evidence = Some(InstalledEvidence::QnxRestored {
            startup: AbsenceStartup {
                path: "/scripts/startup_cluster.sh".into(),
                original_sha256: STARTUP_SHA.into(),
                restored_sha256: STARTUP_SHA.into(),
            },
            restore_fence_sha256: voboost_contract_core::hash(
                &voboost_contract_core::ascii_json(&request.transaction_id).unwrap(),
            ),
            resident_restore: ResidentRestore::ReloadRequired,
            reason: "reboot required".into(),
        });
        let material = offline_material(&observer, &profile, &pairing, &pending).unwrap();
        assert!(material.input_bytes.len() <= 4096);
        let unknown_helper = b"unknown retained helper".to_vec();
        fake.files
            .insert(material.helper.clone(), unknown_helper.clone());
        fake.files
            .insert(material.path.clone(), material.input_bytes.clone());
        let error = restore_offline(&observer, None, &mut fake, &profile, &pairing, &pending)
            .err()
            .expect("offline restore must reject unrelated evidence");
        assert!(error.contains("retained offline helper differs"));
        assert_eq!(fake.files.remove(&material.helper), Some(unknown_helper));
        assert_eq!(fake.files[&material.path], material.input_bytes);

        let mut foreign_preparation = preparation.clone();
        foreign_preparation.report.release_manifest_sha256 = observer.install_transaction_id();
        fake.files.insert(
            "test-offline-preparation".into(),
            foreign_preparation.sign(&key).unwrap(),
        );
        let error = restore_offline(&observer, None, &mut fake, &profile, &pairing, &pending)
            .err()
            .expect("offline restore must reject unrelated evidence");
        assert!(error.contains("signed preparation rejected"));
        fake.files.insert(
            "test-offline-preparation".into(),
            preparation.sign(&key).unwrap(),
        );
        fake.files
            .insert("test-offline-handoff-busy".into(), Vec::new());
        let restored =
            restore_offline(&observer, None, &mut fake, &profile, &pairing, &pending).unwrap();
        assert!(!fake.files.contains_key("test-offline-handoff-busy"));
        assert_eq!(restored.state, "restored");
        assert_eq!(pending.state, "pending");
        assert_eq!(fake.files["/var/voboost/boot.json"], original);
        assert!(!fake.files.contains_key(&material.helper));
        assert!(!fake.files.contains_key(&material.path));
        // Lost preparation leaves deterministic files which a later restored
        // classification retires without needing live native RAM identity.
        fake.files
            .insert(material.helper.clone(), material.helper_bytes.clone());
        fake.files
            .insert(material.path.clone(), material.input_bytes.clone());
        retire_offline(&mut fake, &material).unwrap();
        assert!(!fake.files.contains_key(&material.helper));
        assert!(!fake.files.contains_key(&material.path));
        fake.files.insert("test-offline-preparation".into(), serde_json::to_vec(&serde_json::json!({"schemaVersion":1,"sequence":1,"timestamp":"2026-10-28T00:00:00.000Z","source":{"kind":"qnx","id":"native:1"},"level":"error","component":"native-entry","message":"per-boot RAM object is not prepared","fields":{}})).unwrap());
        let error = restore_offline(&observer, None, &mut fake, &profile, &pairing, &pending)
            .err()
            .unwrap();
        assert!(error.contains("Cluster restore-offline signed preparation rejected"));
        assert!(error.contains("kind=NativeFailure"));
        assert!(error.contains("nativeReason=per-boot RAM object is not prepared"));
        assert!(!error.contains(request.challenge.as_str()));
        retire_offline(&mut fake, &material).unwrap();
        assert!(pairing.exists());
    }

    #[test]
    fn recovery_rejects_changed_product_catalog_and_request() {
        let product = "1".repeat(64);
        let catalog = "2".repeat(64);
        let pair = "3".repeat(64);
        let epoch = "4".repeat(64);
        let mut value = serde_json::json!({
            "schemaVersion":1,"state":"pending", "qnxPublicKey":"5".repeat(64),
            "pairId":pair,"authorityEpoch":epoch,"releaseManifestSha256":product,"catalogSha256":catalog,
            "request":{"schemaVersion":1,"domain":"cluster","kind":"uninstall","pairId":pair,"authorityEpoch":epoch,"releaseManifestSha256":product,"catalogSha256":catalog,
            "transactionId":"6".repeat(64),"challenge":"7".repeat(64)}
        });
        let authority =
            crate::cluster_uninstall::Export::parse(&serde_json::to_vec(&value).unwrap()).unwrap();
        validate_recovery_product(&authority, &product, &catalog).unwrap();
        assert!(validate_recovery_product(&authority, &"8".repeat(64), &catalog).is_err());
        assert!(validate_recovery_product(&authority, &product, &"8".repeat(64)).is_err());
        value["request"]["authorityEpoch"] = serde_json::json!("9".repeat(64));
        let changed =
            crate::cluster_uninstall::Export::parse(&serde_json::to_vec(&value).unwrap()).unwrap();
        assert!(validate_recovery_product(&changed, &product, &catalog).is_err());
    }

    #[test]
    fn interrupted_bootfile_upload_resumes_only_original_authority() {
        let transaction = "1".repeat(64);
        let mut first = stage(&transaction);
        let original = b"original protected pairing configuration";
        let mut transport = FinalizationTransport::default();
        // First bootstrap publishes its authority, then the next upload is interrupted.
        publish_original_bootfile(&mut transport, &first, original, false).unwrap();
        transport.partial_upload = true;
        assert!(transport
            .upload(
                "/var/voboost-stage-first/provision/qnx-signing.seed",
                b"seed",
                0o600
            )
            .is_err());
        first.existing_bootfile = true;
        let bytes = canonical(&first).unwrap();
        assert!(Stage::parse(&bytes, &transaction).is_err());
        let resumed = Stage::parse_mode(&bytes, &transaction, true).unwrap();
        publish_original_bootfile(&mut transport, &resumed, original, true).unwrap();
        // A fresh exclusive stage can receive the same retained authority.
        transport
            .upload(
                "/var/voboost-stage-second/provision/qnx-signing.seed",
                b"seed",
                0o600,
            )
            .unwrap();
        assert_eq!(transport.files["/var/voboost/boot.json"], original);
        assert!(
            publish_original_bootfile(&mut transport, &resumed, b"other pairing", true).is_err()
        );
        assert!(publish_original_bootfile(&mut transport, &resumed, original, false).is_err());
        assert!(Stage::parse_mode(&bytes, &"2".repeat(64), true).is_err());
        first.existing_installation = true;
        assert!(Stage::parse_mode(&canonical(&first).unwrap(), &transaction, true).is_err());
    }

    #[test]
    fn prepare_output_reports_existing_authority_without_accepting_it() {
        let transaction = "1".repeat(64);
        for (bootfile, installation) in [(true, false), (false, true), (true, true)] {
            let mut value = stage(&transaction);
            value.existing_bootfile = bootfile;
            value.existing_installation = installation;
            assert_eq!(
                check_prepare_output(&canonical(&value).unwrap(), &transaction).unwrap_err(),
                "QNX pairing or installation already exists; preserve its authority and reconcile explicitly"
            );
        }
    }

    #[test]
    fn prepare_failure_preserves_native_reason_but_never_arbitrary_output() {
        assert!(check_prepare_output(b"", &"1".repeat(64)).is_ok());
        let failure = serde_json::to_vec(&serde_json::json!({
            "schemaVersion":1,"sequence":1,"timestamp":"2026-10-28T00:00:00.000Z",
            "source":{"kind":"qnx","id":"native:1"},"level":"error","component":"native-entry",
            "message":"OEM /var mount contract rejected","fields":{}
        }))
        .unwrap();
        assert_eq!(
            check_prepare_output(&failure, &"1".repeat(64)).unwrap_err(),
            "QNX prepare-stage failed: OEM /var mount contract rejected"
        );
        for output in [
            b"secret arbitrary output".as_slice(),
            b"Voboost native operation failed; no completion claimed: bad\nsecond line".as_slice(),
            b"Voboost native operation failed; no completion claimed: \xff".as_slice(),
        ] {
            assert_eq!(
                check_prepare_output(output, &"1".repeat(64)).unwrap_err(),
                "QNX prepare-stage returned unexpected diagnostic output"
            );
        }
        let oversized = format!(
            "Voboost native operation failed; no completion claimed: {}",
            "a".repeat(513)
        );
        assert_eq!(
            check_prepare_output(oversized.as_bytes(), &"1".repeat(64)).unwrap_err(),
            "QNX prepare-stage returned unexpected diagnostic output"
        );
    }
    #[derive(Default)]
    struct FinalizationTransport {
        files: std::collections::BTreeMap<String, Vec<u8>>,
        partial_upload: bool,
        unreadable: bool,
        receipts: std::collections::VecDeque<Vec<u8>>,
        unavailable_receipts: usize,
        reboot_acknowledged: bool,
        events: Vec<&'static str>,
        absence: std::collections::VecDeque<Result<bool, String>>,
        commands: Vec<(String, Vec<String>)>,
        diagnostics: Vec<String>,
    }
    impl Transport for FinalizationTransport {
        fn recovery_diagnostic(&mut self, _: &'static str, message: &str) {
            self.diagnostics.push(message.to_string());
        }
        fn remove_owned_file(&mut self, path: &str) -> Result<(), String> {
            self.files
                .remove(path)
                .map(|_| ())
                .ok_or_else(|| "not available".into())
        }
        fn probe_absent(&mut self, path: &str) -> Result<bool, String> {
            self.absence
                .pop_front()
                .unwrap_or_else(|| Ok(!self.files.contains_key(path)))
        }
        fn read(&mut self, path: &str, _: usize) -> Result<Vec<u8>, String> {
            if self.unreadable {
                return Err("read rejected".into());
            }
            self.files
                .get(path)
                .cloned()
                .ok_or_else(|| "not available".into())
        }
        fn upload(&mut self, path: &str, bytes: &[u8], _: u32) -> Result<(), String> {
            if self.files.contains_key(path) {
                return Err("exclusive file exists".into());
            }
            if self.partial_upload {
                self.partial_upload = false;
                self.files.insert(path.into(), bytes[..1].to_vec());
                return Err("upload disconnected".into());
            }
            self.files.insert(path.into(), bytes.to_vec());
            Ok(())
        }
        fn rename(&mut self, from: &str, to: &str) -> Result<(), String> {
            let bytes = self.files.remove(from).ok_or("temporary missing")?;
            self.files.insert(to.into(), bytes);
            Ok(())
        }
        fn launch(&mut self, _: &str, _: &[&str]) -> Result<(), String> {
            panic!("unexpected finite launch");
        }
        fn dispatch_reboot(&mut self) -> Result<(), String> {
            self.events.push("shutdown");
            if self.reboot_acknowledged {
                self.recovery_diagnostic(
                    "DEBUG",
                    "step=finalization.reboot QNX shutdown launch acknowledged",
                );
                Ok(())
            } else {
                Err("private transport details".into())
            }
        }
        fn launch_receipt(&mut self, executable: &str, argv: &[&str]) -> Result<Vec<u8>, String> {
            self.commands.push((
                executable.into(),
                argv.iter().map(|s| (*s).into()).collect(),
            ));
            self.events.push("finalizer");
            if self.unavailable_receipts > 0 {
                self.unavailable_receipts -= 1;
                return Err("no route to host".into());
            }
            self.receipts
                .pop_front()
                .ok_or_else(|| "not available".into())
        }
    }

    #[test]
    fn prepares_finalization_with_the_packaged_helper_and_retires_it() {
        let transaction = "a".repeat(64);
        let directory = format!("/var/voboost-finalize-{transaction}");
        let helper = format!("/var/voboost-observe-{transaction}");
        let mut transport = FinalizationTransport {
            receipts: [serde_json::to_vec(
                &serde_json::json!({"schemaVersion": 1, "directory": directory}),
            )
            .unwrap()]
            .into(),
            ..Default::default()
        };
        prepare_finalization_directory(&mut transport, &transaction, &directory, b"verified")
            .unwrap();
        assert_eq!(
            transport.commands,
            [(
                helper.clone(),
                vec![helper, "prepare-remove".into(), transaction]
            )]
        );
        assert!(transport.files.is_empty());
    }

    #[test]
    fn finalization_diagnostic_deduplicates_native_failures_without_changing_receipt() {
        let failure = serde_json::to_vec(&serde_json::json!({"schemaVersion":1,"sequence":1,"timestamp":"2026-10-28T00:00:00.000Z",
            "source":{"kind":"qnx","id":"native:1"},"level":"error","component":"native-entry","message":"QNX qtime bounds invalid","fields":{}})).unwrap();
        let signed = b"exact signed envelope bytes".to_vec();
        let mut transport = FinalizationTransport {
            receipts: [failure.clone(), failure, signed.clone()].into(),
            ..Default::default()
        };
        let result = finalization_receipt(
            &mut transport,
            "/var/helper",
            "/var/input",
            true,
            |bytes| {
                if bytes == signed {
                    Ok(())
                } else {
                    Err("rejected".into())
                }
            },
            Duration::from_secs(1),
        )
        .unwrap();
        assert_eq!(result, signed);
        assert_eq!(transport.diagnostics.len(), 2);
        assert!(transport.diagnostics[0].contains("kind=NativeFailure"));
        assert!(!transport
            .diagnostics
            .iter()
            .any(|line| line.contains("exact signed envelope bytes")));
    }

    #[test]
    fn bootstrap_retirement_retries_exact_command_after_lost_ack() {
        let transaction = "ab".repeat(32);
        let helper = format!("/var/voboost-bootstrap-{transaction}");
        let ack = format!(
            "{{\"schemaVersion\":1,\"transactionId\":\"{transaction}\",\"stageAbsent\":true}}\n"
        );
        let mut transport = FinalizationTransport {
            receipts: [b"connection reset".to_vec(), ack.into_bytes()].into(),
            ..Default::default()
        };
        finish_install(&mut transport, &helper, &transaction).unwrap();
        assert_eq!(
            transport.commands,
            vec![
                (
                    helper.clone(),
                    vec![helper.clone(), "finish-install".into(), transaction.clone()]
                ),
                (
                    helper.clone(),
                    vec![helper, "finish-install".into(), transaction]
                ),
            ]
        );
    }

    #[test]
    fn bootstrap_retirement_requires_matching_positive_ack() {
        let transaction = "ab".repeat(32);
        for ack in [
            "{}".to_string(),
            format!(
                "{{\"schemaVersion\":1,\"transactionId\":\"{transaction}\",\"stageAbsent\":false}}"
            ),
            format!(
                "{{\"schemaVersion\":1,\"transactionId\":\"{}\",\"stageAbsent\":true}}",
                "cd".repeat(32)
            ),
        ] {
            let mut transport = FinalizationTransport {
                receipts: [ack.into_bytes()].into(),
                ..Default::default()
            };
            assert!(finish_install(&mut transport, "/var/helper", &transaction).is_err());
            assert_eq!(transport.commands.len(), 3);
        }
    }

    #[test]
    fn lost_finish_ack_and_completed_retry_require_both_fresh_typed_absences() {
        let transaction = "01".repeat(32);
        for (observations, admitted) in [
            (vec![Ok(true), Ok(true)], true),
            (vec![Ok(true), Ok(false)], false),
            (vec![Ok(false)], false),
            (vec![Ok(true), Err("permission denied".into())], false),
            (vec![Err("EOF".into())], false),
        ] {
            let mut transport = FinalizationTransport {
                absence: observations.into(),
                ..Default::default()
            };
            assert_eq!(
                finish_or_absent(&mut transport, &transaction).is_ok(),
                admitted
            );
        }
    }

    #[test]
    fn unreadable_existing_canonical_is_never_replaced() {
        let mut transport = FinalizationTransport {
            unreadable: true,
            ..Default::default()
        };
        transport
            .files
            .insert("/var/stage/helper".into(), b"foreign".to_vec());
        assert!(publish_finalization_file(
            &mut transport,
            "/var/stage/helper",
            b"signed",
            0o700,
            "attempt"
        )
        .is_err());
        assert_eq!(transport.files.len(), 1);
        assert_eq!(transport.files["/var/stage/helper"], b"foreign");
    }

    #[test]
    fn partial_finalization_upload_retries_without_publishing_partial_canonical_files() {
        for path in [
            "/var/voboost-finalize-tx/helper",
            "/var/voboost-finalize-tx/input.json",
        ] {
            let mut transport = FinalizationTransport {
                partial_upload: true,
                ..Default::default()
            };
            assert!(publish_finalization_file(
                &mut transport,
                path,
                b"complete verified bytes",
                0o600,
                "one"
            )
            .is_err());
            assert!(!transport.files.contains_key(path));
            publish_finalization_file(
                &mut transport,
                path,
                b"complete verified bytes",
                0o600,
                "two",
            )
            .unwrap();
            assert_eq!(transport.files[path], b"complete verified bytes");
            assert_eq!(transport.files[&format!("{path}.attempt-one")], b"c");
        }
    }

    #[test]
    fn finalization_publication_never_replaces_different_canonical_content() {
        let mut transport = FinalizationTransport::default();
        transport
            .files
            .insert("/private/helper".into(), b"foreign bytes".to_vec());
        assert!(publish_finalization_file(
            &mut transport,
            "/private/helper",
            b"signed bytes",
            0o700,
            "one"
        )
        .is_err());
        assert_eq!(transport.files["/private/helper"], b"foreign bytes");
        assert_eq!(transport.files.len(), 1);
    }

    fn signed_test_receipt(bytes: &[u8]) -> Result<(), String> {
        if bytes == b"verified signed new-kernel receipt" {
            Ok(())
        } else {
            Err("not a verified receipt".into())
        }
    }

    fn native_finalization_error(message: &str) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "schemaVersion": 1, "sequence": 1, "timestamp": "2026-11-09T00:00:00Z",
            "source": {"kind": "qnx", "id": "native:1"}, "level": "error",
            "component": "native-entry", "message": message, "fields": {}
        }))
        .unwrap()
    }

    #[test]
    fn resumed_supervisor_boot_requires_exact_reason_and_signed_receipt() {
        let mut invalid = 1_u32.to_be_bytes().to_vec();
        invalid.extend_from_slice(&[0; 65]);
        let mut transport = FinalizationTransport {
            receipts: [
                native_finalization_error(&format!("{SUPERVISOR_BOOT_REQUIRED}\n")),
                native_finalization_error(SUPERVISOR_BOOT_REQUIRED),
                native_finalization_error(SUPERVISOR_BOOT_REQUIRED),
                invalid,
            ]
            .into(),
            ..Default::default()
        };
        let error = finalization_receipt(
            &mut transport,
            "/helper",
            "/input",
            true,
            signed_test_receipt,
            Duration::from_secs(2),
        )
        .unwrap_err();
        assert!(error.contains("invalid signed QNX receipt"));
        assert_eq!(
            transport.events,
            [
                "finalizer",
                "finalizer",
                "shutdown",
                "finalizer",
                "finalizer"
            ]
        );
    }

    #[test]
    fn fresh_stage_reboots_before_finalizer_and_retries_ok_stderr_or_empty_output() {
        let mut transport = FinalizationTransport {
            receipts: [
                b"native exit 2: original kernel".to_vec(),
                Vec::new(),
                b"verified signed new-kernel receipt".to_vec(),
            ]
            .into(),
            ..Default::default()
        };
        let receipt = finalization_receipt(
            &mut transport,
            "/helper",
            "/input",
            false,
            signed_test_receipt,
            Duration::from_secs(2),
        )
        .unwrap();
        assert_eq!(receipt, b"verified signed new-kernel receipt");
        assert_eq!(
            transport.events,
            ["shutdown", "finalizer", "finalizer", "finalizer"]
        );
        assert!(transport.diagnostics.iter().any(|line| {
            line == "step=finalization.reboot QNX shutdown launcher did not reach EOF"
        }));
    }

    #[test]
    fn reboot_dispatch_requires_signed_receipt_with_or_without_acknowledgement() {
        for acknowledged in [false, true] {
            let mut transport = FinalizationTransport {
                reboot_acknowledged: acknowledged,
                ..Default::default()
            };
            let result = finalization_receipt(
                &mut transport,
                "/helper",
                "/input",
                false,
                signed_test_receipt,
                Duration::ZERO,
            );
            assert_eq!(
                result.unwrap_err(),
                "Cluster removal is waiting for a signed QNX receipt; run Uninstall again to continue"
            );
            assert_eq!(transport.events, ["shutdown", "finalizer"]);
            let mut expected =
                vec!["step=finalization.reboot QNX shutdown launcher did not reach EOF"];
            if acknowledged {
                expected = vec![
                    "step=finalization.reboot QNX shutdown launch acknowledged",
                    "step=finalization.reboot QNX shutdown launcher reached EOF",
                ];
            }
            assert_eq!(&transport.diagnostics[..expected.len()], expected);
        }
    }

    #[test]
    fn resumed_stage_uses_valid_receipt_without_another_reboot() {
        let mut transport = FinalizationTransport {
            receipts: [b"verified signed new-kernel receipt".to_vec()].into(),
            ..Default::default()
        };
        finalization_receipt(
            &mut transport,
            "/helper",
            "/input",
            true,
            signed_test_receipt,
            Duration::ZERO,
        )
        .unwrap();
        assert_eq!(transport.events, ["finalizer"]);
    }

    #[test]
    fn resumed_stage_waits_for_qconn_without_rebooting_again() {
        let mut transport = FinalizationTransport {
            unavailable_receipts: 1,
            receipts: [b"verified signed new-kernel receipt".to_vec()].into(),
            ..Default::default()
        };
        finalization_receipt(
            &mut transport,
            "/helper",
            "/input",
            true,
            signed_test_receipt,
            Duration::from_secs(2),
        )
        .unwrap();
        assert_eq!(transport.events, ["finalizer", "finalizer"]);
    }

    #[test]
    fn resumed_stage_rejects_invalid_receipt_without_reboot() {
        let mut bytes = 1_u32.to_be_bytes().to_vec();
        bytes.extend_from_slice(&[0; 65]);
        let mut transport = FinalizationTransport {
            receipts: [bytes].into(),
            ..Default::default()
        };
        let error = finalization_receipt(
            &mut transport,
            "/helper",
            "/input",
            true,
            signed_test_receipt,
            Duration::from_secs(2),
        )
        .unwrap_err();
        assert!(error.contains("invalid signed QNX receipt"));
        assert_eq!(transport.events, ["finalizer"]);
    }

    #[test]
    fn resumed_old_kernel_stderr_is_not_terminal_or_successful() {
        let mut transport = FinalizationTransport {
            receipts: [
                serde_json::to_vec(&serde_json::json!({
                    "schemaVersion": 1, "sequence": 1, "timestamp": "2026-11-09T00:00:00Z",
                    "source": {"kind": "qnx", "id": "native:1"}, "level": "error",
                    "component": "native-entry", "message": CLEAN_BOOT_REQUIRED, "fields": {}
                }))
                .unwrap(),
                b"verified signed new-kernel receipt".to_vec(),
            ]
            .into(),
            ..Default::default()
        };
        finalization_receipt(
            &mut transport,
            "/helper",
            "/input",
            true,
            signed_test_receipt,
            Duration::from_secs(2),
        )
        .unwrap();
        assert_eq!(transport.events, ["finalizer", "shutdown", "finalizer"]);
        let mut invalid = FinalizationTransport {
            receipts: [b"stderr".to_vec()].into(),
            ..Default::default()
        };
        assert!(finalization_receipt(
            &mut invalid,
            "/helper",
            "/input",
            false,
            signed_test_receipt,
            Duration::ZERO
        )
        .is_err());
    }
    #[test]
    fn final_stage_cleanup_requires_correlated_positive_acknowledgement() {
        let transaction = "01".repeat(32);
        let valid =
            format!(r#"{{"schemaVersion":1,"transactionId":"{transaction}","stageAbsent":true}}"#);
        verify_removed_stage(valid.as_bytes(), &transaction).unwrap();
        assert!(verify_removed_stage(b"", &transaction).is_err());
        assert!(verify_removed_stage(valid.as_bytes(), &"02".repeat(32)).is_err());
        assert!(
            verify_removed_stage(valid.replace("true", "false").as_bytes(), &transaction).is_err()
        );
    }

    #[test]
    fn android_absence_admission_follows_verified_stage_removal() {
        use std::cell::RefCell;
        let calls = RefCell::new(Vec::new());
        accept_after_stage_removal(
            b"signed receipt",
            || {
                calls.borrow_mut().push("stage removed");
                Ok(())
            },
            |receipt| {
                assert_eq!(receipt, b"signed receipt");
                calls.borrow_mut().push("root admitted");
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(*calls.borrow(), ["stage removed", "root admitted"]);
        calls.borrow_mut().clear();
        let result = accept_after_stage_removal(
            b"signed receipt",
            || Err("stage acknowledgement unavailable".into()),
            |_| {
                calls.borrow_mut().push("root admitted");
                Ok(())
            },
        );
        assert!(result.is_err());
        assert!(calls.borrow().is_empty());
    }
    #[test]
    fn failed_android_provision_never_opens_native_mutation() {
        let mut mutations = 0;
        let result = with_android_authority(
            &"pair",
            |_| Err("root import failed".into()),
            || {
                mutations += 1;
                Ok(())
            },
        );
        assert_eq!(result.unwrap_err(), "root import failed");
        assert_eq!(mutations, 0);
    }
    #[test]
    fn native_failure_keeps_committed_android_authority() {
        use std::cell::Cell;
        let durable = Cell::new(false);
        let result: Result<(), String> = with_android_authority(
            &"pair",
            |pair| {
                assert_eq!(*pair, "pair");
                durable.set(true);
                Ok(())
            },
            || {
                assert!(
                    durable.get(),
                    "native installation began without root authority"
                );
                Err("host disconnected after remote mutation".into())
            },
        );
        assert!(result.is_err());
        assert!(durable.get());
    }
    #[test]
    fn root_commit_precedes_successful_native_installation() {
        use std::cell::RefCell;
        let events = RefCell::new(Vec::new());
        let value = with_android_authority(
            &(),
            |_| {
                events.borrow_mut().push("durable root import");
                Ok(())
            },
            || {
                events
                    .borrow_mut()
                    .push("native authority upload and install");
                Ok(7)
            },
        )
        .unwrap();
        assert_eq!(value, 7);
        assert_eq!(
            *events.borrow(),
            ["durable root import", "native authority upload and install"]
        );
    }
    fn stage(transaction: &str) -> Stage {
        let directory = format!("/var/voboost-stage-{transaction}");
        Stage {
            schema_version: 1,
            transaction_id: transaction.into(),
            root: "/var/voboost".into(),
            stage_directory: directory.clone(),
            source_directory: format!("{directory}/source"),
            provision_directory: format!("{directory}/provision"),
            bootfile: "/var/voboost/boot.json".into(),
            integration_file: format!("{directory}/integration.json"),
            receipt_file: format!("{directory}/receipt.json"),
            prepare_report_file: format!("{directory}/prepare.json"),
            effective_uid: 0,
            root_uid: 0,
            root_mode: 0o700,
            existing_bootfile: false,
            existing_installation: false,
            startup_file: "/scripts/startup_cluster.sh".into(),
            startup_bytes: 8576,
            original_sha256: STARTUP_SHA.into(),
            anchor: "clusterboot &".into(),
            startup_profile: "clusterboot".into(),
            root_device_id: "123456".into(),
            expected_executable: "/usr/bin/gauge".into(),
            expected_executable_sha256: GAUGE_SHA.into(),
            expected_executable_bytes: 10391536,
            expected_build_ids: vec![BuildIdentity {
                path: "/usr/bin/gauge".into(),
                build_id: GAUGE_BUILD_ID.into(),
            }],
        }
    }
    #[test]
    fn prepare_stdout_accepts_only_exact_correlated_canonical_stage() {
        let transaction = "1".repeat(64);
        let bytes = canonical(&stage(&transaction)).unwrap();
        assert!(check_prepare_output(&bytes, &transaction).is_ok());
        assert!(verify_preparation(&bytes, &bytes, &transaction, false).is_ok());
        assert!(verify_preparation(&bytes, b"", &transaction, false).is_err());
        let mut changed = stage(&transaction);
        changed.root_device_id = "789".into();
        assert!(
            verify_preparation(&bytes, &canonical(&changed).unwrap(), &transaction, false).is_err()
        );
        assert!(check_prepare_output(&bytes, &"2".repeat(64)).is_err());
        let mut different = stage(&transaction);
        different.root_mode = 0o755;
        assert!(check_prepare_output(&canonical(&different).unwrap(), &transaction).is_err());
        let mut extra = bytes.clone();
        extra.extend_from_slice(b"unexpected stdout");
        assert!(check_prepare_output(&extra, &transaction).is_err());
        assert!(check_prepare_output(b"{}\n", &transaction).is_err());
    }
    #[test]
    fn admits_only_correlated_exact603_protected_preparation() {
        let transaction = "1".repeat(64);
        assert!(Stage::parse(&canonical(&stage(&transaction)).unwrap(), &transaction).is_ok());
        for mutate in [
            |v: &mut Stage| v.effective_uid = 52,
            |v: &mut Stage| v.root_uid = 52,
            |v: &mut Stage| v.root_mode = 0o777,
            |v: &mut Stage| v.root_device_id = "invented".into(),
            |v: &mut Stage| v.existing_bootfile = true,
            |v: &mut Stage| v.existing_installation = true,
            |v: &mut Stage| v.transaction_id = "2".repeat(64),
            |v: &mut Stage| v.root = "/data/voboost".into(),
            |v: &mut Stage| v.original_sha256 = "invalid".into(),
            |v: &mut Stage| v.expected_build_ids[0].build_id = "invalid".into(),
        ] {
            let mut value = stage(&transaction);
            mutate(&mut value);
            assert!(Stage::parse(&canonical(&value).unwrap(), &transaction).is_err());
        }
    }
    #[test]
    fn retained_observation_requires_the_original_runtime_identity() {
        let transaction = "1".repeat(64);
        let mut observed = stage(&transaction);
        let config = serde_json::json!({
            "root": observed.root,
            "expectedExecutable": observed.expected_executable,
            "expectedBuildIds": observed.expected_build_ids,
        });
        verify_stage_runtime_config(&observed, &config).unwrap();
        observed.expected_build_ids[0].build_id = "aabbccdd".into();
        assert!(verify_stage_runtime_config(&observed, &config).is_err());
    }
    #[test]
    fn stage_accepts_different_observed_firmware_identities() {
        let transaction = "1".repeat(64);
        let mut value = stage(&transaction);
        value.startup_bytes += 17;
        value.original_sha256 = "ab".repeat(32);
        value.expected_executable_bytes += 128;
        value.expected_executable_sha256 = "cd".repeat(32);
        value.expected_build_ids[0].build_id = "aabbccdd".into();
        Stage::parse(&canonical(&value).unwrap(), &transaction).unwrap();
        for mutate in [
            |v: &mut Stage| v.startup_bytes = 0,
            |v: &mut Stage| v.startup_bytes = 1024 * 1024 + 1,
            |v: &mut Stage| v.expected_executable_bytes = 0,
            |v: &mut Stage| v.expected_executable_bytes = 64 * 1024 * 1024 + 1,
            |v: &mut Stage| v.expected_executable_sha256 = "invalid".into(),
            |v: &mut Stage| v.expected_build_ids[0].build_id = "".into(),
            |v: &mut Stage| v.expected_build_ids[0].build_id = "aaa".into(),
            |v: &mut Stage| v.expected_build_ids[0].build_id = "aa".repeat(65),
        ] {
            let mut changed = stage(&transaction);
            mutate(&mut changed);
            assert!(Stage::parse(&canonical(&changed).unwrap(), &transaction).is_err());
        }
    }
}
