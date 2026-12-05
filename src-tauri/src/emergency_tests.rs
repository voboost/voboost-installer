//! Execute the production shell on an isolated filesystem. Only Android
//! commands are modelled; policy publication and deletion use real host files.
use sha2::{Digest, Sha256};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

fn fixture() -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "voboost-emergency-{}-{}",
        std::process::id(),
        getrandom::u64().unwrap()
    ));
    for dir in [
        "data/voboost/recovery/transaction",
        "vendor/etc/selinux",
        "system/etc/init",
        "proc",
        "data/user/0/ru.voboost",
        "data/user_de/0/ru.voboost",
    ] {
        std::fs::create_dir_all(root.join(dir)).unwrap();
    }
    let pristine = b"pristine firmware policy\n";
    let digest = hex::encode(Sha256::digest(pristine));
    std::fs::write(
        root.join("data/voboost/recovery/transaction/precompiled_sepolicy.orig"),
        pristine,
    )
    .unwrap();
    std::fs::write(
        root.join("data/voboost/recovery/transaction/policy.meta.json"),
        format!("{{\"sha256\":\"{digest}\"}}\n"),
    )
    .unwrap();
    std::fs::write(
        root.join("vendor/etc/selinux/precompiled_sepolicy"),
        b"voboost patched policy\n",
    )
    .unwrap();
    std::fs::write(
        root.join("system/etc/init/voboost.rc"),
        b"terminal uninstall hook",
    )
    .unwrap();
    std::fs::write(root.join("proc/mounts"), b"").unwrap();
    std::fs::write(root.join("package"), b"installed").unwrap();
    root
}

fn run(root: &Path, extra: &str) -> std::process::Output {
    run_script(
        root,
        extra,
        &crate::device_core::emergency_uninstall_script(),
    )
}

fn run_script(root: &Path, extra: &str, source: &str) -> std::process::Output {
    let mut script = source.to_string();
    for prefix in ["/data", "/vendor", "/system", "/proc"] {
        script = script.replace(prefix, &format!("{}{prefix}", root.display()));
    }
    let stat = if cfg!(target_os = "macos") {
        "stat() { command stat -f %z \"$3\"; }"
    } else {
        ""
    };
    let stubs = format!(
        r#"
id() {{ echo 0; }}
setprop() {{ :; }}
getprop() {{ if test "$1" = sys.boot_completed; then echo 1; fi; }}
cmd() {{ :; }}
setenforce() {{ echo "$1" > '{root}/enforcement'; }}
chown() {{ :; }}
chcon() {{ :; }}
sync() {{ :; }}
ls() {{ echo 'u:object_r:vendor_file:s0 policy'; }}
sha256sum() {{ shasum -a 256 "$@"; }}
appops() {{ :; }}
pm() {{ if test "$1" = list; then return 0; fi; if test "$1" = path; then if test -f '{root}/package'; then echo package:base.apk; fi; else rm -f '{root}/package'; echo Success; fi; }}
{stat}
{extra}
"#,
        root = root.display()
    );
    std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg(format!("{stubs}\n{script}"))
        .output()
        .unwrap()
}

