use super::adb;
use serde::Deserialize;

pub(super) fn hash(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn decimal(value: &str, max: u64) -> bool {
    !value.starts_with('0')
        && value.parse::<u64>().is_ok_and(|v| v > 0 && v <= max)
        && value.bytes().all(|b| b.is_ascii_digit())
}
fn text(value: &str, max: usize) -> bool {
    !value.is_empty() && value.chars().count() <= max && !value.chars().any(char::is_control)
}
fn bounds(b: &[i32; 4]) -> bool {
    b.iter().all(|v| (-32768..=32768).contains(v)) && b[0] < b[2] && b[1] < b[3]
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Receipt {
    schema_version: u8,
    request_id: String,
    boot_id: String,
    daemon_pid: String,
    daemon_starttime: String,
    target_pid: String,
    target_starttime: String,
    endpoint_epoch: String,
    generation_id: String,
    catalog_sha256: String,
    document_generation: u64,
    outcome: String,
    reason: String,
    capture_started_boot_ms: u64,
    capture_finished_boot_ms: u64,
    #[serde(default)]
    observation: Option<Observation>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Observation {
    outer_current_item: i32,
    first_position: i32,
    page_count: i32,
    offset_x: i32,
    item_count: i32,
    scroll_state: i32,
    computing_layout: bool,
    window: Window,
    grid: Grid,
    items: Vec<Item>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Window {
    activity_class: String,
    window_type: i32,
    display_id: i32,
    focused: bool,
    attached: bool,
    shown: bool,
    token: String,
    bounds: [i32; 4],
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Grid {
    resource: String,
    class_name: String,
    layout_manager_class: String,
    bounds: [i32; 4],
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Item {
    position: i32,
    label: String,
    bounds: [i32; 4],
}
impl Observation {
    fn valid(&self) -> bool {
        let w = &self.window;
        let g = &self.grid;
        self.outer_current_item == 1
            && (0..=4096).contains(&self.first_position)
            && (1..=4096).contains(&self.page_count)
            && (0..=134217728).contains(&self.offset_x)
            && (1..=4096).contains(&self.item_count)
            && self.first_position < self.item_count
            && self.first_position % 12 == 0
            && self.page_count == (self.item_count + 11) / 12
            && self.scroll_state == 0
            && !self.computing_layout
            && w.activity_class == "com.qinggan.app.launcher.activity.MainActivity"
            && w.window_type == 1
            && w.display_id == 0
            && w.focused
            && w.attached
            && w.shown
            && text(&w.token, 256)
            && bounds(&w.bounds)
            && g.resource == "com.qinggan.app.launcher:id/all_app_view"
            && g.class_name == "com.qinggan.launcher.base.allapp.AllAppBarView"
            && g.layout_manager_class == "com.qinggan.launcher.base.custom.PagerGridLayoutManager"
            && bounds(&g.bounds)
            && !self.items.is_empty()
            && self.items.len() <= 48
            && self.items.iter().all(|i| {
                (0..self.item_count).contains(&i.position)
                    && text(&i.label, 256)
                    && bounds(&i.bounds)
            })
            && self
                .items
                .windows(2)
                .all(|pair| pair[0].position < pair[1].position)
    }
}
pub(super) fn receipt(
    result: &adb::BinaryCommandResult,
    nonce: &str,
) -> Result<serde_json::Value, String> {
    // Diagnostic text is bounded and escaped; it never changes admission.
    let diagnostic = |stage: &str| {
        let stderr: String = result.stderr.chars().take(512).collect();
        format!(
            "invalid bounded launcher page receipt: stage={stage} success={} exit={:?} stdout_bytes={} stderr_bytes={} stderr={:?}",
            result.success, result.exit_code, result.stdout.len(), result.stderr.len(), stderr
        )
    };
    let error = || diagnostic("schema");
    if !result.success
        || result.exit_code != Some(0)
        || !result.stderr.is_empty()
        || result.stdout.len() > 16384
        || result.stdout.is_empty()
    {
        return Err(diagnostic("process"));
    }
    crate::product_core::validate_unique_json_object(&result.stdout)
        .map_err(|_| diagnostic("json-object"))?;
    let r: Receipt =
        serde_json::from_slice(&result.stdout).map_err(|_| diagnostic("json-schema"))?;
    let raw: serde_json::Value = serde_json::from_slice(&result.stdout).map_err(|_| error())?;
    let boot = r.boot_id.as_bytes();
    let boot_valid = boot.len() == 36
        && boot.iter().enumerate().all(|(i, b)| {
            if [8, 13, 18, 23].contains(&i) {
                *b == b'-'
            } else {
                b.is_ascii_digit() || (b'a'..=b'f').contains(b)
            }
        });
    let observed = r.outcome == "observed"
        && r.reason == "observed"
        && r.observation.as_ref().is_some_and(Observation::valid);
    let unavailable = r.outcome == "unavailable"
        && !raw.as_object().unwrap().contains_key("observation")
        && [
            "no-activity",
            "wrong-process",
            "no-grid",
            "capture-failed",
            "timeout",
            "unstable",
            "binding-mismatch",
        ]
        .contains(&r.reason.as_str());
    if r.schema_version != 1
        || r.request_id != nonce
        || !hash(nonce)
        || !boot_valid
        || !decimal(&r.daemon_pid, i32::MAX as u64)
        || !decimal(&r.target_pid, i32::MAX as u64)
        || !decimal(&r.daemon_starttime, u64::MAX)
        || !decimal(&r.target_starttime, u64::MAX)
        || !decimal(&r.endpoint_epoch, u64::MAX)
        || !text(&r.generation_id, 128)
        || !hash(&r.catalog_sha256)
        || r.document_generation == 0
        || r.capture_finished_boot_ms < r.capture_started_boot_ms
        || r.capture_finished_boot_ms - r.capture_started_boot_ms > 10000
        || !(observed || unavailable)
    {
        return Err(error());
    }
    Ok(raw)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn valid() -> serde_json::Value {
        json!({"schemaVersion":1,"requestId":"a".repeat(64),"bootId":"11111111-1111-1111-1111-111111111111","daemonPid":"42","daemonStarttime":"100","targetPid":"43","targetStarttime":"101","endpointEpoch":"2","generationId":"generation","catalogSha256":"b".repeat(64),"documentGeneration":2,"outcome":"observed","reason":"observed","captureStartedBootMs":1000,"captureFinishedBootMs":1001,"observation":{"outerCurrentItem":1,"firstPosition":0,"pageCount":2,"offsetX":0,"itemCount":20,"scrollState":0,"computingLayout":false,"window":{"activityClass":"com.qinggan.app.launcher.activity.MainActivity","windowType":1,"displayId":0,"focused":true,"attached":true,"shown":true,"token":"binder","bounds":[0,0,1920,1080]},"grid":{"resource":"com.qinggan.app.launcher:id/all_app_view","className":"com.qinggan.launcher.base.allapp.AllAppBarView","layoutManagerClass":"com.qinggan.launcher.base.custom.PagerGridLayoutManager","bounds":[0,0,1920,1080]},"items":[{"position":0,"label":"Settings","bounds":[0,0,100,100]}]}})
    }
    fn check(value: &serde_json::Value) -> bool {
        receipt(
            &adb::BinaryCommandResult {
                success: true,
                exit_code: Some(0),
                stdout: serde_json::to_vec(value).unwrap(),
                stderr: String::new(),
            },
            &"a".repeat(64),
        )
        .is_ok()
    }
    #[test]
    fn process_diagnostic_is_bounded_and_escaped_without_stdout_disclosure() {
        let result = adb::BinaryCommandResult {
            success: false,
            exit_code: Some(126),
            stdout: b"private payload".to_vec(),
            stderr: format!("permission denied\n{}", "x".repeat(4096)),
        };
        let error = receipt(&result, &"a".repeat(64)).unwrap_err();
        assert!(error.contains("stage=process success=false exit=Some(126)"));
        assert!(error.contains("permission denied\\n"));
        assert!(!error.contains('\n'));
        assert!(!error.contains("private payload"));
        assert!(error.len() < 800);
    }

    #[test]
    fn receipt_closed_schema_and_bounds() {
        let v = valid();
        assert!(check(&v));
        for (success, exit_code, stderr, stdout) in [
            (
                false,
                Some(0),
                String::new(),
                serde_json::to_vec(&v).unwrap(),
            ),
            (
                true,
                Some(1),
                String::new(),
                serde_json::to_vec(&v).unwrap(),
            ),
            (
                true,
                Some(0),
                "unexpected".to_string(),
                serde_json::to_vec(&v).unwrap(),
            ),
            (true, Some(0), String::new(), vec![b' '; 16385]),
        ] {
            assert!(receipt(
                &adb::BinaryCommandResult {
                    success,
                    exit_code,
                    stderr,
                    stdout
                },
                &"a".repeat(64)
            )
            .is_err());
        }

        for (pointer, replacement) in [
            ("/observation/outerCurrentItem", json!(0)),
            ("/observation/scrollState", json!(1)),
            ("/observation/pageCount", json!(3)),
            ("/observation/firstPosition", json!(1)),
            ("/requestId", json!("c".repeat(64))),
            ("/daemonPid", json!("0")),
            ("/targetPid", json!("-1")),
            ("/daemonStarttime", json!("01")),
            ("/targetStarttime", json!("1x")),
            ("/endpointEpoch", json!(0)),
            ("/bootId", json!("different")),
            ("/documentGeneration", json!(0)),
            ("/catalogSha256", json!("bad")),
            ("/captureFinishedBootMs", json!(999)),
            ("/observation/window/focused", json!(false)),
            ("/observation/window/displayId", json!(1)),
            ("/observation/grid/resource", json!("wrong")),
            ("/observation/grid/bounds", json!([0, 0, 0, 0])),
            ("/observation/items/0/position", json!(20)),
            ("/observation/computingLayout", json!(true)),
            ("/observation/items/0/label", json!("x".repeat(257))),
        ] {
            let mut bad = v.clone();
            *bad.pointer_mut(pointer).unwrap() = replacement;
            assert!(!check(&bad), "{pointer}");
        }
        for pointer in [
            "",
            "/observation",
            "/observation/window",
            "/observation/grid",
            "/observation/items/0",
        ] {
            let mut bad = v.clone();
            bad.pointer_mut(pointer)
                .unwrap()
                .as_object_mut()
                .unwrap()
                .insert("unexpected".into(), json!(1));
            assert!(!check(&bad), "{pointer}");
        }
        let mut partial = v.clone();
        partial["observation"]["offsetX"] = json!(40);
        assert!(check(&partial));
        let mut later = v.clone();
        later["observation"]["firstPosition"] = json!(12);
        later["observation"]["offsetX"] = json!(1920);
        later["observation"]["items"][0]["position"] = json!(12);
        assert!(check(&later));
        let mut unavailable = v.clone();
        unavailable["outcome"] = json!("unavailable");
        unavailable["reason"] = json!("no-grid");
        unavailable.as_object_mut().unwrap().remove("observation");
        assert!(check(&unavailable));
        unavailable["observation"] = serde_json::Value::Null;
        assert!(!check(&unavailable));
        let duplicate =
            serde_json::to_string(&v)
                .unwrap()
                .replacen("{", "{\"schemaVersion\":1,", 1);
        assert!(receipt(
            &adb::BinaryCommandResult {
                success: true,
                exit_code: Some(0),
                stdout: duplicate.into_bytes(),
                stderr: String::new()
            },
            &"a".repeat(64)
        )
        .is_err());
    }
}
