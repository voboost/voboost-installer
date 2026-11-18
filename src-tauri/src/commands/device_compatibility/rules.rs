// OEM profile rules synchronized with voboost-inject/daemon/src/profile.rs.
// tests/device-compatibility-source.test.ts checks the exact upstream rules.
use super::selection::{
    self, AndroidVersion, Chip, Fact, Known, Market, Powertrain, Unknown, UnknownReason,
};
use super::PropSource;

const CHIP_PROPS: [&str; 3] = ["ro.product.board", "ro.board.platform", "ro.hardware"];
const ANDROID_PROP: &str = "ro.build.version.release";
const VEHICLE_PROPS: [&str; 3] = [
    "ro.build.product_3rdparty",
    "ro.build.product",
    "ro.product.device",
];
const POWERTRAIN_PROPS: [&str; 1] = ["persist.sys.qg.powertrain"];
const MARKET_PROPS: [&str; 1] = ["ro.product.locale"];

fn unavailable<T>() -> Fact<T> {
    unknown_fact(UnknownReason::ProbeUnavailable)
}

fn unknown_fact<T>(reason: UnknownReason) -> Fact<T> {
    Fact::Unknown(Unknown { unknown: reason })
}

/// All present props among `names` (for conflict detection).
fn all_present(source: &dyn PropSource, names: &[&str]) -> Vec<String> {
    names.iter().filter_map(|name| source.prop(name)).collect()
}

fn normalized_property(raw: &str) -> String {
    raw.trim().to_ascii_lowercase()
}

fn resolve_chip(source: &dyn PropSource) -> Fact<Chip> {
    const TOKENS_8155: [&str; 3] = ["sa8155", "msmnile", "msmnile_gvmq"];
    const TOKENS_NXP: [&str; 2] = ["imx8", "nxp"];
    let found = all_present(source, &CHIP_PROPS);
    if found.is_empty() {
        return unavailable();
    }
    let mut resolved = None;
    for raw in found {
        let value = normalized_property(&raw);
        // Sources are examined in declared priority order. Unknown noise may
        // fall through to a later definitive source, while two recognized
        // but contradictory identities fail closed.
        let mapped = if TOKENS_8155.contains(&value.as_str()) {
            Some(Chip::Qualcomm8155)
        } else if TOKENS_NXP.contains(&value.as_str()) {
            Some(Chip::Nxp)
        } else {
            None
        };
        if mapped.is_none()
            && TOKENS_8155
                .iter()
                .chain(TOKENS_NXP.iter())
                .any(|token| value.contains(token))
        {
            // An authority token embedded in a longer value (prefix, suffix
            // or infix) is a smuggling attempt, not noise: fail closed even
            // when a higher-priority source already resolved.
            return unknown_fact(UnrecognizedValue);
        }
        match (mapped, resolved) {
            (None, Some(_)) => continue, // unknown source doesn't override a known one
            (None, None) => {}
            (Some(mapped), Some(previous)) if previous != mapped => {
                return unknown_fact(ConflictingSources);
            }
            (Some(mapped), _) => resolved = Some(mapped),
        }
    }
    resolved
        .map(|value| Fact::Known(Known { value }))
        .unwrap_or_else(|| unknown_fact(UnrecognizedValue))
}

