//! Adopt one decoder's canonical tracks against grants from the original referrer's namespace.
use super::{
    intake::exchange,
    remote::optical::{outcome, projection, Inspection, Parsed},
    Binding, BoundOperation, Session,
};
use crate::{
    core::{
        cd::*,
        content::{ContentId, DecodedDiscContent, DiscMedia, LogicalDisc},
        content_broker::Access,
        input_content::InputContent,
        reader_handle::ReaderHandle,
        source::SourceObject,
    },
    input::identity_resolution::Identified,
};
use retromount_protocol::native::{
    artifact::SectorFormat,
    contracts::View,
    intake::MAX_NAME,
    optical::{
        Action, Projection, RawMode, Result as Outcome, Track, MAX_TEXT, MAX_TRACKS,
        VALIDATION_SECTORS,
    },
    serving::{invalid, Offer, Request, MAX_READ},
    source::{NativePath, MAX_NAME_BYTES, MAX_OBJECTS, MAX_PAGE},
};
use std::{io, path::Path};

fn offer(content: &InputContent) -> Offer {
    Offer {
        length: content.size,
        mode: content.mode().into(),
    }
}
fn bad() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "invalid canonical CD track geometry or companion binding",
    )
}
struct Disc<'a> {
    parsed: Parsed,
    op: &'a BoundOperation,
    object: &'a SourceObject,
}
impl Disc<'_> {
    fn ask(&self, action: Action) -> io::Result<Outcome> {
        outcome(exchange(self.op, Request::Optical { action })?)
    }
    fn tracks(&self, files: u8) -> io::Result<Vec<CdTrack>> {
        let disc = self.parsed.id();
        let mut tracks: Vec<CdTrack> = vec![];
        for file in 0..files {
            let Outcome::Reference {
                disc: actual,
                file: selector,
                reference,
                tracks: count,
            } = self.ask(Action::Reference { disc, file })?
            else {
                return Err(bad());
            };
            if actual != disc
                || selector != file
                || reference.is_empty()
                || reference.len() > MAX_NAME
                || count == 0
                || tracks.len() + count as usize > MAX_TRACKS
            {
                return Err(bad());
            }
            let source = self
                .object
                .namespace
                .resolve(self.object, Path::new(&reference))
                .map_err(|e| {
                    io::Error::new(e.kind(), format!("CUE companion {reference:?}: {e}"))
                })?;
            if source.origin == self.object.origin {
                return Err(bad());
            }
            source.content.open_random_access().map_err(|e| {
                io::Error::new(
                    e.kind(),
                    format!(
                        "CUE track source '{}' requires efficient random access: {e}",
                        source.source
                    ),
                )
            })?;
            let mut end = None;
            for ordinal in 0..count {
                let Outcome::Track {
                    disc: actual,
                    track,
                } = self.ask(Action::Track {
                    disc,
                    file,
                    ordinal,
                    source: offer(&source.content),
                })?
                else {
                    return Err(bad());
                };
                if actual != disc
                    || track.ordinal != ordinal
                    || track.file != file
                    || tracks.last().is_some_and(|p| p.number >= track.number)
                    || end.is_some_and(|n| n != track.offset)
                {
                    return Err(bad());
                }
                let track = self.adopt(&source, track)?;
                if tracks.iter().any(|t| {
                    t.source == source.source
                        && t.sector_format.encoded_sector_size()
                            != track.sector_format.encoded_sector_size()
                }) {
                    return Err(bad());
                }
                end = track
                    .source_offset
                    .checked_add(track.encoded_len().ok_or_else(bad)?);
                tracks.push(track);
            }
            if end != Some(source.content.size) {
                return Err(bad());
            }
        }
        Ok(tracks)
    }
    fn adopt(&self, source: &SourceObject, t: Track) -> io::Result<CdTrack> {
        let format = match t.format {
            SectorFormat::Mode1_2048 => CdSectorFormat::Mode1_2048,
            SectorFormat::Mode1_2352 => CdSectorFormat::Mode1_2352,
            SectorFormat::Mode2_2352 => CdSectorFormat::Mode2_2352,
            SectorFormat::Audio2352 => CdSectorFormat::Audio2352,
        };
        let size = u64::from(format.encoded_sector_size());
        let length = t.sectors.checked_mul(size).ok_or_else(bad)?;
        if !(1..=99).contains(&t.number)
            || t.file_pregap >= t.sectors
            || t.file_pregap.checked_add(t.declared_pregap).is_none()
            || !t.offset.is_multiple_of(size)
            || !source.content.size.is_multiple_of(size)
            || t.offset
                .checked_add(length)
                .is_none_or(|e| e > source.content.size)
            || t.indexes.first().is_none_or(|i| i.1 != 0)
            || !t.indexes.contains(&(1, t.file_pregap))
            || t.indexes.iter().any(|&(i, n)| i > 99 || n >= t.sectors)
            || t.indexes
                .windows(2)
                .any(|w| w[0].0 >= w[1].0 || w[0].1 > w[1].1)
        {
            return Err(bad());
        }
        let encoded = source.content.handle.slice(t.offset, length)?;
        let playable = t.sectors - t.file_pregap;
        let logical = match format {
            CdSectorFormat::Audio2352 => None,
            CdSectorFormat::Mode1_2048 => {
                Some(encoded.slice(t.file_pregap * 2048, playable * 2048)?)
            }
            CdSectorFormat::Mode1_2352 | CdSectorFormat::Mode2_2352 => {
                let mode = if format == CdSectorFormat::Mode1_2352 {
                    RawMode::Mode1
                } else {
                    RawMode::Mode2
                };
                self.logical(
                    &encoded,
                    t.file,
                    t.ordinal,
                    Projection {
                        mode,
                        pregap: t.file_pregap,
                        playable,
                    },
                )?
            }
        };
        Ok(CdTrack {
            number: t.number,
            kind: if format == CdSectorFormat::Audio2352 {
                CdTrackKind::Audio
            } else {
                CdTrackKind::Data
            },
            sector_format: format,
            sector_count: t.sectors,
            source: source.source.clone(),
            source_offset: t.offset,
            encoded_content: encoded,
            logical_content: logical,
            subchannel_format: None,
            subchannel_content: None,
            indexes: t
                .indexes
                .into_iter()
                .map(|(number, sector)| CdIndex { number, sector })
                .collect(),
            declared_pregap_sectors: t.declared_pregap,
            file_backed_pregap_sectors: t.file_pregap,
        })
    }
    fn logical(
        &self,
        encoded: &ReaderHandle,
        file: u8,
        ordinal: u8,
        geometry: Projection,
    ) -> io::Result<Option<ReaderHandle>> {
        let scan = Inspection::new(encoded, Access::RandomAccess)?;
        let disc = self.parsed.id();
        let mut first = 0;
        let mut compatible = true;
        while first < geometry.playable {
            let sectors = (geometry.playable - first).min(VALIDATION_SECTORS);
            let action = Action::VerifyRaw {
                disc,
                file,
                ordinal,
                projection: geometry,
                first,
                sectors: sectors as u32,
            };
            let (
                _,
                Outcome::VerifiedRaw {
                    disc: d,
                    file: f,
                    ordinal: o,
                    end,
                    logical,
                },
            ) = scan.scan(
                self.op,
                action,
                (geometry.pregap + first) * 2352,
                sectors * 2352,
            )?
            else {
                return Err(bad());
            };
            if (d, f, o) != (disc, file, ordinal)
                || end != first + sectors
                || !logical && geometry.mode == RawMode::Mode1
            {
                return Err(bad());
            }
            compatible &= logical;
            first = end;
        }
        if !compatible {
            return Ok(None);
        }
        let preparation = self.object.namespace.preparation()?.ok_or_else(invalid)?;
        let handle = projection(self.op, encoded, geometry)?;
        Ok(Some(
            preparation
                .account
                .register(handle, geometry.playable * 2048, Access::RandomAccess)?
                .handle,
        ))
    }
}
pub(super) fn sidecar(
    op: &BoundOperation,
    object: &SourceObject,
    disc: u64,
) -> io::Result<Option<CdSbi>> {
    let names = object.namespace.siblings(object)?;
    if names.len() > MAX_OBJECTS {
        return Err(bad());
    }

    let mut total_bytes = 0;
    let mut offset = 0;
    let selected = loop {
        let mut page = vec![];
        let mut bytes = 0;
        for name in names[offset..].iter().take(MAX_PAGE) {
            let encoded = NativePath::encode(name);
            let n = encoded.encoded_len() + 4;
            if bytes + n + 512 > op.instance.limits.control_bytes as usize {
                break;
            }
            bytes += n;
            page.push(encoded);
        }
        let next = offset + page.len();
        let last = next == names.len();
        total_bytes += bytes;
        if (!last && next == offset) || total_bytes > MAX_NAME_BYTES * 2 + MAX_OBJECTS * 4 {
            return Err(bad());
        }
        let Outcome::Siblings {
            disc: d,
            end,
            selected,
        } = outcome(exchange(
            op,
            Request::Optical {
                action: Action::Siblings {
                    disc,
                    offset: offset as u32,
                    names: page,
                    last,
                },
            },
        )?)?
        else {
            return Err(bad());
        };
        if d != disc || end as usize != next || selected.is_some_and(|i| !last || i >= end) {
            return Err(bad());
        }
        if last {
            break selected;
        }
        offset = next;
    };
    let Some(sibling) = selected else {
        return Ok(None);
    };
    // A provider selects an ordinal, never a locator. Check that the selected
    // leaf is eligible even when a different in-scope sibling contains valid SBI.
    let member = object.namespace.member(object)?;
    let name = &names[sibling as usize];
    let stem = member
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or_else(bad)?;
    if !name
        .file_stem()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case(stem))
        || !name
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.eq_ignore_ascii_case("sbi"))
    {
        return Err(bad());
    }
    let side = object.namespace.sibling(object, &names[sibling as usize])?;
    if side.origin == object.origin {
        return Err(bad());
    }
    let scan = Inspection::new(&side.content.handle, side.content.mode())?;
    let source = offer(&side.content);
    let mut offset = 0;
    loop {
        let length = (source.length - offset).min(MAX_READ as u64);
        let action = Action::VerifySbi {
            disc,
            sibling,
            source: source.clone(),
            offset,
            length: length as u32,
        };
        let (
            _,
            Outcome::VerifiedSbi {
                disc: d,
                sibling: i,
                end,
            },
        ) = scan
            .scan(op, action, offset, length)
            .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", side.source)))?
        else {
            return Err(bad());
        };
        if (d, i) != (disc, sibling) || end != offset + length {
            return Err(bad());
        }
        offset = end;
        if end == source.length {
            break;
        }
    }
    Ok(Some(CdSbi {
        source: side.source,
        size: source.length,
        content: side.content.handle,
    }))
}

