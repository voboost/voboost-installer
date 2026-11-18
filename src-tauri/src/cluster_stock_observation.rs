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

pub(super) mod staging {
    // QNX Neutrino <sys/statvfs.h>.
    const ST_RDONLY: u64 = 0x01;
    const ST_NOEXEC: u64 = 0x02;

    pub(in crate::cluster_bootstrap) const METADATA: &[(&str, &[&str])] = &[
        ("/", &["drwxrwxr-x", "drwxr-xr-x"]),
        ("/bin", &["drwxr-xr-x"]),
        ("/bin/df", &["-r-x------", "-r-xr-xr-x"]),
        ("/bin/ls", &["-r-x------", "-r-xr-xr-x"]),
        ("/scripts", &["drwxr-xr-x"]),
        ("/scripts/startup_cluster.sh", &["-r-xr-xr-x", "-rwxr-xr-x"]),
        ("/var", &["drwxrwxr-x"]),
    ];
    pub(in crate::cluster_bootstrap) fn metadata(bytes: &[u8]) -> Result<(), String> {
        let invalid = || "QNX staging metadata rejected".to_string();
        let text = std::str::from_utf8(bytes).map_err(|_| invalid())?;
        let mut lines = text.lines();
        for &(path, modes) in METADATA {
            let line = lines.next().ok_or_else(invalid)?;
            let fields: Vec<_> = line.split_ascii_whitespace().collect();
            let [inode, mode, links, "0", "0", size, _, _, _, name] = fields.as_slice() else {
                return Err(invalid());
            };
            if *name != path
                || !modes.contains(mode)
                || inode.parse::<u64>().ok().filter(|n| *n > 0).is_none()
                || size.parse::<u64>().ok().filter(|n| *n > 0).is_none()
                || links
                    .parse::<u64>()
                    .ok()
                    .filter(|&n| if mode.starts_with('-') { n == 1 } else { n > 0 })
                    .is_none()
            {
                return Err(invalid());
            }
        }
        if lines.next().is_some() {
            return Err(invalid());
        }
        Ok(())
    }

    #[derive(Debug, Eq, PartialEq)]
    pub(in crate::cluster_bootstrap) struct Mount<'a> {
        device: &'a str,
        path: &'a str,
        flags: u64,
        names: &'a str,
    }

    impl Mount<'_> {
        pub(in crate::cluster_bootstrap) fn is_readonly(&self) -> bool {
            self.flags & ST_RDONLY != 0
        }
    }

    fn mount_record(text: &str) -> Option<Mount<'_>> {
        let mut lines = text.lines();
        let heading: Vec<_> = lines.next()?.split_ascii_whitespace().collect();
        let [device, path] = heading.as_slice() else {
            return None;
        };
        let device_tail = device.strip_prefix("/dev/")?;
        if device_tail.is_empty()
            || device_tail.split('/').any(|part| {
                part.is_empty()
                    || matches!(part, "." | "..")
                    || !part
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
            })
        {
            return None;
        }
        lines.next()?.strip_prefix("    Blocks:")?;
        lines.next()?.strip_prefix("    Files :")?;
        if lines.next()? != "    Type  : qnx6" {
            return None;
        }
        let (flags, names) = lines
            .next()?
            .strip_prefix("    Flags : ")?
            .split_once(" [")?;
        let names = names.strip_suffix(']')?;
        if !(8..=16).contains(&flags.len())
            || !flags.bytes().all(|b| b.is_ascii_hexdigit())
            || !names
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b", -_".contains(&b))
        {
            return None;
        }
        if let Some(options) = lines.next() {
            options.strip_prefix("    Option: ")?;
            if lines.next().is_some() {
                return None;
            }
        }
        Some(Mount {
            device,
            path,
            flags: u64::from_str_radix(flags, 16).ok()?,
            names,
        })
    }

    pub(in crate::cluster_bootstrap) fn root_mount(bytes: &[u8]) -> Result<Mount<'_>, String> {
        let invalid = || "QNX staging root filesystem rejected".to_string();
        let text = std::str::from_utf8(bytes).map_err(|_| invalid())?;
        let mount = mount_record(text).ok_or_else(invalid)?;
        if mount.path != "/" || mount.flags & ST_NOEXEC != 0 {
            return Err(invalid());
        }
        Ok(mount)
    }

    pub(in crate::cluster_bootstrap) fn var_mount(
        bytes: &[u8],
        root: &Mount<'_>,
    ) -> Result<(), String> {
        let invalid = || "QNX staging /var filesystem rejected".to_string();
        let text = std::str::from_utf8(bytes).map_err(|_| invalid())?;
        let mut records = text.split("\n\n");
        let var = records.next().and_then(mount_record).ok_or_else(invalid)?;
        if var.device == root.device
            || !matches!(var.path, "/var" | "/var/")
            || var.flags & (ST_RDONLY | ST_NOEXEC) != 0
            || var
                .names
                .split([',', ' '])
                .any(|name| matches!(name, "rdonly" | "noexec" | "nocreat"))
        {
            return Err(invalid());
        }
        // QNX pathname resolution may list the OEM lower layer.
        if let Some(lower) = records.next() {
            if root_mount(lower.as_bytes())? != *root || records.next().is_some() {
                return Err(invalid());
            }
        }
        Ok(())
    }
}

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
    if product.manifest.artifact("voboost-cluster-daemon")?.role != ArtifactRole::QnxDaemon {
        return Err("QNX stock observer helper role differs".into());
    }
    let bytes = artifact(product, "voboost-cluster-daemon")?;
    let (app_data, key) =
        crate::commands::device_lock::retain_stock_observer_state(app_data, serial.as_str())?;
    let pending = intent::Intent::open(&app_data, &key)?;
    observe(transport, &bytes, &pending, nonce)
}

