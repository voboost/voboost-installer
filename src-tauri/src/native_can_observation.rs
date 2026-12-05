//! Fixed read-only native RX inspection. Transport success never establishes functional acceptance.
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub(crate) const MAX_OUTPUT: usize = 256 * 1024;

pub(crate) fn cursor(text: &str) -> Result<u64, String> {
    let value = text
        .parse::<u64>()
        .map_err(|_| "native CAN cursor must be canonical unsigned decimal")?;
    if value.to_string() != text {
        return Err("native CAN cursor must be canonical unsigned decimal".into());
    }
    Ok(value)
}

pub(crate) fn script(after: u64) -> String {
    format!("exec /data/voboost/voboost-daemon --observe-native-can {after}")
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Snapshot {
    schema_version: u32,
    producer: String,
    boot_id: String,
    writer_id: String,
    receiver_epoch: String,
    status: String,
    earliest_seq: String,
    latest_seq: String,
    next_cursor: String,
    dropped: String,
    discarded: String,
    unsupported_datagrams: String,
    errors: String,
    has_more: bool,
    gap: bool,
    sampled_boot_ms: Option<String>,
    records: Vec<Record>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    first_target_frames: Vec<FirstRecord>,
}
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Record {
    seq: String,
    receive_boot_ms: String,
    frame_hex: String,
}
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FirstRecord {
    seq: String,
    receiver_epoch: String,
    receive_boot_ms: String,
    frame_hex: String,
}
fn hex(value: &str) -> bool {
    value
        .bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn boot(value: &str) -> bool {
    value.len() == 36
        && value.split('-').map(str::len).eq([8, 4, 4, 4, 12])
        && hex(&value.replace('-', ""))
}

pub(crate) fn parse(bytes: &str, after: u64) -> Result<Value, String> {
    if bytes.len() > MAX_OUTPUT {
        return Err("native CAN observation exceeds its bound".into());
    }
    let result: Snapshot =
        serde_json::from_str(bytes).map_err(|_| "invalid native CAN observation schema")?;
    if result.schema_version != 1
        || result.producer != "actual_kernel_rx"
        || !boot(&result.boot_id)
        || result.writer_id.len() != 32
        || !hex(&result.writer_id)
        || !matches!(
            result.status.as_str(),
            "active" | "draining" | "unavailable"
        )
        || result.has_more
        || result.records.len() > 256
    {
        return Err("native CAN observation identity or bounds differ".into());
    }
    let epoch = cursor(&result.receiver_epoch)?;
    let earliest = cursor(&result.earliest_seq)?;
    let latest = cursor(&result.latest_seq)?;
    let next = cursor(&result.next_cursor)?;
    cursor(&result.dropped)?;
    cursor(&result.discarded)?;
    cursor(&result.unsupported_datagrams)?;
    cursor(&result.errors)?;
    let watermark = result.sampled_boot_ms.as_deref().map(cursor).transpose()?;
    if next != latest
        || earliest == 0
        || earliest > latest.saturating_add(1)
        || result.gap != (after > latest || after.saturating_add(1) < earliest)
        || result.status == "active" && (epoch == 0 || watermark.is_none())
    {
        return Err("native CAN terminal or gap contract differs".into());
    }
    if result.first_target_frames.len() > 4 {
        return Err("native CAN initial frames exceed their bound".into());
    }
    let mut initial_types = std::collections::BTreeSet::new();
    for frame in &result.first_target_frames {
        let seq = cursor(&frame.seq)?;
        let received_epoch = cursor(&frame.receiver_epoch)?;
        let time = cursor(&frame.receive_boot_ms)?;
        let raw = &frame.frame_hex;
        if raw.len() != 20
            || !hex(raw)
            || !matches!(&raw[..4], "6a08" | "7308" | "9a08" | "7108")
            || raw.starts_with("7108") && u8::from_str_radix(&raw[4..6], 16).is_ok_and(|byte| byte & 0x10 != 0)
            || !initial_types.insert(&raw[..2])
            || seq == 0
            || seq > latest
            || received_epoch == 0
            || received_epoch > epoch
            || result.status == "active" && watermark.is_some_and(|end| time > end)
        {
            return Err("native CAN initial frame identity or time differs".into());
        }
    }
    let mut previous = None;
    let mut received = None;
    for record in &result.records {
        let seq = cursor(&record.seq)?;
        let time = cursor(&record.receive_boot_ms)?;
        let frame = &record.frame_hex;
        if seq <= after
            || seq < earliest
            || seq > latest
            || previous.is_some_and(|prior: u64| prior.checked_add(1) != Some(seq))
            || received.is_some_and(|prior| time < prior)
            || result.status == "active" && watermark.is_some_and(|end| time > end)
            || frame.len() < 4
            || frame.len() > 514
            || frame.len() % 2 != 0
            || !hex(frame)
            || usize::from_str_radix(&frame[2..4], 16)
                .ok()
                .map(|len| (len + 2) * 2)
                != Some(frame.len())
        {
            return Err("native CAN record sequence, time or frame differs".into());
        }
        previous = Some(seq);
        received = Some(time);
    }
    if result.records.is_empty() {
        if after < latest && !result.gap {
            return Err("native CAN terminal omits records".into());
        }
    } else if previous != Some(latest)
        || !result.gap && cursor(&result.records[0].seq)? != after.saturating_add(1)
    {
        return Err("native CAN page is not the complete declared bounded range".into());
    }
    serde_json::to_value(result).map_err(|_| "native CAN serialization failed".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn page() -> Value {
        serde_json::json!({"schemaVersion":1,"producer":"actual_kernel_rx","bootId":"11111111-1111-1111-1111-111111111111","writerId":"11111111111111111111111111111111","receiverEpoch":"1","status":"active","earliestSeq":"1","latestSeq":"1","nextCursor":"1","dropped":"0","discarded":"0","unsupportedDatagrams":"0","errors":"0","hasMore":false,"gap":false,"sampledBootMs":"13","records":[{"seq":"1","receiveBootMs":"12","frameHex":"71080000000000000000"}]})
    }
    #[test]
    fn retained_initial_frames_are_bounded_and_preserved() {
        let mut input = page();
        input["firstTargetFrames"] = serde_json::json!([{"seq":"1", "receiverEpoch":"1", "receiveBootMs":"12", "frameHex":"9a080000000000000400"}]);
        assert_eq!(
            parse(&input.to_string(), 0).unwrap()["firstTargetFrames"],
            input["firstTargetFrames"]
        );
        input["firstTargetFrames"][0]["receiverEpoch"] = "2".into();
        assert!(parse(&input.to_string(), 0).is_err());
        input["firstTargetFrames"][0]["receiverEpoch"] = "1".into();
        input["firstTargetFrames"][0]["frameHex"] = "71080000000000000000".into();
        assert!(parse(&input.to_string(), 0).is_ok());
        input["firstTargetFrames"][0]["frameHex"] = "71081000000000000000".into();
        assert!(parse(&input.to_string(), 0).is_err());
    }
    #[test]
    fn cursor_cannot_be_an_option_or_shell_fragment() {
        for bad in ["", "01", "+1", "-1", "1;echo", "18446744073709551616"] {
            assert!(cursor(bad).is_err());
        }
        assert_eq!(cursor("0").unwrap(), 0);
        assert_eq!(cursor("18446744073709551615").unwrap(), u64::MAX);
        assert_eq!(
            script(31),
            "exec /data/voboost/voboost-daemon --observe-native-can 31"
        );
    }
    #[test]
    fn exact_complete_page_preserves_policy_discard_diagnostics() {
        let mut value = page();
        value["discarded"] = "7".into();
        value["unsupportedDatagrams"] = "3".into();
        assert_eq!(parse(&value.to_string(), 0).unwrap(), value);
    }
    #[test]
    fn malformed_or_incomplete_native_data_never_becomes_a_valid_page() {
        let mut omitted = page();
        omitted["records"] = serde_json::json!([]);
        let mut wrong_watermark = page();
        wrong_watermark["sampledBootMs"] = "11".into();
        let mut bad_frame = page();
        bad_frame["records"][0]["frameHex"] = "71090000000000000000".into();
        let mut foreign = page();
        foreign["producer"] = "model".into();
        let mut trailing = page();
        trailing["nextCursor"] = "2".into();
        let mut extra = page();
        extra["callerAdmitted"] = true.into();
        for value in [
            omitted,
            wrong_watermark,
            bad_frame,
            foreign,
            trailing,
            extra,
        ] {
            assert!(parse(&value.to_string(), 0).is_err());
        }
        let duplicate = page().to_string().replacen('{', "{\"schemaVersion\":1,", 1);
        assert!(parse(&duplicate, 0).is_err());
    }
}
