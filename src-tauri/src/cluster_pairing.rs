//! Offline per-device Cluster provisioning. macOS uses its system LibreSSL;
//! no Homebrew executable, Python runtime, or independently encoded ASN.1.
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
#[cfg(test)]
use voboost_contract_core::{catalog::BuildIdentity, qnx_pairing::Applicability};
pub use voboost_contract_core::qnx_pairing::PairingProfile;

#[cfg(target_os = "macos")]
#[path = "cluster_pairing_retirement.rs"]
mod retirement;
#[cfg(target_os = "macos")]
pub(crate) use retirement::Retirement;

/// These paths contain private device credentials. Do not log their contents.
pub struct PreparedPairing {
    pub android_provision: PathBuf,
    pub android_signing_seed: PathBuf,
    pub android_transport: PathBuf,
    pub native_config: PathBuf,
    pub native_signing_seed: PathBuf,
    pub native_server_certificate: PathBuf,
    pub native_server_private_key: PathBuf,
    pub native_client_ca: PathBuf,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Identity {
    pub(crate) qnx_public_key: String,
    pub(crate) pair_id: String,
    pub(crate) authority_epoch: String,
}
impl PreparedPairing {
    fn paths(output: &Path) -> Self {
        Self {
            android_provision: output.join("android/provision.json"),
            android_signing_seed: output.join("android/device-signing.seed"),
            android_transport: output.join("android/transport.p12"),
            native_config: output.join("config.json"),
            native_signing_seed: output.join("native/qnx-signing.seed"),
            native_server_certificate: output.join("native/server.crt"),
            native_server_private_key: output.join("native/server.key"),
            native_client_ca: output.join("native/client-ca.crt"),
        }
    }
}

/// Reopen only the original complete protected authority; never generate replacements.
#[cfg(unix)]
pub(crate) fn resume(profile: &PairingProfile, output: &Path) -> Result<PreparedPairing, String> {
    resume_with_identity(profile, output).map(|(paths, _)| paths)
}

#[cfg(unix)]
pub(crate) fn resume_with_identity(
    profile: &PairingProfile,
    output: &Path,
) -> Result<(PreparedPairing, Identity), String> {
    resume_profile(profile, output, false).map(|(paths, identity, _)| (paths, identity))
}

/// Removal uses the protected installed applicability, not newly observed vehicle facts.
#[cfg(unix)]
pub(crate) fn resume_recorded(
    profile: &PairingProfile,
    output: &Path,
) -> Result<(PreparedPairing, Identity, PairingProfile), String> {
    resume_profile(profile, output, true)
}

#[cfg(unix)]
fn read_retained_pairing_member(path: &Path) -> Result<Vec<u8>, String> {
    use std::io::Read;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .map_err(|_| "retained pairing member unavailable")?;
    let metadata = file
        .metadata()
        .map_err(|_| "retained pairing metadata unavailable")?;
    if !metadata.is_file()
        || metadata.uid() != unsafe { libc::geteuid() }
        || metadata.mode() & 0o777 != 0o600
        || metadata.nlink() != 1
        || metadata.len() > 65536
    {
        return Err("retained pairing member protection differs".into());
    }
    let mut bytes = Vec::new();
    file.take(65537)
        .read_to_end(&mut bytes)
        .map_err(|_| "retained pairing read failed")?;
    if bytes.is_empty() || bytes.len() > 65536 {
        return Err("retained pairing member bound differs".into());
    }
    Ok(bytes)
}

#[cfg(unix)]
impl PreparedPairing {
    pub(crate) fn android_public_key(&self) -> Result<[u8; 32], String> {
        let mut bytes = read_retained_pairing_member(&self.android_signing_seed)?;
        let mut seed: [u8; 32] = bytes
            .as_slice()
            .try_into()
            .map_err(|_| "retained Android signing seed length differs")?;
        let key = ed25519_dalek::SigningKey::from_bytes(&seed);
        seed.fill(0);
        bytes.fill(0);
        Ok(key.verifying_key().to_bytes())
    }
}

#[cfg(unix)]
fn resume_profile(
    profile: &PairingProfile,
    output: &Path,
    recorded: bool,
) -> Result<(PreparedPairing, Identity, PairingProfile), String> {
    use std::os::unix::fs::MetadataExt;
    let paths = PreparedPairing::paths(output);
    for path in [
        output.to_path_buf(),
        output.join("android"),
        output.join("native"),
    ] {
        let metadata =
            std::fs::symlink_metadata(path).map_err(|_| "retained pairing directory missing")?;
        if !metadata.is_dir()
            || metadata.uid() != unsafe { libc::geteuid() }
            || metadata.mode() & 0o777 != 0o700
        {
            return Err("retained pairing directory protection differs".into());
        }
    }
    let read = read_retained_pairing_member;
    let config: serde_json::Value = serde_json::from_slice(&read(&paths.native_config)?)
        .map_err(|_| "retained native configuration invalid")?;
    // Runtime identity comes from this protected pairing, never a firmware pin
    // supplied by a caller. Validate its complete shape before trusting it.
    let mut recorded_profile = profile.clone();
    recorded_profile.expected_build_ids =
        serde_json::from_value(config["expectedBuildIds"].clone())
            .map_err(|_| "retained executable observations invalid")?;
    if recorded {
        recorded_profile.profile = serde_json::from_value(config["profile"].clone())
            .map_err(|_| "retained applicability invalid")?;
    }
    recorded_profile.validate()?;

    let provision: serde_json::Value = serde_json::from_slice(&read(&paths.android_provision)?)
        .map_err(|_| "retained Android provision invalid")?;
    if config["root"] != profile.root
        || config["expectedExecutable"] != profile.expected_executable
        || config["expectedBuildIds"]
            != serde_json::to_value(&recorded_profile.expected_build_ids)
                .map_err(|e| e.to_string())?
        || config["profile"]
            != serde_json::to_value(&recorded_profile.profile).map_err(|e| e.to_string())?
        || config["listen"]["address"] != profile.listen_address
        || config["listen"]["port"] != profile.port
        || provision["transport"]["host"] != profile.host
        || provision["transport"]["port"] != profile.port
    {
        return Err("retained pairing profile differs".into());
    }
    for name in [
        "pairId",
        "authorityEpoch",
        "androidPublicKey",
        "qnxPublicKey",
    ] {
        if config[name].as_str().filter(|v| !v.is_empty()).is_none()
            || config[name] != provision[name]
        {
            return Err("retained pairing authority differs".into());
        }
    }
    for (path, field) in [
        (&paths.native_signing_seed, "qnxPublicKey"),
        (&paths.android_signing_seed, "androidPublicKey"),
    ] {
        let mut seed = read(path)?;
        let mut raw: [u8; 32] = seed
            .as_slice()
            .try_into()
            .map_err(|_| "retained pairing seed length differs")?;
        let key = ed25519_dalek::SigningKey::from_bytes(&raw);
        raw.fill(0);
        seed.fill(0);
        if config[field] != hex::encode(key.verifying_key().to_bytes()) {
            return Err("retained pairing signing authority differs".into());
        }
    }
    let credentials = read(&paths.android_transport)?;
    if provision["transport"]["credentials"]["size"] != credentials.len()
        || provision["transport"]["credentials"]["sha256"]
            != hex::encode(Sha256::digest(&credentials))
    {
        return Err("retained pairing transport differs".into());
    }
    for path in [
        &paths.native_server_certificate,
        &paths.native_server_private_key,
        &paths.native_client_ca,
    ] {
        read(path)?.fill(0);
    }
    let field = |name: &str| {
        provision[name]
            .as_str()
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .ok_or_else(|| "retained pairing identity missing".to_string())
    };
    let identity = Identity {
        qnx_public_key: field("qnxPublicKey")?,
        pair_id: field("pairId")?,
        authority_epoch: field("authorityEpoch")?,
    };
    Ok((paths, identity, recorded_profile))
}

#[cfg(not(unix))]
pub(crate) fn resume(_: &PairingProfile, _: &Path) -> Result<PreparedPairing, String> {
    Err("retained Cluster pairing recovery requires Unix protected files".into())
}

pub fn prepare(profile: &PairingProfile, output: &Path) -> Result<PreparedPairing, String> {
    profile.validate()?;
    #[cfg(target_os = "macos")]
    {
        macos::prepare(profile, output)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = output;
        Err("Cluster pairing generation currently requires macOS system LibreSSL".into())
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn install_setup(base: &Path, transaction: &str, manifest: &str) -> Result<Vec<u8>, String> {
    macos::install_setup(base, transaction, manifest)
}

#[cfg(target_os = "macos")]
mod macos {
    use super::*;
    use std::fs::{self, DirBuilder, OpenOptions};
    use std::io::Write;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    use std::process::{Command, Stdio};
    use voboost_contract_core::qnx_pairing::{InstallSetup, PairingMaterial, Provision};
    use voboost_contract_core::wire::{BlobIdentity, Transport};

    fn directory(path: &Path) -> Result<(), String> {
        DirBuilder::new()
            .mode(0o700)
            .create(path)
            .map_err(|_| "cannot create exclusive protected pairing directory".into())
    }
    fn file(path: &Path) -> Result<std::fs::File, String> {
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
            .map_err(|_| "cannot create exclusive protected pairing file".into())
    }
    fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
        file(path)?
            .write_all(bytes)
            .map_err(|_| "cannot write protected pairing file".into())
    }
    fn json(path: &Path, value: &impl Serialize) -> Result<(), String> {
        let mut bytes = serde_json::to_vec(value).map_err(|_| "cannot encode pairing document")?;
        bytes.push(b'\n');
        write(path, &bytes)
    }
    fn random() -> Result<[u8; 32], String> {
        let mut seed = [0; 32];
        getrandom::fill(&mut seed).map_err(|_| "pairing entropy unavailable")?;
        Ok(seed)
    }

    pub(super) fn install_setup(base: &Path, transaction: &str, manifest: &str) -> Result<Vec<u8>, String> {
        let output = base.join(format!("setup-{}", hex::encode(random()?)));
        directory(&output)?;
        struct Work(PathBuf);
        impl Drop for Work {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let output = Work(output);
        let profile = PairingProfile::free_a9(None);
        let (paths, pairing) = generate_material(&profile.host, profile.port, &output.0)?;
        let read = read_retained_pairing_member;
        let read_seed = |path: &Path| -> Result<[u8; 32], String> {
            let mut bytes = read(path)?;
            let seed = bytes.as_slice().try_into().map_err(|_| "generated pairing seed length invalid".into());
            bytes.fill(0);
            seed
        };
        let setup = InstallSetup {
            schema_version: 1,
            transaction_id: transaction.into(),
            release_manifest_sha256: manifest.into(),
            cluster_transaction_id: hex::encode(random()?),
            challenge: hex::encode(random()?),
            pairing,
            provision: serde_json::from_slice(&read(&paths.android_provision)?)
                .map_err(|_| "generated Cluster provision is invalid")?,
            android_seed: read_seed(&paths.android_signing_seed)?,
            transport_credentials: read(&paths.android_transport)?,
            cluster_seed: read_seed(&paths.native_signing_seed)?,
            server_certificate: read(&paths.native_server_certificate)?,
            server_private_key: read(&paths.native_server_private_key)?,
            client_ca: read(&paths.native_client_ca)?,
        };
        setup.canonical_bytes()
    }
    fn seed(path: &Path) -> Result<String, String> {
        let seed = random()?;
        let key = ed25519_dalek::SigningKey::from_bytes(&seed);
        write(path, &seed)?;
        Ok(hex::encode(key.verifying_key().as_bytes()))
    }
    fn digest(bytes: &[u8]) -> String {
        hex::encode(Sha256::digest(bytes))
    }
    // Never inherit OPENSSL_CONF/engines, PATH overrides, or diagnostic output.
    fn openssl(
        args: &[&std::ffi::OsStr],
        stdout: Option<std::fs::File>,
    ) -> Result<Vec<u8>, String> {
        let mut command = Command::new("/usr/bin/openssl");
        command
            .env_clear()
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null());
        command.stdout(stdout.map(Stdio::from).unwrap_or_else(Stdio::piped));
        let result = command
            .output()
            .map_err(|_| "system LibreSSL unavailable")?;
        if !result.status.success() {
            return Err("system LibreSSL pairing operation failed".into());
        }
        Ok(result.stdout)
    }
    fn cert(work: &Path, name: &str, usage: &str, host: &str) -> Result<(), String> {
        let key = work.join(format!("{name}.key"));
        let crt = work.join(format!("{name}.crt"));
        // Both destinations exist with 0600 before the child may write to them.
        drop(file(&key)?);
        let stdout = file(&crt)?;
        let subject = format!("/CN=Voboost Cluster {name}");
        let eku = format!("extendedKeyUsage={usage}");
        let san = format!("subjectAltName=IP:{host}");
        let config = work.join("request.cnf");
        openssl(
            &[
                "req".as_ref(),
                "-x509".as_ref(),
                "-newkey".as_ref(),
                "rsa:2048".as_ref(),
                "-sha256".as_ref(),
                "-nodes".as_ref(),
                "-days".as_ref(),
                "365".as_ref(),
                "-config".as_ref(),
                config.as_os_str(),
                "-subj".as_ref(),
                subject.as_ref(),
                "-addext".as_ref(),
                "basicConstraints=critical,CA:FALSE".as_ref(),
                "-addext".as_ref(),
                "keyUsage=critical,digitalSignature,keyEncipherment".as_ref(),
                "-addext".as_ref(),
                eku.as_ref(),
                "-addext".as_ref(),
                san.as_ref(),
                "-keyout".as_ref(),
                key.as_os_str(),
            ],
            Some(stdout),
        )?;
        Ok(())
    }
    fn certificate_pin(path: &Path) -> Result<String, String> {
        Ok(digest(&openssl(
            &[
                "x509".as_ref(),
                "-in".as_ref(),
                path.as_os_str(),
                "-outform".as_ref(),
                "DER".as_ref(),
            ],
            None,
        )?))
    }
    pub(super) fn prepare(
        profile: &PairingProfile,
        output: &Path,
    ) -> Result<PreparedPairing, String> {
        prepare_with(profile, output, generate)
    }
    pub(super) fn prepare_with(
        profile: &PairingProfile,
        output: &Path,
        generate: impl FnOnce(&PairingProfile, &Path) -> Result<PreparedPairing, String>,
    ) -> Result<PreparedPairing, String> {
        let parent = output.parent().ok_or("pairing parent missing")?;
        let name = output.file_name().ok_or("pairing slot missing")?;
        match fs::symlink_metadata(output) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
            _ => return Err("pairing slot already exists or cannot be inspected".into()),
        }
        let staging = parent.join(format!(
            ".{}.preparing-{}",
            name.to_string_lossy(),
            hex::encode(random()?)
        ));
        directory(&staging)?;
        // A failed or interrupted generation is never an active authority.
        // Retain its private sibling for diagnosis without blocking this slot.
        generate(profile, &staging)?;
        resume(profile, &staging)?;
        let paths = PreparedPairing::paths(&staging);
        for path in [
            paths.android_provision,
            paths.android_signing_seed,
            paths.android_transport,
            paths.native_config,
            paths.native_signing_seed,
            paths.native_server_certificate,
            paths.native_server_private_key,
            paths.native_client_ca,
            staging.join("android"),
            staging.join("native"),
            staging.clone(),
        ] {
            fs::File::open(path)
                .and_then(|file| file.sync_all())
                .map_err(|_| "cannot sync prepared pairing")?;
        }
        use std::os::unix::ffi::OsStrExt;
        let source = std::ffi::CString::new(staging.as_os_str().as_bytes())
            .map_err(|_| "pairing staging path invalid")?;
        let destination = std::ffi::CString::new(output.as_os_str().as_bytes())
            .map_err(|_| "pairing output path invalid")?;
        // RENAME_EXCL also protects an authority published by another writer
        // after the initial absence check, including an empty existing slot.
        if unsafe { libc::renamex_np(source.as_ptr(), destination.as_ptr(), libc::RENAME_EXCL) }
            != 0
        {
            return Err(
                "cannot exclusively publish prepared pairing; private staging retained".into(),
            );
        }
        fs::File::open(parent)
            .and_then(|file| file.sync_all())
            .map_err(|_| "cannot sync published pairing parent")?;
        Ok(PreparedPairing::paths(output))
    }
    pub(super) fn generate(
        profile: &PairingProfile,
        output: &Path,
    ) -> Result<PreparedPairing, String> {
        let (paths, material) = generate_material(&profile.host, profile.port, output)?;
        let mut config = material.boot_config(profile)?;
        let written = write(&paths.native_config, &config);
        config.fill(0);
        written?;
        Ok(paths)
    }

    pub(super) fn generate_material(
        host: &str,
        port: u16,
        output: &Path,
    ) -> Result<(PreparedPairing, PairingMaterial), String> {
        let paths = PreparedPairing::paths(output);
        let work = output.join("work");
        for path in [output.join("android"), output.join("native"), work.clone()] {
            directory(&path)?;
        }
        let android_key = seed(&paths.android_signing_seed)?;
        let qnx_key = seed(&paths.native_signing_seed)?;
        write(
            &work.join("request.cnf"),
            b"[req]\ndistinguished_name=dn\n[dn]\n",
        )?;
        cert(&work, "server", "serverAuth", host)?;
        cert(&work, "client", "clientAuth", host)?;
        let server_pin = certificate_pin(&work.join("server.crt"))?;
        let client_pin = certificate_pin(&work.join("client.crt"))?;
        let client_key = work.join("client.key");
        let client_cert = work.join("client.crt");
        // Explicit traditional PBE + SHA1 MAC is understood by Android 9's
        // PKCS12 provider. This is local container encoding, not TLS crypto.
        openssl(
            &[
                "pkcs12".as_ref(),
                "-export".as_ref(),
                "-inkey".as_ref(),
                client_key.as_os_str(),
                "-in".as_ref(),
                client_cert.as_os_str(),
                "-name".as_ref(),
                "cluster".as_ref(),
                "-passout".as_ref(),
                "pass:".as_ref(),
                "-keypbe".as_ref(),
                "PBE-SHA1-3DES".as_ref(),
                "-certpbe".as_ref(),
                "PBE-SHA1-3DES".as_ref(),
                "-macalg".as_ref(),
                "sha1".as_ref(),
            ],
            Some(file(&paths.android_transport)?),
        )?;
        for (source, destination) in [
            ("server.crt", &paths.native_server_certificate),
            ("server.key", &paths.native_server_private_key),
            ("client.crt", &paths.native_client_ca),
        ] {
            write(
                destination,
                &fs::read(work.join(source)).map_err(|_| "cannot read generated TLS material")?,
            )?;
        }
        let pair_id = hex::encode(random()?);
        let epoch = hex::encode(random()?);
        let mut credentials =
            fs::read(&paths.android_transport).map_err(|_| "cannot read generated transport")?;
        let provision = Provision {
            schema_version: 1,
            pair_id: pair_id.clone(),
            authority_epoch: epoch.clone(),
            android_public_key: android_key.clone(),
            qnx_public_key: qnx_key.clone(),
            transport: Transport {
                host: host.into(),
                port,
                server_certificate_sha256: server_pin,
                client_certificate_sha256: client_pin.clone(),
                credentials: BlobIdentity {
                    size: credentials.len() as u64,
                    sha256: digest(&credentials),
                },
            },
        };
        credentials.fill(0);
        provision.validate()?;
        json(&paths.android_provision, &provision)?;
        fs::remove_dir_all(&work).map_err(|_| "cannot remove transient pairing credentials")?;
        Ok((
            paths,
            PairingMaterial {
                pair_id,
                authority_epoch: epoch,
                android_public_key: android_key,
                qnx_public_key: qnx_key,
                ipc_secret: hex::encode(random()?),
                client_certificate_sha256: client_pin,
            },
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn profile() -> PairingProfile {
        PairingProfile {
            root: "/data/voboost-cluster-daemon".into(),
            expected_executable: "/bin/procnto".into(),
            expected_build_ids: vec![BuildIdentity {
                path: "/bin/procnto".into(),
                build_id: "abcdef".into(),
            }],
            profile: Applicability {
                chip: None,
                vehicle: None,
                powertrain: None,
                market: None,
                qnx_version: None,
            },
            host: "192.168.1.4".into(),
            port: 4433,
            listen_address: "0.0.0.0".into(),
        }
    }
    #[test]
    fn rejects_unsafe_or_incomplete_profile() {
        assert!(profile().validate().is_ok());
        let mut invalid = profile();
        invalid.root += "/../escape";
        assert!(invalid.validate().is_err());
        let mut invalid = profile();
        invalid.expected_build_ids.clear();
        assert!(invalid.validate().is_err());
        let mut invalid = profile();
        invalid.expected_build_ids[0].build_id = "ABCDEF".into();
        assert!(invalid.validate().is_err());
        let mut invalid = profile();
        invalid.host = "example.com".into();
        assert!(invalid.validate().is_err());
        let mut invalid = profile();
        invalid.profile.chip = Some("$(command)".into());
        assert!(invalid.validate().is_err());
    }
    #[cfg(target_os = "macos")]
    #[test]
    fn real_system_libressl_produces_protected_consistent_material() {
        use std::fs;
        use std::os::unix::fs::PermissionsExt;
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
            "pairing-test-{}-{}",
            std::process::id(),
            hex::encode(getrandom_id())
        ));
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let paths = prepare(&profile(), &base).unwrap();
        let _cleanup = Cleanup(base.clone());
        assert!(resume(&profile(), &base).is_ok());
        let (_, identity) = resume_with_identity(&profile(), &base).unwrap();
        let provision: serde_json::Value =
            serde_json::from_slice(&fs::read(&paths.android_provision).unwrap()).unwrap();
        assert_eq!(
            hex::encode(paths.android_public_key().unwrap()),
            provision["androidPublicKey"]
        );
        assert_eq!(identity.qnx_public_key, provision["qnxPublicKey"]);
        assert_eq!(identity.pair_id, provision["pairId"]);
        assert_eq!(identity.authority_epoch, provision["authorityEpoch"]);
        let original_config = fs::read(&paths.native_config).unwrap();
        let mut changed_powertrain = profile();
        changed_powertrain.profile.powertrain = Some("ev".into());
        assert!(resume_with_identity(&changed_powertrain, &base).is_err());
        let (_, recorded_identity, recorded_profile) =
            resume_recorded(&changed_powertrain, &base).unwrap();
        assert_eq!(recorded_identity, identity);
        assert_eq!(
            recorded_profile.profile.powertrain,
            profile().profile.powertrain
        );
        assert_eq!(fs::read(&paths.native_config).unwrap(), original_config);
        let provision_bytes = fs::read(&paths.android_provision).unwrap();
        fs::set_permissions(&paths.android_provision, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(resume_with_identity(&profile(), &base).is_err());
        fs::set_permissions(&paths.android_provision, fs::Permissions::from_mode(0o600)).unwrap();
        fs::write(&paths.android_provision, b"malformed").unwrap();
        assert!(resume_with_identity(&profile(), &base).is_err());
        fs::write(&paths.android_provision, provision_bytes).unwrap();
        let retained_provision = base.join("android/provision.kept");
        fs::rename(&paths.android_provision, &retained_provision).unwrap();
        assert!(resume_with_identity(&profile(), &base).is_err());
        std::os::unix::fs::symlink(&retained_provision, &paths.android_provision).unwrap();
        assert!(resume_with_identity(&profile(), &base).is_err());
        fs::remove_file(&paths.android_provision).unwrap();
        fs::rename(retained_provision, &paths.android_provision).unwrap();
        assert_eq!(resume_with_identity(&profile(), &base).unwrap().1, identity);
        // Callers supply endpoint/application policy; retained runtime identities
        // are read from the protected pairing rather than known-firmware pins.
        let mut caller = profile();
        caller.expected_build_ids.clear();
        assert!(resume(&caller, &base).is_ok());
        caller.expected_build_ids = vec![BuildIdentity {
            path: caller.expected_executable.clone(),
            build_id: "deadbeef".into(),
        }];
        assert!(resume(&caller, &base).is_ok());
        let original_config = fs::read(&paths.native_config).unwrap();
        let mut invalid_config: serde_json::Value =
            serde_json::from_slice(&original_config).unwrap();
        invalid_config["expectedBuildIds"][0]["buildId"] = "INVALID".into();
        fs::write(
            &paths.native_config,
            serde_json::to_vec(&invalid_config).unwrap(),
        )
        .unwrap();
        assert!(resume(&caller, &base).is_err());
        fs::write(&paths.native_config, original_config).unwrap();
        let mut changed_profile = profile();
        changed_profile.port += 1;
        assert!(resume(&changed_profile, &base).is_err());
        let mut original_seed = fs::read(&paths.native_signing_seed).unwrap();
        fs::write(&paths.native_signing_seed, [7u8; 32]).unwrap();
        assert!(resume(&profile(), &base).is_err());
        fs::write(&paths.native_signing_seed, &original_seed).unwrap();
        original_seed.fill(0);
        assert!(resume(&profile(), &base).is_ok());
        assert!(!base.join("work").exists());
        let provision: serde_json::Value =
            serde_json::from_slice(&fs::read(&paths.android_provision).unwrap()).unwrap();
        let config: serde_json::Value =
            serde_json::from_slice(&fs::read(&paths.native_config).unwrap()).unwrap();
        for path in [&base, &base.join("android"), &base.join("native")] {
            assert_eq!(
                fs::metadata(path).unwrap().permissions().mode() & 0o777,
                0o700
            );
        }
        for path in [
            &paths.android_provision,
            &paths.android_signing_seed,
            &paths.android_transport,
            &paths.native_config,
            &paths.native_signing_seed,
            &paths.native_server_certificate,
            &paths.native_server_private_key,
            &paths.native_client_ca,
        ] {
            assert_eq!(
                fs::metadata(path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        for (path, name) in [
            (&paths.android_signing_seed, "androidPublicKey"),
            (&paths.native_signing_seed, "qnxPublicKey"),
        ] {
            let seed: [u8; 32] = fs::read(path).unwrap().try_into().unwrap();
            assert_eq!(
                hex::encode(
                    ed25519_dalek::SigningKey::from_bytes(&seed)
                        .verifying_key()
                        .as_bytes()
                ),
                provision[name]
            );
            assert_eq!(provision[name], config[name]);
        }
        assert_ne!(provision["androidPublicKey"], provision["qnxPublicKey"]);
        assert_eq!(
            config["bootIdentityFile"],
            format!(
                "/dev/shmem/voboost-boot-{}",
                provision["pairId"].as_str().unwrap()
            )
        );
        assert_eq!(provision["pairId"], config["pairId"]);
        assert_eq!(provision["authorityEpoch"], config["authorityEpoch"]);
        let credentials = fs::read(&paths.android_transport).unwrap();
        assert_eq!(
            provision["transport"]["credentials"]["size"],
            credentials.len()
        );
        assert_eq!(
            provision["transport"]["credentials"]["sha256"],
            hex::encode(Sha256::digest(&credentials))
        );
        for (cert, field) in [
            (&paths.native_server_certificate, "serverCertificateSha256"),
            (&paths.native_client_ca, "clientCertificateSha256"),
        ] {
            let result = std::process::Command::new("/usr/bin/openssl")
                .args(["x509", "-outform", "DER", "-in"])
                .arg(cert)
                .output()
                .unwrap();
            assert!(result.status.success());
            assert_eq!(
                provision["transport"][field],
                hex::encode(Sha256::digest(&result.stdout))
            );
        }
        let result = std::process::Command::new("/usr/bin/openssl")
            .args(["pkcs12", "-noout", "-passin", "pass:", "-in"])
            .arg(&paths.android_transport)
            .output()
            .unwrap();
        assert!(result.status.success());
        // Existing successful output survives a second invocation unchanged.
        let before = fs::read(&paths.android_signing_seed).unwrap();
        assert!(prepare(&profile(), &base).is_err());
        assert!(before == fs::read(&paths.android_signing_seed).unwrap());
        // Struct serialization must keep consumer canonical order.
        let text = String::from_utf8(fs::read(&paths.android_provision).unwrap()).unwrap();
        assert!(text.starts_with("{\"schemaVersion\":1,\"pairId\":"));
        assert!(text.ends_with("}\n"));
    }
    #[cfg(target_os = "macos")]
    fn getrandom_id() -> [u8; 8] {
        let mut v = [0; 8];
        getrandom::fill(&mut v).unwrap();
        v
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn pairing_material_precedes_observation_without_changing_authority() {
        use std::fs;
        use std::os::unix::fs::DirBuilderExt;
        use voboost_contract_core::qnx_pairing::InstallSetup;

        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let private = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("pairing-material-test-{}", hex::encode(getrandom_id())));
        fs::DirBuilder::new().mode(0o700).create(&private).unwrap();
        let private = Cleanup(private);
        let mut profile = profile();
        let build_ids = std::mem::take(&mut profile.expected_build_ids);
        let (paths, material) =
            macos::generate_material(&profile.host, profile.port, &private.0).unwrap();
        assert!(!paths.native_config.exists());
        assert!(material.boot_config(&profile).is_err());

        let read = |path: &Path| read_retained_pairing_member(path).unwrap();
        let transaction = "1".repeat(64);
        let manifest = "2".repeat(64);
        let mut staging = InstallSetup {
            schema_version: 1,
            transaction_id: transaction.clone(),
            release_manifest_sha256: manifest.clone(),
            cluster_transaction_id: "3".repeat(64),
            challenge: "4".repeat(64),
            pairing: material,
            provision: serde_json::from_slice(&read(&paths.android_provision)).unwrap(),
            android_seed: read(&paths.android_signing_seed).try_into().unwrap(),
            transport_credentials: read(&paths.android_transport),
            cluster_seed: read(&paths.native_signing_seed).try_into().unwrap(),
            server_certificate: read(&paths.native_server_certificate),
            server_private_key: read(&paths.native_server_private_key),
            client_ca: read(&paths.native_client_ca),
        };
        let mut transferred = staging.canonical_bytes().unwrap();
        assert!(InstallSetup::parse(&transferred, &"0".repeat(64), &manifest).is_err());
        assert!(InstallSetup::parse(&transferred, &transaction, &"0".repeat(64)).is_err());
        let observed = InstallSetup::parse(&transferred, &transaction, &manifest).unwrap();
        transferred.fill(0);
        profile.expected_build_ids = build_ids;
        let mut config = observed.pairing.boot_config(&profile).unwrap();
        let boot: serde_json::Value = serde_json::from_slice(&config).unwrap();
        config.fill(0);
        let provision: serde_json::Value =
            serde_json::from_slice(&fs::read(paths.android_provision).unwrap()).unwrap();
        for key in [
            "pairId",
            "authorityEpoch",
            "androidPublicKey",
            "qnxPublicKey",
        ] {
            assert_eq!(boot[key], provision[key]);
        }
        assert_eq!(boot["expectedBuildIds"][0]["buildId"], "abcdef");
        staging.cluster_seed = staging.android_seed;
        assert!(staging.canonical_bytes().is_err());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn interrupted_crypto_generation_retains_only_private_sibling_and_allows_retry() {
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
            "pairing-failure-test-{}-{}",
            std::process::id(),
            hex::encode(getrandom_id())
        ));
        std::fs::create_dir(&base).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(base.clone());
        let output = base.join("active");
        let mut invalid = profile();
        // Invoke the internal generator past validation to force a real child
        // failure after seeds/private output have been created.
        invalid.host = "invalid IP address".into();
        assert!(macos::prepare(&invalid, &output).is_err());
        assert!(!output.exists());
        let siblings = std::fs::read_dir(&base)
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(siblings.len(), 1);
        assert!(siblings[0]
            .file_name()
            .to_str()
            .unwrap()
            .starts_with(".active.preparing-"));
        assert!(siblings[0]
            .path()
            .join("android/device-signing.seed")
            .is_file());
        let paths = macos::prepare_with(&profile(), &output, |profile, staging| {
            assert!(
                !output.exists(),
                "active authority must not be visible during generation"
            );
            macos::generate(profile, staging)
        })
        .unwrap();
        assert_eq!(paths.native_config, output.join("config.json"));
        assert!(resume(&profile(), &output).is_ok());
        assert!(
            siblings[0].path().exists(),
            "incomplete sibling stays separate from active authority"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn atomic_publication_never_replaces_a_concurrently_created_slot() {
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
            "pairing-race-test-{}-{}",
            std::process::id(),
            hex::encode(getrandom_id()),
        ));
        std::fs::create_dir(&base).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(base.clone());
        let output = base.join("active");
        let result = macos::prepare_with(&profile(), &output, |profile, staging| {
            let paths = macos::generate(profile, staging)?;
            std::fs::create_dir(&output).unwrap();
            Ok(paths)
        });
        assert!(result.is_err());
        assert_eq!(std::fs::read_dir(&output).unwrap().count(), 0);
        assert_eq!(std::fs::read_dir(&base).unwrap().count(), 2);
    }
}
