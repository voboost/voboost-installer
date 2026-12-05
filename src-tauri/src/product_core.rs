//! Tauri-independent product manifest and packaged-artifact core.
#![allow(dead_code)]

use ed25519_dalek::{Signature, VerifyingKey};
use semver::Version;
use serde::de::{DeserializeOwned, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Number, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt;
use std::fs::File;
use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::io::{Seek, SeekFrom};
use std::path::Path;
use std::path::PathBuf;

pub const MANIFEST_NAME: &str = "voboost.json";
pub const MANIFEST_SIGNATURE_NAME: &str = "voboost.json.sig";
pub const STAGING_DESCRIPTOR_NAME: &str = "staging.json";
pub const WINDOWS_READABLE_LICENSES: &[(&str, &str)] = &[
    (
        "android-jvm-NOTICES.txt",
        "91fdca4183a059ac2811dbb338f001caf7e0badee6fadf6ff3eb7596bf6c0602",
    ),
    (
        "rust-standard-library-NOTICES.html",
        "68129500b616d5838629e68f55ff3aed5e096dacf60ce9eb41bbe599a563afa6",
    ),
    (
        "LICENSE",
        "1ad31a0a4fbab5c2e220a1ed351e48d6803a62798b492f8f7fd721d85b96cf84",
    ),
    (
        "LICENSE.ru.md",
        "3ef383ba58ddfea59af2dfe34d1607744300ea800b76d7b2996a7c9a71cdb24e",
    ),
    (
        "native-runtime-NOTICES.txt",
        "db98806e173362991c8e6b26594fb5c7a4b34e3f6858d77be2bb7f36b47114ef",
    ),
    (
        "native-rust-NOTICES.txt",
        "3e319627dead37a54a95e91e1e0fd6cd157aae5c1ccba310124d36799c08fc76",
    ),
    (
        "yyjson-LICENSE.txt",
        "45e384d3d52c73cba3a64d6e6c25d47cd738cd8a55c30629e3201046eda62947",
    ),
    (
        "lsplant-LICENSE.txt",
        "09acdfb5bfb7aaed93d7d7fa5cebfc7350c555847d2ed07b5b9716da43670e04",
    ),
    (
        "dobby-LICENSE.txt",
        "43070e2d4e532684de521b885f385d0841030efa2b1a20bafb76133a5e1379c1",
    ),
    (
        "libsepol-COPYING.txt",
        "6095e9ffa777dd22839f7801aa845b31c9ed07f3d6bf8a26dc5d2dec8ccc0ef3",
    ),
    (
        "installer-windows-rust-NOTICES.txt",
        "85f6aed3e5a75ec07860fe1c14e0886c9a47e1c31fe66f65fc13d2b85f3d331e",
    ),
    (
        "installer-frontend-NOTICES.txt",
        "18dee0271a00c15d9a9e9b0d78cf9f4b7cef506c1329eef07a91b18e2eb50d9a",
    ),
];
const ADB_LICENSE_NAME: &str = "ADB-LICENSE.txt";
pub const MAX_MANIFEST_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_STAGING_DESCRIPTOR_BYTES: usize = 4096;
pub(crate) const MAX_ARTIFACTS: usize = 1024;
const MAX_VERSION_CODE: u64 = 2_100_000_000;
const PACKAGE_MAGIC: &[u8; 10] = b"VBOOSTPKG1";
const PACKAGE_TRAILER_BYTES: u64 = 18;
const MAX_PACKAGE_TABLE_BYTES: u64 = 1024 * 1024;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Manifest {
    pub schema_version: u32,
    pub release_identity: String,
    pub compatibility: Compatibility,
    pub artifacts: Vec<Artifact>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Compatibility {
    pub installer_protocol: u32,
    pub operation_protocol: u32,
    pub app_daemon_protocol: u32,
    pub agent_catalog_schema: u32,
    pub agent_entry_abi: u32,
    pub implant_abi: u32,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Artifact {
    pub role: ArtifactRole,
    pub file: String,
    pub size: u64,
    pub sha256: String,
    pub activation: Activation,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub package_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version_code: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub certificate_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub abi: Option<Abi>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource: Option<ResourceMetadata>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResourceMetadata {
    pub owner: String,
    pub locale: String,
    pub target_package: String,
    pub compatibility_schema: u32,
    pub overlay_package: String,
    pub coverage_ledger: ResourceFile,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResourceFile {
    pub file: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EmulatorAcceptance {
    pub attempt_token: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StagingDescriptor {
    pub schema_version: u32,
    pub transaction_id: String,
    pub release_identity: String,
    pub manifest_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emulator_acceptance: Option<EmulatorAcceptance>,
}

impl StagingDescriptor {
    pub fn new(
        transaction_id: String,
        release_identity: String,
        manifest_sha256: String,
    ) -> Result<Self, String> {
        let value = Self {
            schema_version: 1,
            transaction_id,
            release_identity,
            manifest_sha256,
            emulator_acceptance: None,
        };
        value.validate()?;
        Ok(value)
    }

    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        if bytes.is_empty() || bytes.len() > MAX_STAGING_DESCRIPTOR_BYTES {
            return Err("staging.json byte envelope is invalid".to_string());
        }
        let value: Self = parse_canonical(bytes, STAGING_DESCRIPTOR_NAME)?;
        value.validate()?;
        Ok(value)
    }

    pub fn canonical_bytes(&self) -> Result<Vec<u8>, String> {
        self.validate()?;
        let mut bytes =
            serde_json::to_vec(self).map_err(|_| "cannot serialize staging.json".to_string())?;
        bytes.push(b'\n');
        Ok(bytes)
    }

    fn validate(&self) -> Result<(), String> {
        if self.schema_version != 1
            || !lower_hash(&self.transaction_id)
            || self.release_identity.is_empty()
            || self.release_identity.len() > 128
            || Version::parse(&self.release_identity)
                .ok()
                .is_none_or(|version| version.to_string() != self.release_identity)
            || !lower_hash(&self.manifest_sha256)
            || self
                .emulator_acceptance
                .as_ref()
                .is_some_and(|value| !lower_hash(&value.attempt_token))
        {
            return Err("staging.json identity is invalid".to_string());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ArtifactRole {
    App,
    Daemon,
    Inject,
    Install,
    Restore,
    Uninstall,
    Selinux,
    Init,
    RestoreAuthorization,
    RestoreSignature,
    Implant,
    Lsplant,
    AgentCatalog,
    AgentCatalogSignature,
    AgentCommon,
    AgentModule,
    QnxDaemon,
    QnxInit,
    QnxImplant,
    QnxRuntime,
    QnxAgentModule,
    ResourceApk,
    ResourceLedger,
    QnxResourcePack,
    QnxResourceLedger,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Activation {
    PackageInstaller,
    NativeRuntime,
    Init,
    RestoreAuthority,
    AgentGeneration,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum Abi {
    #[serde(rename = "arm64-v8a")]
    Arm64V8a,
    #[serde(rename = "armeabi-v7a")]
    ArmeabiV7a,
    #[serde(rename = "qnx-aarch64")]
    QnxAarch64,
}

impl Manifest {
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        if bytes.is_empty() || bytes.len() > MAX_MANIFEST_BYTES {
            return Err("voboost.json byte envelope is invalid".to_string());
        }
        let manifest: Self = parse_canonical(bytes, MANIFEST_NAME)?;
        manifest.validate()?;
        Ok(manifest)
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.schema_version != 1
            || self.release_identity.len() > 128
            || Version::parse(&self.release_identity)
                .ok()
                .is_none_or(|value| value.to_string() != self.release_identity)
        {
            return Err("voboost.json release identity is invalid".to_string());
        }
        if [
            self.compatibility.installer_protocol,
            self.compatibility.operation_protocol,
            self.compatibility.app_daemon_protocol,
            self.compatibility.agent_catalog_schema,
            self.compatibility.agent_entry_abi,
            self.compatibility.implant_abi,
        ] != [1, 1, 1, 2, 1, 1]
        {
            return Err("unsupported compatibility contract".to_string());
        }
        if self.artifacts.is_empty() || self.artifacts.len() > MAX_ARTIFACTS {
            return Err("artifacts count is outside the supported bound".to_string());
        }
        let mut files = BTreeSet::new();
        let mut roles = BTreeMap::<ArtifactRole, usize>::new();
        let mut previous = None;
        for artifact in &self.artifacts {
            validate_basename(&artifact.file)?;
            if !files.insert(artifact.file.as_str()) {
                return Err(format!("duplicate artifact filename {}", artifact.file));
            }
            *roles.entry(artifact.role).or_default() += 1;
            if artifact.size == 0 || artifact.size > maximum_size(artifact.role) {
                return Err(format!("artifact {} has unsafe size", artifact.file));
            }
            if !lower_hash(&artifact.sha256) {
                return Err(format!("artifact {} has invalid sha256", artifact.file));
            }
            if (artifact.role, artifact.activation, artifact.abi) != classify(&artifact.file)? {
                return Err(format!(
                    "artifact {} metadata does not match its canonical filename",
                    artifact.file
                ));
            }
            let key = (role_rank(artifact.role), artifact.file.as_str());
            if previous.is_some_and(|value| value >= key) {
                return Err("artifacts are not in canonical role/name order".to_string());
            }
            previous = Some(key);
            if artifact.role == ArtifactRole::ResourceApk {
                let resource = artifact
                    .resource
                    .as_ref()
                    .ok_or("resource APK requires descriptor")?;
                let valid_package = |v: &str| {
                    v.len() <= 255
                        && v.split('.').count() >= 2
                        && v.split('.').all(|s| {
                            !s.is_empty()
                                && s.as_bytes()[0].is_ascii_alphabetic()
                                && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                        })
                };
                if !matches!(
                    (resource.owner.as_str(), resource.locale.as_str()),
                    ("i18n-ru", "ru") | ("i18n-en", "en")
                ) || !artifact
                    .file
                    .starts_with(&format!("resource-{}-", resource.owner))
                    || !valid_package(&resource.target_package)
                    || !valid_package(&resource.overlay_package)
                    || !resource
                        .overlay_package
                        .starts_with("ru.voboost.translation.")
                    || resource.target_package == resource.overlay_package
                    || resource.compatibility_schema != 1
                    || artifact.package_name.as_deref() != Some(resource.overlay_package.as_str())
                    || !artifact
                        .version_code
                        .is_some_and(|v| (1..=MAX_VERSION_CODE).contains(&v))
                    || !artifact
                        .certificate_sha256
                        .as_deref()
                        .is_some_and(lower_hash)
                {
                    return Err("resource APK identity rejected".into());
                }
                let ledger = &resource.coverage_ledger;
                validate_basename(&ledger.file)?;
                if ledger.size == 0
                    || ledger.size > 1024 * 1024
                    || !lower_hash(&ledger.sha256)
                    || !self.artifacts.iter().any(|a| {
                        a.file == ledger.file
                            && a.role == ArtifactRole::ResourceLedger
                            && a.size == ledger.size
                            && a.sha256 == ledger.sha256
                    })
                {
                    return Err("resource ledger absent or identity differs".into());
                }
            } else if artifact.resource.is_some() {
                return Err("resource descriptor on foreign artifact role".into());
            }
            let has_apk = artifact.package_name.is_some()
                || artifact.version_code.is_some()
                || artifact.certificate_sha256.is_some();
            if artifact.role == ArtifactRole::App {
                if artifact.package_name.as_deref() != Some("ru.voboost")
                    || !artifact
                        .version_code
                        .is_some_and(|value| (1..=MAX_VERSION_CODE).contains(&value))
                    || !artifact
                        .certificate_sha256
                        .as_deref()
                        .is_some_and(lower_hash)
                {
                    return Err("app artifact requires exact APK identity metadata".to_string());
                }
            } else if has_apk && artifact.role != ArtifactRole::ResourceApk {
                return Err("APK metadata is only allowed on role app".to_string());
            }
        }
        let mut overlay_packages = BTreeSet::new();
        for resource in self.artifacts.iter().filter_map(|a| a.resource.as_ref()) {
            if !overlay_packages.insert(resource.overlay_package.as_str()) {
                return Err("duplicate resource overlay package".into());
            }
        }
        for ledger in self
            .artifacts
            .iter()
            .filter(|a| a.role == ArtifactRole::ResourceLedger)
        {
            if self
                .artifacts
                .iter()
                .filter_map(|a| a.resource.as_ref())
                .filter(|r| r.coverage_ledger.file == ledger.file)
                .count()
                != 1
            {
                return Err("resource ledger must have exactly one resource APK owner".into());
            }
        }
        for artifact in self.artifacts.iter().filter(|a| {
            matches!(
                a.role,
                ArtifactRole::QnxResourcePack | ArtifactRole::QnxResourceLedger
            )
        }) {
            let (suffix, peer_suffix, peer_role) = if artifact.role == ArtifactRole::QnxResourcePack
            {
                (".kzb", ".json", ArtifactRole::QnxResourceLedger)
            } else {
                (".json", ".kzb", ArtifactRole::QnxResourcePack)
            };
            let peer = format!(
                "{}{peer_suffix}",
                artifact
                    .file
                    .strip_suffix(suffix)
                    .ok_or("QNX resource suffix")?
            );
            if !self
                .artifacts
                .iter()
                .any(|a| a.file == peer && a.role == peer_role)
            {
                return Err("QNX resource requires exact same-stem pack and ledger".into());
            }
        }
        for (role, count) in roles {
            if !matches!(
                role,
                ArtifactRole::Implant
                    | ArtifactRole::Lsplant
                    | ArtifactRole::AgentModule
                    | ArtifactRole::QnxAgentModule
                    | ArtifactRole::ResourceApk
                    | ArtifactRole::ResourceLedger
                    | ArtifactRole::QnxResourcePack
                    | ArtifactRole::QnxResourceLedger
            ) && count != 1
            {
                return Err(format!("singleton role {role:?} appears {count} times"));
            }
        }
        for required in required_inventory() {
            if !files.contains(required) {
                return Err(format!("required artifact {required} is missing"));
            }
        }
        if !self
            .artifacts
            .iter()
            .any(|artifact| artifact.role == ArtifactRole::AgentModule)
        {
            return Err("at least one agent module DEX is required".to_string());
        }
        Ok(())
    }

    pub fn artifact(&self, name: &str) -> Result<&Artifact, String> {
        self.artifacts
            .iter()
            .find(|artifact| artifact.file == name)
            .ok_or_else(|| format!("voboost.json lacks {name}"))
    }
}

pub fn verify_manifest_signature(
    bytes: &[u8],
    signature: &[u8],
    public_key: &[u8; 32],
) -> Result<Manifest, String> {
    let signature = Signature::from_slice(signature)
        .map_err(|_| "voboost.json signature is not raw Ed25519".to_string())?;
    VerifyingKey::from_bytes(public_key)
        .map_err(|_| "voboost.json public key is invalid".to_string())?
        .verify_strict(bytes, &signature)
        .map_err(|_| "voboost.json signature is invalid".to_string())?;
    Manifest::parse(bytes)
}

pub trait ArtifactSource: Send + Sync {
    fn list(&self, maximum_entries: usize) -> Result<Vec<String>, String>;
    fn open(&self, name: &str) -> Result<Box<dyn Read + Send>, String>;
}

const MAC_ICON: (&str, &str) = (
    "icon.icns",
    "f58a4f34264dfc0509bee18f751f880047f8eca9f00daf56dbaa56b7ee9ef2f6",
);

pub const MAC_READABLE_LICENSES: &[(&str, &str)] = &[
    (
        "installer-native-adb-NOTICES.txt",
        "9b8776cbf0eb80d7330fb14d8e013520fcfaaec3520cbbb2941b984bd5b32035",
    ),
    (
        "android-jvm-NOTICES.txt",
        "91fdca4183a059ac2811dbb338f001caf7e0badee6fadf6ff3eb7596bf6c0602",
    ),
    (
        "LICENSE",
        "1ad31a0a4fbab5c2e220a1ed351e48d6803a62798b492f8f7fd721d85b96cf84",
    ),
    (
        "LICENSE.ru.md",
        "3ef383ba58ddfea59af2dfe34d1607744300ea800b76d7b2996a7c9a71cdb24e",
    ),
    (
        "native-runtime-NOTICES.txt",
        "db98806e173362991c8e6b26594fb5c7a4b34e3f6858d77be2bb7f36b47114ef",
    ),
    (
        "native-rust-NOTICES.txt",
        "3e319627dead37a54a95e91e1e0fd6cd157aae5c1ccba310124d36799c08fc76",
    ),
    (
        "yyjson-LICENSE.txt",
        "45e384d3d52c73cba3a64d6e6c25d47cd738cd8a55c30629e3201046eda62947",
    ),
    (
        "lsplant-LICENSE.txt",
        "09acdfb5bfb7aaed93d7d7fa5cebfc7350c555847d2ed07b5b9716da43670e04",
    ),
    (
        "dobby-LICENSE.txt",
        "43070e2d4e532684de521b885f385d0841030efa2b1a20bafb76133a5e1379c1",
    ),
    (
        "libsepol-COPYING.txt",
        "6095e9ffa777dd22839f7801aa845b31c9ed07f3d6bf8a26dc5d2dec8ccc0ef3",
    ),
    (
        "installer-frontend-NOTICES.txt",
        "18dee0271a00c15d9a9e9b0d78cf9f4b7cef506c1329eef07a91b18e2eb50d9a",
    ),
    (
        "rust-standard-library-NOTICES.html",
        "68129500b616d5838629e68f55ff3aed5e096dacf60ce9eb41bbe599a563afa6",
    ),
    (
        "installer-mac-rust-NOTICES.txt",
        "a02072d53393d10f5184161129298307ac22841ee45f180f2ea542b480a377cd",
    ),
];
pub struct DirectoryArtifactSource {
    root: PathBuf,
    mac_licenses: bool,
}

impl DirectoryArtifactSource {
    pub fn new(root: PathBuf) -> Result<Self, String> {
        let metadata = std::fs::symlink_metadata(&root)
            .map_err(|_| "packaged product resource directory is missing".to_string())?;
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
            return Err("packaged product resource directory is unsafe".to_string());
        }
        Ok(Self {
            root,
            mac_licenses: false,
        })
    }
}

impl DirectoryArtifactSource {
    pub fn new_packaged_mac(root: PathBuf) -> Result<Self, String> {
        let mut source = Self::new(root)?;
        source.verify_mac_licenses()?;
        source.mac_licenses = true;
        Ok(source)
    }
    fn verify_mac_licenses(&self) -> Result<(), String> {
        for (name, expected) in MAC_READABLE_LICENSES
            .iter()
            .chain(std::iter::once(&MAC_ICON))
        {
            let path = self.root.join(name);
            let metadata =
                std::fs::symlink_metadata(&path).map_err(|_| "Mac readable license missing")?;
            if !metadata.is_file()
                || metadata.file_type().is_symlink()
                || metadata.len() == 0
                || metadata.len() > 4 * 1024 * 1024
            {
                return Err("Mac readable license must be bounded regular file".into());
            }
            let mut options = OpenOptions::new();
            options.read(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
            }
            let mut file = options
                .open(path)
                .map_err(|_| "Mac readable license unavailable")?;
            let mut bytes = Vec::new();
            (&mut file)
                .take(4 * 1024 * 1024 + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| "cannot read Mac readable license")?;
            if hex::encode(Sha256::digest(&bytes)) != *expected {
                return Err("Mac readable license identity differs".into());
            }
        }
        Ok(())
    }
}

impl ArtifactSource for DirectoryArtifactSource {
    fn list(&self, maximum_entries: usize) -> Result<Vec<String>, String> {
        if self.mac_licenses {
            self.verify_mac_licenses()?;
        }
        let mut names = Vec::new();
        let mut encountered = 0_usize;
        for entry in std::fs::read_dir(&self.root)
            .map_err(|_| "cannot enumerate packaged product resources".to_string())?
        {
            encountered = encountered
                .checked_add(1)
                .ok_or_else(|| "packaged product resource count overflow".to_string())?;
            if encountered
                > maximum_entries.saturating_add(
                    2 + if self.mac_licenses {
                        MAC_READABLE_LICENSES.len() + 1
                    } else {
                        0
                    },
                )
            {
                return Err("packaged product resources exceed the manifest bound".to_string());
            }
            let entry = entry.map_err(|_| "cannot inspect packaged product entry".to_string())?;
            let metadata = entry
                .file_type()
                .map_err(|_| "cannot inspect packaged product entry type".to_string())?;
            if !metadata.is_file() || metadata.is_symlink() {
                return Err("packaged product resources must be flat regular files".to_string());
            }
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| "packaged product filename is not UTF-8".to_string())?;
            if self.mac_licenses
                && MAC_READABLE_LICENSES
                    .iter()
                    .chain(std::iter::once(&MAC_ICON))
                    .any(|(entry, _)| *entry == name)
            {
                continue;
            }
            if matches!(name.as_str(), "adb" | ADB_LICENSE_NAME) {
                if self.mac_licenses {
                    return Err(
                        "external ADB resources are forbidden in native macOS packages".into(),
                    );
                }
                continue;
            }
            validate_basename(&name)?;
            names.push(name);
        }
        names.sort();
        Ok(names)
    }

    fn open(&self, name: &str) -> Result<Box<dyn Read + Send>, String> {
        if self.mac_licenses
            && MAC_READABLE_LICENSES
                .iter()
                .chain(std::iter::once(&MAC_ICON))
                .any(|(entry, _)| *entry == name)
        {
            return Err(
                "Mac readable licenses are outside signed device artifact authority".into(),
            );
        }
        validate_basename(name)?;
        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
        }
        let file = options
            .open(self.root.join(name))
            .map_err(|_| format!("packaged product artifact {name} is unavailable"))?;
        if !file
            .metadata()
            .map_err(|_| format!("cannot inspect packaged product artifact {name}"))?
            .is_file()
        {
            return Err(format!("packaged product artifact {name} is not regular"));
        }
        Ok(Box::new(file))
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PackageTable {
    schema_version: u32,
    payload_start: u64,
    entries: Vec<PackageEntry>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PackageEntry {
    name: String,
    offset: u64,
    size: u64,
    compression: String,
    sha256: String,
}

pub struct ExecutableArtifactSource {
    executable: PathBuf,
    entries: BTreeMap<String, (u64, u64, String)>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExecutableOverlay {
    Windows,
    Linux,
}

impl ExecutableArtifactSource {
    pub fn open_current() -> Result<Self, String> {
        let executable =
            std::env::current_exe().map_err(|_| "cannot resolve current executable")?;
        #[cfg(target_os = "windows")]
        {
            Self::open_for_target(executable, ExecutableOverlay::Windows)
        }
        #[cfg(target_os = "linux")]
        {
            Self::open_for_target(executable, ExecutableOverlay::Linux)
        }
        #[cfg(not(any(target_os = "windows", target_os = "linux")))]
        {
            let _ = executable;
            Err("executable product packages are unsupported on this target".to_string())
        }
    }

    pub fn open_for_target(
        executable: PathBuf,
        overlay: ExecutableOverlay,
    ) -> Result<Self, String> {
        let mut file = File::open(&executable)
            .map_err(|_| "cannot open executable product package".to_string())?;
        let length = file
            .metadata()
            .map_err(|_| "cannot inspect executable product package".to_string())?
            .len();
        if length < PACKAGE_TRAILER_BYTES {
            return Err("executable product package lacks its trailer".to_string());
        }
        file.seek(SeekFrom::End(-(PACKAGE_TRAILER_BYTES as i64)))
            .map_err(|_| "cannot seek executable product package trailer".to_string())?;
        let mut trailer = [0_u8; PACKAGE_TRAILER_BYTES as usize];
        file.read_exact(&mut trailer)
            .map_err(|_| "cannot read executable product package trailer".to_string())?;
        if &trailer[8..] != PACKAGE_MAGIC {
            return Err("executable product package magic is invalid".to_string());
        }
        let table_length = u64::from_le_bytes(trailer[..8].try_into().unwrap());
        if table_length == 0
            || table_length > MAX_PACKAGE_TABLE_BYTES
            || table_length + PACKAGE_TRAILER_BYTES > length
        {
            return Err("executable product package table size is invalid".to_string());
        }
        let table_start = length - PACKAGE_TRAILER_BYTES - table_length;
        file.seek(SeekFrom::Start(table_start))
            .map_err(|_| "cannot seek executable product package table".to_string())?;
        let mut table_bytes = vec![0_u8; table_length as usize];
        file.read_exact(&mut table_bytes)
            .map_err(|_| "cannot read executable product package table".to_string())?;
        let table: PackageTable = parse_canonical(&table_bytes, "executable package table")?;
        if table.schema_version != 1 || table.entries.is_empty() {
            return Err("executable product package table fields are invalid".to_string());
        }
        let mut entries = BTreeMap::new();
        let mut expected_offset = table.payload_start;
        let mut previous_name = None;
        for entry in table.entries {
            validate_basename(&entry.name)?;
            if entry.compression != "none"
                || entry.size == 0
                || !lower_hash(&entry.sha256)
                || entry.offset != expected_offset
                || previous_name
                    .as_deref()
                    .is_some_and(|previous| previous >= entry.name.as_str())
                || entries
                    .insert(
                        entry.name.clone(),
                        (entry.offset, entry.size, entry.sha256.clone()),
                    )
                    .is_some()
            {
                return Err("executable product package entry is invalid".to_string());
            }
            expected_offset = expected_offset
                .checked_add(entry.size)
                .ok_or_else(|| "executable product package offset overflow".to_string())?;
            previous_name = Some(entry.name);
        }
        if expected_offset != table_start {
            return Err(
                "executable product package has a gap, overlap, or trailing data".to_string(),
            );
        }
        let runtime = entries
            .keys()
            .filter(|name| is_host_overlay(name))
            .cloned()
            .collect::<BTreeSet<_>>();
        let mut expected_runtime = [
            ADB_LICENSE_NAME,
            "AdbWinApi.dll",
            "AdbWinUsbApi.dll",
            "adb.exe",
        ]
        .into_iter()
        .map(str::to_string)
        .collect::<BTreeSet<_>>();
        expected_runtime.extend(
            WINDOWS_READABLE_LICENSES
                .iter()
                .map(|(name, _)| name.to_string()),
        );
        let runtime_valid = match overlay {
            ExecutableOverlay::Windows => runtime == expected_runtime,
            ExecutableOverlay::Linux => runtime.is_empty(),
        };
        if !runtime_valid {
            return Err("executable package runtime overlay differs from target".to_string());
        }
        if overlay == ExecutableOverlay::Windows {
            for (name, expected) in WINDOWS_READABLE_LICENSES {
                let (offset, size, table_sha) =
                    entries.get(*name).ok_or("missing readable license")?;
                if *size > 4 * 1024 * 1024 || table_sha != expected {
                    return Err("readable license table identity differs".into());
                }
                file.seek(SeekFrom::Start(*offset))
                    .map_err(|_| "cannot seek readable license")?;
                let mut bytes = vec![0_u8; *size as usize];
                file.read_exact(&mut bytes)
                    .map_err(|_| "cannot read readable license")?;
                if hex::encode(Sha256::digest(&bytes)) != *expected {
                    return Err("readable license byte identity differs".into());
                }
            }
        }
        Ok(Self {
            executable,
            entries,
        })
    }

    pub fn read_readable_license(&self, name: &str) -> Result<Vec<u8>, String> {
        let expected = if name == ADB_LICENSE_NAME {
            "619a0f10825d687640f4924a47286d2c285faa5339301cc92b9168ab334412ad"
        } else {
            WINDOWS_READABLE_LICENSES
                .iter()
                .find(|(entry, _)| *entry == name)
                .map(|(_, digest)| *digest)
                .ok_or("unknown packaged license document")?
        };
        let (_, size, table_sha) = self.entries.get(name).ok_or("missing readable license")?;
        if *size == 0 || *size > 4 * 1024 * 1024 || table_sha.as_str() != expected {
            return Err("readable license table identity differs".into());
        }
        let mut bytes = Vec::new();
        self.open_entry(name)?
            .take(4 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "cannot read readable license")?;
        if bytes.len() as u64 != *size || hex::encode(Sha256::digest(&bytes)) != expected {
            return Err("readable license bytes differ".into());
        }
        Ok(bytes)
    }

    pub fn extract_readable_licenses(&self, directory: &Path) -> Result<(), String> {
        if !directory.is_absolute() {
            return Err("licenses directory must be absolute".into());
        }
        let mut verified = Vec::new();
        for (name, expected_sha) in WINDOWS_READABLE_LICENSES {
            let (_, size, table_sha) = self.entries.get(*name).ok_or("missing readable license")?;
            if size > &(4 * 1024 * 1024) || table_sha != expected_sha {
                return Err("readable license table identity differs".into());
            }
            let mut bytes = Vec::new();
            self.open_entry(name)?
                .read_to_end(&mut bytes)
                .map_err(|_| "cannot read readable license")?;
            if bytes.len() as u64 != *size || hex::encode(Sha256::digest(&bytes)) != *expected_sha {
                return Err("readable license bytes differ".into());
            }
            verified.push((*name, bytes));
        }
        std::fs::create_dir(directory).map_err(|_| "licenses directory must be new")?;
        for (name, bytes) in verified {
            let mut output = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(directory.join(name))
                .map_err(|_| "cannot create readable license")?;
            output
                .write_all(&bytes)
                .and_then(|_| output.sync_all())
                .map_err(|_| "cannot persist readable license")?;
        }
        Ok(())
    }

    pub fn extract_windows_runtime(&self, directory: &Path) -> Result<(), String> {
        let names = ["AdbWinApi.dll", "AdbWinUsbApi.dll", "adb.exe"];
        if names.iter().any(|name| !self.entries.contains_key(*name)) {
            return Err("executable package lacks the Windows ADB runtime".to_string());
        }
        std::fs::create_dir(directory)
            .map_err(|_| "cannot create private Windows ADB directory".to_string())?;
        for name in names {
            let (_, expected_size, expected_sha256) = self.entries[name].clone();
            let mut input = self.open_entry(name)?;
            let destination = directory.join(name);
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            let mut output = options
                .open(&destination)
                .map_err(|_| "cannot create extracted Windows ADB file".to_string())?;
            let mut hasher = Sha256::new();
            let mut size = 0_u64;
            let mut buffer = [0_u8; 64 * 1024];
            loop {
                let read = input
                    .read(&mut buffer)
                    .map_err(|_| "cannot read embedded Windows ADB file".to_string())?;
                if read == 0 {
                    break;
                }
                size += read as u64;
                hasher.update(&buffer[..read]);
                output
                    .write_all(&buffer[..read])
                    .map_err(|_| "cannot write extracted Windows ADB file".to_string())?;
            }
            output
                .sync_all()
                .map_err(|_| "cannot persist extracted Windows ADB file".to_string())?;
            if size != expected_size || hex::encode(hasher.finalize()) != expected_sha256 {
                return Err("extracted Windows ADB identity mismatch".to_string());
            }
        }
        Ok(())
    }

    fn open_entry(&self, name: &str) -> Result<Box<dyn Read + Send>, String> {
        let (offset, size, _) = self
            .entries
            .get(name)
            .cloned()
            .ok_or_else(|| format!("executable package lacks {name}"))?;
        let mut file = File::open(&self.executable)
            .map_err(|_| "cannot reopen executable product package".to_string())?;
        file.seek(SeekFrom::Start(offset))
            .map_err(|_| "cannot seek executable product artifact".to_string())?;
        Ok(Box::new(file.take(size)))
    }
}

impl ArtifactSource for ExecutableArtifactSource {
    fn list(&self, maximum_entries: usize) -> Result<Vec<String>, String> {
        let names = self
            .entries
            .keys()
            .filter(|name| !is_host_overlay(name))
            .cloned()
            .collect::<Vec<_>>();
        if names.len() > maximum_entries {
            return Err("executable product resources exceed the manifest bound".to_string());
        }
        Ok(names)
    }

    fn open(&self, name: &str) -> Result<Box<dyn Read + Send>, String> {
        if is_host_overlay(name) {
            return Err("Windows ADB runtime is outside ArtifactSource authority".to_string());
        }
        self.open_entry(name)
    }
}

fn is_host_overlay(name: &str) -> bool {
    WINDOWS_READABLE_LICENSES
        .iter()
        .any(|(entry, _)| *entry == name)
        || matches!(
            name,
            ADB_LICENSE_NAME | "AdbWinApi.dll" | "AdbWinUsbApi.dll" | "adb.exe"
        )
}

pub struct VerifiedProduct<S: ArtifactSource> {
    source: S,
    pub manifest: Manifest,
    manifest_bytes: Vec<u8>,
    signature_bytes: Vec<u8>,
    public_key: [u8; 32],
}

impl<S: ArtifactSource> VerifiedProduct<S> {
    pub(crate) fn manifest_bytes(&self) -> &[u8] {
        &self.manifest_bytes
    }

    #[cfg(all(feature = "emulator-driver", target_os = "macos", voboost_native_adb))]
    pub(crate) fn manifest_signature(&self) -> &[u8] {
        &self.signature_bytes
    }

    pub(crate) fn public_key(&self) -> &[u8; 32] {
        &self.public_key
    }

    pub fn open(source: S, public_key: &[u8; 32]) -> Result<Self, String> {
        let manifest_bytes = read_bounded(
            source.open(MANIFEST_NAME)?,
            MAX_MANIFEST_BYTES as u64,
            MANIFEST_NAME,
        )?;
        let signature_bytes = read_bounded(
            source.open(MANIFEST_SIGNATURE_NAME)?,
            64,
            MANIFEST_SIGNATURE_NAME,
        )?;
        if signature_bytes.len() != 64 {
            return Err("voboost.json.sig must contain exactly 64 bytes".to_string());
        }
        let manifest = verify_manifest_signature(&manifest_bytes, &signature_bytes, public_key)?;
        let mut expected = manifest
            .artifacts
            .iter()
            .map(|artifact| artifact.file.clone())
            .collect::<BTreeSet<_>>();
        expected.insert(MANIFEST_NAME.to_string());
        expected.insert(MANIFEST_SIGNATURE_NAME.to_string());
        let actual = source
            .list(expected.len())?
            .into_iter()
            .collect::<BTreeSet<_>>();
        if actual != expected {
            return Err("packaged product inventory differs from voboost.json".to_string());
        }
        let product = Self {
            source,
            manifest,
            manifest_bytes,
            signature_bytes,
            public_key: *public_key,
        };
        for artifact in &product.manifest.artifacts {
            product.verify_artifact(artifact)?;
        }
        product.verify_resource_inventory()?;
        Ok(product)
    }

    // Integration fragment for impl<S: ArtifactSource> VerifiedProduct<S>.
    // Uses resource-role.patch types and the shared contract byte inspector.
    // Invoke once from VerifiedProduct::open after all product artifact hashes pass.
    // It does NOT claim installed target identity or runtime overlay application.
    fn verify_resource_inventory(&self) -> Result<(), String> {
        let resources = self
            .manifest
            .artifacts
            .iter()
            .filter(|a| a.role == ArtifactRole::ResourceApk)
            .collect::<Vec<_>>();
        if resources.is_empty() {
            return Ok(());
        }
        let mut catalog_bytes = Vec::new();
        self.copy_verified("agents.json", &mut catalog_bytes)?;
        let catalog = validate_unique_json_value(&catalog_bytes)?;
        let agents = catalog
            .get("agents")
            .and_then(Value::as_array)
            .ok_or("resource owner catalog agents are absent")?;
        for artifact in resources {
            let descriptor = artifact
                .resource
                .as_ref()
                .ok_or("resource descriptor absent")?;
            if agents
                .iter()
                .filter(|a| a.get("id").and_then(Value::as_str) == Some(&descriptor.owner))
                .count()
                != 1
            {
                return Err("resource owner absent or ambiguous in authenticated catalog".into());
            }
            let mut apk = Vec::new();
            self.copy_verified(&artifact.file, &mut apk)?;
            voboost_contract_core::resource_apk::InspectedResourceApk::inspect(
                &apk,
                &descriptor.overlay_package,
                &descriptor.target_package,
                artifact
                    .version_code
                    .ok_or("resource version absent")?
                    .try_into()
                    .map_err(|_| "resource version overflows APK representation")?,
            )
            .map_err(|e| format!("resource APK byte admission: {e}"))?;
            let signer = voboost_contract_core::apk_signer::signer_sha256_v2_v3_bytes(&apk)?;
            if artifact.certificate_sha256.as_deref() != Some(hex::encode(signer).as_str()) {
                return Err("resource APK signing certificate differs from descriptor".into());
            }
            let mut ledger = Vec::new();
            self.copy_verified(&descriptor.coverage_ledger.file, &mut ledger)?;
            let ledger = validate_unique_json_value(&ledger)?;
            let scope = ledger.get("scope").and_then(Value::as_str);
            let valid_scope = if descriptor.locale == "en" {
                scope == Some("english-delta")
            } else {
                matches!(scope, Some("admission-subset" | "complete-ui-owner"))
            };

            if ledger.get("schema").and_then(Value::as_u64) != Some(1)
                || ledger.get("targetPackage").and_then(Value::as_str)
                    != Some(&descriptor.target_package)
                || ledger
                    .get("compatibility")
                    .and_then(|c| c.get("schemaVersion"))
                    .and_then(Value::as_u64)
                    != Some(u64::from(descriptor.compatibility_schema))
                || ledger.get("overlayPackage").and_then(Value::as_str)
                    != Some(&descriptor.overlay_package)
                || !valid_scope
            {
                return Err(
                    "resource ledger identity differs from authenticated descriptor".into(),
                );
            }
            let rows = ledger
                .get("resources")
                .and_then(Value::as_array)
                .ok_or("resource ledger rows absent")?;
            if rows.is_empty() || rows.len() > 32768 {
                return Err("resource ledger row bound".into());
            }
            let mut names = BTreeSet::new();
            for row in rows {
                let name = row
                    .get("resource")
                    .and_then(Value::as_str)
                    .ok_or("resource ledger name absent")?;
                let Some((kind, key)) = name.split_once('/') else {
                    return Err("resource ledger name malformed".into());
                };
                if !matches!(kind, "string" | "array" | "plurals")
                    || key.is_empty()
                    || !key
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.'))
                    || !matches!(key.as_bytes()[0],b'a'..=b'z'|b'A'..=b'Z'|b'_')
                    || !names.insert(name)
                    || !matches!(row.get("source").and_then(Value::as_str), Some("ru" | "en"))
                {
                    return Err("resource ledger invalid or duplicate row".into());
                }
            }
            voboost_contract_core::resource_compatibility::validate(
                &ledger["compatibility"],
                &descriptor.target_package,
                &names,
            )?;
            // Do not trust ledger.admission/runtimeApplied nor publish RU from scope.
            // The admitted Android owner must satisfy real Resources probes before activation.
        }
        Ok(())
    }

    pub fn list(&self) -> Result<Vec<String>, String> {
        self.source.list(self.manifest.artifacts.len() + 2)
    }

    pub fn identity(&self, name: &str) -> Result<(u64, String), String> {
        if name == MANIFEST_NAME {
            return Ok((
                self.manifest_bytes.len() as u64,
                hex::encode(Sha256::digest(&self.manifest_bytes)),
            ));
        }
        if name == MANIFEST_SIGNATURE_NAME {
            return Ok((
                self.signature_bytes.len() as u64,
                hex::encode(Sha256::digest(&self.signature_bytes)),
            ));
        }
        let artifact = self.manifest.artifact(name)?;
        Ok((artifact.size, artifact.sha256.clone()))
    }

    /// A pre-admission Install transaction is the signed product manifest
    /// identity. Reopening the same release therefore resumes only its exact
    /// staging tree; another release necessarily selects another transaction.
    pub fn install_transaction_id(&self) -> String {
        hex::encode(Sha256::digest(&self.manifest_bytes))
    }

    pub fn open_reader(&self, name: &str) -> Result<Box<dyn Read + Send>, String> {
        self.identity(name)?;
        self.source.open(name)
    }

    pub fn copy_verified(&self, name: &str, writer: &mut dyn Write) -> Result<(), String> {
        let (expected_size, expected_sha256) = self.identity(name)?;
        let mut reader = self.source.open(name)?;
        let mut hasher = Sha256::new();
        let mut buffer = [0_u8; 64 * 1024];
        let mut size = 0_u64;
        loop {
            let read = reader
                .read(&mut buffer)
                .map_err(|_| format!("cannot stream packaged artifact {name}"))?;
            if read == 0 {
                break;
            }
            size = size
                .checked_add(read as u64)
                .ok_or_else(|| format!("packaged artifact {name} size overflow"))?;
            if size > expected_size {
                return Err(format!("packaged artifact {name} exceeds declared size"));
            }
            hasher.update(&buffer[..read]);
            writer
                .write_all(&buffer[..read])
                .map_err(|_| format!("cannot upload packaged artifact {name}"))?;
        }
        if size != expected_size || hex::encode(hasher.finalize()) != expected_sha256 {
            return Err(format!("packaged artifact {name} identity mismatch"));
        }
        Ok(())
    }

    fn verify_artifact(&self, artifact: &Artifact) -> Result<(), String> {
        self.copy_verified(&artifact.file, &mut std::io::sink())
    }
}

fn read_bounded(
    mut reader: Box<dyn Read + Send>,
    maximum: u64,
    label: &str,
) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    reader
        .by_ref()
        .take(maximum + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| format!("cannot read {label}"))?;
    if bytes.is_empty() || bytes.len() as u64 > maximum {
        return Err(format!("{label} byte envelope is invalid"));
    }
    Ok(bytes)
}

fn parse_canonical<T>(bytes: &[u8], label: &str) -> Result<T, String>
where
    T: DeserializeOwned + Serialize,
{
    if bytes.last() != Some(&b'\n') || bytes[..bytes.len() - 1].last() == Some(&b'\n') {
        return Err(format!("{label} must end with exactly one LF"));
    }
    let value = serde_json::from_slice::<UniqueValue>(bytes)
        .map_err(|error| format!("parse {label}: {error}"))?
        .0;
    let parsed: T =
        serde_json::from_value(value).map_err(|error| format!("decode {label}: {error}"))?;
    let mut canonical =
        serde_json::to_vec(&parsed).map_err(|error| format!("encode {label}: {error}"))?;
    canonical.push(b'\n');
    if canonical != bytes {
        return Err(format!("{label} is not canonical"));
    }
    Ok(parsed)
}

pub(crate) fn validate_unique_json_value(bytes: &[u8]) -> Result<Value, String> {
    serde_json::from_slice::<UniqueValue>(bytes)
        .map(|value| value.0)
        .map_err(|_| "resident status JSON is malformed or contains duplicate keys".into())
}

pub(crate) fn validate_unique_json_object(bytes: &[u8]) -> Result<(), String> {
    let value = validate_unique_json_value(bytes)?;
    if !value.is_object() {
        return Err("resident status JSON is not an object".into());
    }
    Ok(())
}

struct UniqueValue(Value);

impl<'de> Deserialize<'de> for UniqueValue {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserializer.deserialize_any(UniqueVisitor).map(Self)
    }
}

struct UniqueVisitor;

impl<'de> Visitor<'de> for UniqueVisitor {
    type Value = Value;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("JSON without duplicate keys")
    }
    fn visit_bool<E>(self, value: bool) -> Result<Value, E> {
        Ok(Value::Bool(value))
    }
    fn visit_i64<E>(self, value: i64) -> Result<Value, E> {
        Ok(Value::Number(value.into()))
    }
    fn visit_u64<E>(self, value: u64) -> Result<Value, E> {
        Ok(Value::Number(value.into()))
    }
    fn visit_f64<E: serde::de::Error>(self, value: f64) -> Result<Value, E> {
        Number::from_f64(value)
            .map(Value::Number)
            .ok_or_else(|| E::custom("non-finite JSON number"))
    }
    fn visit_str<E>(self, value: &str) -> Result<Value, E> {
        Ok(Value::String(value.to_owned()))
    }
    fn visit_string<E>(self, value: String) -> Result<Value, E> {
        Ok(Value::String(value))
    }
    fn visit_none<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut sequence: A) -> Result<Value, A::Error> {
        let mut values = Vec::new();
        while let Some(value) = sequence.next_element::<UniqueValue>()? {
            values.push(value.0);
        }
        Ok(Value::Array(values))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut object: A) -> Result<Value, A::Error> {
        let mut keys = HashSet::new();
        let mut values = Map::new();
        while let Some(key) = object.next_key::<String>()? {
            if !keys.insert(key.clone()) {
                return Err(serde::de::Error::custom(format!(
                    "duplicate JSON key {key:?}"
                )));
            }
            values.insert(key, object.next_value::<UniqueValue>()?.0);
        }
        Ok(Value::Object(values))
    }
}

fn validate_basename(value: &str) -> Result<(), String> {
    if value.is_empty()
        || value.len() > 255
        || value == "."
        || value == ".."
        || value.contains('/')
        || value.contains('\\')
        || value.contains('\0')
    {
        return Err("artifact file must be a bounded basename".to_string());
    }
    Ok(())
}

fn lower_hash(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn maximum_size(role: ArtifactRole) -> u64 {
    match role {
        ArtifactRole::App => 128 * 1024 * 1024,
        ArtifactRole::ResourceApk => 16 * 1024 * 1024,
        ArtifactRole::ResourceLedger | ArtifactRole::QnxResourceLedger => 1024 * 1024,
        ArtifactRole::QnxResourcePack => 16 * 1024 * 1024,
        ArtifactRole::AgentCatalog | ArtifactRole::RestoreAuthorization => 4 * 1024 * 1024,
        ArtifactRole::AgentCatalogSignature | ArtifactRole::RestoreSignature => 64,
        ArtifactRole::AgentCommon | ArtifactRole::AgentModule => 64 * 1024 * 1024,
        _ => 64 * 1024 * 1024,
    }
}

fn required_inventory() -> BTreeSet<&'static str> {
    [
        "voboost-app.apk",
        "voboost-daemon",
        "voboost-inject",
        "voboost-install",
        "voboost-restore",
        "voboost-uninstall",
        "voboost-selinux",
        "voboost.rc",
        "restore.json",
        "restore.json.sig",
        "libimplant-arm64-v8a.so",
        "libimplant-armeabi-v7a.so",
        "agents.json",
        "agents.json.sig",
        "agent-common.dex",
        "voboost-cluster-daemon",
        "voboost-cluster-startup.sh",
        "libvoboost-cluster-inject.so",
        "libvoboost-runtime-cluster.so",
        "libagent-font-cyrillic.so",
    ]
    .into_iter()
    .collect()
}

fn classify(name: &str) -> Result<(ArtifactRole, Activation, Option<Abi>), String> {
    for (suffix, role) in [
        (".kzb", ArtifactRole::QnxResourcePack),
        (".json", ArtifactRole::QnxResourceLedger),
    ] {
        if let Some(stem) = name
            .strip_prefix("qnx-resource-i18n-ru-")
            .and_then(|s| s.strip_suffix(suffix))
        {
            if !stem.is_empty()
                && stem.len() <= 96
                && stem.split('-').all(|part| {
                    !part.is_empty()
                        && part
                            .bytes()
                            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
                })
            {
                return Ok((role, Activation::AgentGeneration, Some(Abi::QnxAarch64)));
            }
        }
    }
    if let Ok((role, _, _)) = voboost_contract_core::release::classify(name) {
        use voboost_contract_core::release::ArtifactRole as SharedRole;
        let resource_role = match role {
            SharedRole::ResourceApk => Some(ArtifactRole::ResourceApk),
            SharedRole::ResourceLedger => Some(ArtifactRole::ResourceLedger),
            _ => None,
        };
        if let Some(resource_role) = resource_role {
            return Ok((resource_role, Activation::AgentGeneration, None));
        }
    }
    let exact = match name {
        "voboost-cluster-daemon" => Some((
            ArtifactRole::QnxDaemon,
            Activation::NativeRuntime,
            Some(Abi::QnxAarch64),
        )),
        "voboost-cluster-startup.sh" => Some((ArtifactRole::QnxInit, Activation::Init, None)),
        "libvoboost-cluster-inject.so" => Some((
            ArtifactRole::QnxImplant,
            Activation::NativeRuntime,
            Some(Abi::QnxAarch64),
        )),
        "libvoboost-runtime-cluster.so" => Some((
            ArtifactRole::QnxRuntime,
            Activation::AgentGeneration,
            Some(Abi::QnxAarch64),
        )),
        "libagent-font-cyrillic.so" => Some((
            ArtifactRole::QnxAgentModule,
            Activation::AgentGeneration,
            Some(Abi::QnxAarch64),
        )),

        "voboost-app.apk" => Some((ArtifactRole::App, Activation::PackageInstaller, None)),
        "voboost-daemon" => Some((ArtifactRole::Daemon, Activation::NativeRuntime, None)),
        "voboost-inject" => Some((ArtifactRole::Inject, Activation::NativeRuntime, None)),
        "voboost-install" => Some((ArtifactRole::Install, Activation::NativeRuntime, None)),
        "voboost-restore" => Some((ArtifactRole::Restore, Activation::RestoreAuthority, None)),
        "voboost-uninstall" => Some((ArtifactRole::Uninstall, Activation::RestoreAuthority, None)),
        "voboost-selinux" => Some((ArtifactRole::Selinux, Activation::NativeRuntime, None)),
        "voboost.rc" => Some((ArtifactRole::Init, Activation::Init, None)),
        "restore.json" => Some((
            ArtifactRole::RestoreAuthorization,
            Activation::RestoreAuthority,
            None,
        )),
        "restore.json.sig" => Some((
            ArtifactRole::RestoreSignature,
            Activation::RestoreAuthority,
            None,
        )),
        "agents.json" => Some((
            ArtifactRole::AgentCatalog,
            Activation::AgentGeneration,
            None,
        )),
        "agents.json.sig" => Some((
            ArtifactRole::AgentCatalogSignature,
            Activation::AgentGeneration,
            None,
        )),
        "agent-common.dex" => Some((ArtifactRole::AgentCommon, Activation::AgentGeneration, None)),
        "libimplant-arm64-v8a.so" => Some((
            ArtifactRole::Implant,
            Activation::NativeRuntime,
            Some(Abi::Arm64V8a),
        )),
        "libimplant-armeabi-v7a.so" => Some((
            ArtifactRole::Implant,
            Activation::NativeRuntime,
            Some(Abi::ArmeabiV7a),
        )),
        "liblsplant-arm64-v8a.so" => Some((
            ArtifactRole::Lsplant,
            Activation::NativeRuntime,
            Some(Abi::Arm64V8a),
        )),
        "liblsplant-armeabi-v7a.so" => Some((
            ArtifactRole::Lsplant,
            Activation::NativeRuntime,
            Some(Abi::ArmeabiV7a),
        )),
        _ => None,
    };
    if let Some(value) = exact {
        return Ok(value);
    }
    if let Some(module) = name
        .strip_prefix("libagent-")
        .and_then(|value| value.strip_suffix(".so"))
    {
        if !module.is_empty()
            && module.split('-').all(|part| {
                !part.is_empty()
                    && part
                        .bytes()
                        .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
            })
        {
            return Ok((
                ArtifactRole::QnxAgentModule,
                Activation::AgentGeneration,
                Some(Abi::QnxAarch64),
            ));
        }
    }
    if name.starts_with("agent-") && name.ends_with(".dex") {
        let module = &name[6..name.len() - 4];
        if !module.is_empty()
            && module.split('-').all(|segment| {
                !segment.is_empty()
                    && segment
                        .bytes()
                        .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
            })
        {
            return Ok((ArtifactRole::AgentModule, Activation::AgentGeneration, None));
        }
    }
    Err(format!("unknown product artifact {name:?}"))
}

fn role_rank(role: ArtifactRole) -> u8 {
    match role {
        ArtifactRole::App => 0,
        ArtifactRole::Daemon => 1,
        ArtifactRole::Inject => 2,
        ArtifactRole::Install => 3,
        ArtifactRole::Restore => 4,
        ArtifactRole::Uninstall => 5,
        ArtifactRole::Selinux => 6,
        ArtifactRole::Init => 7,
        ArtifactRole::RestoreAuthorization => 8,
        ArtifactRole::RestoreSignature => 9,
        ArtifactRole::Implant => 10,
        ArtifactRole::Lsplant => 11,
        ArtifactRole::AgentCatalog => 12,
        ArtifactRole::AgentCatalogSignature => 13,
        ArtifactRole::AgentCommon => 14,
        ArtifactRole::AgentModule => 15,
        ArtifactRole::QnxDaemon => 16,
        ArtifactRole::QnxInit => 17,
        ArtifactRole::QnxImplant => 18,
        ArtifactRole::QnxRuntime => 19,
        ArtifactRole::QnxAgentModule => 20,
        ArtifactRole::ResourceApk => 21,
        ArtifactRole::ResourceLedger => 22,
        ArtifactRole::QnxResourcePack => 23,
        ArtifactRole::QnxResourceLedger => 24,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    const PRODUCT_VALID: &[u8] =
        include_bytes!("../../../voboost/release/fixtures/voboost/valid/minimal.json");
    #[test]
    fn product_parser_matches_the_canonical_product_fixture_corpus() {
        let valid: &[(&str, &[u8])] = &[
            ("minimal", PRODUCT_VALID),
            (
                "version-code-max",
                include_bytes!(
                    "../../../voboost/release/fixtures/voboost/valid/version-code-max.json"
                ),
            ),
        ];
        let invalid: &[(&str, &[u8])] = &[
            (
                "bad-agent-name",
                include_bytes!(
                    "../../../voboost/release/fixtures/voboost/invalid/bad-agent-name.json"
                ),
            ),
            (
                "bad-filename",
                include_bytes!(
                    "../../../voboost/release/fixtures/voboost/invalid/bad-filename.json"
                ),
            ),
            (
                "duplicate-key",
                include_bytes!(
                    "../../../voboost/release/fixtures/voboost/invalid/duplicate-key.json"
                ),
            ),
            (
                "missing-app-metadata",
                include_bytes!(
                    "../../../voboost/release/fixtures/voboost/invalid/missing-app-metadata.json"
                ),
            ),
            (
                "native-oversize",
                include_bytes!(
                    "../../../voboost/release/fixtures/voboost/invalid/native-oversize.json"
                ),
            ),
            (
                "noncanonical-semver",
                include_bytes!(
                    "../../../voboost/release/fixtures/voboost/invalid/noncanonical-semver.json"
                ),
            ),
            (
                "unknown-field",
                include_bytes!(
                    "../../../voboost/release/fixtures/voboost/invalid/unknown-field.json"
                ),
            ),
            (
                "version-code-over-max",
                include_bytes!(
                    "../../../voboost/release/fixtures/voboost/invalid/version-code-over-max.json"
                ),
            ),
            (
                "version-code-zero",
                include_bytes!(
                    "../../../voboost/release/fixtures/voboost/invalid/version-code-zero.json"
                ),
            ),
            (
                "wrong-activation",
                include_bytes!(
                    "../../../voboost/release/fixtures/voboost/invalid/wrong-activation.json"
                ),
            ),
        ];
        assert_eq!(valid.len() + invalid.len(), 12);
        for (name, bytes) in valid {
            let manifest = Manifest::parse(bytes)
                .unwrap_or_else(|error| panic!("valid fixture {name} failed: {error}"));
            for artifact in manifest.artifacts {
                assert_eq!(
                    classify(&artifact.file).unwrap(),
                    (artifact.role, artifact.activation, artifact.abi),
                    "classification differs for {name}: {}",
                    artifact.file
                );
            }
        }
        for (name, bytes) in invalid {
            assert!(
                Manifest::parse(bytes).is_err(),
                "invalid fixture {name} passed"
            );
        }
    }

    #[test]
    fn product_signature_is_raw_and_exact_byte_bound() {
        let key = SigningKey::from_bytes(&[31; 32]);
        let signature = key.sign(PRODUCT_VALID).to_bytes();
        assert!(verify_manifest_signature(
            PRODUCT_VALID,
            &signature,
            key.verifying_key().as_bytes()
        )
        .is_ok());
        let mut changed = PRODUCT_VALID.to_vec();
        changed.push(b' ');
        assert!(
            verify_manifest_signature(&changed, &signature, key.verifying_key().as_bytes())
                .is_err()
        );
    }

    #[test]
    fn staging_acceptance_is_optional_closed_and_preserves_frozen_identity() {
        let mut descriptor =
            StagingDescriptor::new("a".repeat(64), "1.0.0".into(), "b".repeat(64)).unwrap();
        assert!(!String::from_utf8(descriptor.canonical_bytes().unwrap())
            .unwrap()
            .contains("emulatorAcceptance"));
        descriptor.emulator_acceptance = Some(EmulatorAcceptance {
            attempt_token: "c".repeat(64),
        });
        assert_eq!(
            StagingDescriptor::parse(&descriptor.canonical_bytes().unwrap()).unwrap(),
            descriptor
        );
        descriptor
            .emulator_acceptance
            .as_mut()
            .unwrap()
            .attempt_token = "C".repeat(64);
        assert!(descriptor.canonical_bytes().is_err());
    }

    #[test]
    fn staging_descriptor_matches_the_native_canonical_fixture() {
        let bytes = include_bytes!("../tests/fixtures/staging.json");
        let value = StagingDescriptor::parse(bytes).unwrap();
        assert_eq!(value.transaction_id, "1".repeat(64));
        assert_eq!(value.release_identity, "1.0.0-beta1");
        assert_eq!(value.manifest_sha256, "2".repeat(64));
        assert_eq!(value.canonical_bytes().unwrap(), bytes);

        let foreign = bytes
            .strip_suffix(b"}\n")
            .unwrap()
            .iter()
            .copied()
            .chain(b",\"extra\":true}\n".iter().copied())
            .collect::<Vec<_>>();
        assert!(StagingDescriptor::parse(&foreign).is_err());
    }

    #[test]
    fn directory_artifact_source_verifies_and_streams_the_exact_flat_closure() {
        let root = std::env::temp_dir().join(format!(
            "voboost-product-core-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let mut manifest = Manifest::parse(PRODUCT_VALID).unwrap();
        for artifact in &mut manifest.artifacts {
            let bytes = format!("artifact:{}", artifact.file).into_bytes();
            std::fs::write(root.join(&artifact.file), &bytes).unwrap();
            artifact.size = bytes.len() as u64;
            artifact.sha256 = hex::encode(Sha256::digest(&bytes));
        }
        let mut manifest_bytes = serde_json::to_vec(&manifest).unwrap();
        manifest_bytes.push(b'\n');
        let key = SigningKey::from_bytes(&[41; 32]);
        std::fs::write(root.join(MANIFEST_NAME), &manifest_bytes).unwrap();
        std::fs::write(
            root.join(MANIFEST_SIGNATURE_NAME),
            key.sign(&manifest_bytes).to_bytes(),
        )
        .unwrap();
        let product = VerifiedProduct::open(
            DirectoryArtifactSource::new(root.clone()).unwrap(),
            key.verifying_key().as_bytes(),
        )
        .unwrap();
        assert_eq!(
            product.install_transaction_id(),
            hex::encode(Sha256::digest(&manifest_bytes))
        );
        let mut copied = Vec::new();
        product
            .copy_verified("voboost-app.apk", &mut copied)
            .unwrap();
        assert_eq!(copied, b"artifact:voboost-app.apk");

        std::fs::write(root.join("voboost-daemon"), b"tampered").unwrap();
        assert!(VerifiedProduct::open(
            DirectoryArtifactSource::new(root.clone()).unwrap(),
            key.verifying_key().as_bytes(),
        )
        .is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn directory_artifact_source_stops_at_the_manifest_derived_bound() {
        let root = std::env::temp_dir().join(format!(
            "voboost-product-bound-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        for name in ["one", "two", "three", "four", "five"] {
            std::fs::write(root.join(name), name).unwrap();
        }
        let error = DirectoryArtifactSource::new(root.clone())
            .unwrap()
            .list(2)
            .unwrap_err();
        assert!(error.contains("manifest bound"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn mac_readable_license_overlay_is_complete_pinned_and_not_product_authority() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join(format!("mac-license-test-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let fixtures: &[(&str, &[u8])] = &[
            ("icon.icns", include_bytes!("../icons/icon.icns")),
            (
                "android-jvm-NOTICES.txt",
                include_bytes!("../resources/licenses/android-jvm-NOTICES.txt"),
            ),
            ("LICENSE", include_bytes!("../resources/licenses/LICENSE")),
            (
                "LICENSE.ru.md",
                include_bytes!("../resources/licenses/LICENSE.ru.md"),
            ),
            (
                "native-runtime-NOTICES.txt",
                include_bytes!("../resources/licenses/native-runtime-NOTICES.txt"),
            ),
            (
                "native-rust-NOTICES.txt",
                include_bytes!("../resources/licenses/native-rust-NOTICES.txt"),
            ),
            (
                "yyjson-LICENSE.txt",
                include_bytes!("../resources/licenses/yyjson-LICENSE.txt"),
            ),
            (
                "lsplant-LICENSE.txt",
                include_bytes!("../resources/licenses/lsplant-LICENSE.txt"),
            ),
            (
                "dobby-LICENSE.txt",
                include_bytes!("../resources/licenses/dobby-LICENSE.txt"),
            ),
            (
                "libsepol-COPYING.txt",
                include_bytes!("../resources/licenses/libsepol-COPYING.txt"),
            ),
            (
                "installer-frontend-NOTICES.txt",
                include_bytes!("../resources/licenses/installer-frontend-NOTICES.txt"),
            ),
            (
                "rust-standard-library-NOTICES.html",
                include_bytes!("../resources/licenses/rust-standard-library-NOTICES.html"),
            ),
            (
                "installer-mac-rust-NOTICES.txt",
                include_bytes!("../resources/licenses/installer-mac-rust-NOTICES.txt"),
            ),
            (
                "installer-native-adb-NOTICES.txt",
                include_bytes!("../resources/licenses/installer-native-adb-NOTICES.txt"),
            ),
        ];
        for (name, bytes) in fixtures {
            std::fs::write(root.join(name), bytes).unwrap();
        }
        std::fs::write(root.join("voboost.json"), b"manifest").unwrap();
        let source = DirectoryArtifactSource::new_packaged_mac(root.clone()).unwrap();
        assert_eq!(source.list(1).unwrap(), ["voboost.json"]);
        for name in ["adb", ADB_LICENSE_NAME] {
            std::fs::write(root.join(name), b"external ADB").unwrap();
            assert!(source.list(1).is_err());
            std::fs::remove_file(root.join(name)).unwrap();
        }
        for (name, _) in fixtures {
            assert!(source.open(name).is_err());
        }
        std::fs::write(root.join("foreign"), b"unexpected").unwrap();
        assert!(source.list(1).unwrap().contains(&"foreign".to_string()));
        std::fs::remove_file(root.join("foreign")).unwrap();
        std::fs::write(root.join(fixtures[0].0), b"stale").unwrap();
        assert!(source.list(1).is_err());
        assert!(DirectoryArtifactSource::new_packaged_mac(root.clone()).is_err());
        std::fs::remove_file(root.join(fixtures[0].0)).unwrap();
        assert!(DirectoryArtifactSource::new_packaged_mac(root.clone()).is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("icons/icon.icns"),
                root.join(MAC_ICON.0),
            )
            .unwrap();
            assert!(DirectoryArtifactSource::new_packaged_mac(root.clone()).is_err());
            std::fs::remove_file(root.join(MAC_ICON.0)).unwrap();
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn executable_overlay_is_exactly_target_specific() {
        fn package(names: &[&str], suffix: &str) -> PathBuf {
            let path = std::env::temp_dir().join(format!(
                "voboost-overlay-{}-{}-{suffix}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            let mut bytes = b"executable".to_vec();
            let payload_start = bytes.len() as u64;
            let mut entries = Vec::new();
            let mut sorted = names.to_vec();
            sorted.sort_unstable();
            for name in sorted {
                let body = match name {
                    "android-jvm-NOTICES.txt" => {
                        include_bytes!("../resources/licenses/android-jvm-NOTICES.txt").to_vec()
                    }
                    "rust-standard-library-NOTICES.html" => {
                        include_bytes!("../resources/licenses/rust-standard-library-NOTICES.html")
                            .to_vec()
                    }
                    "LICENSE" => include_bytes!("../resources/licenses/LICENSE").to_vec(),
                    "LICENSE.ru.md" => {
                        include_bytes!("../resources/licenses/LICENSE.ru.md").to_vec()
                    }
                    "native-runtime-NOTICES.txt" => {
                        include_bytes!("../resources/licenses/native-runtime-NOTICES.txt").to_vec()
                    }
                    "native-rust-NOTICES.txt" => {
                        include_bytes!("../resources/licenses/native-rust-NOTICES.txt").to_vec()
                    }
                    "yyjson-LICENSE.txt" => {
                        include_bytes!("../resources/licenses/yyjson-LICENSE.txt").to_vec()
                    }
                    "lsplant-LICENSE.txt" => {
                        include_bytes!("../resources/licenses/lsplant-LICENSE.txt").to_vec()
                    }
                    "dobby-LICENSE.txt" => {
                        include_bytes!("../resources/licenses/dobby-LICENSE.txt").to_vec()
                    }
                    "libsepol-COPYING.txt" => {
                        include_bytes!("../resources/licenses/libsepol-COPYING.txt").to_vec()
                    }
                    "installer-windows-rust-NOTICES.txt" => {
                        include_bytes!("../resources/licenses/installer-windows-rust-NOTICES.txt")
                            .to_vec()
                    }
                    "installer-frontend-NOTICES.txt" => {
                        include_bytes!("../resources/licenses/installer-frontend-NOTICES.txt")
                            .to_vec()
                    }
                    _ => format!("entry:{name}").into_bytes(),
                };
                let offset = bytes.len() as u64;
                bytes.extend_from_slice(&body);
                entries.push(PackageEntry {
                    name: name.to_string(),
                    offset,
                    size: body.len() as u64,
                    compression: "none".to_string(),
                    sha256: hex::encode(Sha256::digest(&body)),
                });
            }
            let table = PackageTable {
                schema_version: 1,
                payload_start,
                entries,
            };
            let mut table_bytes = serde_json::to_vec(&table).unwrap();
            table_bytes.push(b'\n');
            bytes.extend_from_slice(&table_bytes);
            bytes.extend_from_slice(&(table_bytes.len() as u64).to_le_bytes());
            bytes.extend_from_slice(PACKAGE_MAGIC);
            std::fs::write(&path, bytes).unwrap();
            path
        }

        let linux = package(&["voboost.json"], "linux");
        assert!(
            ExecutableArtifactSource::open_for_target(linux.clone(), ExecutableOverlay::Linux)
                .is_ok()
        );
        assert!(ExecutableArtifactSource::open_for_target(
            linux.clone(),
            ExecutableOverlay::Windows
        )
        .is_err());

        let mut windows_names = vec![
            ADB_LICENSE_NAME,
            "AdbWinApi.dll",
            "AdbWinUsbApi.dll",
            "adb.exe",
            "voboost.json",
        ];
        windows_names.extend(WINDOWS_READABLE_LICENSES.iter().map(|(name, _)| *name));
        let windows = package(&windows_names, "windows");
        let source =
            ExecutableArtifactSource::open_for_target(windows.clone(), ExecutableOverlay::Windows)
                .unwrap();
        assert_eq!(source.list(1).unwrap(), ["voboost.json"]);
        let extracted = windows.with_extension("licenses");
        source.extract_readable_licenses(&extracted).unwrap();
        for (name, expected) in WINDOWS_READABLE_LICENSES {
            assert_eq!(
                source.read_readable_license(name).unwrap(),
                std::fs::read(extracted.join(name)).unwrap()
            );
            assert_eq!(
                hex::encode(Sha256::digest(std::fs::read(extracted.join(name)).unwrap())),
                *expected
            );
            assert!(
                source.open(name).is_err(),
                "license must remain outside signed device artifact source"
            );
        }
        for name in ["voboost.json", "adb.exe", "../LICENSE", "/etc/passwd"] {
            assert!(source.read_readable_license(name).is_err());
        }
        assert!(
            source.extract_readable_licenses(&extracted).is_err(),
            "must not overwrite user directory"
        );
        assert!(source
            .extract_readable_licenses(Path::new("relative"))
            .is_err());
        std::fs::remove_dir_all(extracted).unwrap();
        let (offset, _, _) = &source.entries[WINDOWS_READABLE_LICENSES[0].0];
        let mut corrupted = std::fs::read(&windows).unwrap();
        corrupted[*offset as usize] ^= 1;
        std::fs::write(&windows, corrupted).unwrap();
        assert!(source
            .read_readable_license(WINDOWS_READABLE_LICENSES[0].0)
            .is_err());
        assert!(source
            .extract_readable_licenses(&windows.with_extension("corrupt-licenses"))
            .is_err());
        assert!(!windows.with_extension("corrupt-licenses").exists());
        assert!(ExecutableArtifactSource::open_for_target(
            windows.clone(),
            ExecutableOverlay::Linux
        )
        .is_err());

        let partial = package(&["adb.exe", "voboost.json"], "partial");
        for overlay in [ExecutableOverlay::Windows, ExecutableOverlay::Linux] {
            assert!(ExecutableArtifactSource::open_for_target(partial.clone(), overlay).is_err());
        }
        for path in [linux, windows, partial] {
            std::fs::remove_file(path).unwrap();
        }
    }
}

#[cfg(test)]
mod qnx_resource_pair_tests {
    use super::*;
    fn fixture() -> Manifest {
        let mut m: Manifest = serde_json::from_slice(include_bytes!(
            "../../../voboost/release/fixtures/voboost/valid/minimal.json"
        ))
        .unwrap();
        for (role, suffix) in [
            (ArtifactRole::QnxResourcePack, "kzb"),
            (ArtifactRole::QnxResourceLedger, "json"),
        ] {
            m.artifacts.push(Artifact {
                role,
                file: format!("qnx-resource-i18n-ru-stock-gauge.{suffix}"),
                size: 32,
                sha256: "a".repeat(64),
                activation: Activation::AgentGeneration,
                package_name: None,
                version_code: None,
                certificate_sha256: None,
                abi: Some(Abi::QnxAarch64),
                resource: None,
            });
        }
        m
    }
    #[test]
    fn english_android_resources_follow_the_shared_allowlist() {
        for stem in voboost_contract_core::release::EN_RESOURCE_PROFILES {
            assert_eq!(
                classify(&format!("resource-i18n-en-{stem}.apk")).unwrap(),
                (ArtifactRole::ResourceApk, Activation::AgentGeneration, None)
            );
            assert_eq!(
                classify(&format!("resource-i18n-en-{stem}.json")).unwrap(),
                (
                    ArtifactRole::ResourceLedger,
                    Activation::AgentGeneration,
                    None
                )
            );
        }
        assert!(classify("resource-i18n-en-unknown-a9.apk").is_err());
    }

    #[test]
    fn qnx_pair_and_shared_product_parser_agree() {
        let m = fixture();
        m.validate().unwrap();
        let mut bytes = serde_json::to_vec(&m).unwrap();
        bytes.push(b'\n');
        voboost_contract_core::release::Manifest::parse(&bytes).unwrap();
        for n in 0..4 {
            let mut m = fixture();
            let i = m.artifacts.len() - 1;
            match n {
                0 => {
                    m.artifacts.pop();
                }
                1 => m.artifacts[i].file = "qnx-resource-i18n-ru-stock-point.json".into(),
                2 => m.artifacts[i].size = 1024 * 1024 + 1,
                _ => m.artifacts[i].abi = None,
            };
            assert!(m.validate().is_err());
            let mut bytes = serde_json::to_vec(&m).unwrap();
            bytes.push(b'\n');
            assert!(voboost_contract_core::release::Manifest::parse(&bytes).is_err());
        }
    }
}
