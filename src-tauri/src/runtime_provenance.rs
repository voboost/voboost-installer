//! Passive publication provenance. No process or filesystem access.
use serde_json::{json, Value};
const MAX_AGE_MS: u64 = 5000;

#[derive(Debug, PartialEq)]
struct Process {
    pid: String,
    starttime: String,
    uid: String,
    exe: String,
    boot_ms: u64,
}
fn decimal(value: &str, minimum: u64) -> Option<u64> {
    let number = value.parse::<u64>().ok()?;
    (number >= minimum && number.to_string() == value).then_some(number)
}
fn process(frame: Option<&str>) -> Option<Process> {
    let fields: Vec<_> = frame?.split('\t').collect();
    let [pid, starttime, uid, exe, boot_ms] = fields.as_slice() else {
        return None;
    };
    if decimal(pid, 2)? > i32::MAX as u64
        || decimal(starttime, 1).is_none()
        || *uid != "0"
        || exe.is_empty()
        || exe.len() > 128
        || !exe.bytes().all(|b| b.is_ascii_digit() || b == b':')
    {
        return None;
    }
    let identity: Vec<_> = exe.split(':').collect();
    if identity.len() != 2 || decimal(identity[0], 0).is_none() || decimal(identity[1], 1).is_none()
    {
        return None;
    }
    Some(Process {
        pid: pid.to_string(),
        starttime: starttime.to_string(),
        uid: uid.to_string(),
        exe: exe.to_string(),
        boot_ms: decimal(boot_ms, 0)?,
    })
}
fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key)?.as_str()
}
fn pid_text(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(str::to_owned)
        .or_else(|| value.as_u64().map(|n| n.to_string()))
}
/// A current publication is a bounded sampled report by the same live publisher.
/// It does not attest target liveness or freshly reread any retained agent state.
pub(crate) fn project(
    runtime: &Value,
    boot: &str,
    before: Option<&str>,
    after: Option<&str>,
) -> Value {
    let unavailable = |reason: &str| {
        json!({"status":"unavailable","current":false,
        "proof":"historical-publication","coverage":"sampled-publication",
        "age_ms":null,"reason":reason})
    };
    let (Some(before), Some(after)) = (process(before), process(after)) else {
        return unavailable("publisher-process-unavailable");
    };
    if before.pid != after.pid
        || before.starttime != after.starttime
        || before.exe != after.exe
        || before.uid != after.uid
        || before.boot_ms > after.boot_ms
    {
        return unavailable("publisher-process-changed");
    }
    let (identity, published, legacy) = if let Some(publisher) = runtime.get("publisher") {
        let published = text(publisher, "publishedAtBootMs").and_then(|s| decimal(s, 0));
        (publisher, published, false)
    } else {
        let Some(identity) = runtime.pointer("/startupMilestones/identity") else {
            return unavailable("publisher-identity-unavailable");
        };
        let snapshot = runtime.get("persistentVehicleState");
        let published = snapshot
            .filter(|v| text(v, "bootId") == Some(boot))
            .and_then(|v| v.get("observedAtBootMs"))
            .and_then(Value::as_u64);
        (identity, published, true)
    };
    if text(identity, "bootId") != Some(boot)
        || identity.get("daemonPid").and_then(pid_text).as_deref() != Some(after.pid.as_str())
        || text(identity, "daemonStarttime") != Some(after.starttime.as_str())
    {
        return unavailable("publisher-identity-mismatch");
    }
    let Some(published) = published else {
        return unavailable("publication-time-unavailable");
    };
    // Reader /proc uptime precision is 10ms; accept only that bounded trailing quantization.
    if published > after.boot_ms.saturating_add(9) {
        return unavailable("publication-time-ahead");
    }
    let age = after.boot_ms.saturating_sub(published);
    let current = age <= MAX_AGE_MS;
    json!({"status":if current {"ready"}else{"stale"},"current":current,
        "proof":if current {"same-boot-live-publisher"}else{"historical-publication"},
        "coverage":"sampled-publication","age_ms":age,"max_age_ms":MAX_AGE_MS,
        "legacy_identity":legacy,"reason":if current {Value::Null}else{json!("publication-stale")},
        "persistent_state_coverage":"retained-publication"})
}
#[cfg(test)]
mod tests {
    use super::*;
    const BOOT: &str = "11111111-1111-1111-1111-111111111111";
    fn runtime() -> Value {
        json!({"publisher":{"bootId":BOOT,"daemonPid":"42",
        "daemonStarttime":"100","publishedAtBootMs":"20000"}})
    }
    fn frame(now: u64) -> String {
        format!("42\t100\t0\t8:123\t{now}")
    }
    #[test]
    fn matching_live_owner_is_sampled_and_bounded() {
        let f = frame(21000);
        let v = project(&runtime(), BOOT, Some(&f), Some(&f));
        assert_eq!(v["current"], true);
        assert_eq!(v["age_ms"], 1000);
        assert_eq!(v["persistent_state_coverage"], "retained-publication");
        let f = frame(25001);
        assert_eq!(
            project(&runtime(), BOOT, Some(&f), Some(&f))["status"],
            "stale"
        );
    }
    #[test]
    fn missing_reused_foreign_changed_and_cross_boot_are_never_current() {
        let f = frame(21000);
        for bad in [
            "43\t100\t0\t8:123\t21000",
            "42\t101\t0\t8:123\t21000",
            "42\t100\t2000\t8:123\t21000",
            "42\t100\t0\t8:124\t21000",
            "042\t100\t0\t8:123\t21000",
            "unavailable",
        ] {
            assert_eq!(
                project(&runtime(), BOOT, Some(&f), Some(bad))["current"],
                false
            );
        }
        assert_eq!(
            project(&runtime(), "other", Some(&f), Some(&f))["current"],
            false
        );
        assert_eq!(project(&runtime(), BOOT, None, Some(&f))["current"], false);
    }
    #[test]
    fn legacy_is_explicit_and_missing_clock_never_fabricated() {
        let f = frame(21000);
        let mut r = json!({"startupMilestones":{"identity":{"bootId":BOOT,"daemonPid":42,
            "daemonStarttime":"100"}},"persistentVehicleState":{"bootId":BOOT,"observedAtBootMs":20000,
            "forcedEv":{"outcome":"value","value":true}}});
        assert_eq!(
            project(&r, BOOT, Some(&f), Some(&f))["legacy_identity"],
            true
        );
        r["persistentVehicleState"]["bootId"] = json!("old");
        assert_eq!(project(&r, BOOT, Some(&f), Some(&f))["current"], false);
    }
    #[test]
    fn future_timestamp_is_rejected_and_quantization_is_bounded() {
        let f = frame(19990);
        assert_eq!(
            project(&runtime(), BOOT, Some(&f), Some(&f))["current"],
            false
        );
        let f = frame(19991);
        assert_eq!(project(&runtime(), BOOT, Some(&f), Some(&f))["age_ms"], 0);
    }
}