#[test]
fn emergency_removal_restores_original_digest_before_deleting_its_authority() {
    let root = fixture();
    let authority = format!(
        "/data/voboost/recovery/{}/policy-sidecars.json",
        "a".repeat(64)
    );
    let bytes = include_bytes!("../tests/fixtures/policy-sidecars.json");
    let file = root.join(authority.trim_start_matches('/'));
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, bytes).unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    let digest = root.join("vendor/etc/selinux/precompiled_sepolicy.plat_and_mapping.sha256");
    std::fs::write(&digest, b"patched selector\n").unwrap();
    let mut output = format!("{authority}\n").into_bytes();
    output.extend_from_slice(bytes);
    let plan = crate::policy_recovery::parse(&output).unwrap().unwrap();
    let stat = if cfg!(target_os = "macos") {
        "stat() { case \"$2\" in %u:%g:%a:%h) printf '0:0:'; command stat -f '%Lp:%l' \"$3\";; %s) command stat -f %z \"$3\";; *) return 97;; esac; }"
    } else {
        "stat() { case \"$2\" in %u:%g:%a:%h) printf '0:0:'; command stat -c '%a:%h' \"$3\";; %s) command stat -c %s \"$3\";; *) return 97;; esac; }"
    };
    let extra = format!("{stat}\nls() {{ case \"$2\" in *sha256) echo 'u:object_r:vendor_configs_file:s0 digest';; *) echo 'u:object_r:vendor_file:s0 policy';; esac; }}");
    let result = run_script(&root, &extra, &plan.script());
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        std::fs::read(&digest).unwrap(),
        [b"aa".repeat(32), b"\n".to_vec()].concat()
    );
    assert!(!root.join("data/voboost").exists());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn recovery_writer_fence_rejects_live_or_unknown_writers_before_cleanup() {
    for case in [
        "running-service",
        "stop-denied",
        "live-executable",
        "unknown-executable",
        "kernel-thread",
        "stopped",
        "zombie",
    ] {
        let root = fixture();
        let process = root.join("proc/4321");
        if matches!(
            case,
            "live-executable" | "unknown-executable" | "kernel-thread" | "zombie"
        ) {
            std::fs::create_dir(&process).unwrap();
            if case == "live-executable" {
                std::os::unix::fs::symlink(
                    root.join("data/voboost/voboost-uninstall"),
                    process.join("exe"),
                )
                .unwrap();
            }
            if case == "zombie" {
                std::fs::write(process.join("status"), b"State:\tZ (zombie)\n").unwrap();
            }
            if matches!(case, "kernel-thread" | "unknown-executable") {
                let flags = if case == "kernel-thread" { 2097152 } else { 0 };
                std::fs::write(
                    process.join("stat"),
                    format!("4321 (worker (name)) S 0 0 0 0 -1 {flags} 0\n"),
                )
                .unwrap();
            }
        }
        let mut extra = "sleep() { :; }\n".to_string();
        if case == "running-service" {
            extra.push_str("getprop() { echo running; }\n");
        }
        if case == "stop-denied" {
            extra.push_str("setprop() { return 1; }\n");
        }
        let output = run_script(
            &root,
            &extra,
            &crate::device_core::stop_recovery_writers_script(),
        );
        let accepted = matches!(case, "stopped" | "zombie" | "kernel-thread");
        assert_eq!(
            output.status.success(),
            accepted,
            "{case}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            root.join("data/voboost/recovery/transaction/precompiled_sepolicy.orig")
                .exists(),
            true
        );
        if accepted {
            assert_eq!(output.stdout, b"recovery-writers-stopped\n");
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn installed_uninstall_inspection_restores_enforcing_on_every_exit_and_disconnect() {
    for case in [
        "success",
        "child-failed",
        "timeout",
        "HUP",
        "INT",
        "TERM",
        "relax-failed",
        "restore-failed",
        "HUP-during-restore",
    ] {
        let root = fixture();
        let extra = format!(
            r#"
setenforce() {{
  if test '{case}':"$1" = HUP-during-restore:1; then kill -HUP $$; fi
  echo "$1" > '{root}/enforcement'
  if test '{case}':"$1" = relax-failed:0 || test '{case}':"$1" = restore-failed:1; then return 1; fi
}}
getenforce() {{ if test "$(cat '{root}/enforcement')" = 0; then echo Permissive; else echo Enforcing; fi; }}
timeout() {{
  test "$#" = 5 && test "$1:$2:$3:$4:$5" = '-k:1:15:{root}/data/voboost/voboost-inject:--inspect-uninstall-admission' || return 99
  case '{case}' in
    success|restore-failed|HUP-during-restore) printf '%s\n' '{{"schemaVersion":1,"state":"pending"}}';;
    child-failed) return 5;;
    timeout) return 124;;
    HUP|INT|TERM) kill -'{case}' $$;;
  esac
}}
"#,
            root = root.display()
        );
        let output = run_script(
            &root,
            &extra,
            crate::device_core::INSPECT_UNINSTALL_ADMISSION,
        );
        assert_eq!(
            output.status.success(),
            matches!(case, "success" | "HUP-during-restore"),
            "{case}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            std::fs::read(root.join("enforcement")).unwrap(),
            b"1\n",
            "{case}"
        );
        assert!(root
            .join("data/voboost/recovery/transaction/precompiled_sepolicy.orig")
            .exists());
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn emergency_digest_recovery_restores_absence_and_preserves_foreign_or_changed_authority() {
    for case in ["absent", "changed-authority", "symlink"] {
        let root = fixture();
        let authority = format!(
            "/data/voboost/recovery/{}/policy-sidecars.json",
            "a".repeat(64)
        );
        let mut backup: serde_json::Value =
            serde_json::from_slice(include_bytes!("../tests/fixtures/policy-sidecars.json"))
                .unwrap();
        if case == "absent" {
            backup["sidecars"][0]["present"] = false.into();
            backup["sidecars"][0]["pristine"] = serde_json::json!([]);
            backup["sidecars"][0]["sha256"] = hex::encode(Sha256::digest([])).into();
        }
        let bytes = serde_json::to_vec(&backup).unwrap();
        let file = root.join(authority.trim_start_matches('/'));
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, &bytes).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
        let mut output = format!("{authority}\n").into_bytes();
        output.extend_from_slice(&bytes);
        let plan = crate::policy_recovery::parse(&output).unwrap().unwrap();
        let digest = root.join("vendor/etc/selinux/precompiled_sepolicy.plat_and_mapping.sha256");
        let victim = root.join("foreign");
        std::fs::write(&victim, b"foreign").unwrap();
        if case == "symlink" {
            std::os::unix::fs::symlink(&victim, &digest).unwrap();
        } else {
            std::fs::write(&digest, b"patched selector\n").unwrap();
        }
        if case == "changed-authority" {
            std::fs::write(&file, b"changed").unwrap();
        }
        let stat = if cfg!(target_os = "macos") {
            "stat() { case \"$2\" in %u:%g:%a:%h) printf '0:0:'; command stat -f '%Lp:%l' \"$3\";; %s) command stat -f %z \"$3\";; *) return 97;; esac; }"
        } else {
            "stat() { case \"$2\" in %u:%g:%a:%h) printf '0:0:'; command stat -c '%a:%h' \"$3\";; %s) command stat -c %s \"$3\";; *) return 97;; esac; }"
        };
        let extra = format!("{stat}\nls() {{ case \"$2\" in *sha256) echo 'u:object_r:vendor_configs_file:s0 digest';; *) echo 'u:object_r:vendor_file:s0 policy';; esac; }}");
        let result = run_script(&root, &extra, &plan.script());
        assert_eq!(
            result.status.success(),
            case == "absent",
            "{case}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(root.join("data/voboost").exists(), case != "absent");
        assert_eq!(std::fs::read(&victim).unwrap(), b"foreign");
        if case == "absent" {
            assert!(!digest.exists());
        } else {
            assert_eq!(
                std::fs::read_to_string(root.join("enforcement"))
                    .unwrap()
                    .trim(),
                "1"
            );
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn emergency_removal_restores_exact_policy_before_deleting_backup_and_hook() {
    let root = fixture();
    let output = run(&root, "");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        std::fs::read(root.join("vendor/etc/selinux/precompiled_sepolicy")).unwrap(),
        b"pristine firmware policy\n"
    );
    assert!(!root.join("data/voboost").exists());
    assert!(!root.join("system/etc/init/voboost.rc").exists());
    assert!(!root.join("package").exists());
    assert!(!root.join("data/user/0/ru.voboost").exists());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn emergency_removal_accepts_exact_already_restored_baseline_without_its_backup() {
    for pristine in [true, false] {
        let root = fixture();
        let original = b"pristine firmware policy\n";
        let digest = hex::encode(Sha256::digest(original));
        std::fs::create_dir_all(root.join("data/voboost/uninstall/baselines")).unwrap();
        std::fs::write(
            root.join("data/voboost/uninstall/current-baseline.json"),
            format!("{{\"policySha256\":\"{digest}\"}}\n"),
        )
        .unwrap();
        if pristine {
            std::fs::write(
                root.join("vendor/etc/selinux/precompiled_sepolicy"),
                original,
            )
            .unwrap();
        }
        let output = run(&root, "");
        assert_eq!(output.status.success(), pristine);
        assert_eq!(root.join("data/voboost").exists(), !pristine);
        assert_eq!(root.join("system/etc/init/voboost.rc").exists(), !pristine);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn emergency_removal_preserves_recovery_on_corrupt_or_unwritable_policy() {
    for corrupt in [true, false] {
        let root = fixture();
        if corrupt {
            std::fs::write(
                root.join("data/voboost/recovery/transaction/precompiled_sepolicy.orig"),
                b"corrupt",
            )
            .unwrap();
        }
        let output = run(
            &root,
            if corrupt {
                ""
            } else {
                "mktemp() { return 1; }"
            },
        );
        assert!(!output.status.success());
        assert!(root
            .join("data/voboost/recovery/transaction/precompiled_sepolicy.orig")
            .exists());
        assert!(root.join("system/etc/init/voboost.rc").exists());
        assert!(root.join("package").exists());
        assert_eq!(
            std::fs::read_to_string(root.join("enforcement")).unwrap(),
            "1\n"
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn emergency_removal_cleans_orphan_hook_but_preserves_patched_policy_without_backup() {
    for pristine in [true, false] {
        let root = fixture();
        std::fs::remove_dir_all(root.join("data/voboost")).unwrap();
        if pristine {
            std::fs::write(
                root.join("vendor/etc/selinux/precompiled_sepolicy"),
                b"pristine firmware policy\n",
            )
            .unwrap();
        }
        let output = run(&root, "");
        assert_eq!(
            output.status.success(),
            pristine,
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(root.join("system/etc/init/voboost.rc").exists(), !pristine);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn emergency_policy_marker_respects_identifier_boundaries() {
    for (policy, patched) in [
        ("voboost_v2", true),
        ("prefix_voboost_domain", true),
        ("voboost patched policy", true),
        ("prefixMyvoboostToken", false),
    ] {
        let root = fixture();
        std::fs::remove_dir_all(root.join("data/voboost")).unwrap();
        std::fs::write(root.join("vendor/etc/selinux/precompiled_sepolicy"), policy).unwrap();
        let output = run(&root, "");
        assert_eq!(output.status.success(), !patched, "policy: {policy}");
        assert_eq!(root.join("system/etc/init/voboost.rc").exists(), patched);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn protected_loaded_policy_read_window_restores_enforcing_before_success() {
    let block = include_str!("commands/uninstall-absence-observer.sh")
        .split_once("\npolicy=false\n")
        .unwrap()
        .1
        .split("printf '{\"schemaVersion\"")
        .next()
        .unwrap();
    for (emergency, unreadable, restoration_fails, clean, surfaces) in [
        (false, false, false, false, true),
        (true, false, false, false, true),
        (true, true, false, false, true),
        (true, false, true, false, true),
        (true, false, false, true, true),
        (true, false, false, true, false),
    ] {
        let root = fixture();
        std::fs::create_dir_all(root.join("sys/fs/selinux")).unwrap();
        std::fs::write(
            root.join("sys/fs/selinux/policy"),
            b"pristine loaded policy\n",
        )
        .unwrap();
        std::fs::write(
            root.join("vendor/etc/selinux/precompiled_sepolicy"),
            b"pristine disk policy\n",
        )
        .unwrap();
        std::fs::write(root.join("enforcement"), b"Enforcing").unwrap();
        let block = block
            .replace("/sys", &format!("{}/sys", root.display()))
            .replace("/vendor", &format!("{}/vendor", root.display()));
        let script = format!(
            r#"
allow_policy_read_window={emergency}
clean_install_policy_read={clean}
root={surfaces}; app_data=true; init_file=true; package=true; appop=true
mounts=true; processes=true; init_services=true; localization_overlays=true
getenforce() {{ cat '{root}/enforcement'; }}
setenforce() {{
  if test "$1" = 1; then
    if {restoration_fails}; then return 1; fi
    printf Enforcing > '{root}/enforcement'
  else
    printf Permissive > '{root}/enforcement'
  fi
}}
strings() {{
  if test "$1" = '{root}/sys/fs/selinux/policy'; then
    if {unreadable} || test "$(getenforce)" = Enforcing; then return 1; fi
  fi
  command strings "$1"
}}
policy=false
{block}
printf '%s:%s\n' "$policy" "$(getenforce)"
"#,
            root = root.display(),
        );
        let output = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(script)
            .output()
            .unwrap();
        if restoration_fails || (clean && !surfaces) {
            assert!(!output.status.success());
            assert!(output.stdout.is_empty());
        } else {
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            let expected = if emergency && !unreadable {
                b"true:Enforcing\n".as_slice()
            } else {
                b"false:Enforcing\n".as_slice()
            };
            assert_eq!(output.stdout, expected);
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}

/// Remediation 2026-10-04 (R3): execute the production absence observer on
/// the isolated filesystem the same way the emergency harness does, with the
/// Android commands modelled per test.
fn run_observer(root: &Path, extra: &str) -> std::process::Output {
    // The observer's boot identity is part of its isolated fixture (the
    // path rewrite sends /proc/... into the fixture root), and the
    // emergency-only voboost surfaces must not leak into the absence input.
    std::fs::remove_dir_all(root.join("data/voboost")).ok();
    std::fs::remove_dir_all(root.join("data/user/0/ru.voboost")).ok();
    std::fs::remove_dir_all(root.join("data/user_de/0/ru.voboost")).ok();
    std::fs::remove_file(root.join("system/etc/init/voboost.rc")).ok();
    // Readable pristine policies: the observer may only publish policy
    // absence when both sources were actually read without a voboost match.
    std::fs::create_dir_all(root.join("sys/fs/selinux")).unwrap();
    std::fs::write(
        root.join("sys/fs/selinux/policy"),
        b"pristine loaded policy\n",
    )
    .unwrap();
    std::fs::write(
        root.join("vendor/etc/selinux/precompiled_sepolicy"),
        b"pristine firmware policy\n",
    )
    .unwrap();
    std::fs::create_dir_all(root.join("proc/sys/kernel/random")).unwrap();
    std::fs::write(
        root.join("proc/sys/kernel/random/boot_id"),
        b"10000000-0000-0000-0000-000000000001\n",
    )
    .unwrap();
    let mut script = crate::device_core::UNINSTALL_ABSENCE_OBSERVER.to_string();
    // /sys/fs/selinux is rewritten before the shorter prefixes: a bare
    // "/sys" pass would also hit the "/proc/sys" tail of the boot-id path.
    for prefix in ["/sys/fs/selinux", "/data", "/vendor", "/system", "/proc"] {
        script = script.replace(prefix, &format!("{}{prefix}", root.display()));
    }
    let stubs = format!(
        r#"
getenforce() {{ echo Enforcing; }}
cmd() {{ :; }}
{extra}
"#,
        extra = extra
    );
    std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg(format!("{stubs}\n{script}"))
        .output()
        .unwrap()
}

fn observer_check(output: &std::process::Output, name: &str) -> bool {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let marker = format!("\"name\":\"{name}\",\"absent\":");
    let position = stdout
        .find(&marker)
        .unwrap_or_else(|| panic!("check {name} missing from observer output: {stdout}"));
    let tail = &stdout[position + marker.len()..];
    tail.starts_with("true")
}

#[test]
fn uninstall_policy_diagnostics_preserve_same_attempt_errors_and_complete_read_markers() {
    for case in [
        "denied",
        "partial",
        "vendor-failure",
        "present",
        "absent",
        "permissive",
        "tool-missing",
        "filter-failure",
        "symlink",
        "missing",
        "nonregular",
        "oversized",
        "bounded-error",
    ] {
        let root = fixture();
        let loaded = root.join("sys/fs/selinux/policy");
        std::fs::create_dir_all(loaded.parent().unwrap()).unwrap();
        std::fs::write(&loaded, b"pristine loaded policy\n").unwrap();
        let vendor = root.join("vendor/etc/selinux/precompiled_sepolicy");
        std::fs::write(&vendor, b"pristine disk policy\n").unwrap();
        if case == "symlink" {
            std::fs::remove_file(&loaded).unwrap();
            std::os::unix::fs::symlink(&vendor, &loaded).unwrap();
        } else if case == "missing" {
            std::fs::remove_file(&loaded).unwrap();
        } else if case == "nonregular" {
            std::fs::remove_file(&loaded).unwrap();
            std::fs::create_dir(&loaded).unwrap();
        } else if case == "oversized" {
            std::fs::File::options()
                .write(true)
                .open(&vendor)
                .unwrap()
                .set_len(64 * 1024 * 1024 + 1)
                .unwrap();
        }
        let source = crate::device_core::UNINSTALL_FAILURE_DIAGNOSTICS
            .split("printf 'native-helper-diagnostics:")
            .next()
            .unwrap()
            .replace(
                "/sys/fs/selinux",
                &format!("{}/sys/fs/selinux", root.display()),
            )
            .replace("/vendor", &format!("{}/vendor", root.display()));
        let stat = if cfg!(target_os = "macos") {
            "stat() { command stat -f '%HT|%Lp|%u:%g|%l|%z' \"$3\"; }"
        } else {
            ""
        };
        let script = format!(
            r#"
id() {{ printf 'u:r:su:s0\n'; }}
getenforce() {{ if test '{case}' = permissive; then echo Permissive; else echo Enforcing; fi; }}
setenforce() {{ echo forbidden >> '{root}/mutations'; return 97; }}
timeout() {{ test "$1" = 5 || return 98; shift; "$@"; }}
grep() {{ if test '{case}' = filter-failure; then cat >/dev/null; printf 'grep: filter failed\n' >&2; return 2; fi; command grep "$@"; }}
strings() {{
  printf '%s\n' "$1" >> '{root}/strings-calls';
  if test '{case}' = tool-missing; then printf 'strings: command not found\n' >&2; return 127; fi
  if test "$1" = '{root}/sys/fs/selinux/policy'; then
    case '{case}' in
      denied) printf 'strings: Permission denied\n' >&2; return 13;;
      partial) printf 'voboost\n'; printf 'strings: Permission denied\n' >&2; return 13;;
      present) printf 'voboost\n'; return 0;;
      bounded-error) printf 'voboost\n'; awk 'BEGIN {{ for (i=0;i<20000;i++) printf "E"; }}' >&2; return 23;;
    esac
  elif test '{case}' = vendor-failure; then
    printf 'strings: Input/output error\n' >&2; return 5
  fi
  printf 'unrelated_policy_string_should_not_be_printed\n';
  return 0
}}
{stat}
{source}
"#,
            root = root.display()
        );
        let output = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(script)
            .output()
            .unwrap();
        assert!(output.status.success(), "{case}: {output:?}");
        assert!(output.stderr.is_empty(), "{case}: {output:?}");
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert!(
            stdout.starts_with("policy-diagnostics:"),
            "{case}: {stdout}"
        );
        assert!(stdout.contains("id-context=u:r:su:s0"), "{case}: {stdout}");
        let enforcement = if case == "permissive" {
            "Permissive"
        } else {
            "Enforcing"
        };
        assert!(
            stdout.contains(&format!("selinux-enforcement={enforcement}")),
            "{case}: {stdout}"
        );
        assert!(!root.join("mutations").exists(), "{case}");
        assert!(!stdout.contains("unrelated_policy_string_should_not_be_printed"));
        assert!(!stdout.lines().any(|line| line == "voboost"));
        assert!(
            stdout.len() <= 4096,
            "{case}: output length {}",
            stdout.len()
        );
        let sections: Vec<_> = stdout.split("policy-path=").skip(1).collect();
        assert_eq!(sections.len(), 2, "{case}: {stdout}");
        let calls = std::fs::read_to_string(root.join("strings-calls")).unwrap();
        let loaded_skipped = matches!(case, "symlink" | "missing" | "nonregular");
        let vendor_skipped = case == "oversized";
        assert_eq!(
            calls
                .lines()
                .filter(|path| *path == loaded.to_str().unwrap())
                .count(),
            usize::from(!loaded_skipped),
            "{case}: {calls}"
        );
        assert_eq!(
            calls
                .lines()
                .filter(|path| *path == vendor.to_str().unwrap())
                .count(),
            usize::from(!vendor_skipped),
            "{case}: {calls}"
        );
        for (index, failed, skipped) in [
            (
                0,
                matches!(
                    case,
                    "denied" | "partial" | "tool-missing" | "filter-failure" | "bounded-error"
                ),
                loaded_skipped,
            ),
            (
                1,
                matches!(case, "vendor-failure" | "tool-missing" | "filter-failure"),
                vendor_skipped,
            ),
        ] {
            assert!(
                sections[index].contains("stat-metadata="),
                "{case}: {stdout}"
            );
            assert!(sections[index].contains("readable="), "{case}: {stdout}");
            assert!(
                sections[index].contains(if index == 0 && case == "symlink" {
                    "symlink=yes"
                } else {
                    "symlink=no"
                }),
                "{case}: {stdout}"
            );
            let marker = if failed || skipped {
                "unavailable"
            } else if index == 0 && case == "present" {
                "present"
            } else {
                "absent"
            };
            assert!(
                sections[index].contains(&format!("voboost-marker={marker}")),
                "{case}: {stdout}"
            );
            if !failed && !skipped {
                assert!(
                    sections[index].contains("strings-exit-status=0"),
                    "{case}: {stdout}"
                );
            }
        }
        if matches!(case, "denied" | "partial") {
            assert!(
                sections[0].contains("strings-exit-status=13"),
                "{case}: {stdout}"
            );
            assert!(
                sections[0].contains("strings-error=strings: Permission denied"),
                "{case}: {stdout}"
            );
        } else if case == "vendor-failure" {
            assert!(
                sections[1].contains("strings-exit-status=5"),
                "{case}: {stdout}"
            );
            assert!(
                sections[1].contains("strings-error=strings: Input/output error"),
                "{case}: {stdout}"
            );
        } else if case == "tool-missing" {
            assert!(
                sections
                    .iter()
                    .all(|section| section.contains("strings-exit-status=127")),
                "{case}: {stdout}"
            );
        } else if case == "filter-failure" {
            assert!(
                sections
                    .iter()
                    .all(|section| section.contains("strings-exit-status=0")
                        && section.contains("marker-filter-exit-status=2")),
                "{case}: {stdout}"
            );
        } else if case == "bounded-error" {
            assert!(
                sections[0].contains("strings-exit-status=23"),
                "{case}: {stdout}"
            );
            let error = sections[0]
                .split("strings-error=")
                .nth(1)
                .unwrap()
                .lines()
                .next()
                .unwrap();
            assert_eq!(error, "E".repeat(512));
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}

/// The review's red probe: every Android command fails with an error message
/// and an existing process hides its surfaces. None of that may publish
/// absence any more (the old shell printed nine absent:true for this input).
#[test]
fn observer_fails_closed_when_probes_error() {
    let root = fixture();
    std::fs::create_dir_all(root.join("proc/777/fd")).unwrap();
    std::fs::write(root.join("proc/777/maps"), b"unrelated mapping\n").unwrap();
    // The round-2 review (R3) denial: the whole live process directory is
    // search-denied. Its stat still succeeds (test -d true), while every
    // child lookup (exe/maps/fd) fails — none of that may read as absence.
    let denied = std::fs::Permissions::from_mode(0o000);
    std::fs::set_permissions(root.join("proc/777"), denied).unwrap();
    let output = run_observer(
        &root,
        r#"
pm() { if test "$1" = path; then printf 'pm: permission denied\n' >&2; fi; return 1; }
appops() { printf 'appops: service unavailable\n' >&2; return 1; }
getprop() { printf 'getprop: property service unavailable\n' >&2; return 1; }
"#,
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    for name in ["package", "app-op", "init-services", "processes"] {
        assert!(
            !observer_check(&output, name),
            "a failing {name} probe must not publish absence"
        );
    }
    assert!(observer_check(&output, "policy"));
    // Restore the denied directory so the fixture cleanup can traverse it.
    let writable = std::fs::Permissions::from_mode(0o755);
    std::fs::set_permissions(root.join("proc/777"), writable).unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

/// A readable live process directory without voboost surfaces — the allowed
/// kernel-thread-like case — must not block absence.
#[test]
fn observer_allows_readable_processes_without_voboost_surfaces() {
    let root = fixture();
    std::fs::create_dir_all(root.join("proc/9/fd")).unwrap();
    std::fs::write(root.join("proc/9/maps"), b"unrelated mapping\n").unwrap();
    let output = run_observer(
        &root,
        r#"
pm() { if test "$1" = list; then return 0; fi; return 1; }
appops() { printf 'No UID for ru.voboost in user 0\n' >&2; return 255; }
getprop() { if test "$1" = sys.boot_completed; then echo 1; fi; }
"#,
    );
    assert!(observer_check(&output, "processes"));
    std::fs::remove_dir_all(root).unwrap();
}

/// The exact OEM absence verdicts (empty global inventory, appops 255 "No UID",
/// empty getprop, no unreadable live process) still publish the all-absent
/// receipt the uninstall flow fast-path relies on.
#[test]
fn observer_accepts_exact_oem_absence_verdicts() {
    let root = fixture();
    let output = run_observer(
        &root,
        r#"
pm() { if test "$1" = list; then return 0; fi; return 1; }
appops() { printf 'No UID for ru.voboost in user 0\n' >&2; return 255; }
getprop() { if test "$1" = sys.boot_completed; then echo 1; fi; }
"#,
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    for name in [
        "root",
        "app-data",
        "init-file",
        "package",
        "app-op",
        "mounts",
        "processes",
        "init-services",
        "localization-overlays",
        "policy",
    ] {
        assert!(observer_check(&output, name), "{name} must stay absent");
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn observer_requires_no_global_registration_when_package_is_absent_for_user_zero() {
    let root = fixture();
    for (global_output, diagnostics, absent) in [
        ("package:ru.voboost", "", false),
        ("package:ru.voboost.translation.setting", "", true),
        ("Package service unavailable", "", false),
        ("", "Package service unavailable", false),
    ] {
        let output = run_observer(
            &root,
            &format!(
                r#"
pm() {{
  case "$*" in
    'list packages -u --user 0 ru.voboost')
      printf '%s' '{global_output}'
      printf '%s' '{diagnostics}' >&2
      return 0;;
    'list packages -u ru.voboost.translation') return 0;;
    *) return 1;;
  esac
}}
getprop() {{ if test "$1" = sys.boot_completed; then echo 1; fi; }}
"#
            ),
        );
        assert_eq!(
            observer_check(&output, "package"),
            absent,
            "{global_output} {diagnostics}"
        );
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn observer_rejects_overlay_file_registration_and_unavailable_manager() {
    let root = fixture();
    let overlay = root.join("vendor/overlay/voboost-setting-ru.apk");
    std::fs::create_dir_all(overlay.parent().unwrap()).unwrap();
    std::fs::write(&overlay, b"unknown older bytes").unwrap();
    let output = run_observer(&root, "");
    assert!(!observer_check(&output, "localization-overlays"));
    assert!(String::from_utf8_lossy(&output.stderr).contains("overlay present:"));
    assert_eq!(std::fs::read(&overlay).unwrap(), b"unknown older bytes");
    std::fs::remove_file(overlay).unwrap();
    for command in [
        "cmd() { echo '[x] ru.voboost.translation.setting'; }",
        "cmd() { echo 'Permission denied' >&2; return 1; }",
        "grep() { return 2; }",
    ] {
        let output = run_observer(
            &root,
            &format!(
                r#"
pm() {{ if test "$1" = list; then return 0; fi; return 1; }}
getprop() {{ if test "$1" = sys.boot_completed; then echo 1; fi; }}
{command}
"#
            ),
        );
        assert!(!observer_check(&output, "localization-overlays"));
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn interrupted_stage_is_observed_without_deleting_its_files() {
    let root = fixture();
    let transaction = "ab".repeat(32);
    let script = crate::device_core::inspect_pending_install_stage_script(&transaction).unwrap();
    let missing = run_script(&root, "", &script);
    assert!(missing.status.success());
    crate::device_core::require_no_pending_install_stage(&missing.stdout, &transaction).unwrap();

    let stage = root.join("data/voboost/install").join(&transaction);
    std::fs::create_dir_all(&stage).unwrap();
    let descriptor = stage.join("staging.json");
    std::fs::write(&descriptor, b"partial staged transfer").unwrap();
    let retained = run_script(&root, "", &script);
    assert!(retained.status.success());
    assert!(
        crate::device_core::require_no_pending_install_stage(&retained.stdout, &transaction)
            .unwrap_err()
            .contains(&transaction)
    );
    assert_eq!(
        std::fs::read(descriptor).unwrap(),
        b"partial staged transfer"
    );
    assert!(crate::device_core::inspect_pending_install_stage_script("../other").is_err());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn emergency_retains_recovery_authority_for_overlay_and_cluster_state() {
    for residue in [
        "vendor/overlay/voboost-setting-ru.apk",
        "data/voboost/cluster/provision.json",
        "data/voboost/recovery/transaction/cluster/provision.json",
        "data/voboost/recovery/transaction/recovery.json",
    ] {
        let root = fixture();
        let residue = root.join(residue);
        std::fs::create_dir_all(residue.parent().unwrap()).unwrap();
        std::fs::write(&residue, b"retained state").unwrap();
        let output = run(&root, "");
        assert!(!output.status.success());
        assert_eq!(std::fs::read(residue).unwrap(), b"retained state");
        assert!(root
            .join("data/voboost/recovery/transaction/precompiled_sepolicy.orig")
            .exists());
        assert!(root.join("system/etc/init/voboost.rc").exists());
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn observer_rejects_a_remaining_inject_service() {
    let root = fixture();
    let output = run_observer(
        &root,
        r#"
pm() { if test "$1" = list; then return 0; fi; return 1; }
appops() { printf 'No UID for ru.voboost in user 0\n' >&2; return 255; }
getprop() { if test "$1" = init.svc.voboost-inject; then printf 'running\n'; fi; }
"#,
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!observer_check(&output, "init-services"));
    assert!(observer_check(&output, "processes"));
    std::fs::remove_dir_all(root).unwrap();
}

/// A live process that denies its fd surfaces is unobservable, while a
/// process that exits between the listing and the surface read is the
/// allowed race and keeps absence published.
#[test]
fn observer_separates_denied_live_process_from_exit_race() {
    let root = fixture();
    std::fs::create_dir_all(root.join("proc/778/fd")).unwrap();
    let denied = std::fs::Permissions::from_mode(0o000);
    std::fs::set_permissions(root.join("proc/778/fd"), denied).unwrap();
    let output = run_observer(
        &root,
        r#"
pm() { if test "$1" = list; then return 0; fi; return 1; }
appops() { printf 'No UID for ru.voboost in user 0\n' >&2; return 255; }
getprop() { if test "$1" = sys.boot_completed; then echo 1; fi; }
"#,
    );
    assert!(!observer_check(&output, "processes"));
    // Restore the denied directory so the fixture cleanup can traverse it.
    std::fs::set_permissions(
        root.join("proc/778/fd"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    std::fs::remove_dir_all(root).unwrap();

    let root = fixture();
    // A vanished process leaves only the /proc entry gone: the glob yields
    // nothing for it, so absence stays provable.
    let output = run_observer(
        &root,
        r#"
pm() { if test "$1" = list; then return 0; fi; return 1; }
appops() { printf 'No UID for ru.voboost in user 0\n' >&2; return 255; }
getprop() { if test "$1" = sys.boot_completed; then echo 1; fi; }
"#,
    );
    assert!(observer_check(&output, "processes"));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn process_observer_batches_descriptors_and_detects_a_managed_target_in_any_position() {
    for managed in [false, true] {
        let root = fixture();
        let descriptors = root.join("proc/778/fd");
        std::fs::create_dir_all(&descriptors).unwrap();
        std::fs::write(root.join("proc/778/maps"), b"").unwrap();
        for number in 0..128 {
            let target = if managed && number == 80 {
                root.join("data/voboost/retained-native.so")
            } else {
                std::path::PathBuf::from("/dev/null")
            };
            std::os::unix::fs::symlink(target, descriptors.join(number.to_string())).unwrap();
        }
        let calls = root.join("readlink-calls");
        let output = run_observer(
            &root,
            &format!(
                r#"
pm() {{ if test "$1" = list; then return 0; fi; return 1; }}
appops() {{ printf 'No UID for ru.voboost in user 0\n' >&2; return 255; }}
getprop() {{ if test "$1" = sys.boot_completed; then echo 1; fi; }}
readlink() {{ printf '%s\n' "$#" >> '{}'; /usr/bin/readlink "$@"; }}
"#,
                calls.display()
            ),
        );
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(observer_check(&output, "processes"), !managed);
        let recorded = std::fs::read_to_string(calls).unwrap();
        assert!(recorded.lines().any(|count| count == "128"));
        assert!(recorded.lines().count() < 5, "{recorded}");
        std::fs::remove_dir_all(root).unwrap();
    }
}

/// A readable fd name inventory is insufficient when descriptor targets cannot
/// be searched. The same Voboost descriptor with search access is the control.
#[test]
fn observer_rejects_search_denied_descriptors() {
    let root = fixture();
    let fd_dir = root.join("proc/779/fd");
    std::fs::create_dir_all(&fd_dir).unwrap();
    std::fs::write(root.join("proc/779/maps"), b"unrelated mapping\n").unwrap();
    std::os::unix::fs::symlink(
        root.join("data/voboost/agent.dex (deleted)"),
        fd_dir.join("3"),
    )
    .unwrap();
    for mode in [0o700, 0o400] {
        std::fs::set_permissions(&fd_dir, std::fs::Permissions::from_mode(mode)).unwrap();
        let output = run_observer(
            &root,
            r#"
pm() { if test "$1" = list; then return 0; fi; return 1; }
appops() { printf 'No UID for ru.voboost in user 0\n' >&2; return 255; }
getprop() { if test "$1" = sys.boot_completed; then echo 1; fi; }
"#,
        );
        // Restore traversal before assertions so even a red run cleans up.
        std::fs::set_permissions(&fd_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        if observer_check(&output, "processes") {
            std::fs::remove_dir_all(&root).unwrap();
            panic!("fd directory mode {mode:o} cannot prove Voboost process absence");
        }
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn pristine_boot_policy_witness_rejects_changed_inputs_and_never_relaxes_enforcing() {
    let root = fixture().canonicalize().unwrap();
    let policy = root.join("vendor/etc/selinux/precompiled_sepolicy");
    let original = b"original compiled firmware policy\n";
    std::fs::write(&policy, original).unwrap();
    std::fs::set_permissions(&policy, std::fs::Permissions::from_mode(0o644)).unwrap();
    let digest_path = root.join("vendor/etc/selinux/precompiled_sepolicy.plat_and_mapping.sha256");
    let digest = format!("{}\n", "a".repeat(64));
    std::fs::write(&digest_path, &digest).unwrap();
    std::fs::set_permissions(&digest_path, std::fs::Permissions::from_mode(0o644)).unwrap();
    let cil = root.join("system/etc/selinux/plat_and_mapping_sepolicy.cil.sha256");
    std::fs::create_dir_all(cil.parent().unwrap()).unwrap();
    std::fs::write(&cil, &digest).unwrap();
    let sidecar = serde_json::json!({ "path": "/vendor/etc/selinux/precompiled_sepolicy.plat_and_mapping.sha256", "present": true, "pristine": digest.as_bytes(), "sha256": hex::encode(Sha256::digest(digest.as_bytes())), "uid":0,"gid":0,"mode":420,"selinuxContext":b"u:object_r:vendor_configs_file:s0".to_vec() });
    let metadata = serde_json::json!({ "schemaVersion":2,"path":"/vendor/etc/selinux/precompiled_sepolicy","size":original.len(),"sha256":hex::encode(Sha256::digest(original)),"uid":0,"gid":0,"mode":"0644","context":"u:object_r:vendor_configs_file:s0","sidecars":[sidecar] });
    let source = format!("/data/voboost/uninstall/policy.meta.json\n{metadata}");
    let proof = crate::policy_recovery::parse(source.as_bytes())
        .unwrap()
        .unwrap()
        .boot_policy()
        .unwrap();
    let source = proof
        .script()
        .replace(
            "/sys/fs/selinux",
            &format!("{}/sys/fs/selinux", root.display()),
        )
        .replace(
            "/odm/etc/selinux",
            &format!("{}/odm/etc/selinux", root.display()),
        );
    let stat = if cfg!(target_os = "macos") {
        "stat() { case \"$2\" in %u:%g:%a:%h) printf '0:0:'; command stat -f '%Lp:%l' \"$3\";; %s) command stat -f %z \"$3\";; *) return 97;; esac; }"
    } else {
        "stat() { case \"$2\" in %u:%g:%a:%h) printf '0:0:'; command stat -c '%a:%h' \"$3\";; %s) command stat -c %s \"$3\";; *) return 97;; esac; }"
    };
    let common = format!("{stat}\ngetenforce() {{ echo Enforcing; }}\nls() {{ echo 'u:object_r:vendor_configs_file:s0 policy'; }}\n");
    let denied =
        format!("{common}strings() {{ echo 'strings: Permission denied' >&2; return 1; }}");
    let output = run_script(&root, &denied, &source);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"verified-pristine-boot-policy-v1\n");
    assert!(!root.join("enforcement").exists());
    for extra in [
        format!("{common}strings() {{ echo voboost; }}"),
        format!("{common}strings() {{ echo voboost; echo 'strings: Permission denied' >&2; return 1; }}"),
        format!("{common}strings() {{ echo 'I/O error' >&2; return 1; }}"),
        format!("{denied}\ngetenforce() {{ echo Permissive; }}"),
        format!("{denied}\nls() {{ echo 'u:object_r:foreign:s0 policy'; }}"),
    ] {
        assert!(!run_script(&root, &extra, &source).status.success());
    }
    for target in [&policy, &digest_path, &cil] {
        let original = std::fs::read(target).unwrap();
        std::fs::write(target, b"changed\n").unwrap();
        assert!(!run_script(&root, &denied, &source).status.success());
        std::fs::write(target, original).unwrap();
    }
    // A pristine CIL fallback remains verifiable when OEM cache selectors differ.
    std::fs::write(&cil, format!("{}\n", "b".repeat(64))).unwrap();
    for (path, bytes) in [
        (
            "vendor/etc/selinux/plat_sepolicy_vers.txt",
            b"28.0\n".as_slice(),
        ),
        (
            "system/etc/selinux/plat_sepolicy.cil",
            b"(type stock_platform)\n".as_slice(),
        ),
        (
            "system/etc/selinux/mapping/28.0.cil",
            b"(type stock_mapping)\n".as_slice(),
        ),
        (
            "vendor/etc/selinux/nonplat_sepolicy.cil",
            b"(type stock_vendor)\n".as_slice(),
        ),
        ("sys/fs/selinux/policyvers", b"30\n".as_slice()),
    ] {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, bytes).unwrap();
        std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o644)).unwrap();
    }
    let compiler = root.join("system/bin/secilc");
    std::fs::create_dir_all(compiler.parent().unwrap()).unwrap();
    std::fs::write(&compiler, b"stock compiler fixture").unwrap();
    std::fs::set_permissions(&compiler, std::fs::Permissions::from_mode(0o700)).unwrap();
    let cil_stat = stat.replace("case \"$2\" in", "case \"$2\" in %u:%a) echo 0:755;;");
    let cil_extra = format!("{denied}\n{cil_stat}\ngetprop() {{ echo 28; }}\n");
    let reader = crate::policy_recovery::READ_CIL
        .replace(
            "/sys/fs/selinux",
            &format!("{}/sys/fs/selinux", root.display()),
        )
        .replace(
            "/odm/etc/selinux",
            &format!("{}/odm/etc/selinux", root.display()),
        );
    let inventory = run_script(&root, &cil_extra, &reader);
    assert!(
        inventory.status.success(),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&inventory.stdout),
        String::from_utf8_lossy(&inventory.stderr)
    );
    let canonical = String::from_utf8(inventory.stdout.clone())
        .unwrap()
        .replace(&root.display().to_string(), "");
    let mut cil_proof = proof.clone();
    cil_proof.capture_cil(canonical.as_bytes()).unwrap();
    // Host path substitution also changes emitted paths; bind to that exact host inventory.
    let expected = hex::encode(Sha256::digest(canonical.as_bytes()));
    let host_digest = hex::encode(Sha256::digest(&inventory.stdout));
    let cil_source = cil_proof
        .script()
        .replace(&expected, &host_digest)
        .replace(
            "/sys/fs/selinux",
            &format!("{}/sys/fs/selinux", root.display()),
        )
        .replace(
            "/odm/etc/selinux",
            &format!("{}/odm/etc/selinux", root.display()),
        );
    assert!(run_script(&root, &cil_extra, &cil_source).status.success());
    for path in [
        "system/etc/selinux/plat_sepolicy.cil",
        "system/etc/selinux/mapping/28.0.cil",
        "vendor/etc/selinux/nonplat_sepolicy.cil",
    ] {
        let file = root.join(path);
        let pristine = std::fs::read(&file).unwrap();
        for changed in [
            b"(type voboost)\n".as_slice(),
            b"(type changed_stock)\n".as_slice(),
        ] {
            std::fs::write(&file, changed).unwrap();
            let rejection = run_script(&root, &cil_extra, &format!("set -x\n{cil_source}"));
            assert!(
                !rejection.status.success(),
                "path={path} stderr={}",
                String::from_utf8_lossy(&rejection.stderr)
            );
        }
        std::fs::remove_file(&file).unwrap();
        assert!(!run_script(&root, &cil_extra, &cil_source).status.success());
        std::os::unix::fs::symlink(&cil, &file).unwrap();
        assert!(!run_script(&root, &cil_extra, &cil_source).status.success());
        std::fs::remove_file(&file).unwrap();
        std::fs::write(file, pristine).unwrap();
    }
    for malformed in [
        canonical.replace("stock-cil-v1|28|", "stock-cil-v1|29|"),
        canonical.replace("/system/etc/selinux/plat_sepolicy.cil", "/foreign.cil"),
        canonical.replace("0:0:644:1", "1:0:644:1"),
        canonical.lines().take(2).collect::<Vec<_>>().join("\n"),
    ] {
        assert!(proof.clone().capture_cil(malformed.as_bytes()).is_err());
    }
    assert!(!root.join("enforcement").exists());
    let preferred = root.join("odm/etc/selinux/precompiled_sepolicy");
    std::fs::create_dir_all(preferred.parent().unwrap()).unwrap();
    std::fs::write(preferred, b"preferred alternative").unwrap();
    assert!(!run_script(&root, &denied, &source).status.success());
    assert!(!root.join("enforcement").exists());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn checked_boot_witness_handles_unreadable_kernel_access_probe_without_relaxing() {
    let block = include_str!("commands/uninstall-absence-observer.sh")
        .split_once("\npolicy=false\n")
        .unwrap()
        .1
        .split("printf '{\"schemaVersion\"")
        .next()
        .unwrap();
    for verified in [false, true] {
        let root = fixture();
        std::fs::write(
            root.join("vendor/etc/selinux/precompiled_sepolicy"),
            b"pristine disk policy\n",
        )
        .unwrap();
        // No host /sys policy file: the production test -r branch is false,
        // modeling stock SELinux denial before strings can be invoked.
        let block = block.replace(
            "/sys/fs/selinux",
            &format!("{}/sys/fs/selinux", root.display()),
        );
        let extra = format!("verified_boot_policy={verified}\ngetenforce() {{ echo Enforcing; }}\nstrings() {{ cat \"$1\"; }}\n");
        let output = run_script(
            &root,
            &extra,
            &format!("policy=false\n{block}\nprintf '%s\\n' \"$policy\""),
        );
        assert!(output.status.success());
        assert_eq!(
            output.stdout,
            if verified {
                b"true\n".as_slice()
            } else {
                b"false\n".as_slice()
            }
        );
        assert!(!root.join("enforcement").exists());
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(feature = "desktop")]
#[test]
fn completed_cluster_recovery_is_bound_to_its_records_and_removed_last() {
    use crate::commands::operations::AdbOperation;
    for case in [
        "valid",
        "authority",
        "receipt",
        "report",
        "boot",
        "marker-link",
        "foreign",
        "delete-failure",
    ] {
        let root = fixture();
        let (completion, authority, receipt, report, boot) =
            crate::cluster_uninstall::recovery_completion_fixture();
        let product = root.join("data/voboost");
        let transaction = product.join("recovery").join("ab".repeat(32));
        std::fs::rename(product.join("recovery/transaction"), &transaction).unwrap();
        let cluster = transaction.join("cluster");
        std::fs::create_dir(&cluster).unwrap();
        for directory in [
            product.join("recovery"),
            transaction.clone(),
            cluster.clone(),
        ] {
            std::fs::set_permissions(directory, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let marker = transaction.join("recovery.json");
        let authority_path = cluster.join("uninstall-authority.json");
        let receipt_path = cluster.join("uninstall-final-report.vbc");
        let report_path = product.join("operation.json");
        for (path, bytes) in [
            (&marker, b"private marker".as_slice()),
            (&authority_path, authority.as_slice()),
            (&receipt_path, receipt.as_slice()),
            (&report_path, report.as_slice()),
        ] {
            std::fs::write(path, bytes).unwrap();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        std::fs::write(product.join("voboost-uninstall"), b"inert executable").unwrap();
        std::fs::set_permissions(
            product.join("voboost-uninstall"),
            std::fs::Permissions::from_mode(0o700),
        )
        .unwrap();
        std::fs::write(product.join("operation.lock"), b"lock").unwrap();
        let boot_path = root.join("proc/sys/kernel/random/boot_id");
        std::fs::create_dir_all(boot_path.parent().unwrap()).unwrap();
        std::fs::write(&boot_path, format!("{boot}\n")).unwrap();
        std::fs::write(
            root.join("vendor/etc/selinux/precompiled_sepolicy"),
            b"pristine firmware policy\n",
        )
        .unwrap();
        std::fs::remove_file(root.join("system/etc/init/voboost.rc")).unwrap();
        std::fs::remove_file(root.join("package")).unwrap();
        match case {
            "authority" => std::fs::write(&authority_path, b"altered authority").unwrap(),
            "receipt" => std::fs::write(&receipt_path, b"altered receipt").unwrap(),
            "report" => std::fs::write(&report_path, b"altered report").unwrap(),
            "boot" => std::fs::write(&boot_path, "00000000-0000-0000-0000-000000000088\n").unwrap(),
            "marker-link" => {
                std::fs::remove_file(&marker).unwrap();
                std::os::unix::fs::symlink(&authority_path, &marker).unwrap();
            }
            "foreign" => std::fs::write(product.join("foreign"), b"foreign").unwrap(),
            _ => {}
        }
        let source = AdbOperation::EmergencyRecoveryUninstall {
            policy: None,
            completion,
        }
        .adb_args()
        .pop()
        .unwrap();
        let stat = if cfg!(target_os = "macos") {
            "stat() { for stat_path in \"$@\"; do :; done; case \"$2\" in %u:%g:%a:%h) printf '0:0:'; command stat -f '%Lp:%l' \"$stat_path\";; %u:%g:%a) printf '0:0:'; command stat -f '%Lp' \"$stat_path\";; %s) command stat -f %z \"$stat_path\";; *) return 97;; esac; }"
        } else {
            "stat() { for stat_path in \"$@\"; do :; done; case \"$2\" in %u:%g:%a:%h) printf '0:0:'; command stat -c '%a:%h' \"$stat_path\";; %u:%g:%a) printf '0:0:'; command stat -c '%a' \"$stat_path\";; %s) command stat -c %s \"$stat_path\";; *) return 97;; esac; }"
        };
        let fail_delete = if case == "delete-failure" {
            format!(
                "if test \"$2\" = '{}/data/voboost/voboost-uninstall'; then return 1; fi;",
                root.display()
            )
        } else {
            String::new()
        };
        let extra = format!("{stat}\nrm() {{ printf '%s\\n' \"$*\" >> '{}/removal-order'; {fail_delete} command rm \"$@\"; }}\n", root.display());
        let output = run_script(&root, &extra, &source);
        if case == "valid" {
            assert!(output.status.success(), "{case}: {output:?}");
            assert!(!product.exists());
            let order = std::fs::read_to_string(root.join("removal-order")).unwrap();
            assert!(
                order
                    .lines()
                    .last()
                    .unwrap()
                    .ends_with("/data/voboost/recovery"),
                "{order}"
            );
        } else {
            assert!(!output.status.success(), "{case}: {output:?}");
            assert!(cluster.exists(), "{case}: recovery removed");
            assert!(report_path.exists(), "{case}: native report removed");
            if case == "delete-failure" {
                assert_eq!(std::fs::read(&receipt_path).unwrap(), receipt);
            }
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}