impl Session<'_> {
    pub(crate) fn cue_decode(
        &self,
        object: &SourceObject,
        id: &Identified,
        require_logical: bool,
    ) -> io::Result<(Binding, DecodedDiscContent)> {
        let (binding, exec) = self.resolve_decoder(object, id, View::DecodedCd {})?;
        let content = id
            .decode_with(&binding.operation.id, |identity| {
                decode(&exec.operation, object, identity, require_logical)
            })
            .map_err(|e| io::Error::new(e.source.kind(), e))?;
        Ok((binding, content))
    }
}

fn decode(
    op: &BoundOperation,
    object: &SourceObject,
    identity: &retromount_protocol::native::Contract<
        retromount_protocol::native::contracts::InputFormatId,
    >,
    require_logical: bool,
) -> io::Result<DecodedDiscContent> {
    if object.content.size > MAX_TEXT as u64 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "CUE text exceeds metadata limit",
        ));
    }
    let member = object.namespace.member(object)?;
    let leaf = NativePath::encode(Path::new(member.file_name().ok_or_else(invalid)?));
    let action = Action::Parse {
        operation: op.operation.id.clone(),
        identity: identity.clone(),
        original: offer(&object.content),
        name: object.name.clone(),
        leaf,
        require_logical,
    };
    let scan = Inspection::new(&object.content.handle, object.content.mode())?;
    let (
        Some(parsed),
        Outcome::Parsed {
            disc,
            original,
            files,
            search_siblings,
            title,
            disc_number,
        },
    ) = scan.scan(op, action, 0, object.content.size)?
    else {
        return Err(bad());
    };
    if disc != parsed.id()
        || original.offer != 0
        || original.offset != 0
        || original.length != object.content.size
        || original.mode != object.content.mode().into()
        || files == 0
        || files as usize > MAX_TRACKS
        || title.len() > MAX_NAME
    {
        return Err(bad());
    }
    let operation = Disc { parsed, op, object };
    let cd = CdDisc {
        tracks: operation.tracks(files)?,
        sbi: if search_siblings {
            sidecar(op, object, disc)?
        } else {
            None
        },
    };
    let logical_disc = cd.lossless_logical_track().map(|t| LogicalDisc {
        media: DiscMedia::Cd,
        sector_size: 2048,
        sector_count: t.sector_count - t.file_backed_pregap_sectors,
        content: t.logical_content.clone().unwrap(),
    });
    if require_logical && logical_disc.is_none() {
        return Err(io::Error::new(io::ErrorKind::Unsupported,"CUE/BIN disc contains mixed-mode, audio, Form 2, or multiple-track content without the required lossless 2048-byte ISO projection"));
    }
    let mut consumed_sources = vec![];
    for track in &cd.tracks {
        if !consumed_sources.contains(&track.source) {
            consumed_sources.push(track.source.clone());
        }
    }
    if let Some(s) = &cd.sbi {
        if consumed_sources.contains(&s.source) {
            return Err(bad());
        }
        consumed_sources.push(s.source.clone());
    }
    Ok(DecodedDiscContent {
        id: ContentId::new(object.name.clone()),
        title,
        disc_number,
        source: object.source.clone(),
        original: Some(object.content.clone()),
        cd_disc: Some(cd),
        native_chd: None,
        logical_disc,
        consumed_sources,
    })
}
