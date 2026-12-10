//! Bind the entire admitted original only after validating one decoder's optical result.
use super::{
    cue_disc::sidecar,
    remote::optical::{chd_projection, Inspection},
    Binding, BoundOperation, Session,
};
use crate::{
    core::{
        cd::*,
        content::*,
        content_broker::{Access, OwnedAccount},
        reader_handle::ReaderHandle,
        source::SourceObject,
    },
    input::{disc_name::parse_disc_info_from_name, identity_resolution::Identified},
};
use retromount_protocol::native::{
    artifact::SectorFormat,
    contracts::{Contract, InputFormatId, View},
    optical::{Action, ChdMedia, ChdProjection, ChdTrack, Result as Outcome, Subchannel},
    serving::{invalid, Offer},
    source::NativePath,
};
use std::{io, path::Path, sync::Arc};

impl Session<'_> {
    pub(crate) fn chd_decode(
        &self,
        object: &SourceObject,
        id: &Identified,
    ) -> io::Result<(Binding, DecodedDiscContent)> {
        let (binding, exec) = self
            .resolve_decoder(object, id, View::DecodedChd {})
            .map_err(|e| {
                if object.content.mode() != Access::RandomAccess {
                    io::Error::new(
                        io::ErrorKind::Unsupported,
                        format!("{e}: CHD requires efficient random access"),
                    )
                } else {
                    e
                }
            })?;
        let preparation = object.namespace.preparation()?.ok_or_else(invalid)?;
        let decoder = Decoder {
            op: &exec.operation,
            object,
            account: &preparation.account,
        };
        let content = id
            .decode_with(&binding.operation.id, |identity| decoder.decode(identity))
            .map_err(|e| io::Error::new(e.source.kind(), e))?;
        Ok((binding, content))
    }
}

