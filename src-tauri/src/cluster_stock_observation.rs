//! Structural pre-pair observation over the existing QNX bootstrap route.
use super::canonical;
#[cfg(all(feature = "desktop", target_os = "macos", voboost_native_adb))]
use super::{artifact, nonce};
#[cfg(unix)]
use super::{retire_bootstrap_helper, Transport};
#[cfg(all(feature = "desktop", target_os = "macos", voboost_native_adb))]
use crate::product_core::{ArtifactRole, ArtifactSource, VerifiedProduct};
use serde::{Deserialize, Serialize};

#[cfg(unix)]
#[path = "cluster_stock_intent.rs"]
mod intent;

#[derive(Debug, Eq, PartialEq)]
pub(crate) enum StockObservation {
    Absent,
    Present(String),
    Unknown(String),
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum State {
    Absent,
    Present,
    Unknown,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Report {
    schema_version: u32,
    kind: String,
    challenge: String,
    state: State,
    object: String,
}

fn parse(bytes: &[u8], challenge: &str) -> Result<StockObservation, String> {
    let invalid = || "QNX stock observation envelope rejected".to_string();
    if bytes.len() > 1024 {
        return Err(invalid());
    }
    let report: Report = serde_json::from_slice(bytes).map_err(|_| invalid())?;
    if report.schema_version != 1
        || report.kind != "bootstrap-stock-observation"
        || report.challenge != challenge
        || canonical(&report)? != bytes
    {
        return Err(invalid());
    }
    let surface = matches!(
        report.object.as_str(),
        "product-root"
            | "transaction-stage"
            | "temporary-helper"
            | "startup"
            | "supervisor-config"
            | "managed-process"
    );
    match report.state {
        State::Absent if report.object == "known-surfaces" => Ok(StockObservation::Absent),
        State::Present if surface => Ok(StockObservation::Present(report.object)),
        State::Unknown
            if surface || matches!(report.object.as_str(), "authority" | "oem-profile") =>
        {
            Ok(StockObservation::Unknown(report.object))
        }
        _ => Err(invalid()),
    }
}

/// Observe a pre-pair installation baseline. This report does not replace a
/// signed receipt for a known prior pairing or uninstall.
#[cfg(all(feature = "desktop", target_os = "macos", voboost_native_adb))]
pub(crate) fn observe_stock<S: ArtifactSource, T: Transport>(
    product: &VerifiedProduct<S>,
    transport: &mut T,
    app_data: &std::path::Path,
    serial: &crate::device_core::DeviceSerial,
) -> Result<StockObservation, String> {
    let (bytes, pending) = prepare_stock_observer(product, app_data, serial)?;
    observe(transport, &bytes, &pending, nonce)
}

#[cfg(all(feature = "emulator-driver", target_os = "macos", voboost_native_adb))]
pub(crate) fn observe_stock_for_candidate<S: ArtifactSource, T: Transport>(
    product: &VerifiedProduct<S>,
    transport: &mut T,
    app_data: &std::path::Path,
    serial: &crate::device_core::DeviceSerial,
    signature: &str,
) -> Result<StockObservation, String> {
    let (bytes, pending) = prepare_stock_observer(product, app_data, serial)?;
    observe_candidate(transport, &bytes, &pending, signature, nonce)
}

#[cfg(all(feature = "desktop", target_os = "macos", voboost_native_adb))]
fn prepare_stock_observer<S: ArtifactSource>(
    product: &VerifiedProduct<S>,
    app_data: &std::path::Path,
    serial: &crate::device_core::DeviceSerial,
) -> Result<(Vec<u8>, intent::Intent), String> {
    if product.manifest.artifact("voboost-cluster-daemon")?.role != ArtifactRole::QnxDaemon {
        return Err("QNX stock observer helper role differs".into());
    }
    let bytes = artifact(product, "voboost-cluster-daemon")?;
    let (app_data, key) =
        crate::commands::device_lock::retain_stock_observer_state(app_data, serial.as_str())?;
    let pending = intent::Intent::open(&app_data, &key)?;
    Ok((bytes, pending))
}

#[cfg(all(
    unix,
    any(
        test,
        all(feature = "emulator-driver", target_os = "macos", voboost_native_adb)
    )
))]
fn observe_candidate<T: Transport>(
    transport: &mut T,
    bytes: &[u8],
    pending: &intent::Intent,
    signature: &str,
    fresh_nonce: impl FnOnce() -> Result<String, String>,
) -> Result<StockObservation, String> {
    pending.require_candidate(signature)?;
    let observation = observe_pending(transport, bytes, pending, || {
        let nonce = fresh_nonce()?;
        pending.bind_candidate(&nonce, signature)?;
        Ok(nonce)
    })?;
    pending.clear_candidate()?;
    Ok(observation)
}

