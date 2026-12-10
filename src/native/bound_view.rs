//! Derive eligibility facts from canonical content and its live broker grants.
use crate::core::{
    cd::{CdDisc, CdSectorFormat, CdTrackKind},
    content::LogicalDisc,
    input_content::InputContent,
    reader_handle::ReaderHandle,
};
use crate::output::plan::ContentArtifact;
use retromount_protocol::native::artifact::{
    ExtentRole, SectorFormat, MAX_REFERENCES, MAX_REFERENCE_BYTES,
};
use retromount_protocol::native::{contracts::View, serving::Mode};
use serde::Serialize;
use std::num::NonZeroU32;

pub enum BoundInput<'a> {
    Collection,
    Archive(
        retromount_protocol::native::Contract<retromount_protocol::native::contracts::ContainerId>,
        &'a InputContent,
    ),
    Bytes(&'a InputContent),
    OrderedPrimaries(&'a [String]),
    Identified {
        recognition: &'a crate::input::identity_resolution::Identified,
        content: &'a InputContent,
    },
    Disc(&'a ContentArtifact),
}

#[derive(Clone, Debug, Serialize)]
pub struct BoundView {
    pub view: View,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sector_compatibility: Option<crate::core::content::SectorCompatibility>,
    pub length: u64,
    pub access: Mode,
    pub sbi: bool,
    pub subchannel: bool,
}

pub(crate) struct Authority {
    pub facts: BoundView,
    pub extents: Vec<(ExtentRole, InputContent)>,
    pub references: Vec<String>,
}
type Extents = Vec<(ExtentRole, InputContent)>;

fn extent(
    extents: &mut Extents,
    role: ExtentRole,
    handle: &ReaderHandle,
    expected: u64,
) -> Result<Mode, String> {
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
    extents.push((
        role,
        InputContent::with_mode(expected, info.policy.access, handle.clone()),
    ));
    Ok(info.policy.access.into())
}

fn original_extent(extents: &mut Extents, input: &InputContent) -> Result<Mode, String> {
    let access = extent(extents, ExtentRole::Content {}, &input.handle, input.size)?;
    if access != input.mode().into() {
        return Err("canonical access differs from broker grant".into());
    }
    Ok(access)
}

fn logical(extents: &mut Extents, disc: &LogicalDisc) -> Result<BoundView, String> {
    let sector_size = NonZeroU32::new(disc.sector_size).ok_or("zero logical sector size")?;
    let length = disc
        .byte_len()
        .filter(|&n| n > 0)
        .ok_or("empty or overflowing logical sector extent")?;
    Ok(BoundView {
        sector_compatibility: Some(disc.sector_compatibility),
        view: View::LogicalSectors { sector_size },
        length,
        access: extent(extents, ExtentRole::Content {}, &disc.content, length)?,
        sbi: false,
        subchannel: false,
    })
}

fn tracks(extents: &mut Extents, disc: &CdDisc) -> Result<BoundView, String> {
    if disc.tracks.is_empty() {
        return Err("empty track view".into());
    }
    let mut facts = BoundView {
        sector_compatibility: None,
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
            || track.indexes.iter().any(|i| i.number > 99)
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
        let sector_format = match track.sector_format {
            CdSectorFormat::Mode1_2048 => SectorFormat::Mode1_2048,
            CdSectorFormat::Mode1_2352 => SectorFormat::Mode1_2352,
            CdSectorFormat::Mode2_2352 => SectorFormat::Mode2_2352,
            CdSectorFormat::Audio2352 => SectorFormat::Audio2352,
        };
        let role = ExtentRole::Track {
            number: track.number,
            sector_format,
            sectors: track.sector_count,
            indexes: track.indexes.iter().map(|i| (i.number, i.sector)).collect(),
            file_pregap: track.file_backed_pregap_sectors,
            declared_pregap: track.declared_pregap_sectors,
        };
        facts.access = facts
            .access
            .min(extent(extents, role, &track.encoded_content, n)?);
        facts.length = facts
            .length
            .checked_add(n)
            .ok_or("combined track length overflow")?;
        match (&track.subchannel_content, track.subchannel_format) {
            (Some(h), Some(format)) => {
                facts.subchannel = true;
                facts.access = facts.access.min(extent(
                    extents,
                    ExtentRole::Subchannel {
                        track: track.number,
                        raw: format == crate::core::cd::CdSubchannelFormat::Raw,
                    },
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
        self.validate().map(|input| input.facts)
    }

    pub(crate) fn validate(&self) -> Result<Authority, String> {
        let mut extents = vec![];
        let mut references = vec![];
        let (mut facts, sbi) = match self {
            Self::Archive(contract, content) => {
                let mut authority = Self::Bytes(content).validate()?;
                authority.facts.view = View::Archive {
                    contract: Box::new(contract.clone()),
                };
                return Ok(authority);
            }
            Self::Collection => (
                BoundView {
                    sector_compatibility: None,
                    view: View::Collection {},
                    length: 0,
                    access: Mode::Sequential,
                    sbi: false,
                    subchannel: false,
                },
                None,
            ),
            Self::Identified {
                recognition,
                content,
            } => {
                let mut authority = Self::Bytes(content).validate()?;
                authority.facts.view = View::Identified {
                    format: recognition.identity.clone(),
                };
                return Ok(authority);
            }
            Self::OrderedPrimaries(paths) => {
                if paths.is_empty()
                    || paths.len() > MAX_REFERENCES
                    || paths.iter().map(|p| p.len()).sum::<usize>() > MAX_REFERENCE_BYTES
                {
                    return Err(
                        "ordered primary references exceed contract bounds or are empty".into(),
                    );
                }
                references = paths.to_vec();
                (
                    BoundView {
                        sector_compatibility: None,
                        view: View::OrderedPrimaries {},
                        length: paths.len() as u64,
                        access: Mode::RandomAccess,
                        sbi: false,
                        subchannel: false,
                    },
                    None,
                )
            }
            Self::Bytes(input) => (
                BoundView {
                    sector_compatibility: None,
                    view: View::Bytes {},
                    length: input.size,
                    access: original_extent(&mut extents, input)?,
                    sbi: false,
                    subchannel: false,
                },
                None,
            ),
            Self::Disc(ContentArtifact::LogicalDisc(d)) => (logical(&mut extents, d)?, None),
            Self::Disc(ContentArtifact::CdDisc(d)) => (tracks(&mut extents, d)?, d.sbi.as_ref()),
            Self::Disc(ContentArtifact::NativeChd { binding, sbi }) => {
                let original = binding.content();
                (
                    BoundView {
                        sector_compatibility: None,
                        view: View::NativeChd {},
                        length: original.size,
                        access: original_extent(&mut extents, original)?,
                        sbi: false,
                        subchannel: false,
                    },
                    sbi.as_ref(),
                )
            }
        };
        if let Some(aux) = sbi {
            facts.sbi = true;
            facts.access = facts.access.min(extent(
                &mut extents,
                ExtentRole::Sbi {},
                &aux.content,
                aux.size,
            )?);
        }
        Ok(Authority {
            facts,
            extents,
            references,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{
        cd::{CdIndex, CdSbi, CdSubchannelFormat, CdTrack},
        content_broker::{Access, ContentBroker, GrantPolicy},
        source::SourceRef,
    };
    #[test]
    fn full_track_view_preserves_all_199_offers_and_geometry() {
        let broker = ContentBroker::default();
        let r = broker.recipient().unwrap();
        let bind = |length| {
            let id = broker
                .register_generated(
                    r.id(),
                    &vec![0; length],
                    GrantPolicy {
                        access: Access::Replay,
                        open: true,
                        derive: true,
                        delegate: true,
                    },
                )
                .unwrap();
            broker.input_content(r.id(), id).unwrap().handle
        };
        let audio = bind(2352);
        let sub = bind(96);
        let disc = ContentArtifact::CdDisc(CdDisc {
            tracks: (1..=99)
                .map(|number| CdTrack {
                    number,
                    kind: CdTrackKind::Audio,
                    sector_format: CdSectorFormat::Audio2352,
                    sector_count: 1,
                    source: SourceRef::new("display"),
                    source_offset: 123,
                    encoded_content: audio.clone(),
                    logical_content: None,
                    subchannel_content: Some(sub.clone()),
                    subchannel_format: Some(CdSubchannelFormat::Raw),
                    indexes: vec![CdIndex {
                        number: 1,
                        sector: 0,
                    }],
                    file_backed_pregap_sectors: 0,
                    declared_pregap_sectors: 2,
                })
                .collect(),
            sbi: Some(CdSbi {
                source: SourceRef::new("display"),
                size: 4,
                content: bind(4),
            }),
        });
        let input = BoundInput::Disc(&disc).validate().unwrap();
        assert_eq!(input.extents.len(), 199);
        assert_eq!(input.facts.length, 99 * 2352);
        assert!(matches!(
            input.extents[196].0,
            ExtentRole::Track {
                number: 99,
                declared_pregap: 2,
                ..
            }
        ));
        assert!(matches!(
            input.extents[197].0,
            ExtentRole::Subchannel {
                track: 99,
                raw: true
            }
        ));
        assert!(matches!(input.extents[198].0, ExtentRole::Sbi {}));
    }
}