fn resolve_vehicle(source: &dyn PropSource) -> Fact<selection::Vehicle> {
    let found = all_present(source, &VEHICLE_PROPS);
    if found.is_empty() {
        return unavailable();
    }
    // Exact Voyah product codes supported by the profile schema:
    //   Free:    f0506h (A9), f0501h (NXP), f6802h/f6805h/f6811 (A11)
    //   Dreamer: f0505h (A9), f6804h (A11)
    // ro.build.product on A11 is the generic "msmnile_gvmq" for both, so the
    // 3rdparty product code (f68xx) is the only A11 differentiator and is
    // probed first.
    let mut resolved: Option<selection::Vehicle> = None;
    for raw in &found {
        let value = normalized_property(raw);
        let mapped = if matches!(
            value.as_str(),
            "f0506h" | "f0501h" | "f6802h" | "f6805h" | "f6811"
        ) {
            Some(selection::Vehicle::Free)
        } else if matches!(value.as_str(), "f0505h" | "f6804h") {
            Some(selection::Vehicle::Dreamer)
        } else {
            None
        };
        match (mapped, resolved, value.as_str()) {
            // The exact documented generic A11 product carries no vehicle
            // identity and cannot override a recognized 3rd-party authority.
            (None, _, "msmnile_gvmq") => {}
            (None, Some(_), _) => return unknown_fact(UnrecognizedValue),
            (None, None, _) => {}
            (Some(mapped), Some(previous), _) if previous != mapped => {
                return unknown_fact(ConflictingSources);
            }
            (Some(mapped), _, _) => resolved = Some(mapped),
        }
    }
    match resolved {
        Some(value) => Fact::Known(Known { value }),
        None => unknown_fact(UnrecognizedValue),
    }
}

fn resolve_android(source: &dyn PropSource) -> Fact<AndroidVersion> {
    let Some(raw) = source.prop(ANDROID_PROP) else {
        return unavailable();
    };
    let major = raw
        .trim()
        .split('.')
        .next()
        .and_then(|part| part.parse::<u8>().ok());
    match major {
        Some(9) => Fact::Known(Known {
            value: AndroidVersion::Nine,
        }),
        Some(11) => Fact::Known(Known {
            value: AndroidVersion::Eleven,
        }),
        Some(_) => unknown_fact(UnrecognizedValue),
        None => unknown_fact(MalformedOutput),
    }
}

fn resolve_powertrain(source: &dyn PropSource) -> Fact<Powertrain> {
    let found = all_present(source, &POWERTRAIN_PROPS);
    if found.is_empty() {
        return unavailable();
    }
    let mut resolved: Option<Powertrain> = None;
    for raw in &found {
        let value = raw.to_ascii_lowercase();
        let mapped = if value == "ev" || value == "electric" {
            Some(Powertrain::Ev)
        } else if value == "hybrid" || value == "reev" {
            Some(Powertrain::Hybrid)
        } else {
            None
        };
        match (mapped, resolved) {
            (None, _) => return unknown_fact(UnrecognizedValue),
            (Some(mapped), Some(previous)) if previous != mapped => {
                return unknown_fact(ConflictingSources);
            }
            (Some(mapped), _) => resolved = Some(mapped),
        }
    }
    match resolved {
        Some(value) => Fact::Known(Known { value }),
        None => unavailable(),
    }
}

fn resolve_market(source: &dyn PropSource) -> Fact<Market> {
    let found = all_present(source, &MARKET_PROPS);
    if found.is_empty() {
        return unavailable();
    }
    // Only exact supported locale values identify a market. Wi-Fi country and
    // `en-US` are not vehicle-market authority and remain excluded.
    let mut resolved: Option<Market> = None;
    for raw in &found {
        let value = normalized_property(raw);
        let mapped = match value.as_str() {
            "zh-cn" => Some(Market::China),
            "ru-ru" | "ar-sa" => Some(Market::Global),
            _ => None,
        };
        match (mapped, resolved) {
            (None, _) => return unknown_fact(UnrecognizedValue),
            (Some(mapped), Some(previous)) if previous != mapped => {
                return unknown_fact(ConflictingSources);
            }
            (Some(mapped), _) => resolved = Some(mapped),
        }
    }
    match resolved {
        Some(value) => Fact::Known(Known { value }),
        None => unavailable(),
    }
}

use UnknownReason::{ConflictingSources, MalformedOutput, UnrecognizedValue};

pub(super) fn facts(source: &dyn PropSource) -> super::Facts {
    super::Facts {
        chip: resolve_chip(source),
        vehicle: resolve_vehicle(source),
        android: resolve_android(source),
        market: resolve_market(source),
    }
}
