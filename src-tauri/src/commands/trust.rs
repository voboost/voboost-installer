use base64ct::{Base64, Encoding};
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use pkcs8::spki::SubjectPublicKeyInfoRef;
use std::fs::OpenOptions;
use std::io::Read;
use std::path::{Path, PathBuf};

const RELEASE_CATALOG_PUBLIC_KEY_PEM: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/release-catalog-public.pem"));
const RESTORE_PUBLIC_KEY_PEM: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/restore-public.pem"));
const NATIVE_EXECUTABLE_PUBLIC_KEY_PEM: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/native-executable-public.pem"));
const ROLE_FIXTURE_DOCUMENTS: [&[u8]; 3] = [
    b"voboost-role-trust-fixture-v1:release-catalog\n",
    b"voboost-role-trust-fixture-v1:restore\n",
    b"voboost-role-trust-fixture-v1:native-executable\n",
];

#[derive(Clone, Copy, Debug)]
enum Role {
    Catalog,
    Restore,
    Native,
}

struct Roots {
    catalog: VerifyingKey,
    restore: VerifyingKey,
    native: VerifyingKey,
}

impl Roots {
    fn embedded() -> Result<Self, String> {
        let roots = Self {
            catalog: parse_key(RELEASE_CATALOG_PUBLIC_KEY_PEM, "catalog")?,
            restore: parse_key(RESTORE_PUBLIC_KEY_PEM, "restore")?,
            native: parse_key(NATIVE_EXECUTABLE_PUBLIC_KEY_PEM, "native-executable")?,
        };
        let identities = [
            roots.catalog.to_bytes(),
            roots.restore.to_bytes(),
            roots.native.to_bytes(),
        ];
        if identities[0] == identities[1]
            || identities[0] == identities[2]
            || identities[1] == identities[2]
        {
            return Err("embedded role trust roots are not distinct".to_string());
        }
        Ok(roots)
    }

    fn key(&self, role: Role) -> &VerifyingKey {
        match role {
            Role::Catalog => &self.catalog,
            Role::Restore => &self.restore,
            Role::Native => &self.native,
        }
    }
}

fn parse_key(pem: &[u8], label: &str) -> Result<VerifyingKey, String> {
    if pem.is_empty() || pem.len() > 4096 {
        return Err(format!("missing or oversized {label} public key"));
    }
    let body = std::str::from_utf8(pem)
        .map_err(|_| format!("{label} public key is not UTF-8"))?
        .lines()
        .filter(|line| !line.starts_with("-----"))
        .collect::<String>();
    let der = Base64::decode_vec(&body)
        .map_err(|_| format!("{label} public key is not valid PEM base64"))?;
    let spki = SubjectPublicKeyInfoRef::try_from(der.as_slice())
        .map_err(|_| format!("{label} public key is not SPKI"))?;
    let bytes: [u8; 32] = spki
        .subject_public_key
        .as_bytes()
        .ok_or_else(|| format!("{label} public key is empty"))?
        .try_into()
        .map_err(|_| format!("{label} public key is not Ed25519"))?;
    VerifyingKey::from_bytes(&bytes).map_err(|_| format!("{label} public key is invalid"))
}

fn verify(bytes: &[u8], signature: &[u8], role: Role, roots: &Roots) -> Result<(), String> {
    let signature = Signature::from_slice(signature)
        .map_err(|_| "detached signature must contain exactly 64 bytes".to_string())?;
    roots
        .key(role)
        .verify(bytes, &signature)
        .map_err(|_| format!("{role:?} signature verification failed"))
}

fn read_signature(path: &Path) -> Result<Vec<u8>, String> {
    let metadata = std::fs::symlink_metadata(path)
        .map_err(|_| "role fixture signature is missing".to_string())?;
    if !path.is_absolute() || !metadata.is_file() || metadata.file_type().is_symlink() {
        return Err("role fixture signature path is not an absolute regular file".to_string());
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    }
    let file = options
        .open(path)
        .map_err(|_| "cannot open role fixture signature".to_string())?;
    let mut bytes = Vec::with_capacity(65);
    file.take(65)
        .read_to_end(&mut bytes)
        .map_err(|_| "cannot read role fixture signature".to_string())?;
    if bytes.len() != 64 {
        return Err("role fixture signature must contain exactly 64 bytes".to_string());
    }
    Ok(bytes)
}

pub(crate) fn verify_embedded_role_root_fixtures(paths: &[PathBuf]) -> Result<(), String> {
    if paths.len() != ROLE_FIXTURE_DOCUMENTS.len() {
        return Err(
            "packaged role-root verification requires exactly three signatures".to_string(),
        );
    }
    let roots = Roots::embedded()?;
    let roles = [Role::Catalog, Role::Restore, Role::Native];
    let signatures = paths
        .iter()
        .map(|path| read_signature(path))
        .collect::<Result<Vec<_>, _>>()?;
    for index in 0..roles.len() {
        verify(
            ROLE_FIXTURE_DOCUMENTS[index],
            &signatures[index],
            roles[index],
            &roots,
        )?;
        for (rejected, rejected_role) in roles.iter().copied().enumerate() {
            if rejected != index
                && verify(
                    ROLE_FIXTURE_DOCUMENTS[index],
                    &signatures[index],
                    rejected_role,
                    &roots,
                )
                .is_ok()
            {
                return Err("role fixture crossed a trust boundary".to_string());
            }
        }
    }
    Ok(())
}

pub(crate) fn product_manifest_public_key() -> Result<[u8; 32], String> {
    Ok(Roots::embedded()?.catalog.to_bytes())
}
