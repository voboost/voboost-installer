//! Product-owned fixed passive file reader and bounded projection.
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

// Encoded passive file frames, including HEX expansion and record delimiters.
pub(crate) const MAX_WIRE_BYTES: usize = 100 * 1024 * 1024;
// Matches the resident runtime owner status-file contract (contract/runtime_owner.rs).
const MAX_RUNTIME_BYTES: usize = 1024 * 1024;

pub(crate) const SCRIPT: &str = concat!(
    include_str!("retained_runtime.sh"),
    r#"LC_ALL=C; export LC_ALL
stage=boot
fail() { printf 'error\t%s\t%s\n' "$stage" "$1"; exit 0; }
boot=$(head -c 37 /proc/sys/kernel/random/boot_id) || fail 1
printf 'boot\t%s\n' "$boot"
test "$(id -u)" = 0 || fail 2
stage=metadata
root=/data/voboost
list_names() {
 parent_before=$(stat -c '%d:%i:%s:%u:%g:%a:%h:%y:%z' "$1" 2>/dev/null) || { listing_error=22; return 1; }
 names=$(ls -1a "$1" 2>/dev/null) || { listing_error=23; return 1; }
 test "${#names}" -le 32768 || { listing_error=24; return 1; }
 test "$(stat -c '%d:%i:%s:%u:%g:%a:%h:%y:%z' "$1" 2>/dev/null)" = "$parent_before" || { listing_error=25; return 1; }
}
prove_missing() {
 parent=${1%/*}
 test -d "$parent" && test ! -L "$parent" || { listing_error=22; return 1; }
 parent_before=$(stat -c '%d:%i:%s:%u:%g:%a:%h:%y:%z' "$parent" 2>/dev/null) || { listing_error=22; return 1; }
 missing=$(/system/bin/stat -c '%d:%i:%s:%u:%g:%a:%h:%y:%z' "$1" 2>&1; missing_status=$?; printf '\001%s' "$missing_status") || { listing_error=28; return 1; }
 expected_missing=$(printf "stat: '%s': No such file or directory\n\0011" "$1")
 test "${#missing}" -le 512 && test "$missing" = "$expected_missing" || { listing_error=28; return 1; }
 test ! -e "$1" && test ! -L "$1" || { listing_error=27; return 1; }
 test "$(stat -c '%d:%i:%s:%u:%g:%a:%h:%y:%z' "$parent" 2>/dev/null)" = "$parent_before" || { listing_error=25; return 1; }
}
read_unavailable() {
 exec 3<&-
 read_record=$(printf 'unavailable\t%s\t%s\t%s' "$key" "$stage" "$1")
}
read_file_once() {
 p=$1; mode=$2; key=$3
 stage=metadata
 if test ! -e "$p" && test ! -L "$p"; then if prove_missing "$p"; then read_record=$(printf 'absent\t%s' "$key"); else read_record=$(printf 'unavailable\t%s\tmetadata\t%s' "$key" "$listing_error"); fi; return; fi
 if test "$key" = runtime; then
  file=$root/status.json
  runtime_open 1048576 || { read_unavailable "$runtime_check"; return; }
  stage=read
  bytes=$(head -c 1048577 <&3 | od -An -v -tx1 | tr -d ' \n') || { read_unavailable 11; return; }
  confirm=$(head -c 1048577 /proc/$$/fd/3 | od -An -v -tx1 | tr -d ' \n') || { read_unavailable 12; return; }
  test "${#bytes}" = "$((size*2))" && test "$bytes" = "$confirm" || { read_unavailable 13; return; }
  runtime_confirm || { read_unavailable "$runtime_check"; return; }
  exec 3<&-
  read_record=$(printf 'file\t%s\t%s' "$key" "$bytes")
  return
 fi
 test -f "$p" && test ! -L "$p" || { read_unavailable 3; return; }
 before=$(stat -c '%d:%i:%s:%u:%g:%a:%h' "$p") || { read_unavailable 4; return; }
 case "$before" in *:0:0:$mode:1) ;; *) { read_unavailable 5; return; };; esac
 exec 3<"$p" || { read_unavailable 6; return; }
 held=$(stat -L -c '%d:%i:%s:%u:%g:%a:%h' /proc/$$/fd/3) || { read_unavailable 7; return; }
 test "$held" = "$before" && test "$(stat -c '%d:%i:%s:%u:%g:%a:%h' "$p")" = "$before" || { read_unavailable 8; return; }
 size=$(stat -L -c %s /proc/$$/fd/3) || { read_unavailable 9; return; }
 test "$size" -gt 0 || { read_unavailable 10; return; }
 if test "$size" -gt 32768; then exec 3<&-; read_record=$(printf 'unavailable\t%s' "$key"); return; fi
 stage=read
 bytes=$(head -c 32769 <&3 | od -An -v -tx1 | tr -d ' \n') || { read_unavailable 11; return; }
 confirm=$(head -c 32769 /proc/$$/fd/3 | od -An -v -tx1 | tr -d ' \n') || { read_unavailable 12; return; }
 test "${#bytes}" = "$((size*2))" && test "$bytes" = "$confirm" || { read_unavailable 13; return; }
 test "$(stat -L -c '%d:%i:%s:%u:%g:%a:%h' /proc/$$/fd/3)" = "$before" || { read_unavailable 14; return; }
 test "$(stat -c '%d:%i:%s:%u:%g:%a:%h' "$p")" = "$before" && test ! -L "$p" || { read_unavailable 15; return; }
 stage=metadata
 exec 3<&-
 read_record=$(printf 'file\t%s\t%s' "$key" "$bytes")
}
read_file() {
 attempt=0
 while :; do
  read_record=
  read_file_once "$@"
  case "$read_record" in
   "$(printf 'unavailable\truntime\tmetadata\t8')"|"$(printf 'unavailable\truntime\tread\t13')"|"$(printf 'unavailable\truntime\tread\t14')"|"$(printf 'unavailable\truntime\tread\t15')")
    attempt=$((attempt+1)); if test "$attempt" -lt 3; then continue; fi;;
  esac
  printf '%s\n' "$read_record"
  return
 done
}

proc_sample() (
 phase=$1
 test -d "$root/run" && test ! -L "$root/run" && test "$(stat -c '%u:%g:%a' "$root/run" 2>/dev/null)" = 0:0:755 || exit 1
 test -f "$root/run/inject.pid" && test ! -L "$root/run/inject.pid" || exit 1
 pid_meta=$(stat -c '%d:%i:%s:%u:%g:%a:%h' "$root/run/inject.pid" 2>/dev/null) || exit 1
 case "$pid_meta" in *:0:0:600:1) ;; *) exit 1;; esac
 pid=$(head -c 12 "$root/run/inject.pid" 2>/dev/null) || exit 1
 case "$pid" in ''|*[!0-9]*) exit 1;; esac
 test -f "$root/voboost-inject" && test -x "$root/voboost-inject" && test ! -L "$root/voboost-inject" || exit 1
 test "$(stat -c '%u:%g' "$root/voboost-inject" 2>/dev/null)" = 0:0 || exit 1
 exe=$(stat -c '%d:%i' "$root/voboost-inject" 2>/dev/null) || exit 1
 test "$(stat -L -c '%d:%i' "/proc/$pid/exe" 2>/dev/null)" = "$exe" || exit 1
 sample=$(head -c 4096 "/proc/$pid/stat" 2>/dev/null) || exit 1
 rest=${sample##*) }
 test "$rest" != "$sample" || exit 1
 set -- $rest
 test "$#" -ge 20 || exit 1
 case "$1" in Z|X|x) exit 1;; esac
 shift 19
 start=$1
 uid=$(awk '/^Uid:/ { if ($2 == 0 && $3 == 0 && $4 == 0 && $5 == 0) print "0"; }' "/proc/$pid/status" 2>/dev/null) || exit 1
 test "$uid" = 0 || exit 1
 uptime=$(awk '{ printf "%.0f", int($1 * 1000) }' /proc/uptime 2>/dev/null) || exit 1
 test "$(stat -c '%d:%i:%s:%u:%g:%a:%h' "$root/run/inject.pid" 2>/dev/null)" = "$pid_meta" || exit 1
 test "$(stat -L -c '%d:%i' "/proc/$pid/exe" 2>/dev/null)" = "$exe" || exit 1
 printf 'proc\t%s\t%s\t%s\t%s\t%s\t%s\n' "$phase" "$pid" "$start" "$uid" "$exe" "$uptime"
)
proc_sample before || printf 'proc\tbefore\tunavailable\n'
if test ! -e "$root" && test ! -L "$root"; then prove_missing "$root" || fail "$listing_error"; printf 'root\tabsent\n'; else
 test -d "$root" && test ! -L "$root" && test "$(stat -c '%u:%g:%a' "$root")" = 0:0:755 || fail 16
 printf 'root\tpresent\n'
 read_file "$root/agents.json" 600 config
 read_file "$root/status.json" 644 runtime
 read_file "$root/initial-seeding.json" 600 initial-seeding
 if test ! -e "$root/state" && test ! -L "$root/state"; then if prove_missing "$root/state"; then printf 'absent\tstate\n'; else printf 'unavailable\tstate\tmetadata\t%s\n' "$listing_error"; fi; else
 test -d "$root/state" && test ! -L "$root/state" && test "$(stat -c '%u:%g:%a' "$root/state")" = 0:0:700 || fail 17
 if list_names "$root/state"; then
 state_names=$names
 count=0
 saved_ifs=$IFS
 IFS='
'
 for entry in $state_names; do
 case "$entry" in *.json) ;; *) continue;; esac
 p="$root/state/$entry"
 key=${entry%.json}
 case "$key" in ''|*[!a-zA-Z0-9_-]*) fail 18;; esac
 count=$((count+1)); test "$count" -le 16 || fail 19
 read_file "$p" 600 "state/$key"
 done
 IFS=$saved_ifs
 else printf 'unavailable\tstate\tmetadata\t%s\n' "$listing_error"; fi
 fi
fi
proc_sample after || printf 'proc\tafter\tunavailable\n'
stage=boot
after=$(head -c 37 /proc/sys/kernel/random/boot_id) || fail 20
test "$after" = "$boot" || fail 21
printf 'after\t%s\n' "$after"
"#
);

pub(crate) fn unavailable(error: &str) -> Value {
    let (stage, check) = if let Some(marker) = error.strip_prefix("passive:") {
        let mut fields = marker.split(':');
        let stage = fields.next().unwrap_or("");
        let check = fields.next().unwrap_or("");
        if matches!(stage, "metadata" | "read" | "boot")
            && check.len() <= 3
            && check.parse::<u8>().is_ok_and(|n| (1..=32).contains(&n))
            && fields.next().is_none()
        {
            (stage, check)
        } else {
            ("transport", "unavailable")
        }
    } else if error == "product document is not an object" {
        ("object", "expected-object")
    } else if error == "resident status JSON is malformed or contains duplicate keys" {
        ("json", "invalid-json")
    } else if matches!(
        error,
        "observation nesting exceeds bound" | "observation array exceeds bound"
    ) {
        ("projection", "limit")
    } else if matches!(
        error,
        "invalid boot identity" | "missing boot identity" | "observation fence missing"
    ) {
        ("boot", "invalid-fence")
    } else if matches!(
        error,
        "observation exceeds bound" | "file count exceeds bound" | "file bound differs"
    ) {
        ("projection", "limit")
    } else if matches!(
        error,
        "trailing observation data"
            | "duplicate file"
            | "file encoding differs"
            | "observation framing differs"
    ) {
        ("projection", "invalid-frame")
    } else {
        ("transport", "unavailable")
    };
    json!({"schema":2,"source":"voboost","status":"unavailable","errors":[{"code":"PASSIVE_READ_UNAVAILABLE","stage":stage,"check":check,"errno":null}]})
}

fn redact(value: &mut Value, depth: usize) -> Result<(), String> {
    if depth > 16 {
        return Err("observation nesting exceeds bound".into());
    }
    match value {
        Value::Object(fields) => {
            for (key, value) in fields {
                let name = key.to_ascii_lowercase();
                if ["password", "secret", "token", "credential", "authorization"]
                    .iter()
                    .any(|s| name.contains(s))
                {
                    *value = json!("[redacted]");
                } else {
                    redact(value, depth + 1)?;
                }
            }
        }
        Value::Array(values) => {
            if values.len() > 256 {
                return Err("observation array exceeds bound".into());
            }
            for value in values {
                redact(value, depth + 1)?;
            }
        }
        Value::String(text) => {
            *text = text.chars().take(256).collect();
        }
        _ => {}
    }
    Ok(())
}

fn valid_key(key: &str) -> bool {
    matches!(key, "config" | "runtime" | "state" | "initial-seeding")
        || key.strip_prefix("state/").is_some_and(|name| {
            !name.is_empty()
                && name.len() <= 128
                && name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
        })
}

pub(crate) fn parse(body: &str) -> Result<Value, String> {
    if body.len() > MAX_WIRE_BYTES {
        return Err("observation exceeds bound".into());
    }
    if let Some(line) = body.lines().find(|line| line.starts_with("error\t")) {
        let fields: Vec<_> = line.splitn(4, '\t').collect();
        if let ["error", stage, check] = fields.as_slice() {
            if stage.len() <= 16 && check.len() <= 3 {
                return Err(format!("passive:{stage}:{check}"));
            }
        }
        return Err("observation framing differs".into());
    }
    let mut lines = body.lines();
    let boot = lines
        .next()
        .and_then(|s| s.strip_prefix("boot\t"))
        .ok_or("missing boot identity")?;
    if boot.len() != 36
        || !boot.chars().enumerate().all(|(i, c)| {
            if [8, 13, 18, 23].contains(&i) {
                c == '-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
    {
        return Err("invalid boot identity".into());
    }
    let mut files = serde_json::Map::new();
    let mut root = None;
    let mut fenced = false;
    let mut proc_before = None;
    let mut proc_after = None;
    let mut proc_seen = std::collections::HashSet::new();
    for line in lines {
        if fenced {
            return Err("trailing observation data".into());
        }
        if files
            .len()
            .saturating_sub(usize::from(files.contains_key("initial-seeding")))
            > 18
        {
            return Err("file count exceeds bound".into());
        }
        let fields: Vec<_> = line.splitn(8, '\t').collect();
        match fields.as_slice() {
            ["proc", phase @ ("before" | "after"), payload @ ..]
                if line.len() <= 256 && (payload.len() == 5 || payload == ["unavailable"]) =>
            {
                if !proc_seen.insert(*phase) {
                    return Err("duplicate file".into());
                }
                let value = (payload.len() == 5).then(|| payload.join("\t"));
                if *phase == "before" {
                    proc_before = value;
                } else {
                    proc_after = value;
                }
            }
            ["root", status @ ("present" | "absent")] if root.is_none() => root = Some(*status),
            ["after", after] if *after == boot => fenced = true,
            ["unavailable", key, stage @ ("metadata" | "read"), check]
                if valid_key(key)
                    && check.len() <= 3
                    && check.parse::<u8>().is_ok_and(|n| match *stage {
                        "metadata" => (3..=10).contains(&n) || (22..=28).contains(&n),
                        "read" => (11..=15).contains(&n),
                        _ => false,
                    }) =>
            {
                let error = unavailable(&format!("passive:{stage}:{check}"));
                if files
                    .insert(
                        (*key).into(),
                        json!({"status":"unavailable","errors":error["errors"]}),
                    )
                    .is_some()
                {
                    return Err("duplicate file".into());
                }
            }
            [status @ ("absent" | "unavailable"), key] if valid_key(key) => {
                if files
                    .insert((*key).into(), json!({"status":status}))
                    .is_some()
                {
                    return Err("duplicate file".into());
                }
            }
            ["file", key, hex] if valid_key(key) => {
                let maximum = if *key == "runtime" {
                    MAX_RUNTIME_BYTES
                } else {
                    32768
                };
                let encoded_maximum = maximum.checked_mul(2).ok_or("file bound differs")?;
                if hex.len() > encoded_maximum || hex.len() % 2 != 0 || !hex.is_ascii() {
                    return Err("file bound differs".into());
                }
                let bytes: Result<Vec<_>, _> = (0..hex.len())
                    .step_by(2)
                    .map(|i| u8::from_str_radix(&hex[i..i + 2], 16))
                    .collect();
                let bytes = bytes.map_err(|_| "file encoding differs")?;
                let mut document = crate::product_core::validate_unique_json_value(&bytes)?;
                if !key.starts_with("state/") && !document.is_object() {
                    return Err("product document is not an object".into());
                }
                redact(&mut document, 0)?;
                let value = json!({"status":"present","revision":format!("{:x}",Sha256::digest(&bytes)),"current":*key != "runtime","proof":if *key == "runtime" { "historical-publication" } else { "same-boot-retained-file" },"data":document});
                if files.insert((*key).into(), value).is_some() {
                    return Err("duplicate file".into());
                }
            }
            _ => return Err("observation framing differs".into()),
        }
    }
    if !fenced || root.is_none() {
        return Err("observation fence missing".into());
    }
    let runtime_provenance = files.get("runtime").and_then(|file| file.get("data"))
        .map(|runtime| crate::runtime_provenance::project(runtime, boot, proc_before.as_deref(), proc_after.as_deref()))
        .unwrap_or_else(|| json!({"status":"unavailable","current":false,"proof":"historical-publication","reason":"runtime-unavailable"}));
    if let Some(runtime) = files.get_mut("runtime").and_then(Value::as_object_mut) {
        runtime.insert("current".into(), runtime_provenance["current"].clone());
        runtime.insert("proof".into(), runtime_provenance["proof"].clone());
        runtime.insert("provenance".into(), runtime_provenance.clone());
    }
    if let Some(seeding) = files
        .get_mut("initial-seeding")
        .and_then(Value::as_object_mut)
    {
        if seeding.get("status") == Some(&json!("present")) {
            let same_boot = seeding
                .get("data")
                .and_then(|data| data.get("bootId"))
                .and_then(Value::as_str)
                == Some(boot);
            seeding.insert("current".into(), json!(same_boot));
            seeding.insert(
                "proof".into(),
                json!(if same_boot {
                    "same-boot-retained-file"
                } else {
                    "historical-initial-seeding-file"
                }),
            );
            // This fixed file read does not authenticate the daemon's current log writer.
            // The case24 consumer must join a fresh authenticated --logs writer and install transaction.
            seeding.insert("current_writer_verified".into(), json!(false));
        }
    }
    let complete = files.values().all(|file| file["status"] != "unavailable");
    let state_coverage = if files
        .get("state")
        .is_some_and(|file| file["status"] == "unavailable")
        || files
            .iter()
            .any(|(key, file)| key.starts_with("state/") && file["status"] == "unavailable")
    {
        "unavailable"
    } else {
        "sampled-persistent-files"
    };
    Ok(
        json!({"schema":2,"source":"voboost","status":"ready","boot_id":boot,"source_instance":boot,"revision":format!("{:x}",Sha256::digest(body.as_bytes())),"coverage":"sampled-persistent-files","data":{"root":root,"root_proof":"fixed-path-owner-mode-boot-fenced","files":files,"complete":complete,"state_coverage":state_coverage,"runtime_current":runtime_provenance["current"],"runtime_provenance":runtime_provenance,"observer":{"kind":"official-installer","version":env!("VOBOOST_PRODUCT_VERSION"),"protocol":2}}}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    const BOOT: &str = "11111111-1111-1111-1111-111111111111";
    #[test]
    fn initial_seeding_is_a_fixed_root_file_and_never_claims_current_writer_authentication() {
        const BOOT: &str = "11111111-1111-1111-1111-111111111111";
        assert!(SCRIPT.contains("read_file \"$root/initial-seeding.json\" 600 initial-seeding"));
        for (document_boot, current) in [
            (BOOT, true),
            ("22222222-2222-2222-2222-222222222222", false),
        ] {
            let document = json!({"schemaVersion":1,"bootId":document_boot,"writerId":"a".repeat(32),"transactionId":"b".repeat(64),"candidate":"c".repeat(64),"initialWriterFloor":0,"installState":"unseeded","captureState":"pending","operations":[]});
            let bytes = serde_json::to_vec(&document).unwrap();
            let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
            let snapshot = parse(&format!(
                "boot\t{BOOT}\nroot\tpresent\nfile\tinitial-seeding\t{hex}\nafter\t{BOOT}\n"
            ))
            .unwrap();
            let file = &snapshot["data"]["files"]["initial-seeding"];
            assert_eq!(file["status"], "present");
            assert_eq!(file["current"], current);
            assert_eq!(file["current_writer_verified"], false);
            assert_eq!(file["data"], document);
        }
        assert!(!valid_key("initial-seeding/../agents"));
        assert!(!valid_key("/data/voboost/initial-seeding.json"));
    }

    #[test]
    fn absent_is_observed_without_defaults() {
        let value = parse(&format!("boot\t{BOOT}\nroot\tabsent\nafter\t{BOOT}\n")).unwrap();
        assert_eq!(value["data"]["root"], "absent");
        assert!(value["data"]["files"].as_object().unwrap().is_empty());
    }
    #[test]
    fn stale_boot_and_oversize_are_rejected() {
        assert!(parse(&format!(
            "boot\t{BOOT}\nroot\tpresent\nafter\t22222222-2222-2222-2222-222222222222\n"
        ))
        .is_err());
        assert!(parse(&"x".repeat(1_200_001)).is_err());
    }
    #[test]
    fn reader_has_no_mutating_or_daemon_commands() {
        for forbidden in [
            "mkdir",
            "chmod",
            "chown",
            "--inspect",
            "debuggerd",
            "setenforce",
            "su ",
        ] {
            assert!(!SCRIPT.contains(forbidden), "{forbidden}");
        }
        assert!(SCRIPT.contains("exec 3<"));
        assert!(!SCRIPT.contains("exec \"$root/voboost-inject"));
        assert!(SCRIPT.contains("test \"$held\" = \"$before\""));
    }
    #[test]
    #[cfg(target_os = "macos")]
    fn shell_reader_keeps_held_descriptor_in_dollar_pid_owner() {
        use std::{fs, os::unix::fs::PermissionsExt, process::Command};
        let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("observe-fd-owner-{}", std::process::id()));
        fs::create_dir(&base).unwrap();
        let file = base.join("status.json");
        fs::write(&file, b"{}\n").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
        let reader = SCRIPT
            .split("read_unavailable() {")
            .nth(1)
            .unwrap()
            .split("\nproc_sample()")
            .next()
            .unwrap();
        let reader = format!("read_unavailable() {{{reader}");
        let prefix = r#"
stat() {
 case "$*" in
  *"/proc/$$/fd/3") /usr/sbin/lsof -a -p "$$" -d 3 -Fn 2>/dev/null | /usr/bin/grep -Fx "n$expected_file" >/dev/null || return 1;;
 esac
 if test "$*" = '-L -c %s /proc/'"$$"'/fd/3'; then printf '3\n'; else printf '1:2:3:0:0:644:1\n'; fi
}
head() {
 if test "$3" = /proc/$$/fd/3; then node -e 'const fs=require("fs"),b=Buffer.alloc(3);fs.readSync(3,b,0,3,0);process.stdout.write(b);'; else command head "$@"; fi
}
"#;
        let run = |body: &str| {
            Command::new("sh")
                .arg("-c")
                .arg(format!(
                    "expected_file='{}'\n{prefix}\n{body}\nread_file '{}' 644 config",
                    file.display(),
                    file.display()
                ))
                .output()
                .unwrap()
        };
        let direct = run(&reader);
        assert!(direct.status.success());
        assert_eq!(
            String::from_utf8(direct.stdout).unwrap(),
            "file\tconfig\t7b7d0a\n"
        );
        // Reproduce the rejected implementation: POSIX $$ still names the
        // parent, but fd3 exists only inside the command substitution child.
        let broken = reader.replace(
            "read_file_once \"$@\"",
            "read_record=$(read_file_once \"$@\"; printf '%s' \"$read_record\")",
        );
        let broken = run(&broken);
        assert!(broken.status.success());
        assert_eq!(
            String::from_utf8(broken.stdout).unwrap(),
            "unavailable\tconfig\tmetadata\t7\n"
        );
        fs::remove_file(file).unwrap();
        fs::remove_dir(base).unwrap();
    }

    #[test]
    fn host_shell_missing_state_stays_missing_and_replaced_inode_is_refused() {
        use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf, process::Command};
        let project = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .to_path_buf();
        let test_root = project.join(".observe-test");
        fs::create_dir_all(&test_root).unwrap();
        let base = test_root.join(format!("passive-observe-{}", std::process::id()));
        fs::create_dir(&base).unwrap();
        let root = base.join("product");
        fs::create_dir(&root).unwrap();
        fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap();
        let runtime_probe_limit = MAX_RUNTIME_BYTES + 1;
        let prefix = format!(
            r#"
id() {{ printf '0\n'; }}
head() {{
 if test "$*" = '-c 37 /proc/sys/kernel/random/boot_id'; then printf '{BOOT}\n';
 elif test "$1" = -c && test "$3" = /dev/fd/3; then node -e 'const fs=require("node:fs"),limit=Number(process.argv[1]);if(!Number.isSafeInteger(limit)||limit<1||limit>{runtime_probe_limit})process.exit(1);const b=Buffer.alloc(limit),n=fs.readSync(3,b,0,b.length,0);process.stdout.write(b.subarray(0,n));' "$2";
 else command head "$@"; fi
}}
stat() {{ node -e '
const fs=require("node:fs"),args=process.argv.slice(1),fmt=args[args.indexOf("-c")+1],p=args.at(-1);
try {{
 const s=p.endsWith("/fd/3")?fs.fstatSync(3,{{bigint:true}}):fs.lstatSync(p,{{bigint:true}});
 const values={{"%d":s.dev,"%i":s.ino,"%s":s.size,"%u":0,"%g":0,"%a":(Number(s.mode)&511).toString(8),"%h":s.nlink,"%y":s.mtimeNs,"%z":s.ctimeNs}};
 process.stdout.write(fmt.replace(/%[disugahyz]/g,k=>String(values[k]))+"\n");
}} catch(e) {{
 process.stderr.write("stat: "+String.fromCharCode(39)+p+String.fromCharCode(39)+": "+(e.code==="ENOENT"?"No such file or directory":"unknown error")+"\n");process.exit(1);
}}
' -- "$@"; }}

"#
        );
        let script = SCRIPT
            .replace("root=/data/voboost", &format!("root='{}'", root.display()))
            .replace("/system/bin/stat", "stat")
            .replace("/proc/$$/fd/3", "/dev/fd/3");
        let run = |script: &str| {
            Command::new("sh")
                .arg("-c")
                .arg(format!("{prefix}\n{script}"))
                .output()
                .unwrap()
        };
        let absent = run(&script);
        assert!(
            absent.status.success(),
            "{}",
            String::from_utf8_lossy(&absent.stderr)
        );
        let value = parse(std::str::from_utf8(&absent.stdout).unwrap()).unwrap();
        assert_eq!(value["data"]["files"]["config"]["status"], "absent");
        assert!(!root.join("agents.json").exists());
        assert!(!root.join("state").exists());
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
        fs::write(root.join("agents.json"), b"{}\n").unwrap();
        fs::set_permissions(root.join("agents.json"), fs::Permissions::from_mode(0o600)).unwrap();
        let normal = run(&script);
        assert!(
            normal.status.success(),
            "{}",
            String::from_utf8_lossy(&normal.stderr)
        );
        assert!(parse(std::str::from_utf8(&normal.stdout).unwrap()).is_ok());
        fs::write(root.join("replacement"), b"{}\n").unwrap();
        let replaced = script.replace(
            " held=$(stat",
            " mv \"$root/replacement\" \"$p\"\n held=$(stat",
        );
        let replaced = parse(std::str::from_utf8(&run(&replaced).stdout).unwrap()).unwrap();
        assert_eq!(replaced["data"]["files"]["config"]["status"], "unavailable");
        assert_eq!(replaced["data"]["complete"], false);
        let cross_boot = script.replace(
            "test \"$after\" = \"$boot\"",
            "test \"$after\" = changed-boot",
        );
        assert!(parse(std::str::from_utf8(&run(&cross_boot).stdout).unwrap()).is_err());

        fs::set_permissions(root.join("agents.json"), fs::Permissions::from_mode(0o600)).unwrap();
        let denied_listing = run(&format!("ls() {{ return 1; }}\n{script}"));
        let value = parse(std::str::from_utf8(&denied_listing.stdout).unwrap()).unwrap();
        assert_eq!(value["data"]["files"]["runtime"]["status"], "absent");
        let hidden_metadata = run(&format!(
            "test() {{ case \"$*\" in '! -e {0}/agents.json'|'! -L {0}/agents.json') return 0;; esac; command test \"$@\"; }}\n{script}",
            root.display()
        ));
        let value = parse(std::str::from_utf8(&hidden_metadata.stdout).unwrap()).unwrap();
        assert_eq!(value["data"]["files"]["config"]["status"], "unavailable");
        fs::create_dir(root.join("state")).unwrap();
        fs::set_permissions(root.join("state"), fs::Permissions::from_mode(0o700)).unwrap();
        let empty = run(&script);
        let empty = parse(std::str::from_utf8(&empty.stdout).unwrap()).unwrap();
        assert!(empty["data"]["files"].get("state").is_none());
        let denied_state = run(&format!(
            "ls() {{ if test \"$2\" = '{}/state'; then return 1; fi; command ls \"$@\"; }}\n{script}",
            root.display()
        ));
        let value = parse(std::str::from_utf8(&denied_state.stdout).unwrap()).unwrap();
        assert_eq!(value["data"]["files"]["state"]["status"], "unavailable");
        assert_eq!(value["data"]["complete"], false);
        assert_eq!(value["data"]["state_coverage"], "unavailable");
        for (key, value) in [
            ("vehicle-drive-forced-ev_forced-ev-armed", "true\n"),
            (
                "vehicle-drive-pedestrian-warning_pedestrian-warning-armed",
                "false\n",
            ),
        ] {
            let path = root.join("state").join(format!("{key}.json"));
            fs::write(&path, value).unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
        }
        for marker in [" metadata=$(stat", " runtime_confirm ||"] {
            for name in ["status.json", "replacement"] {
                fs::write(root.join(name), b"{}\n").unwrap();
                fs::set_permissions(root.join(name), fs::Permissions::from_mode(0o644)).unwrap();
            }
            let one_replacement = script.replacen(
                marker,
                &format!(" if test \"$key\" = runtime && test -f \"$root/replacement\"; then mv \"$root/replacement\" \"$p\"; fi\n{marker}"),
                1,
            );
            let without_retry =
                one_replacement.replace("test \"$attempt\" -lt 3", "test \"$attempt\" -lt 1");
            let output = run(&without_retry);
            let before = parse(std::str::from_utf8(&output.stdout).unwrap()).unwrap();
            assert_eq!(before["data"]["files"]["runtime"]["status"], "present");
            fs::write(root.join("replacement"), b"{}\n").unwrap();
            fs::set_permissions(root.join("replacement"), fs::Permissions::from_mode(0o644))
                .unwrap();
            let output = run(&one_replacement);
            assert!(output.status.success());
            let value = parse(std::str::from_utf8(&output.stdout).unwrap()).unwrap();
            assert_eq!(value["data"]["files"]["runtime"]["status"], "present");
            assert_eq!(value["data"]["files"]["runtime"]["data"], json!({}));

            let racing = script.replacen(
                marker,
                &format!(" if test \"$key\" = runtime; then printf '{{}}\\n' > \"$root/replacement\"; chmod 644 \"$root/replacement\"; mv \"$root/replacement\" \"$p\"; fi\n{marker}"),
                1,
            );
            let output = run(&racing);
            assert!(output.status.success());
            let value = parse(std::str::from_utf8(&output.stdout).unwrap()).unwrap();
            let files = &value["data"]["files"];
            assert_eq!(files["runtime"]["status"], "present");
            assert_eq!(value["data"]["runtime_current"], false);
            assert_eq!(value["data"]["complete"], true);
            assert_eq!(
                files["state/vehicle-drive-forced-ev_forced-ev-armed"]["data"],
                true
            );
            assert_eq!(
                files["state/vehicle-drive-pedestrian-warning_pedestrian-warning-armed"]["data"],
                false
            );
        }
        // A retry must not accept a replacement whose protection differs.
        fs::write(root.join("replacement"), b"{}\n").unwrap();
        fs::set_permissions(root.join("replacement"), fs::Permissions::from_mode(0o600)).unwrap();
        let wrong_mode = script.replacen(
            " post_metadata=$(stat",
            " if test \"$key\" = runtime && test -f \"$root/replacement\"; then mv \"$root/replacement\" \"$p\"; fi\n post_metadata=$(stat",
            1,
        );
        let output = run(&wrong_mode.replace("test \"$attempt\" -lt 3", "test \"$attempt\" -lt 1"));
        let value = parse(std::str::from_utf8(&output.stdout).unwrap()).unwrap();
        assert_eq!(value["data"]["files"]["runtime"]["status"], "unavailable");
        assert_eq!(value["data"]["files"]["runtime"]["errors"][0]["check"], "8");
        // The runtime file follows the resident bound; HEX has its own aggregate budget.
        for (size, expected) in [
            (MAX_RUNTIME_BYTES, "present"),
            (MAX_RUNTIME_BYTES + 1, "unavailable"),
        ] {
            let mut body = vec![b' '; size];
            body[..2].copy_from_slice(b"{}");
            fs::write(root.join("status.json"), body).unwrap();
            fs::set_permissions(root.join("status.json"), fs::Permissions::from_mode(0o644))
                .unwrap();
            let output = run(&script);
            let value = parse(std::str::from_utf8(&output.stdout).unwrap()).unwrap();
            assert_eq!(
                value["data"]["files"]["runtime"]["status"], expected,
                "size={size}: {value}"
            );
        }
        fs::remove_dir_all(base).unwrap();
        if let Err(error) = fs::remove_dir(test_root) {
            assert_eq!(error.kind(), std::io::ErrorKind::DirectoryNotEmpty);
        }
    }
    #[test]
    fn official_observer_preserves_native_target_proof_without_rebinding_qnx_authority() {
        let native = json!({"schemaVersion":1,"domain":"cluster","snapshotRevision":7,"catalogSha256":"b".repeat(64),"generationId":"c".repeat(64),"desiredRevision":3,"desiredSha256":"d".repeat(64),"observationRevision":5,"bootId":"native-qnx-boot","daemonEpoch":"e".repeat(64),"deliveryState":"idle","agents":[{"id":"i18n-ru","enabled":true,"state":"applied","reason":"all-selected-targets-applied","targets":[{"id":"i18n-ru","targetProcess":"gauge","state":"applied","reason":"confirmed locale and full private Russian dictionary","process":{"pid":42,"birthIdentity":"8".repeat(64),"endpointEpoch":"a".repeat(64),"lifecycleGeneration":1}}]}]});
        let runtime = json!({"schemaVersion":1,"cluster":native});
        let hex: String = serde_json::to_vec(&runtime)
            .unwrap()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let body = format!("boot\t{BOOT}\nroot\tpresent\nabsent\tconfig\nfile\truntime\t{hex}\nabsent\tstate\nafter\t{BOOT}\n");
        let value = parse(&body).unwrap();
        assert_eq!(value["data"]["files"]["runtime"]["data"]["cluster"], native);
        assert_ne!(value["boot_id"], native["bootId"]);
        assert_eq!(
            value["data"]["runtime_current"], false,
            "native proof presence does not fabricate current Android publisher authority"
        );
        let runtime = json!({"schemaVersion":1,"clusterUnavailable":"passive-budget-exceeded"});
        let hex: String = serde_json::to_vec(&runtime)
            .unwrap()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let unavailable = parse(&format!("boot\t{BOOT}\nroot\tpresent\nabsent\tconfig\nfile\truntime\t{hex}\nabsent\tstate\nafter\t{BOOT}\n")).unwrap();
        assert_eq!(
            unavailable["data"]["files"]["runtime"]["data"]["clusterUnavailable"],
            "passive-budget-exceeded"
        );
    }

    #[test]
    fn persistent_fields_are_current_and_credentials_are_redacted() {
        let document =
            br#"{"startupMode":"none","token":"do-not-return","revision":"9007199254740993"}"#;
        let hex: String = document.iter().map(|b| format!("{b:02x}")).collect();
        let body = format!("boot\t{BOOT}\nroot\tpresent\nfile\tconfig\t{hex}\nabsent\truntime\nabsent\tstate\nafter\t{BOOT}\n");
        let value = parse(&body).unwrap();
        assert_eq!(value["data"]["files"]["config"]["current"], true);
        assert_eq!(
            value["data"]["files"]["config"]["data"]["token"],
            "[redacted]"
        );
        assert_eq!(
            value["data"]["files"]["config"]["data"]["revision"],
            "9007199254740993"
        );
        assert!(parse(&body.replace("file\tconfig", "file\t../arbitrary")).is_err());
    }
    fn frame(key: &str, document: &[u8]) -> String {
        let hex: String = document.iter().map(|b| format!("{b:02x}")).collect();
        format!("file\t{key}\t{hex}\n")
    }

    #[test]
    fn boolean_vehicle_state_remains_visible_with_failed_agent() {
        for armed in [false, true] {
            let runtime = br#"{"agents":[{"id":"font-cyrillic","state":"failed","reason":"resident-rebind-exhausted"}]}"#;
            let body = format!(
                "boot\t{BOOT}\nroot\tpresent\n{}{}{}after\t{BOOT}\n",
                frame("runtime", runtime),
                frame(
                    "state/vehicle-drive-forced-ev_forced-ev-armed",
                    format!("{armed}\n").as_bytes()
                ),
                frame(
                    "state/vehicle-drive-pedestrian-warning_pedestrian-warning-armed",
                    b"false\n"
                )
            );
            let value = parse(&body).unwrap();
            assert_eq!(value["status"], "ready");
            let files = &value["data"]["files"];
            assert_eq!(
                files["state/vehicle-drive-forced-ev_forced-ev-armed"]["data"],
                armed
            );
            assert_eq!(
                files["state/vehicle-drive-pedestrian-warning_pedestrian-warning-armed"]["data"],
                false
            );
            assert_eq!(files["runtime"]["data"]["agents"][0]["state"], "failed");
            assert_eq!(files["runtime"]["current"], false);
        }
    }

    #[test]
    fn state_accepts_json_values_but_rejects_malformed_and_recursive_duplicates() {
        for document in [
            b"null".as_slice(),
            b"17",
            b"\"text\"",
            b"[false,{\"a\":1}]",
            b"{\"a\":true}",
        ] {
            let body = format!(
                "boot\t{BOOT}\nroot\tpresent\n{}after\t{BOOT}\n",
                frame("state/example", document)
            );
            assert!(parse(&body).is_ok(), "{document:?}");
        }
        for document in [
            b"false trailing".as_slice(),
            b"{\"a\":1,\"a\":2}",
            b"[{\"nested\":{\"x\":1,\"x\":2}}]",
            b"{",
        ] {
            let body = format!(
                "boot\t{BOOT}\nroot\tpresent\n{}after\t{BOOT}\n",
                frame("state/example", document)
            );
            assert!(parse(&body).is_err(), "{document:?}");
        }
        for key in ["config", "runtime"] {
            for document in [b"false".as_slice(), b"null", b"[]", b"123"] {
                let body = format!(
                    "boot\t{BOOT}\nroot\tpresent\n{}after\t{BOOT}\n",
                    frame(key, document)
                );
                assert!(parse(&body).is_err(), "{key}: {document:?}");
            }
        }
    }

    #[test]
    fn unavailable_runtime_preserves_proven_vehicle_state() {
        for (stage, check) in [("metadata", "8"), ("read", "14")] {
            let body = format!(
                "boot\t{BOOT}\nroot\tpresent\nunavailable\truntime\t{stage}\t{check}\n{}{}after\t{BOOT}\n",
                frame("state/vehicle-drive-forced-ev_forced-ev-armed", b"true\n"),
                frame("state/vehicle-drive-pedestrian-warning_pedestrian-warning-armed", b"false\n")
            );
            let value = parse(&body).unwrap();
            assert_eq!(value["status"], "ready");
            assert_eq!(value["data"]["complete"], false);
            assert_eq!(value["data"]["runtime_current"], false);
            assert_eq!(value["data"]["state_coverage"], "sampled-persistent-files");
            let files = &value["data"]["files"];
            assert_eq!(files["runtime"]["status"], "unavailable");
            assert_eq!(files["runtime"]["current"], false);
            assert_eq!(files["runtime"]["errors"][0]["stage"], stage);
            assert_eq!(files["runtime"]["errors"][0]["check"], check);
            assert_eq!(
                files["state/vehicle-drive-forced-ev_forced-ev-armed"]["data"],
                true
            );
            assert_eq!(
                files["state/vehicle-drive-pedestrian-warning_pedestrian-warning-armed"]["data"],
                false
            );
        }
        for (stage, check) in [
            ("boot", "21"),
            ("read", "25"),
            ("read", "99"),
            ("read", "8"),
            ("metadata", "14"),
        ] {
            assert!(parse(&format!("boot\t{BOOT}\nroot\tpresent\nunavailable\truntime\t{stage}\t{check}\nafter\t{BOOT}\n")).is_err());
        }
    }

    #[test]
    #[cfg(unix)]
    fn host_shell_fixed_enoent_does_not_require_unrelated_metadata() {
        use std::{fs, path::PathBuf, process::Command};
        let witness: Value =
            serde_json::from_str(include_str!("../../tests/fixtures/observe-stat-a9.json"))
                .unwrap();
        assert_eq!(witness["cases"][0]["path"], "/data/voboost");
        assert_eq!(witness["cases"][1]["path"], "/data/local");
        assert_eq!(
            witness["cases"][2]["path"],
            "/data/app-private/voboost-observation-never-created"
        );
        let missing = &witness["cases"][0];
        assert_eq!(missing["status"], 1);
        assert_eq!(missing["stdout"], "");
        assert_eq!(
            missing["stderr"],
            "stat: '/data/voboost': No such file or directory\n"
        );
        assert_eq!(witness["cases"][1]["status"], 0);
        assert_eq!(witness["cases"][2]["status"], 1);
        assert_eq!(
            witness["cases"][2]["stderr"],
            "stat: '/data/app-private/voboost-observation-never-created': Permission denied\n"
        );
        let project = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .to_path_buf();
        let scratch = project.join(".observe-test");
        fs::create_dir_all(&scratch).unwrap();
        let base = scratch.join(format!("fixed-enoent-{}", std::process::id()));
        fs::create_dir(&base).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(base.clone());
        let helper = base.join("stat.cjs");
        let fixture = base.join("witness.json");
        fs::write(&fixture, serde_json::to_vec(&witness).unwrap()).unwrap();
        fs::write(
            &helper,
            r#"const fs=require('node:fs');
const fixture=JSON.parse(fs.readFileSync(process.env.WITNESS,'utf8'));
const file=process.argv.at(-1),leaf=file===process.env.ROOT+'/voboost',mode=process.env.CASE;
function absent(kind='missing',status=1){
 const w=fixture.cases.find(c=>c.name===kind);
 process.stderr.write(w.stderr.replace(w.path,file));
 if(mode==='extra-newline')process.stderr.write('\n');
 if(mode==='extra-output')process.stdout.write('unexpected output\n');
 process.exit(status);
}
if(leaf&&mode==='denied')absent('denied');
if(leaf&&mode==='wrong-status')absent('missing',2);
if(leaf&&mode==='forged-dangling')absent();
if(leaf&&mode==='unknown'){process.stderr.write('stat: unrecognized diagnostic\n');process.exit(1);}
try{const s=fs.lstatSync(file,{bigint:true});console.log([s.dev,s.ino,s.size,s.uid,s.gid,(Number(s.mode)&511).toString(8),s.nlink,s.mtimeNs,s.ctimeNs].join(':'));}
catch(error){
 if(error.code!=='ENOENT')throw error;
 if(leaf&&mode==='changed-parent')fs.writeFileSync(process.env.ROOT+'/new-entry','changed');
 absent();
}
"#,
        )
        .unwrap();
        let start = SCRIPT.find("list_names() {").unwrap();
        let end = SCRIPT.find("read_unavailable() {").unwrap();
        let functions = SCRIPT[start..end].replace("/system/bin/stat", "stat");
        assert!(!functions.contains("stat -L"));
        let harness = format!(
            r#"LC_ALL=C; export LC_ALL
stat() {{ node "$STAT_HELPER" "$@"; }}
ls() {{ printf 'ls: unrelated child metadata denied\n' >&2; return 1; }}
{functions}
if prove_missing "$ROOT/voboost"; then printf 'proven-absent\n'; else printf 'unavailable:%s\n' "$listing_error"; fi
"#
        );
        for (case, expected) in [
            ("absent", "proven-absent"),
            ("present", "unavailable:28"),
            ("dangling", "unavailable:28"),
            ("denied", "unavailable:28"),
            ("unknown", "unavailable:28"),
            ("wrong-status", "unavailable:28"),
            ("extra-newline", "unavailable:28"),
            ("extra-output", "unavailable:28"),
            ("changed-parent", "unavailable:25"),
            ("forged-dangling", "unavailable:27"),
            ("symlink-parent", "unavailable:22"),
        ] {
            let root = base.join(case);
            if case == "symlink-parent" {
                let target = base.join("real-parent");
                fs::create_dir(&target).unwrap();
                std::os::unix::fs::symlink(&target, &root).unwrap();
            } else {
                fs::create_dir(&root).unwrap();
            }
            if case == "present" {
                fs::create_dir(root.join("voboost")).unwrap();
            }
            if matches!(case, "dangling" | "forged-dangling") {
                std::os::unix::fs::symlink("missing-target", root.join("voboost")).unwrap();
            }
            let result = Command::new("sh")
                .args(["-c", &harness])
                .env("STAT_HELPER", &helper)
                .env("WITNESS", &fixture)
                .env("ROOT", &root)
                .env("CASE", case)
                .output()
                .unwrap();
            assert!(result.status.success(), "{case}: {:?}", result.stderr);
            assert_eq!(
                String::from_utf8(result.stdout).unwrap().trim(),
                expected,
                "{case}"
            );
        }
    }

    #[test]
    fn passive_observation_runtime_file_keeps_the_resident_one_mib_contract_without_widening_other_files(
    ) {
        let runtime = serde_json::to_vec(&json!({"padding":"r".repeat(70_000)})).unwrap();
        let frame = |key: &str, bytes: &[u8]| {
            format!(
                "boot\t{BOOT}\nroot\tpresent\nfile\t{key}\t{}\nafter\t{BOOT}\n",
                hex::encode(bytes)
            )
        };
        let observed = parse(&frame("runtime", &runtime)).unwrap();
        assert_eq!(observed["data"]["files"]["runtime"]["status"], "present");
        assert_eq!(MAX_RUNTIME_BYTES, 1024 * 1024);
        assert!(SCRIPT.contains(&format!("runtime_open {}", MAX_RUNTIME_BYTES)));
        assert!(SCRIPT.contains(&format!("head -c {} <&3", MAX_RUNTIME_BYTES + 1)));
        assert!(parse(&frame("config", &runtime)).is_err());
        let excess = vec![b'x'; MAX_RUNTIME_BYTES + 1];
        assert!(parse(&frame("runtime", &excess)).is_err());
    }

    #[test]
    fn passive_observation_malformed_records_do_not_expand_into_unbounded_field_or_process_copies()
    {
        let oversized_process = format!(
            "boot\t{BOOT}\nroot\tpresent\nproc\tbefore\t1714\t148\t0\t259:44\t{}\nafter\t{BOOT}\n",
            "1".repeat(1024 * 1024)
        );
        assert_eq!(
            unavailable(&parse(&oversized_process).unwrap_err())["errors"][0]["check"],
            "invalid-frame"
        );
        for prefix in ["error\t", "proc\tbefore\t", "file\truntime\t"] {
            let frame = format!(
                "boot\t{BOOT}\nroot\tpresent\n{prefix}{}\nafter\t{BOOT}\n",
                "x\t".repeat(65_536)
            );
            assert!(parse(&frame).is_err());
        }
    }

    #[test]
    fn passive_observation_error_record_never_copies_large_untrusted_fields() {
        for (stage, check) in [
            ("s".repeat(1024 * 1024), "1".to_string()),
            ("read".to_string(), "1".repeat(1024 * 1024)),
        ] {
            let wire = format!("boot\t{BOOT}\nerror\t{stage}\t{check}\n");
            let error = parse(&wire).unwrap_err();
            assert!(error.len() < 128);
            assert_eq!(unavailable(&error)["status"], "unavailable");
        }
        let check = format!("{}11", "0".repeat(1024 * 1024));
        let wire = format!(
            "boot\t{BOOT}\nroot\tpresent\nunavailable\truntime\tread\t{check}\nafter\t{BOOT}\n"
        );
        assert!(parse(&wire).is_err());
        assert!(
            unavailable(&format!("passive:read:{check}"))
                .to_string()
                .len()
                < 256
        );
    }

    #[test]
    fn failures_have_safe_finite_stages_without_private_error_text() {
        for (error, stage) in [
            ("passive:metadata:7", "metadata"),
            ("passive:metadata:28", "metadata"),
            ("passive:read:12", "read"),
            ("passive:boot:21", "boot"),
            ("product document is not an object", "object"),
            (
                "resident status JSON is malformed or contains duplicate keys",
                "json",
            ),
            ("observation array exceeds bound", "projection"),
            ("private token value secret:123", "transport"),
            ("passive:private-secret:999", "transport"),
        ] {
            let value = unavailable(error);
            assert_eq!(value["errors"][0]["stage"], stage);
            assert!(value["errors"][0]["errno"].is_null());
            assert!(!value.to_string().contains("secret"));
        }
        let error = parse(&format!(
            "boot\t{BOOT}\nroot\tpresent\nerror\tmetadata\t7\n"
        ))
        .unwrap_err();
        assert_eq!(unavailable(&error)["errors"][0]["check"], "7");
    }
}
