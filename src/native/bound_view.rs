//! Derive eligibility facts from canonical content and its live broker grants.
use crate::core::{
    cd::{CdDisc, CdSectorFormat, CdTrackKind},
    content::LogicalDisc,
    input_content::InputContent,
    reader_handle::ReaderHandle,
};
use crate::output::plan::ContentArtifact;
use retromount_protocol::native::{contracts::View, serving::Mode};
use serde::Serialize;
use std::num::NonZeroU32;

pub enum BoundInput<'a> {
    Bytes(&'a InputContent),
    Identified {
        recognition: &'a crate::input::identity_resolution::Identified,
        content: &'a InputContent,
    },
    Disc(&'a ContentArtifact),
}

#[derive(Clone, Debug, Serialize)]
pub struct BoundView {
    pub view: View,
    pub length: u64,
    pub access: Mode,
    pub sbi: bool,
    pub subchannel: bool,
}

fn extent(handle: &ReaderHandle, expected: u64) -> Result<Mode, String> {
    let info = handle
        .grant()
        .ok_or("content lacks a host broker grant")?
        .describe_dependency()
        .map_err(|e| e.to_string())?;
    if info.length != expected {
        return Err(format!(
            "canonical extent {expected} differs from broker length {}",
            info.length
        ));
    }
    Ok(info.policy.access.into())
}

fn logical(disc: &LogicalDisc) -> Result<BoundView, String> {
    let sector_size = NonZeroU32::new(disc.sector_size).ok_or("zero logical sector size")?;
    let length = disc
        .byte_len()
        .filter(|&n| n > 0)
        .ok_or("empty or overflowing logical sector extent")?;
    Ok(BoundView {
        view: View::LogicalSectors { sector_size },
        length,
        access: extent(&disc.content, length)?,
        sbi: false,
        subchannel: false,
    })
}

fn tracks(disc: &CdDisc) -> Result<BoundView, String> {
    if disc.tracks.is_empty() {
        return Err("empty track view".into());
    }
    let mut facts = BoundView {
        view: View::CdTracks {},
        length: 0,
        access: Mode::RandomAccess,
        sbi: false,
        subchannel: false,
    };
    let mut previous = 0;
    for track in &disc.tracks {
        if track.number <= previous
            || track.number > 99
            || (track.kind == CdTrackKind::Audio)
                != (track.sector_format == CdSectorFormat::Audio2352)
            || track.index_one_sector() != Some(track.file_backed_pregap_sectors)
            || track.indexes.first().is_none_or(|i| i.sector != 0)
            || track.indexes.iter().any(|i| i.sector >= track.sector_count)
            || track
                .indexes
                .windows(2)
                .any(|p| p[0].number >= p[1].number || p[0].sector > p[1].sector)
        {
            return Err(format!(
                "invalid geometry or indexes on track {}",
                track.number
            ));
        }
        previous = track.number;
        let n = track.encoded_len().ok_or("encoded track length overflow")?;
        facts.access = facts.access.min(extent(&track.encoded_content, n)?);
        facts.length = facts
            .length
            .checked_add(n)
            .ok_or("combined track length overflow")?;
        match (&track.subchannel_content, track.subchannel_format) {
            (Some(h), Some(_)) => {
                facts.subchannel = true;
                facts.access = facts.access.min(extent(
                    h,
                    track
                        .sector_count
                        .checked_mul(96)
                        .ok_or("subchannel length overflow")?,
                )?);
            }
            (None, None) => {}
            _ => {
                return Err(format!(
                    "incomplete subchannel binding on track {}",
                    track.number
                ))
            }
        }
    }
    Ok(facts)
}

impl BoundInput<'_> {
    pub fn describe(&self) -> Result<BoundView, String> {
        let (mut facts, sbi) = match self {
            Self::Identified {
                recognition,
                content,
            } => {
                let mut facts = Self::Bytes(content).describe()?;
                facts.view = View::Identified {
                    format: recognition.identity.clone(),
                };
                return Ok(facts);
            }
            Self::Bytes(input) => (
                BoundView {
                    view: View::Bytes {},
                    length: input.size,
                    access: extent(&input.handle, input.size)?,
                    sbi: false,
                    subchannel: false,
                },
                None,
            ),
            Self::Disc(ContentArtifact::LogicalDisc(d)) => return logical(d),
            Self::Disc(ContentArtifact::CdDisc(d)) => (tracks(d)?, d.sbi.as_ref()),
            Self::Disc(ContentArtifact::NativeChd { binding, sbi }) => {
                let original = binding.content();
                (
                    BoundView {
                        view: View::NativeChd {},
                        length: original.size,
                        access: extent(&original.handle, original.size)?,
                        sbi: false,
                        subchannel: false,
                    },
                    sbi.as_ref(),
                )
            }
        };
        if let Some(aux) = sbi {
            facts.sbi = true;
            facts.access = facts.access.min(extent(&aux.content, aux.size)?);
        }
        Ok(facts)
    }
}
