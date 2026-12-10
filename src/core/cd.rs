use crate::core::content::{DiscMedia, LogicalDisc, SectorCompatibility};
use crate::core::content_broker::Access;
use serde::Serialize;

use crate::core::reader_handle::ReaderHandle;
use crate::core::source::SourceRef;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum CdTrackKind {
    Data,
    Audio,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum CdSectorFormat {
    Mode1_2048,
    Mode1_2352,
    Mode2_2352,
    Audio2352,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum CdSubchannelFormat {
    Normal,
    Raw,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CdSbi {
    pub source: SourceRef,
    pub size: u64,
    pub content: ReaderHandle,
}

impl CdSectorFormat {
    pub fn encoded_sector_size(self) -> u32 {
        match self {
            Self::Mode1_2048 => 2048,
            Self::Mode1_2352 | Self::Mode2_2352 | Self::Audio2352 => 2352,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CdIndex {
    pub number: u8,
    pub sector: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(remote = "Self")]
pub struct CdTrack {
    pub number: u8,
    pub kind: CdTrackKind,
    pub sector_format: CdSectorFormat,
    /// Number of encoded sectors in the preserved track extent. The extent
    /// includes file-backed INDEX 00 content.
    pub sector_count: u64,
    pub source: SourceRef,
    /// Original BIN byte offset of the earliest preserved index. CHD frames
    /// are decoded projections and carry no compressed-file byte offset (zero).
    pub source_offset: u64,
    /// Zero-based view of exactly the preserved sectors, including INDEX 00.
    pub encoded_content: ReaderHandle,
    pub logical_content: Option<ReaderHandle>,
    pub subchannel_content: Option<ReaderHandle>,
    pub subchannel_format: Option<CdSubchannelFormat>,
    /// Index positions relative to the beginning of the preserved extent.
    pub indexes: Vec<CdIndex>,
    /// File-backed sectors between INDEX 00 and INDEX 01.
    pub file_backed_pregap_sectors: u64,
    /// Synthetic pregap declared with the CUE PREGAP directive.
    pub declared_pregap_sectors: u64,
}

impl Serialize for CdTrack {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Description<'a> {
            #[serde(flatten, with = "CdTrack")]
            track: &'a CdTrack,
            logical_compatibility: Option<SectorCompatibility>,
        }
        Description {
            track: self,
            logical_compatibility: self.logical_compatibility(),
        }
        .serialize(serializer)
    }
}

impl CdTrack {
    pub fn logical_compatibility(&self) -> Option<SectorCompatibility> {
        self.logical_content.as_ref()?;
        match self.sector_format {
            CdSectorFormat::Mode1_2048 => Some(SectorCompatibility::ByLayout),
            CdSectorFormat::Mode1_2352 | CdSectorFormat::Mode2_2352 => {
                Some(SectorCompatibility::CheckOnRead)
            }
            CdSectorFormat::Audio2352 => None,
        }
    }

    pub fn encoded_len(&self) -> Option<u64> {
        u64::from(self.sector_format.encoded_sector_size()).checked_mul(self.sector_count)
    }

    pub fn index_one_sector(&self) -> Option<u64> {
        self.indexes
            .iter()
            .find(|index| index.number == 1)
            .map(|index| index.sector)
    }

    pub fn playable_sector_count(&self) -> Option<u64> {
        self.sector_count.checked_sub(self.index_one_sector()?)
    }

    pub fn total_pregap_sectors(&self) -> Option<u64> {
        self.file_backed_pregap_sectors
            .checked_add(self.declared_pregap_sectors)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CdDisc {
    pub tracks: Vec<CdTrack>,
    pub sbi: Option<CdSbi>,
}

impl CdDisc {
    fn iso_track(&self) -> Result<(&CdTrack, &ReaderHandle), &'static str> {
        let [track] = self.tracks.as_slice() else {
            return Err("ISO requires exactly one data track");
        };
        if track.kind != CdTrackKind::Data || track.sector_format == CdSectorFormat::Audio2352 {
            return Err("audio has no logical data sectors");
        }
        if track.number != 1 {
            return Err("ISO cannot preserve the track number");
        }
        if track.file_backed_pregap_sectors != 0 {
            return Err("ISO would discard file-backed pregap sectors");
        }
        if track.declared_pregap_sectors != 0 {
            return Err("ISO cannot preserve a declared pregap");
        }
        match track.indexes.as_slice() {
            [CdIndex {
                number: 1,
                sector: 0,
            }]
            | [CdIndex {
                number: 0,
                sector: 0,
            }, CdIndex {
                number: 1,
                sector: 0,
            }] => (),
            _ => return Err("ISO cannot preserve these track indexes"),
        }
        if self.sbi.is_some() {
            return Err("ISO cannot preserve SBI");
        }
        if track.subchannel_content.is_some() || track.subchannel_format.is_some() {
            return Err("ISO cannot preserve embedded subchannels");
        }
        let content = track
            .logical_content
            .as_ref()
            .ok_or("track lacks a logical user-data binding")?;
        let length = track
            .sector_count
            .checked_mul(2048)
            .filter(|n| *n > 0)
            .ok_or("empty or overflowing logical extent")?;
        for (handle, expected) in [
            (&track.encoded_content, track.encoded_len()),
            (content, Some(length)),
        ] {
            let actual = if let Some(grant) = handle.grant() {
                let (caller, id) = grant.credentials();
                let info = caller.describe(id).map_err(|_| "unavailable track grant")?;
                if !info.policy.open || info.policy.access != Access::RandomAccess {
                    return Err("ISO requires efficient random access");
                }
                info.length
            } else {
                // Standalone canonical callers can supply a local positioned Reader.
                handle.open().map_err(|_| "unavailable track reader")?.len()
            };
            if Some(actual) != expected {
                return Err("track geometry differs from its authoritative extent");
            }
        }
        Ok((track, content))
    }

    pub fn lossless_logical_track(&self) -> Option<&CdTrack> {
        self.iso_track()
            .ok()
            .map(|(track, _)| track)
            .filter(|track| track.logical_compatibility() == Some(SectorCompatibility::ByLayout))
    }

    pub fn logical_disc(&self) -> Result<LogicalDisc, &'static str> {
        let (track, content) = self.iso_track()?;
        Ok(LogicalDisc {
            sector_compatibility: track
                .logical_compatibility()
                .ok_or("track lacks a logical sector layout")?,
            media: DiscMedia::Cd,
            sector_size: 2048,
            sector_count: track.sector_count,
            content: content.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::readers::inline_reader::InlineReader;

    fn handle(id: &str) -> ReaderHandle {
        let size = if id == "encoded" { 23520 } else { 20480 };
        ReaderHandle::new(id.to_string(), move || {
            Ok(Box::new(InlineReader::new(vec![0; size])))
        })
    }

    #[test]
    fn exposes_only_single_logical_data_tracks_to_opl() {
        let data = CdTrack {
            number: 1,
            kind: CdTrackKind::Data,
            sector_format: CdSectorFormat::Mode1_2352,
            sector_count: 10,
            source: SourceRef::new("file:game.bin"),
            source_offset: 0,
            encoded_content: handle("encoded"),
            logical_content: Some(handle("logical")),
            subchannel_content: None,
            subchannel_format: None,
            indexes: vec![CdIndex {
                number: 1,
                sector: 0,
            }],
            file_backed_pregap_sectors: 0,
            declared_pregap_sectors: 0,
        };
        let mut disc = CdDisc {
            tracks: vec![data.clone()],
            sbi: None,
        };
        disc.tracks[0].indexes.insert(
            0,
            CdIndex {
                number: 0,
                sector: 0,
            },
        );
        let logical = disc.logical_disc().unwrap();
        assert_eq!(
            logical.sector_compatibility,
            SectorCompatibility::CheckOnRead
        );
        assert_eq!(logical.byte_len(), Some(20480));
        assert_eq!(logical.content.id(), "logical");
        disc.tracks[0].sector_count = 9;
        assert!(disc.logical_disc().unwrap_err().contains("extent"));
        disc.tracks[0].sector_count = u64::MAX;
        assert!(disc.logical_disc().unwrap_err().contains("overflow"));
        disc.tracks[0].sector_count = 10;
        disc.tracks[0].logical_content = Some(handle("encoded"));
        assert!(disc.logical_disc().unwrap_err().contains("extent"));
        let audio = CdTrack {
            number: 2,
            kind: CdTrackKind::Audio,
            sector_format: CdSectorFormat::Audio2352,
            logical_content: None,
            subchannel_content: None,
            subchannel_format: None,
            ..data.clone()
        };

        assert!(CdDisc {
            tracks: vec![data.clone()],
            sbi: None,
        }
        .lossless_logical_track()
        .is_none());
        assert!(CdDisc {
            tracks: vec![data.clone(), audio],
            sbi: None,
        }
        .lossless_logical_track()
        .is_none());
        assert!(CdDisc {
            tracks: vec![],
            sbi: None,
        }
        .lossless_logical_track()
        .is_none());
    }

    #[test]
    fn reports_playable_and_pregap_sector_counts() {
        let track = CdTrack {
            number: 2,
            kind: CdTrackKind::Audio,
            sector_format: CdSectorFormat::Audio2352,
            sector_count: 12,
            source: SourceRef::new("file:game.bin"),
            source_offset: 2352,
            encoded_content: handle("encoded"),
            logical_content: None,
            subchannel_content: None,
            subchannel_format: None,
            indexes: vec![
                CdIndex {
                    number: 0,
                    sector: 0,
                },
                CdIndex {
                    number: 1,
                    sector: 2,
                },
            ],
            file_backed_pregap_sectors: 2,
            declared_pregap_sectors: 3,
        };

        assert_eq!(track.playable_sector_count(), Some(10));
        assert_eq!(track.total_pregap_sectors(), Some(5));
        assert_eq!(track.encoded_len(), Some(12 * 2352));
    }
}
