//! Read the installation-owned hardware cache; never start a hardware probe here.
#[cfg(unix)]
use voboost_shared::vehicle_profile::{Fact, VehicleProfileDocument};

pub(crate) const READ: &str = "p=/data/voboost/vehicle.json; test -d /data/voboost && test ! -L /data/voboost && test \"$(stat -c '%u:%g:%a' /data/voboost)\" = '0:0:755' || exit 75; test -f \"$p\" && test ! -L \"$p\" && test \"$(stat -c '%u:%g:%a:%h' \"$p\")\" = '0:0:644:1' && test \"$(stat -c %s \"$p\")\" -le 4096 || exit 75; exec head -c 4097 \"$p\"";

#[cfg(unix)]
pub(crate) fn powertrain(output: &str) -> Result<Option<String>, String> {
    let document = VehicleProfileDocument::parse_canonical(output.as_bytes())
        .map_err(|_| "Installed vehicle profile is invalid".to_string())?;
    Ok(match document.facts.powertrain {
        Fact::Known(value) => Some(value.value.as_str()),
        Fact::Unknown(_) => None,
    })
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use serde_json::json;
    use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
    use std::{
        fs,
        path::PathBuf,
        process::Command,
        sync::atomic::{AtomicU64, Ordering},
    };
    static NEXT: AtomicU64 = AtomicU64::new(0);

    fn profile(powertrain: serde_json::Value) -> String {
        let document: VehicleProfileDocument =
            serde_json::from_value(json!({"schemaVersion":1,"facts":{
            "chip":{"value":"8155"},"vehicle":{"value":"free"},"android":{"value":9},
            "powertrain":powertrain,"market":{"value":"china"}}}))
            .unwrap();
        serde_json::to_string(&document).unwrap()
    }

    #[test]
    fn canonical_hardware_cache_is_used_without_a_property_probe() {
        assert_eq!(
            powertrain(&profile(json!({"value":"hybrid"})))
                .unwrap()
                .as_deref(),
            Some("hybrid")
        );
        assert_eq!(
            powertrain(&profile(json!({"value":"ev"})))
                .unwrap()
                .as_deref(),
            Some("ev")
        );
        assert_eq!(
            powertrain(&profile(json!({"unknown":"probe-unavailable"}))).unwrap(),
            None
        );
    }

    #[test]
    fn synthetic_property_and_malformed_documents_cannot_become_hardware_facts() {
        for invalid in [
            "hybrid\n".into(),
            "electric".into(),
            profile(json!({"value":"hybrid"})) + "\n",
            profile(json!({"value":"hybrid"}))
                .replace("\"schemaVersion\":1", "\"schemaVersion\":2"),
            "x".repeat(4097),
        ] {
            assert!(powertrain(&invalid).is_err());
        }
    }

    struct Fixture {
        base: PathBuf,
        root: PathBuf,
        owner: String,
    }
    impl Fixture {
        fn new() -> Self {
            let base = std::env::temp_dir().join(format!(
                "installed-profile-proposal-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&base).unwrap();
            let root = base.join("voboost");
            fs::create_dir(&root).unwrap();
            fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap();
            let owner = format!(
                "{}:{}",
                fs::metadata(&root).unwrap().uid(),
                fs::metadata(&root).unwrap().gid()
            );
            let bin = base.join("bin");
            fs::create_dir(&bin).unwrap();
            for (name,body) in [("stat","#!/bin/sh\nformat=$2;shift 2\ncase \"$format\" in %u:%g:%a) exec /usr/bin/stat -f '%u:%g:%Lp' \"$1\";; %u:%g:%a:%h) exec /usr/bin/stat -f '%u:%g:%Lp:%l' \"$1\";; %s) exec /usr/bin/stat -f '%z' \"$1\";; *) exit 99;;esac\n".to_owned()),
                ("getprop",format!("#!/bin/sh\nprintf called > '{}'\nprintf hybrid\\n\n",base.join("property-called").display()))] {
                let path=bin.join(name);fs::write(&path,body).unwrap();fs::set_permissions(path,fs::Permissions::from_mode(0o700)).unwrap();
            }
            Self { base, root, owner }
        }
        fn write(&self, bytes: &str) {
            let path = self.root.join("vehicle.json");
            fs::write(&path, bytes).unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o644)).unwrap();
        }
        fn read(&self) -> std::process::Output {
            let script = READ
                .replace("/data/voboost", self.root.to_str().unwrap())
                .replace("'0:0:755'", &format!("'{}:755'", self.owner))
                .replace("'0:0:644:1'", &format!("'{}:644:1'", self.owner));
            Command::new("sh")
                .args(["-c", &script])
                .env(
                    "PATH",
                    format!(
                        "{}:{}",
                        self.base.join("bin").display(),
                        std::env::var("PATH").unwrap()
                    ),
                )
                .output()
                .unwrap()
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.base).unwrap();
        }
    }

    #[test]
    fn real_read_ignores_synthetic_property_and_preserves_unknown_cache() {
        let fixture = Fixture::new();
        for (fact, expected) in [
            (json!({"value":"ev"}), Some("ev")),
            (json!({"unknown":"probe-unavailable"}), None),
        ] {
            fixture.write(&profile(fact));
            let output = fixture.read();
            assert!(output.status.success(), "{:?}", output);
            let value = String::from_utf8(output.stdout).unwrap();
            assert_eq!(powertrain(&value).unwrap().as_deref(), expected);
            assert!(!fixture.base.join("property-called").exists());
        }
    }

    #[test]
    fn real_read_rejects_unsafe_metadata_and_oversized_cache() {
        for case in ["mode", "hardlink", "symlink", "oversized", "root-mode"] {
            let fixture = Fixture::new();
            fixture.write(&profile(json!({"value":"hybrid"})));
            let path = fixture.root.join("vehicle.json");
            match case {
                "mode" => fs::set_permissions(&path, fs::Permissions::from_mode(0o666)).unwrap(),
                "hardlink" => fs::hard_link(&path, fixture.base.join("alias")).unwrap(),
                "symlink" => {
                    let original = fixture.base.join("original");
                    fs::rename(&path, &original).unwrap();
                    symlink(original, &path).unwrap()
                }
                "oversized" => fixture.write(&"x".repeat(4097)),
                "root-mode" => {
                    fs::set_permissions(&fixture.root, fs::Permissions::from_mode(0o777)).unwrap()
                }
                _ => unreachable!(),
            };
            let output = fixture.read();
            assert_eq!(output.status.code(), Some(75), "{case}");
            assert!(output.stdout.is_empty());
        }
    }
}