#[cfg(unix)]
fn observe<T: Transport>(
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
    let incomplete =
        |step| format!("QNX stock observation {step}; temporary path {helper} may remain");
    // The native upload uses exclusive, no-follow creation and byte readback.
    transport
        .upload(&helper, helper_bytes, 0o700)
        .map_err(|_| incomplete("upload not acknowledged"))?;
    // Keep the helper after an ambiguous launch. EOF is required before
    // attempting retirement, including when the observed report is invalid.
    let report = transport
        .launch_receipt(&helper, &[&helper, "observe-stock", &challenge])
        .map_err(|_| incomplete("launch not acknowledged"))?;
    retire_bootstrap_helper(transport, &helper, helper_bytes)?;
    pending.clear(&challenge)?;
    parse(&report, &challenge)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHALLENGE: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    #[test]
    fn staging_requires_trusted_oem_paths_and_distinct_executable_var() {
        let metadata = staging::METADATA
            .iter()
            .map(|(path, modes)| format!("1 {} 1 0 0 4096 Nov 09 06:59 {path}\n", modes[0]))
            .collect::<String>();
        staging::metadata(metadata.as_bytes()).unwrap();
        for changed in [
            metadata.replace("drwxrwxr-x", "drwxrwxrwx"),
            metadata.replace("0 0 4096", "0 1 4096"),
            metadata.replace("/scripts\n", "/scripts -> /log/scripts\n"),
            metadata.replace("-r-x------ 1", "-r-x------ 2"),
        ] {
            assert!(staging::metadata(changed.as_bytes()).is_err());
        }

        let root = concat!(
            "/dev/oem/hd0   /\n    Blocks:   262140 total     87799 avail   [4096-byte blocks]\n",
            "    Files :     8192 total      7185 avail\n    Type  : qnx6\n",
            "    Flags : 00000001 [rdonly]\n    Option: sync=optional,ro\n",
        );
        let var = concat!(
            "/dev/ud/hd2   /var/\n    Blocks:     8188 total      4748 avail   [4096-byte blocks]\n",
            "    Files :     1024 total       937 avail\n    Type  : qnx6\n",
            "    Flags : 00000000 []\n    Option: sync=optional,sync=optional\n",
        );
        let root_mount = staging::root_mount(root.as_bytes()).unwrap();
        assert!(root_mount.is_readonly());
        let writable_root = root.replace("00000001 [rdonly]", "00000020 [noatime]");
        let writable_mount = staging::root_mount(writable_root.as_bytes()).unwrap();
        assert!(!writable_mount.is_readonly());
        staging::var_mount(
            format!("{var}\n{writable_root}").as_bytes(),
            &writable_mount,
        )
        .unwrap();
        assert!(staging::root_mount(
            root.replace("00000001 [rdonly]", "00000002 [noexec]")
                .as_bytes()
        )
        .is_err());
        assert!(staging::root_mount(format!("{root}\n{root}").as_bytes()).is_err());
        staging::var_mount(var.as_bytes(), &root_mount).unwrap();
        staging::var_mount(format!("{var}\n{root}").as_bytes(), &root_mount).unwrap();
        for changed in [
            var.replace("00000000 []", "00000001 [rdonly]"),
            var.replace("00000000 []", "00000002 [noexec]"),
            var.replace("/dev/ud/hd2", "/dev/oem/hd0"),
            var.replace("/var/", "/var/unsafe"),
            var.replace("qnx6", "ram"),
            format!("{var}\n{root}\n{root}"),
        ] {
            assert!(staging::var_mount(changed.as_bytes(), &root_mount).is_err());
        }
    }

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
        assert!(observe(
            &mut first,
            b"helper",
            &first_intent,
            || Ok(CHALLENGE.into())
        )
        .is_err());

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
