//! Metadata-only intake. Offer zero is the sole original extent in this request.
use super::{
    contracts::{Contract, InputFormatId, View},
    serving::Mode,
};
use serde::{Deserialize, Serialize};

pub const PREFIX: usize = 8;
pub const MAX_NAME: usize = 8192;
pub const MAX_OBSERVATION: usize = 256;
pub const MAX_RECOGNIZERS: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Strength {
    Generic,
    Hint,
    Structural,
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BasicKind {
    #[default]
    Bytes,
    Rom,
    Text,
}

impl BasicKind {
    pub fn view(self) -> View {
        match self {
            Self::Bytes => View::Bytes {},
            Self::Rom => View::Rom {},
            Self::Text => View::Text {},
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Observation {
    pub identity: Contract<InputFormatId>,
    pub strength: Strength,
    pub observation: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub product: Option<BasicKind>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OriginalSlice {
    pub offer: u8,
    pub offset: u64,
    pub length: u64,
    pub mode: Mode,
}