#[cfg(unix)]
fn observe<T: Transport>(
    transport: &mut T,
    helper_bytes: &[u8],
    pending: &intent::Intent,
    fresh_nonce: impl FnOnce() -> Result<String, String>,
) -> Result<StockObservation, String> {
    pending.require_ordinary()?;
    observe_pending(transport, helper_bytes, pending, fresh_nonce)
}

#[cfg(unix)]
fn observe_pending<T: Transport>(
    transport: &mut T,
    helper_bytes: &[u8],
    pending: &intent::Intent,
    fresh_nonce: impl FnOnce() -> Result<String, String>,
) -> Result<StockObservation, String> {
    if transport.cancelled() {
        return Err("QNX stock observation cancelled".into());
    }
    transport.protect_bootstrap_staging()?;
    if let Some(previous) = pending.load()? {
        let helper = format!("/var/voboost-stock-{previous}");
        if !transport.probe_absent(&helper)? {
            let observed = transport.read(&helper, helper_bytes.len())?;
            if !helper_bytes.starts_with(&observed) {
                return Err(format!(
                    "QNX stock observation prior helper identity changed: {helper}"
                ));
            }
            transport.remove_owned_file(&helper)?;
            if !transport.probe_absent(&helper)? {
                return Err(format!(
                    "QNX stock observation prior helper absence unproved: {helper}"
                ));
            }
        }
        pending.clear(&previous)?;
    }
    let challenge = fresh_nonce()?;
    pending.store(&challenge)?;
    let helper = format!("/var/voboost-stock-{challenge}");
    let incomplete = |step, cause| {
        format!("QNX stock observation {step}: {cause}. Temporary path {helper} may remain")
    };
    // The native upload uses exclusive, no-follow creation and byte readback.
    transport
        .upload(&helper, helper_bytes, 0o700)
        .map_err(|cause| incomplete("upload not acknowledged", cause))?;
    // Keep the helper after an ambiguous launch. EOF is required before
    // attempting retirement, including when the observed report is invalid.
    let report = transport
        .launch_receipt(&helper, &[&helper, "observe-stock", &challenge])
        .map_err(|cause| incomplete("launch not acknowledged", cause))?;
    retire_bootstrap_helper(transport, &helper, helper_bytes)?;
    pending.clear(&challenge)?;
    parse(&report, &challenge)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHALLENGE: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn report(challenge: &str, state: &str, object: &str) -> Vec<u8> {
        let mut bytes = format!(
            r#"{{"schemaVersion":1,"kind":"bootstrap-stock-observation","challenge":"{challenge}","state":"{state}","object":"{object}"}}"#
        )
        .into_bytes();
        bytes.push(b'\n');
        bytes
    }

    #[test]
    fn accepts_only_the_expected_challenge_and_closed_observations() {
        let absent = report(CHALLENGE, "absent", "known-surfaces");
        assert_eq!(parse(&absent, CHALLENGE).unwrap(), StockObservation::Absent);
        assert_eq!(
            parse(&report(CHALLENGE, "present", "startup"), CHALLENGE).unwrap(),
            StockObservation::Present("startup".into())
        );
        assert_eq!(
            parse(&report(CHALLENGE, "unknown", "oem-profile"), CHALLENGE).unwrap(),
            StockObservation::Unknown("oem-profile".into())
        );
        for invalid in [
            report("unrelated", "absent", "known-surfaces"),
            report(CHALLENGE, "absent", "supervisor-config"),
            report(CHALLENGE, "present", "unexpected"),
            absent[..absent.len() - 1].to_vec(),
            vec![b' '; 1025],
        ] {
            assert!(parse(&invalid, CHALLENGE).is_err());
        }
    }

    #[cfg(unix)]
    struct IntentFixture(std::path::PathBuf);

    #[cfg(unix)]
    impl IntentFixture {
        fn new() -> Self {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
                "stock-intent-test-{}",
                super::super::nonce().unwrap()
            ));
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }

        fn pending(&self) -> intent::Intent {
            intent::Intent::open(&std::fs::File::open(&self.0).unwrap(), CHALLENGE).unwrap()
        }
    }

    #[cfg(unix)]
    impl Drop for IntentFixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[cfg(unix)]
    struct StockTransport<'a> {
        pending: &'a intent::Intent,
        files: std::collections::BTreeMap<String, Vec<u8>>,
        removed: Vec<String>,
        protected: bool,
        fail_upload: bool,
        fail_launch: bool,
        change_identity: bool,
        invalid_report: bool,
    }

    #[cfg(unix)]
    impl<'a> StockTransport<'a> {
        fn new(pending: &'a intent::Intent) -> Self {
            Self {
                pending,
                files: Default::default(),
                removed: Vec::new(),
                protected: true,
                fail_upload: false,
                fail_launch: false,
                change_identity: false,
                invalid_report: false,
            }
        }
    }

    #[cfg(unix)]
    impl Transport for StockTransport<'_> {
        fn protect_bootstrap_staging(&mut self) -> Result<(), String> {
            self.protected.then_some(()).ok_or("staging changed".into())
        }
        fn probe_absent(&mut self, path: &str) -> Result<bool, String> {
            Ok(!self.files.contains_key(path))
        }
        fn remove_owned_file(&mut self, path: &str) -> Result<(), String> {
            assert!(self.protected && self.files.remove(path).is_some());
            self.removed.push(path.into());
            Ok(())
        }
        fn read(&mut self, path: &str, maximum: usize) -> Result<Vec<u8>, String> {
            assert_eq!(maximum, 6);
            self.files.get(path).cloned().ok_or("missing helper".into())
        }
        fn upload(&mut self, path: &str, bytes: &[u8], mode: u32) -> Result<(), String> {
            assert_eq!(
                path,
                format!("/var/voboost-stock-{}", self.pending.load()?.unwrap())
            );
            assert_eq!(bytes, b"helper");
            assert_eq!(mode, 0o700);
            let body = if self.fail_upload { &bytes[..3] } else { bytes };
            assert!(self.files.insert(path.into(), body.to_vec()).is_none());
            if self.fail_upload {
                return Err("interrupted upload".into());
            }
            Ok(())
        }
        fn rename(&mut self, _: &str, _: &str) -> Result<(), String> {
            panic!("the observer does not rename remote files")
        }
        fn launch(&mut self, _: &str, _: &[&str]) -> Result<(), String> {
            panic!("the observer requires a complete report")
        }
        fn launch_receipt(&mut self, path: &str, args: &[&str]) -> Result<Vec<u8>, String> {
            let nonce = self.pending.load()?.unwrap();
            assert_eq!(args, [path, "observe-stock", nonce.as_str()]);
            if self.fail_launch {
                return Err("QNX launcher output read failed: TimedOut".into());
            }
            if self.change_identity {
                self.files.insert(path.into(), b"other!".to_vec());
            }
            if self.invalid_report {
                return Ok(Vec::new());
            }
            Ok(report(&nonce, "absent", "known-surfaces"))
        }
    }

    #[cfg(unix)]
    #[test]
    fn retires_exact_helper_before_acceptance_and_preserves_a_changed_file() {
        for (valid_identity, valid_report) in [(true, true), (true, false), (false, true)] {
            let fixture = IntentFixture::new();
            let pending = fixture.pending();
            let mut transport = StockTransport::new(&pending);
            transport.change_identity = !valid_identity;
            transport.invalid_report = !valid_report;
            let outcome = observe(&mut transport, b"helper", &pending, || Ok(CHALLENGE.into()));
            assert_eq!(outcome.is_ok(), valid_identity && valid_report);
            assert_eq!(transport.removed.len(), usize::from(valid_identity));
            assert_eq!(pending.load().unwrap().is_none(), valid_identity);
        }
    }

    #[cfg(unix)]
    #[test]
    fn interrupted_upload_is_retired_on_next_observation_after_protection_is_reproved() {
        let fixture = IntentFixture::new();
        let first_intent = fixture.pending();
        let mut first = StockTransport::new(&first_intent);
        first.fail_upload = true;
        let error = observe(
            &mut first,
            b"helper",
            &first_intent,
            || Ok(CHALLENGE.into()),
        )
        .unwrap_err();
        assert!(error.contains("upload not acknowledged"), "{error}");
        assert!(error.contains("interrupted upload"), "{error}");

        let retry_intent = fixture.pending();
        let old_path = format!("/var/voboost-stock-{CHALLENGE}");
        assert_eq!(retry_intent.load().unwrap().as_deref(), Some(CHALLENGE));
        let mut retry = StockTransport::new(&retry_intent);
        retry.files = first.files;
        assert_eq!(retry.files[&old_path], b"hel");
        retry.protected = false;
        assert!(observe(&mut retry, b"helper", &retry_intent, || panic!(
            "staging unsafe"
        ))
        .is_err());
        assert!(retry.removed.is_empty());
        assert_eq!(retry_intent.load().unwrap().as_deref(), Some(CHALLENGE));

        retry.protected = true;
        let next = "a".repeat(64);
        assert_eq!(
            observe(&mut retry, b"helper", &retry_intent, || Ok(next.clone())).unwrap(),
            StockObservation::Absent
        );
        assert_eq!(
            retry.removed,
            [old_path, format!("/var/voboost-stock-{next}")]
        );
        assert!(retry_intent.load().unwrap().is_none());
        assert!(retry.files.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn interrupted_host_qnx_stock_observation_requires_the_exact_candidate() {
        let fixture = IntentFixture::new();
        let pending = fixture.pending();
        let original_signature = "ab".repeat(64);
        let alternate_signature = "cd".repeat(64);
        let mut first = StockTransport::new(&pending);
        first.fail_upload = true;
        let error = observe_candidate(&mut first, b"helper", &pending, &original_signature, || {
            Ok(CHALLENGE.into())
        })
        .unwrap_err();
        assert!(error.contains("upload not acknowledged"), "{error}");
        assert_eq!(pending.load().unwrap().as_deref(), Some(CHALLENGE));

        let resumed = fixture.pending();
        let mut retry = StockTransport::new(&resumed);
        retry.files = first.files;
        let old_path = format!("/var/voboost-stock-{CHALLENGE}");
        assert_eq!(retry.files[&old_path], b"hel");
        let error = observe_candidate(
            &mut retry,
            b"helper",
            &resumed,
            &alternate_signature,
            || panic!("the alternate candidate cannot issue a new observation"),
        )
        .unwrap_err();
        assert!(error.contains("exact original signed candidate"), "{error}");
        assert!(retry.removed.is_empty());
        assert_eq!(resumed.load().unwrap().as_deref(), Some(CHALLENGE));

        let next = "a".repeat(64);
        assert_eq!(
            observe_candidate(&mut retry, b"helper", &resumed, &original_signature, || Ok(
                next.clone()
            ))
            .unwrap(),
            StockObservation::Absent
        );
        assert_eq!(
            retry.removed,
            [old_path, format!("/var/voboost-stock-{next}")]
        );
        assert!(retry.files.is_empty());
        assert!(resumed.load().unwrap().is_none());
        assert!(!fixture
            .0
            .join("qnx-stock-observer")
            .join(format!("{CHALLENGE}.candidate"))
            .exists());
    }

    #[cfg(unix)]
    #[test]
    fn host_qnx_stock_observation_preserves_an_unbound_ordinary_installer_intent() {
        let fixture = IntentFixture::new();
        let pending = fixture.pending();
        pending.store(CHALLENGE).unwrap();
        let mut transport = StockTransport::new(&pending);
        assert!(observe_candidate(
            &mut transport,
            b"helper",
            &pending,
            &"ab".repeat(64),
            || { panic!("the ordinary installer intent has no verified host candidate") }
        )
        .is_err());
        assert_eq!(pending.load().unwrap().as_deref(), Some(CHALLENGE));
        assert!(transport.removed.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn ordinary_observer_preserves_an_interrupted_host_candidate() {
        let fixture = IntentFixture::new();
        let pending = fixture.pending();
        let mut transport = StockTransport::new(&pending);
        transport.fail_upload = true;
        assert!(observe_candidate(
            &mut transport,
            b"helper",
            &pending,
            &"ab".repeat(64),
            || Ok(CHALLENGE.into())
        )
        .is_err());

        let old_path = format!("/var/voboost-stock-{CHALLENGE}");
        transport.fail_upload = false;
        let error = observe(&mut transport, b"helper", &pending, || Ok("a".repeat(64)))
            .expect_err("ordinary observer adopted a host candidate");
        assert!(error.contains("exact original signed candidate"), "{error}");
        assert_eq!(transport.files[&old_path], b"hel");
        assert!(transport.removed.is_empty());
        assert_eq!(pending.load().unwrap().as_deref(), Some(CHALLENGE));
    }

    #[cfg(unix)]
    #[test]
    fn orphan_host_binding_does_not_block_an_ordinary_retry() {
        let fixture = IntentFixture::new();
        let pending = fixture.pending();
        pending.bind_candidate(CHALLENGE, &"ab".repeat(64)).unwrap();
        let mut transport = StockTransport::new(&pending);
        let ordinary_nonce = "a".repeat(64);
        transport.fail_upload = true;
        assert!(observe(&mut transport, b"helper", &pending, || Ok(
            ordinary_nonce.clone()
        ))
        .is_err());
        assert_eq!(
            pending.load().unwrap().as_deref(),
            Some(ordinary_nonce.as_str())
        );

        transport.fail_upload = false;
        assert_eq!(
            observe(&mut transport, b"helper", &pending, || Ok("b".repeat(64))).unwrap(),
            StockObservation::Absent
        );
        assert!(pending.load().unwrap().is_none());
        assert!(transport.files.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn launcher_read_failure_keeps_the_transport_cause_and_recovery_intent() {
        let fixture = IntentFixture::new();
        let pending = fixture.pending();
        let mut transport = StockTransport::new(&pending);
        transport.fail_launch = true;
        let error =
            observe(&mut transport, b"helper", &pending, || Ok(CHALLENGE.into())).unwrap_err();
        assert!(error.contains("launch not acknowledged"), "{error}");
        assert!(
            error.contains("QNX launcher output read failed: TimedOut"),
            "{error}"
        );
        assert_eq!(pending.load().unwrap().as_deref(), Some(CHALLENGE));
        assert!(transport.removed.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn retry_preserves_foreign_bytes_and_refuses_a_nonprivate_intent() {
        use std::os::unix::fs::PermissionsExt;

        let fixture = IntentFixture::new();
        let pending = fixture.pending();
        pending.store(CHALLENGE).unwrap();
        let old_path = format!("/var/voboost-stock-{CHALLENGE}");
        let mut transport = StockTransport::new(&pending);
        transport.files.insert(old_path.clone(), b"hex".to_vec());
        assert!(observe(&mut transport, b"helper", &pending, || panic!(
            "prior helper changed"
        ))
        .is_err());
        assert!(transport.removed.is_empty());
        assert_eq!(pending.load().unwrap().as_deref(), Some(CHALLENGE));

        let path = fixture
            .0
            .join("qnx-stock-observer")
            .join(format!("{CHALLENGE}.pending"));
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o644)).unwrap();
        transport.files.insert(old_path, b"hel".to_vec());
        assert!(observe(&mut transport, b"helper", &pending, || panic!(
            "intent not private"
        ))
        .is_err());
        assert!(transport.removed.is_empty());
    }
}
