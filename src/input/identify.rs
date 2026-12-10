pub use super::intake::InputIdentifier;
use retromount_protocol::native::contracts::{Contract, InputFormatId};
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub enum InputIdentity {
    File,
    Directory,
    Archive,
    DiscImage,
    ChdDisc,
    IsoDisc,
    Text,
    Unknown,
    Catalogue(Contract<InputFormatId>),
}

impl InputIdentity {
    /// Compatibility label for inspect and the three remaining local decoders.
    pub fn from_contract(contract: &Contract<InputFormatId>) -> Self {
        match (contract.id.to_string().as_str(), contract.major.get()) {
            ("retromount.file", 1) => Self::File,
            ("retromount.bytes", 1) => Self::Unknown,
            ("retromount.iso", 1) => Self::IsoDisc,
            ("retromount.chd", 1) => Self::ChdDisc,
            ("retromount.cue", 1) => Self::DiscImage,
            ("retromount.text", 1) => Self::Text,
            _ => Self::Catalogue(contract.clone()),
        }
    }
}
