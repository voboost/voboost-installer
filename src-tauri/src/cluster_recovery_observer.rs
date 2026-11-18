//! Emulator acceptance only: a separately verified newer observation helper.
use crate::product_core::{DirectoryArtifactSource, VerifiedProduct};

pub(crate) fn open() -> Result<Option<VerifiedProduct<DirectoryArtifactSource>>, String> {
    let pins = validate_pins(
        option_env!("VOBOOST_TEST_QNX_RECOVERY_OBSERVER_DIRECTORY"),
        option_env!("VOBOOST_TEST_QNX_RECOVERY_OBSERVER_MANIFEST_SHA256"),
    )?;
    let Some((directory, expected)) = pins else {
        return Ok(None);
    };
    let product = VerifiedProduct::open(
        DirectoryArtifactSource::new(directory.into())?,
        &crate::commands::trust::product_manifest_public_key()?,
    )?;
    verify_identity(&product.install_transaction_id(), expected)?;
    Ok(Some(product))
}

/// Explicit acceptance-only predecessor: the existing product trust is unchanged.
pub(crate) fn predecessor(
) -> Result<Option<crate::cluster_bootstrap::RecoveryHelperPredecessor>, String> {
    let pins = validate_pins(
        option_env!("VOBOOST_TEST_QNX_RECOVERY_PREDECESSOR_DIRECTORY"),
        option_env!("VOBOOST_TEST_QNX_RECOVERY_PREDECESSOR_MANIFEST_SHA256"),
    )?;
    let Some((directory, expected)) = pins else {
        return Ok(None);
    };
    let product = VerifiedProduct::open(
        DirectoryArtifactSource::new(directory.into())?,
        &crate::commands::trust::product_manifest_public_key()?,
    )?;
    verify_identity(&product.install_transaction_id(), expected)?;
    crate::cluster_bootstrap::RecoveryHelperPredecessor::verified(&product).map(Some)
}

fn validate_pins<'a>(
    directory: Option<&'a str>,
    digest: Option<&'a str>,
) -> Result<Option<(&'a str, &'a str)>, String> {
    match (directory, digest) {
        (None, None) => Ok(None),
        (Some(path), Some(sha))
            if std::path::Path::new(path).is_absolute()
                && !path.chars().any(char::is_control)
                && sha.len() == 64
                && sha
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) =>
        {
            Ok(Some((path, sha)))
        }
        _ => Err("QNX recovery observer requires both valid compile-time pins".into()),
    }
}

fn verify_identity(observed: &str, expected: &str) -> Result<(), String> {
    if observed == expected {
        Ok(())
    } else {
        Err("QNX recovery observer manifest pin differs".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pins_are_complete_absolute_and_exact() {
        let sha = "a".repeat(64);
        assert!(validate_pins(None, None).unwrap().is_none());
        assert!(validate_pins(Some("/project/closure"), Some(&sha))
            .unwrap()
            .is_some());
        assert!(validate_pins(Some("relative"), Some(&sha)).is_err());
        assert!(validate_pins(Some("/project/closure"), None).is_err());
        assert!(validate_pins(None, Some(&sha)).is_err());
        assert!(validate_pins(Some("/project/closure"), Some("invalid")).is_err());
        assert!(verify_identity(&sha, &sha).is_ok());
        assert!(verify_identity(&"b".repeat(64), &sha).is_err());
    }
}