struct Decoder<'a> {
    op: &'a BoundOperation,
    object: &'a SourceObject,
    account: &'a OwnedAccount,
}
impl Decoder<'_> {
    fn projection(&self, geometry: ChdProjection) -> io::Result<ReaderHandle> {
        let handle = chd_projection(self.op, &self.object.content.handle, geometry)?;
        Ok(self
            .account
            .register(
                handle,
                geometry.length().ok_or_else(invalid)?,
                Access::RandomAccess,
            )?
            .handle)
    }

    fn tracks(&self, tracks: Vec<ChdTrack>, logical: u64) -> io::Result<Vec<CdTrack>> {
        let mut frame = 0;
        let mut previous = 0;
        let mut result = Vec::with_capacity(tracks.len());
        if tracks.is_empty() {
            return Err(invalid());
        }
        for t in tracks {
            if t.number > 99
                || t.number <= previous
                || t.file_pregap >= t.sectors
                || (t.file_pregap != 0 && t.declared_pregap != 0)
            {
                return Err(invalid());
            }
            previous = t.number;
            let next = t
                .next_frame(frame)
                .filter(|n| *n <= logical / 2448)
                .ok_or_else(invalid)?;
            let mut indexes = Vec::new();
            if t.file_pregap > 0 {
                indexes.push(CdIndex {
                    number: 0,
                    sector: 0,
                });
            }
            indexes.push(CdIndex {
                number: 1,
                sector: t.file_pregap,
            });
            let sectors = t.sectors;
            let format = t.format;
            let encoded_content = self.projection(ChdProjection::Track {
                frame,
                sectors,
                format,
            })?;
            let playable = sectors - t.file_pregap;
            let logical_content = if format == SectorFormat::Mode1_2048 {
                Some(encoded_content.slice(
                    t.file_pregap.checked_mul(2048).ok_or_else(invalid)?,
                    playable.checked_mul(2048).ok_or_else(invalid)?,
                )?)
            } else if let Some(geometry) = t.raw_geometry() {
                Some(self.projection(ChdProjection::RawLogical {
                    frame: frame.checked_add(t.file_pregap).ok_or_else(invalid)?,
                    sectors: playable,
                    mode: geometry.mode,
                })?)
            } else {
                None
            };
            result.push(CdTrack {
                number: t.number,
                sector_count: sectors,
                source: self.object.source.clone(),
                source_offset: 0,
                kind: if format == SectorFormat::Audio2352 {
                    CdTrackKind::Audio
                } else {
                    CdTrackKind::Data
                },
                sector_format: match format {
                    SectorFormat::Mode1_2048 => CdSectorFormat::Mode1_2048,
                    SectorFormat::Mode1_2352 => CdSectorFormat::Mode1_2352,
                    SectorFormat::Mode2_2352 => CdSectorFormat::Mode2_2352,
                    SectorFormat::Audio2352 => CdSectorFormat::Audio2352,
                },
                encoded_content,
                subchannel_format: t.subchannel.map(|s| match s {
                    Subchannel::Normal => CdSubchannelFormat::Normal,
                    Subchannel::Raw => CdSubchannelFormat::Raw,
                }),
                subchannel_content: t
                    .subchannel
                    .map(|_| self.projection(ChdProjection::Subchannel { frame, sectors }))
                    .transpose()?,
                logical_content,
                indexes,
                file_backed_pregap_sectors: t.file_pregap,
                declared_pregap_sectors: t.declared_pregap,
            });
            frame = next;
        }
        Ok(result)
    }

    fn decode(&self, identity: &Contract<InputFormatId>) -> io::Result<DecodedDiscContent> {
        let o = self.object;
        let path = o.namespace.member(o)?;
        let leaf = NativePath::encode(Path::new(path.file_name().ok_or_else(invalid)?));
        let original = Offer {
            length: o.content.size,
            mode: o.content.mode().into(),
        };
        let action = Action::InspectChd {
            operation: self.op.operation.id.clone(),
            identity: identity.clone(),
            original,
            leaf,
        };
        let (
            Some(parsed),
            Outcome::Chd {
                disc,
                original,
                unit,
                logical_bytes,
                media,
            },
        ) = Inspection::new(&o.content.handle, Access::RandomAccess)?
            .positioned(self.op, action)?
        else {
            return Err(invalid());
        };
        if parsed.id() != disc
            || original.offer != 0
            || original.offset != 0
            || original.length != o.content.size
            || original.mode != o.content.mode().into()
            || logical_bytes == 0
        {
            return Err(invalid());
        }
        let (cd_disc, logical_disc) = match media {
            ChdMedia::Dvd {} if unit == 2048 && logical_bytes.is_multiple_of(2048) => {
                let sectors = logical_bytes / 2048;
                (
                    None,
                    Some(LogicalDisc {
                        sector_compatibility: crate::core::content::SectorCompatibility::ByLayout,
                        media: DiscMedia::Dvd,
                        sector_size: unit,
                        sector_count: sectors,
                        content: self.projection(ChdProjection::Dvd { sectors })?,
                    }),
                )
            }
            ChdMedia::Cd { tracks } if unit == 2448 && logical_bytes.is_multiple_of(2448) => {
                let cd = CdDisc {
                    tracks: self.tracks(tracks, logical_bytes)?,
                    sbi: sidecar(self.op, o, disc)?,
                };
                let logical = cd.logical_disc().ok();
                (Some(cd), logical)
            }
            _ => return Err(invalid()),
        };
        let (title, disc_number) = parse_disc_info_from_name(
            Path::new(&o.name)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(&o.name),
        );
        let consumed_sources = cd_disc
            .as_ref()
            .and_then(|cd| cd.sbi.as_ref())
            .map(|s| vec![s.source.clone()])
            .unwrap_or_default();
        Ok(DecodedDiscContent {
            id: ContentId::new(o.name.clone()),
            source: o.source.clone(),
            title,
            disc_number,
            consumed_sources,
            cd_disc,
            logical_disc,
            original: Some(o.content.clone()),
            native_chd: Some(Arc::new(ValidatedChd::verified(o))),
        })
    }
}
