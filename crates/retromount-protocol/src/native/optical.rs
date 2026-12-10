//! Staged decoding of one original CD description and its scoped companions.
use super::{
    artifact::SectorFormat,
    contracts::{Contract, InputFormatId},
    intake::OriginalSlice,
    serving::Offer,
    source::NativePath,
};
use serde::{Deserialize, Serialize};

pub const MAX_TEXT: usize = 1024 * 1024;
pub const MAX_TRACKS: usize = 99;
pub const MAX_INDEXES: usize = 100;
/// Sixteen bounded upstream transfers per validation operation.
pub const VALIDATION_SECTORS: u64 = 16 * (super::serving::MAX_READ as u64 / 2352);

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RawMode {
    Mode1,
    Mode2,
}

/// The upstream grant is the complete encoded track, starting at byte zero.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Projection {
    pub mode: RawMode,
    pub pregap: u64,
    pub playable: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "stage", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Parse {
        operation: String,
        identity: Contract<InputFormatId>,
        original: Offer,
        name: String,
        leaf: NativePath,
        require_logical: bool,
    },
    Reference {
        disc: u64,
        file: u8,
    },
    Track {
        disc: u64,
        file: u8,
        ordinal: u8,
        source: Offer,
    },
    Siblings {
        disc: u64,
        offset: u32,
        #[serde(deserialize_with = "super::artifact::bounded::<_, _, 64>")]
        names: Vec<NativePath>,
        last: bool,
    },
    VerifySbi {
        disc: u64,
        sibling: u32,
        source: Offer,
        offset: u64,
        length: u32,
    },
    VerifyRaw {
        disc: u64,
        file: u8,
        ordinal: u8,
        projection: Projection,
        first: u64,
        sectors: u32,
    },
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Track {
    pub file: u8,
    pub ordinal: u8,
    pub number: u8,
    pub format: SectorFormat,
    pub offset: u64,
    pub sectors: u64,
    pub file_pregap: u64,
    pub declared_pregap: u64,
    #[serde(deserialize_with = "super::artifact::bounded::<_, _, MAX_INDEXES>")]
    pub indexes: Vec<(u8, u64)>,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "stage", rename_all = "snake_case", deny_unknown_fields)]
pub enum Result {
    Parsed {
        disc: u64,
        original: OriginalSlice,
        files: u8,
        search_siblings: bool,
        title: String,
        disc_number: u32,
    },
    Reference {
        disc: u64,
        file: u8,
        reference: String,
        tracks: u8,
    },
    Track {
        disc: u64,
        track: Track,
    },
    Siblings {
        disc: u64,
        end: u32,
        selected: Option<u32>,
    },
    VerifiedSbi {
        disc: u64,
        sibling: u32,
        end: u64,
    },
    VerifiedRaw {
        disc: u64,
        file: u8,
        ordinal: u8,
        end: u64,
        logical: bool,
    },
    Rejected {
        unsupported: bool,
        message: String,
    },
}
