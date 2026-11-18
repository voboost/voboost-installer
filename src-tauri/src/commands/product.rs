use tauri::AppHandle;

use crate::commands::trust;
#[cfg(target_os = "macos")]
use crate::product_core::DirectoryArtifactSource;
#[cfg(not(target_os = "macos"))]
use crate::product_core::ExecutableArtifactSource;
use crate::product_core::{ArtifactSource, StagingDescriptor, VerifiedProduct};

pub(crate) enum PackagedSource {
    #[cfg(target_os = "macos")]
    Directory(DirectoryArtifactSource),
    #[cfg(not(target_os = "macos"))]
    Executable(ExecutableArtifactSource),
}

impl ArtifactSource for PackagedSource {
    fn list(&self, maximum_entries: usize) -> Result<Vec<String>, String> {
        match self {
            #[cfg(target_os = "macos")]
            Self::Directory(source) => source.list(maximum_entries),
            #[cfg(not(target_os = "macos"))]
            Self::Executable(source) => source.list(maximum_entries),
        }
    }

    fn open(&self, name: &str) -> Result<Box<dyn std::io::Read + Send>, String> {
        match self {
            #[cfg(target_os = "macos")]
            Self::Directory(source) => source.open(name),
            #[cfg(not(target_os = "macos"))]
            Self::Executable(source) => source.open(name),
        }
    }
}

pub(crate) struct PackagedProduct(VerifiedProduct<PackagedSource>);

impl PackagedProduct {
    pub(crate) fn open(app: &AppHandle) -> Result<Self, String> {
        let _ = app;
        Self::open_current()
    }

    pub(crate) fn open_current() -> Result<Self, String> {
        let source = packaged_source()?;
        VerifiedProduct::open(source, &trust::product_manifest_public_key()?).map(Self)
    }

    pub(crate) fn verified(&self) -> &VerifiedProduct<PackagedSource> {
        &self.0
    }

    pub(crate) fn release_identity(&self) -> &str {
        &self.0.manifest.release_identity
    }

    pub(crate) fn names(&self) -> Result<Vec<String>, String> {
        self.0.list()
    }

    pub(crate) fn identity(&self, name: &str) -> Result<(u64, String), String> {
        self.0.identity(name)
    }

    pub(crate) fn open_reader(&self, name: &str) -> Result<Box<dyn std::io::Read + Send>, String> {
        self.0.open_reader(name)
    }

    pub(crate) fn staging_descriptor_bytes(&self, transaction: &str) -> Result<Vec<u8>, String> {
        let (_, manifest_sha256) = self.identity(crate::product_core::MANIFEST_NAME)?;
        StagingDescriptor::new(
            transaction.to_string(),
            self.release_identity().to_string(),
            manifest_sha256,
        )?
        .canonical_bytes()
    }
}

pub(crate) fn install_transaction_id(product: &PackagedProduct) -> Result<String, String> {
    Ok(product.0.install_transaction_id())
}

/// Verified content identity of the opened packaged product: the SHA-256 of
/// the exact signed manifest bytes.
impl PackagedProduct {
    pub(crate) fn manifest_sha256(&self) -> Result<String, String> {
        self.identity(crate::product_core::MANIFEST_NAME)
            .map(|(_, sha256)| sha256)
    }
}

/// Content identity of the embedded kit for read-only inspection surfaces:
/// the SHA-256 of the exact packaged manifest bytes. Unlike
/// `PackagedProduct::open` this does not verify the full signed closure, so
/// mutating flows must keep deriving the identity from the verified product.
pub(crate) fn packaged_manifest_sha256() -> Result<String, String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let source = packaged_source()?;
    let mut bytes = Vec::new();
    source
        .open(crate::product_core::MANIFEST_NAME)?
        .take(crate::product_core::MAX_MANIFEST_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "cannot read the packaged product manifest".to_string())?;
    if bytes.is_empty() || bytes.len() > crate::product_core::MAX_MANIFEST_BYTES {
        return Err("packaged product manifest size is invalid".to_string());
    }
    Ok(hex::encode(Sha256::digest(&bytes)))
}

fn packaged_source() -> Result<PackagedSource, String> {
    #[cfg(target_os = "macos")]
    {
        let resources =
            crate::utils::platform::resolve_macos_bundle_resources_from_current_executable()
                .map_err(|_| "failed to resolve packaged product resources".to_string())?;
        DirectoryArtifactSource::new_packaged_mac(resources).map(PackagedSource::Directory)
    }
    #[cfg(not(target_os = "macos"))]
    {
        ExecutableArtifactSource::open_current().map(PackagedSource::Executable)
    }
}
