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
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum RawMode {
    Mode1 = 1,
    Mode2 = 2,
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
    InspectChd {
        operation: String,
        identity: Contract<InputFormatId>,
        original: Offer,
        leaf: NativePath,
    },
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
    Chd {
        disc: u64,
        original: OriginalSlice,
        unit: u32,
        logical_bytes: u64,
        media: ChdMedia,
    },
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
    Rejected {
        unsupported: bool,
        message: String,
    },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ChdMedia {
    Dvd {},
    Cd {
        #[serde(deserialize_with = "super::artifact::bounded::<_, _, MAX_TRACKS>")]
        tracks: Vec<ChdTrack>,
    },
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Subchannel {
    Normal,
    Raw,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChdTrack {
    pub number: u8,
    pub format: SectorFormat,
    pub sectors: u64,
    pub file_pregap: u64,
    pub declared_pregap: u64,
    pub subchannel: Option<Subchannel>,
}

impl ChdTrack {
    pub fn next_frame(&self, start: u64) -> Option<u64> {
        self.sectors
            .checked_add(self.declared_pregap)?
            .checked_next_multiple_of(4)?
            .checked_add(start)
    }

    pub fn raw_geometry(&self) -> Option<Projection> {
        let mode = match self.format {
            SectorFormat::Mode1_2352 => RawMode::Mode1,
            SectorFormat::Mode2_2352 => RawMode::Mode2,
            _ => return None,
        };
        Some(Projection {
            mode,
            pregap: self.file_pregap,
            playable: self
                .sectors
                .checked_sub(self.file_pregap)
                .filter(|n| *n != 0)?,
        })
    }
}

/// Offsets in the decompressed CHD stream are distinct from source provenance.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ChdProjection {
    Dvd {
        sectors: u64,
    },
    Track {
        frame: u64,
        sectors: u64,
        format: SectorFormat,
    },
    /// First playable frame after file-backed pregap, and complete playable extent.
    RawLogical {
        frame: u64,
        sectors: u64,
        mode: RawMode,
    },
    Subchannel {
        frame: u64,
        sectors: u64,
    },
}
impl ChdProjection {
    /// First frame, count, stored stride, input offset in frame, exposed width.
    /// RawLogical starts at the sector header for validation before extracting payload.
    pub fn layout(self) -> (u64, u64, u64, u64, u64) {
        match self {
            Self::Dvd { sectors } => (0, sectors, 2048, 0, 2048),
            Self::Track {
                frame,
                sectors,
                format,
            } => (
                frame,
                sectors,
                2448,
                0,
                if matches!(format, SectorFormat::Mode1_2048) {
                    2048
                } else {
                    2352
                },
            ),
            Self::RawLogical { frame, sectors, .. } => (frame, sectors, 2448, 0, 2048),
            Self::Subchannel { frame, sectors } => (frame, sectors, 2448, 2352, 96),
        }
    }
    pub fn length(self) -> Option<u64> {
        let (frame, sectors, stride, _, width) = self.layout();
        frame.checked_add(sectors)?.checked_mul(stride)?;
        sectors.checked_mul(width).filter(|n| *n != 0)
    }
}
