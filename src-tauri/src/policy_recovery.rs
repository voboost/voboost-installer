//! Fixed-path policy digest recovery before emergency teardown removes authority.
use serde::Deserialize;
use sha2::{Digest, Sha256};

const A9: &str = "/vendor/etc/selinux/precompiled_sepolicy.plat_and_mapping.sha256";
const A11: [&str; 3] = [
    "/vendor/etc/selinux/precompiled_sepolicy.plat_sepolicy_and_mapping.sha256",
    "/vendor/etc/selinux/precompiled_sepolicy.system_ext_sepolicy_and_mapping.sha256",
    "/vendor/etc/selinux/precompiled_sepolicy.product_sepolicy_and_mapping.sha256",
];
const MARKER: &str = "# Restore policy digests before any destructive cleanup.";

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Sidecar {
    path: String,
    present: bool,
    pristine: Vec<u8>,
    sha256: String,
    uid: u32,
    gid: u32,
    mode: u32,
    selinux_context: Vec<u8>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Backup {
    schema_version: u32,
    sidecars: Vec<Sidecar>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Metadata {
    schema_version: u32,
    path: String,
    size: u64,
    sha256: String,
    uid: u32,
    gid: u32,
    mode: String,
    context: String,
    sidecars: Vec<Sidecar>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Document {
    Backup(Backup),
    Metadata(Metadata),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Plan {
    authority: String,
    authority_sha256: String,
    sidecars: Vec<Sidecar>,
    boot_policy: Option<BootPolicy>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BootPolicy {
    size: u64,
    sha256: String,
    context: String,
    sidecars: Vec<Sidecar>,
    cil_inventory: Option<String>,
}

fn hex(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn context(bytes: &[u8]) -> Result<&str, String> {
    let value = bytes.strip_suffix(&[0]).unwrap_or(bytes);
    if value.len() > 128
        || !value.starts_with(b"u:object_r:")
        || !value
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || b"_:,.-".contains(b))
    {
        return Err("policy digest context is invalid".into());
    }
    std::str::from_utf8(value).map_err(|_| "policy digest context is invalid".into())
}

pub(crate) fn parse(output: &[u8]) -> Result<Option<Plan>, String> {
    if output == b"absent\n" {
        return Ok(None);
    }
    if output.len() > 16 * 1024 + 256 {
        return Err("policy digest backup exceeds bound".into());
    }
    let split = output
        .iter()
        .position(|b| *b == b'\n')
        .ok_or("policy digest source header missing")?;
    let authority =
        std::str::from_utf8(&output[..split]).map_err(|_| "invalid policy digest source")?;
    let committed = authority == "/data/voboost/uninstall/policy.meta.json";
    let private = authority
        .strip_prefix("/data/voboost/recovery/")
        .and_then(|path| path.strip_suffix("/policy-sidecars.json"))
        .is_some_and(hex);
    if !committed && !private {
        return Err("policy digest source is not fixed recovery authority".into());
    }
    let body = &output[split + 1..];
    let mut boot_policy = None;
    let sidecars = match serde_json::from_slice::<Document>(body)
        .map_err(|e| format!("policy digest backup: {e}"))?
    {
        Document::Backup(v) if !committed && v.schema_version == 1 => v.sidecars,
        Document::Metadata(v)
            if committed
                && v.schema_version == 2
                && v.path == "/vendor/etc/selinux/precompiled_sepolicy"
                && v.size > 0
                && v.size <= 64 * 1024 * 1024
                && hex(&v.sha256)
                && v.uid == 0
                && v.gid == 0
                && v.mode == "0644"
                && context(v.context.as_bytes()).is_ok() =>
        {
            boot_policy = Some(BootPolicy {
                size: v.size,
                sha256: v.sha256,
                context: context(v.context.as_bytes())?.to_string(),
                sidecars: v.sidecars.clone(),
                cil_inventory: None,
            });
            v.sidecars
        }
        _ => return Err("policy digest backup schema/source mismatch".into()),
    };
    let paths: &[&str] = match sidecars.len() {
        1 => &[A9],
        3 => &A11,
        _ => return Err("incomplete policy digest set".into()),
    };
    for (slot, path) in sidecars.iter().zip(paths) {
        if slot.path != *path
            || slot.uid != 0
            || slot.gid != 0
            || !matches!(slot.mode, 0o444 | 0o644)
            || slot.pristine.len() > 512
            || (!slot.present && !slot.pristine.is_empty())
            || !hex(&slot.sha256)
            || format!("{:x}", Sha256::digest(&slot.pristine)) != slot.sha256
        {
            return Err("policy digest backup identity differs".into());
        }
        context(&slot.selinux_context)?;
    }
    Ok(Some(Plan {
        authority: authority.into(),
        authority_sha256: format!("{:x}", Sha256::digest(body)),
        sidecars,
        boot_policy,
    }))
}

pub(crate) const READ_CURRENT: &str = include_str!("commands/current-boot-policy-inputs.sh");

pub(crate) const READ_CIL: &str = include_str!("commands/boot-policy-inputs.sh");

pub(crate) const READ: &str = r#"set -eu
root=/data/voboost
test ! -L "$root" && test ! -L "$root/uninstall" && test ! -L "$root/recovery" || exit 72
chosen=
if test -e "$root/uninstall/policy.meta.json" || test -L "$root/uninstall/policy.meta.json"; then
  chosen=$root/uninstall/policy.meta.json
else
  for candidate in "$root"/recovery/*/policy-sidecars.json; do
    test -e "$candidate" || { test ! -L "$candidate" || exit 72; continue; }
    parent=${candidate%/*}; transaction=${parent##*/}
    test "${#transaction}" = 64 || exit 72
    case "$transaction" in *[!0-9a-f]*) exit 72;; esac
    test -d "$parent" && test ! -L "$parent" || exit 72
    if test -n "$chosen"; then cmp "$chosen" "$candidate" >/dev/null || exit 72; fi
    chosen=$candidate
  done
fi
if test -z "$chosen"; then
  for original in "$root"/recovery/*/precompiled_sepolicy.orig "$root"/uninstall/baselines/*/precompiled_sepolicy.orig; do
    test ! -e "$original" && test ! -L "$original" || { echo 'Policy digest backup is missing; recovery retained.' >&2; exit 72; }
  done
  printf 'absent\n'; exit
fi
test -f "$chosen" && test ! -L "$chosen" && test "$(stat -c '%u:%g:%a:%h' "$chosen")" = '0:0:600:1' || exit 72
size=$(stat -c %s "$chosen"); test "$size" -gt 0 && test "$size" -le 16384 || exit 72
printf '%s\n' "$chosen"; cat "$chosen"
"#;

impl Plan {
    pub(crate) fn boot_policy(&self) -> Option<BootPolicy> {
        self.boot_policy.clone()
    }
    pub(crate) fn script(&self) -> String {
        let mut recovery = format!("test -f '{}' && test ! -L '{}' && test \"$(stat -c '%u:%g:%a:%h' '{}')\" = '0:0:600:1' && test \"$(sha256sum '{}' | cut -d ' ' -f 1)\" = '{}' || {{ echo 'Policy digest authority changed; recovery retained.' >&2; exit 72; }}\n", self.authority, self.authority, self.authority, self.authority, self.authority_sha256);
        for slot in &self.sidecars {
            let path = &slot.path;
            let label = context(&slot.selinux_context).expect("validated context");
            recovery.push_str(&format!("test ! -L '{path}' || exit 72\n"));
            if slot.present {
                let octal = slot
                    .pristine
                    .iter()
                    .map(|b| format!("\\0{b:03o}"))
                    .collect::<String>();
                recovery.push_str(&format!("temporary=$(mktemp /vendor/etc/selinux/.voboost-digest.XXXXXX) || exit 73\nif ! (printf '%b' '{octal}' > \"$temporary\" && chown 0:0 \"$temporary\" && chmod {:o} \"$temporary\" && chcon '{label}' \"$temporary\" && sync \"$temporary\" && mv -f \"$temporary\" '{path}' && sync /vendor/etc/selinux); then rm -f \"$temporary\"; echo 'Policy digest restore failed; recovery retained.' >&2; exit 73; fi\ntest \"$(sha256sum '{path}' | cut -d ' ' -f 1)\" = '{}' && test \"$(stat -c '%u:%g:%a:%h' '{path}')\" = '0:0:{:o}:1' || exit 73\nlabel=$(ls -Zd '{path}'); label=${{label%% *}}; test \"$label\" = '{label}' || exit 73\n", slot.mode, slot.sha256, slot.mode));
            } else {
                recovery.push_str(&format!("if test -e '{path}'; then test -f '{path}' && test \"$(stat -c '%u:%g:%a:%h' '{path}')\" = '0:0:{:o}:1' || exit 73; label=$(ls -Zd '{path}'); label=${{label%% *}}; test \"$label\" = '{label}' || exit 73; rm -f '{path}' && sync /vendor/etc/selinux || exit 73; fi\ntest ! -e '{path}' && test ! -L '{path}' || exit 73\n", slot.mode));
            }
        }
        let template = crate::device_core::emergency_uninstall_script();
        assert_eq!(template.matches(MARKER).count(), 1);
        template.replace(MARKER, &recovery)
    }
}

impl BootPolicy {
    /// Capture current stock inputs for a SUBSEQUENT reboot. This does not
    /// authorize the policy already loaded in the current boot.
    pub(crate) fn capture_current(output: &[u8]) -> Result<Self, String> {
        if output.is_empty() || output.len() > 16384 || !output.ends_with(b"\n") {
            return Err("current stock policy metadata bound differs".into());
        }
        let v: Metadata =
            serde_json::from_slice(output).map_err(|_| "invalid current stock policy metadata")?;
        if v.schema_version != 2
            || v.path != "/vendor/etc/selinux/precompiled_sepolicy"
            || v.size == 0
            || v.size > 64 * 1024 * 1024
            || !hex(&v.sha256)
            || v.uid != 0
            || v.gid != 0
            || v.mode != "0644"
            || context(v.context.as_bytes()).is_err()
        {
            return Err("current stock policy identity differs".into());
        }
        let paths: &[&str] = match v.sidecars.len() {
            1 => &[A9],
            3 => &A11,
            _ => return Err("incomplete current stock selector set".into()),
        };
        for (slot, path) in v.sidecars.iter().zip(paths) {
            if slot.path != *path
                || slot.uid != 0
                || slot.gid != 0
                || !matches!(slot.mode, 0o444 | 0o644)
                || slot.pristine.len() > 512
                || (!slot.present && !slot.pristine.is_empty())
                || !hex(&slot.sha256)
                || format!("{:x}", Sha256::digest(&slot.pristine)) != slot.sha256
                || context(&slot.selinux_context).is_err()
            {
                return Err("current stock selector identity differs".into());
            }
            if slot.present {
                let selector = std::str::from_utf8(&slot.pristine)
                    .map_err(|_| "invalid current stock selector bytes")?;
                if !hex(selector.strip_suffix('\n').unwrap_or(selector)) {
                    return Err("invalid current stock selector digest".into());
                }
            }
        }
        Ok(Self {
            size: v.size,
            sha256: v.sha256,
            context: v.context,
            sidecars: v.sidecars,
            cil_inventory: None,
        })
    }

    pub(crate) fn capture_cil(&mut self, output: &[u8]) -> Result<(), String> {
        if output.is_empty() || output.len() > 16384 || !output.ends_with(b"\n") {
            return Err("stock CIL inventory bound differs".into());
        }
        let text = std::str::from_utf8(output).map_err(|_| "invalid stock CIL inventory")?;
        if !text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/._:|-\n".contains(&b))
        {
            return Err("invalid stock CIL inventory encoding".into());
        }
        let mut rows = text.lines();
        let header: Vec<_> = rows
            .next()
            .ok_or("missing stock CIL header")?
            .split('|')
            .collect();
        if header.len() != 4 || header[0] != "stock-cil-v1" || !matches!(header[1], "28" | "30") {
            return Err("unsupported stock CIL inventory".into());
        }
        let version = header[2];
        let bytes = version.as_bytes();
        if bytes.len() != 4
            || !bytes[0..2].iter().all(u8::is_ascii_digit)
            || bytes[2] != b'.'
            || !bytes[3].is_ascii_digit()
            || !header[3]
                .parse::<u8>()
                .is_ok_and(|v| (15..=33).contains(&v))
        {
            return Err("invalid stock CIL version".into());
        }
        let mut paths = vec![
            ("/system/bin/secilc".to_string(), true),
            (
                "/vendor/etc/selinux/plat_sepolicy_vers.txt".to_string(),
                true,
            ),
            ("/system/etc/selinux/plat_sepolicy.cil".to_string(), true),
            (format!("/system/etc/selinux/mapping/{version}.cil"), true),
        ];
        if header[1] == "30" {
            paths.extend([
                (
                    format!("/system/etc/selinux/mapping/{version}.compat.cil"),
                    false,
                ),
                (
                    "/system_ext/etc/selinux/system_ext_sepolicy.cil".into(),
                    false,
                ),
                (
                    format!("/system_ext/etc/selinux/mapping/{version}.cil"),
                    false,
                ),
                ("/product/etc/selinux/product_sepolicy.cil".into(), false),
                (format!("/product/etc/selinux/mapping/{version}.cil"), false),
            ]);
        }
        paths.extend([
            ("/vendor/etc/selinux/vendor_sepolicy.cil".into(), false),
            ("/vendor/etc/selinux/plat_pub_versioned.cil".into(), false),
            ("/vendor/etc/selinux/nonplat_sepolicy.cil".into(), false),
            ("/odm/etc/selinux/odm_sepolicy.cil".into(), false),
        ]);
        if header[1] == "28" {
            paths.push((
                "/system/etc/selinux/plat_and_mapping_sepolicy.cil.sha256".into(),
                true,
            ));
        } else {
            paths.extend([
                (
                    "/system/etc/selinux/plat_sepolicy_and_mapping.sha256".into(),
                    true,
                ),
                (
                    "/system_ext/etc/selinux/system_ext_sepolicy_and_mapping.sha256".into(),
                    false,
                ),
                (
                    "/product/etc/selinux/product_sepolicy_and_mapping.sha256".into(),
                    false,
                ),
            ]);
        }
        let mut present = Vec::new();
        for (path, required) in paths {
            let row: Vec<_> = rows
                .next()
                .ok_or("incomplete stock CIL inventory")?
                .split('|')
                .collect();
            if row.first() != Some(&path.as_str()) {
                return Err("stock CIL path differs".into());
            }
            if row.len() == 2 && row[1] == "absent" && !required {
                present.push(false);
                continue;
            }
            if row.len() != 5
                || !row[1]
                    .parse::<u64>()
                    .is_ok_and(|v| (1..=16777216).contains(&v))
                || !hex(row[2])
                || !(if path == "/system/bin/secilc" {
                    matches!(row[3], "0:0:700:1" | "0:0:755:1")
                } else {
                    matches!(
                        row[3],
                        "0:0:644:1" | "0:0:444:1" | "0:2000:644:1" | "0:2000:444:1"
                    )
                })
                || context(row[4].as_bytes()).is_err()
            {
                return Err("invalid stock CIL metadata".into());
            }
            present.push(true);
        }
        let vendor = if header[1] == "28" { 4 } else { 9 };
        if rows.next().is_some()
            || (present[vendor] && !present[vendor + 1])
            || (!present[vendor] && !present[vendor + 2])
        {
            return Err("stock CIL selection differs".into());
        }
        // The inventory is produced exclusively by the closed fixed-path reader.
        // Revalidation repeats that reader, including path, owner and marker checks.
        self.cil_inventory = Some(format!("{:x}", Sha256::digest(output)));
        Ok(())
    }

    pub(crate) fn absence_script(&self) -> String {
        format!("verified_boot_policy=false\nif ( {} ) >/dev/null; then verified_boot_policy=true; fi\n{}", self.script(), crate::device_core::UNINSTALL_ABSENCE_OBSERVER)
    }

    pub(crate) fn script(&self) -> String {
        let mut script = format!(
            "set -eu\nstage=enforcing\ntrap 'status=$?; if test \"$status\" -ne 0; then echo \"boot-policy-witness failed: $stage (exit $status)\" >&2; fi' EXIT\ntest \"$(getenforce)\" = Enforcing || exit 72\n\
             stage=preferred-cache\ntest ! -e /odm/etc/selinux/precompiled_sepolicy && test ! -L /odm/etc/selinux/precompiled_sepolicy || exit 72\n\
             stage=vendor-cache\np=/vendor/etc/selinux/precompiled_sepolicy\n\
             test -f \"$p\" && test ! -L \"$p\" && test \"$(stat -c '%u:%g:%a:%h' \"$p\")\" = '0:0:644:1' || exit 72\n\
             test \"$(stat -c %s \"$p\")\" = '{}' && test \"$(sha256sum \"$p\" | cut -d ' ' -f 1)\" = '{}' || exit 72\n\
             label=$(ls -Zd \"$p\"); label=${{label%% *}}; test \"$label\" = '{}' || exit 72\n",
            self.size, self.sha256, self.context,
        );
        script.push_str("verified_cil=false\n");
        if let Some(digest) = &self.cil_inventory {
            script.push_str(&format!("stage=stock-cil\nread_stock_cil() {{\n{}\n}}\ncil=$(read_stock_cil) || exit 72\nactual=$(printf '%s\\n' \"$cil\" | sha256sum | cut -d ' ' -f 1)\ntest \"$actual\" = '{digest}' || exit 72\nverified_cil=true\n", READ_CIL));
        }
        for sidecar in &self.sidecars {
            let source = match sidecar.path.as_str() {
                A9 => "/system/etc/selinux/plat_and_mapping_sepolicy.cil.sha256",
                path if path == A11[0] => "/system/etc/selinux/plat_sepolicy_and_mapping.sha256",
                path if path == A11[1] => {
                    "/system_ext/etc/selinux/system_ext_sepolicy_and_mapping.sha256"
                }
                path if path == A11[2] => {
                    "/product/etc/selinux/product_sepolicy_and_mapping.sha256"
                }
                _ => unreachable!("validated policy selector"),
            };
            if !sidecar.present {
                script.push_str(&format!("test ! -e '{}' && test ! -L '{}' && test ! -e '{source}' && test ! -L '{source}' || exit 72\n", sidecar.path, sidecar.path));
                continue;
            }
            let selector = std::str::from_utf8(&sidecar.pristine)
                .ok()
                .map(|value| value.strip_suffix('\n').unwrap_or(value));
            let Some(_) = selector.filter(|value| hex(value)) else {
                return "exit 72".into();
            };
            script.push_str(&format!(
                "stage=selector\np='{}'\ntest -f \"$p\" && test ! -L \"$p\" && test \"$(stat -c '%u:%g:%a:%h' \"$p\")\" = '0:0:{:o}:1' && test \"$(sha256sum \"$p\" | cut -d ' ' -f 1)\" = '{}' || exit 72\n\
                 label=$(ls -Zd \"$p\"); label=${{label%% *}}; test \"$label\" = '{}' || exit 72\n\
                 stage=stock-selector\ntest -f '{source}' && test ! -L '{source}' || exit 72\nsource_meta=$(stat -c '%u:%g:%a:%h' '{source}'); case \"$source_meta\" in 0:0:444:1|0:0:644:1) ;; *) exit 72;; esac\ncmp \"$p\" '{source}' >/dev/null || test \"$verified_cil\" = true || exit 72\n",
                sidecar.path, sidecar.mode, sidecar.sha256, context(&sidecar.selinux_context).expect("validated context"),
            ));
        }
        // A readable loaded policy containing Voboost is always a failure.
        // Only an explicit permission denial permits the already-bound stock
        // init cache proof; no SELinux mode or stock-domain grant is changed.
        script.push_str("stage=loaded-policy\nloaded_status=0\nloaded=$(strings /sys/fs/selinux/policy 2>&1) || loaded_status=$?\nif printf '%s\\n' \"$loaded\" | grep -Eq '(^|_)voboost(_|$)'; then exit 72; else test $? = 1 || exit 72; fi\nif test \"$loaded_status\" -ne 0; then case \"$loaded\" in *'Permission denied'*|*'Operation not permitted'*) ;; *) exit 72;; esac; fi\ntest \"$(getenforce)\" = Enforcing || exit 72\nprintf 'verified-pristine-boot-policy-v1\\n'\n");
        script
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> Vec<u8> {
        let mut output = format!(
            "/data/voboost/recovery/{}/policy-sidecars.json\n",
            "a".repeat(64)
        )
        .into_bytes();
        output.extend_from_slice(include_bytes!("../tests/fixtures/policy-sidecars.json"));
        output
    }
    #[test]
    fn cil_reader_reports_permissive_without_relaxing_boot_proof() {
        let output = std::process::Command::new("sh")
            .args([
                "-c",
                &format!("getenforce() {{ printf 'Permissive\\n'; }};\n{READ_CIL}"),
            ])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(72));
        assert!(output.stdout.is_empty());
        assert_eq!(
            String::from_utf8(output.stderr).unwrap(),
            "boot-policy-inputs failed: stage=enforcement enforcement=Permissive exit=72\n"
        );
        assert!(!READ_CIL.contains("setenforce"));
    }

    #[test]
    fn cil_reader_reports_the_next_failed_stage() {
        let output = std::process::Command::new("sh")
            .args(["-c", &format!("getenforce() {{ printf 'Enforcing\\n'; }}; getprop() {{ printf '99\\n'; }};\n{READ_CIL}")])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(72));
        assert!(output.stdout.is_empty());
        assert_eq!(
            String::from_utf8(output.stderr).unwrap(),
            "boot-policy-inputs failed: stage=sdk enforcement=Enforcing exit=72\n"
        );
    }

    #[test]
    fn recovery_rejects_duplicate_unknown_and_substituted_authority() {
        let valid = fixture();
        let plan = parse(&valid).unwrap().unwrap();
        let script = plan.script();
        assert!(
            script.find("Policy digest authority changed").unwrap()
                < script.find("cleanup_failed=false").unwrap()
        );
        assert!(script.contains(&plan.authority_sha256));
        for malformed in [
            String::from_utf8(valid.clone())
                .unwrap()
                .replace("\"uid\":0", "\"uid\":1"),
            String::from_utf8(valid.clone())
                .unwrap()
                .replace("\"present\":true", "\"present\":true,\"present\":false"),
            String::from_utf8(valid.clone())
                .unwrap()
                .replace("precompiled_sepolicy.plat_and_mapping.sha256", "../foreign"),
            String::from_utf8(valid.clone())
                .unwrap()
                .replace("policy-sidecars.json\n", "../../foreign\n"),
        ] {
            assert!(parse(malformed.as_bytes()).is_err());
        }
        assert_eq!(parse(b"absent\n").unwrap(), None);
        assert!(parse(b"").is_err());
    }
}

#[cfg(test)]
mod current_stock_metadata_tests {
    use super::BootPolicy;
    use sha2::{Digest, Sha256};
    fn fixture() -> serde_json::Value {
        let bytes = vec![b'a'; 64];
        serde_json::json!({"schemaVersion":2,"path":"/vendor/etc/selinux/precompiled_sepolicy","size":372436,
   "sha256":"b".repeat(64),"uid":0,"gid":0,"mode":"0644","context":"u:object_r:vendor_file:s0",
   "sidecars":[{"path":"/vendor/etc/selinux/precompiled_sepolicy.plat_and_mapping.sha256","present":true,
    "pristine":bytes,"sha256":format!("{:x}",Sha256::digest(&bytes)),"uid":0,"gid":0,"mode":420,
    "selinuxContext":b"u:object_r:vendor_file:s0".to_vec()}]})
    }
    fn input(v: &serde_json::Value) -> Vec<u8> {
        let mut b = serde_json::to_vec(v).unwrap();
        b.push(b'\n');
        b
    }
    #[test]
    fn current_metadata_is_not_recovery_authority() {
        let p = BootPolicy::capture_current(&input(&fixture())).unwrap();
        assert!(p.script().contains("stage=loaded-policy"));
        assert!(p.script().contains("Permission denied"));
        assert!(!p.script().contains("setenforce"));
    }
    #[test]
    fn current_metadata_rejects_identity_and_encoding_substitution() {
        for (key, value) in [
            ("path", serde_json::json!("/data/fake")),
            ("uid", serde_json::json!(1)),
            ("mode", serde_json::json!("0666")),
            ("size", serde_json::json!(0)),
            ("context", serde_json::json!("x';touch hacked")),
        ] {
            let mut v = fixture();
            v[key] = value;
            assert!(BootPolicy::capture_current(&input(&v)).is_err(), "{key}");
        }
        let mut v = fixture();
        v["extra"] = true.into();
        assert!(BootPolicy::capture_current(&input(&v)).is_err());
        assert!(BootPolicy::capture_current(b"{}").is_err());
    }
    #[test]
    fn current_metadata_rejects_selector_content_order_and_permissions() {
        for (key, value) in [
            ("path", serde_json::json!("/vendor/evil")),
            ("uid", serde_json::json!(1)),
            ("mode", serde_json::json!(438)),
            ("sha256", serde_json::json!("c".repeat(64))),
            ("pristine", serde_json::json!([1, 2, 3])),
        ] {
            let mut v = fixture();
            v["sidecars"][0][key] = value;
            assert!(BootPolicy::capture_current(&input(&v)).is_err(), "{key}");
        }
        let mut v = fixture();
        v["sidecars"] = serde_json::json!([]);
        assert!(BootPolicy::capture_current(&input(&v)).is_err());
    }
}
