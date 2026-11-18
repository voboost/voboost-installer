//! Strict OEM profile observation shared by desktop and standalone installers.
#[allow(dead_code)]
#[path = "commands/device_compatibility/rules.rs"]
mod rules;
#[path = "commands/device_compatibility/selection.rs"]
mod selection;
use selection::{AndroidVersion, Chip, Fact, Market, UnknownReason, Vehicle};
use serde::Serialize;
use std::collections::BTreeMap;

pub(crate) const READ_PROPERTIES: &str = "set -eu; for p in ro.product.board ro.board.platform ro.hardware ro.build.product_3rdparty ro.build.product ro.product.device ro.build.version.release ro.product.locale; do printf '%s=' \"$p\"; getprop \"$p\"; done";
const PROPERTIES: [&str; 8] = [
    "ro.product.board",
    "ro.board.platform",
    "ro.hardware",
    "ro.build.product_3rdparty",
    "ro.build.product",
    "ro.product.device",
    "ro.build.version.release",
    "ro.product.locale",
];
trait PropSource {
    fn prop(&self, name: &str) -> Option<String>;
}
impl PropSource for BTreeMap<String, String> {
    fn prop(&self, name: &str) -> Option<String> {
        self.get(name)
            .filter(|value| !value.trim().is_empty())
            .cloned()
    }
}
#[derive(Debug, Clone, Serialize)]
pub struct Facts {
    chip: Fact<Chip>,
    vehicle: Fact<Vehicle>,
    android: Fact<AndroidVersion>,
    market: Fact<Market>,
}
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Supported,
    Unsupported,
    Unknown,
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Inspection {
    schema_version: u8,
    device_serial: String,
    pub(crate) status: Status,
    facts: Facts,
}
impl Inspection {
    pub(crate) fn cluster_applicability(&self) -> Result<bool, String> {
        if self.status != Status::Supported {
            return Err("QNX absence unknown: OEM profile is incomplete or conflicting".into());
        }
        Ok(self.free_a9_cn_cluster_candidate())
    }

    /// Candidate selection only; exact firmware is proved by native startup and ELF pins.
    pub(crate) fn free_a9_cn_cluster_candidate(&self) -> bool {
        self.status == Status::Supported
            && matches!(&self.facts.chip, Fact::Known(value) if value.value == Chip::Qualcomm8155)
            && matches!(&self.facts.vehicle, Fact::Known(value) if value.value == Vehicle::Free)
            && matches!(&self.facts.android, Fact::Known(value) if value.value == AndroidVersion::Nine)
            && matches!(&self.facts.market, Fact::Known(value) if value.value == Market::China)
    }
}
fn reason<T>(fact: &Fact<T>) -> Option<UnknownReason> {
    match fact {
        Fact::Known(_) => None,
        Fact::Unknown(value) => Some(value.unknown),
    }
}
pub(crate) fn inspect(serial: String, output: &str) -> Result<Inspection, String> {
    if output.len() > 4096 {
        return Err("OEM properties exceed bounded output".into());
    }
    let mut props = BTreeMap::new();
    for line in output.lines() {
        let (name, value) = line.split_once('=').ok_or("malformed OEM properties")?;
        if !PROPERTIES.contains(&name)
            || value.len() > 92
            || value.chars().any(char::is_control)
            || props.insert(name.to_string(), value.to_string()).is_some()
        {
            return Err("invalid or duplicate OEM property".into());
        }
    }
    if props.len() != PROPERTIES.len() {
        return Err("incomplete OEM property observation".into());
    }
    let facts = rules::facts(&props);
    let reasons = [
        reason(&facts.chip),
        reason(&facts.vehicle),
        reason(&facts.android),
        reason(&facts.market),
    ];
    let status = if reasons.iter().all(Option::is_none) {
        Status::Supported
    } else if reasons
        .iter()
        .any(|reason| matches!(reason, Some(UnknownReason::UnrecognizedValue)))
    {
        Status::Unsupported
    } else {
        Status::Unknown
    };
    Ok(Inspection {
        schema_version: 1,
        device_serial: serial,
        status,
        facts,
    })
}
