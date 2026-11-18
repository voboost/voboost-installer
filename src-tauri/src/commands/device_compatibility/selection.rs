use serde::Serialize;
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(untagged)]
pub enum Fact<T> {
    Known(Known<T>),
    Unknown(Unknown),
}
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Known<T> {
    pub value: T,
}
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Unknown {
    pub unknown: UnknownReason,
}
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum UnknownReason {
    ProbeUnavailable,
    UnrecognizedValue,
    ConflictingSources,
    MalformedOutput,
}
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
pub enum Chip {
    #[serde(rename = "8155")]
    Qualcomm8155,
    #[serde(rename = "nxp")]
    Nxp,
}
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Vehicle {
    Free,
    Dreamer,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AndroidVersion {
    Nine,
    Eleven,
}
impl Serialize for AndroidVersion {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u8(match self {
            Self::Nine => 9,
            Self::Eleven => 11,
        })
    }
}
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Market {
    China,
    Global,
}
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Powertrain {
    Ev,
    Hybrid,
}
