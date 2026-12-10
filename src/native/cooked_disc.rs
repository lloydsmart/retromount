//! Adopt a metadata-only optical product over the single admitted original.
use super::{intake::exchange, Binding, Session};
use crate::{
    core::{
        cd::{CdDisc, CdIndex, CdSectorFormat, CdTrack, CdTrackKind},
        content::{ContentId, DecodedDiscContent, LogicalDisc},
        source::SourceObject,
    },
    input::identity_resolution::Identified,
};
use retromount_protocol::native::{
    artifact::SectorFormat,
    contracts::View,
    intake::*,
    serving::{invalid, Mode, Offer, Reply, Request},
};
use std::io;

impl Session<'_> {
    pub(crate) fn cooked_decode(
        &self,
        object: &SourceObject,
        identified: &Identified,
        media: DiscMedia,
    ) -> io::Result<(Binding, DecodedDiscContent)> {
        // Exercise the actual grant, including its stability check. A replayable
        // ZIP member cannot satisfy this precondition even with a strict pin.
        object.content.open_random_access().map_err(|e| {
            io::Error::new(
                e.kind(),
                format!(
                    "decoder for {}@{}: {e}",
                    identified.identity.id, identified.identity.major
                ),
            )
        })?;
        let (binding, exec) =
            self.resolve_decoder(object, identified, View::CookedDisc { media })?;
        let facts = &exec.authority.facts;
        let original = Offer {
            length: facts.length,
            mode: facts.access,
        };
        let disc = identified
            .decode_with(&binding.operation.id, |identity| {
                match exchange(
                    &exec.operation,
                    Request::DecodeCookedDisc {
                        operation: binding.operation.id.clone(),
                        identity: identity.clone(),
                        media,
                        name: object.name.clone(),
                        original: original.clone(),
                    },
                )? {
                    Reply::DecodedCookedDisc { disc } => adopt(object, media, &original, disc),
                    Reply::CookedRejected { reason } => Err(match reason {
                        CookedRejection::Empty => io::Error::new(
                            io::ErrorKind::InvalidData,
                            "ISO image must not be empty",
                        ),
                        CookedRejection::PartialSector => io::Error::new(
                            io::ErrorKind::InvalidData,
                            "ISO size must contain whole 2048-byte sectors",
                        ),
                        CookedRejection::RequiresRandomAccess => io::Error::new(
                            io::ErrorKind::Unsupported,
                            "input does not provide efficient random access",
                        ),
                    }),
                    _ => Err(invalid()),
                }
            })
            .map_err(|e| io::Error::new(e.source.kind(), e))?;
        Ok((binding, disc))
    }
}

fn adopt(
    object: &SourceObject,
    media: DiscMedia,
    original: &Offer,
    disc: CookedDisc,
) -> io::Result<DecodedDiscContent> {
    let backing = disc.backing;
    if original.mode != Mode::RandomAccess
        || backing.mode != original.mode
        || backing.offer != 0
        || backing.offset != 0
        || backing.length != original.length
        || disc.media != media
        || disc.sector_size != 2048
        || disc.sector_count == 0
        || disc.sector_count.checked_mul(u64::from(disc.sector_size)) != Some(original.length)
        || disc.id != object.name
        || disc.title.len() > MAX_NAME
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid cooked disc metadata, geometry or original extent",
        ));
    }
    let handle = &object.content.handle;
    let cd_disc = match (media, disc.track) {
        (DiscMedia::Dvd, None) => None,
        (DiscMedia::Cd, Some(track))
            if track.number == 1
                && track.index == (1, 0)
                && track.sector_count == disc.sector_count
                && matches!(track.sector_format, SectorFormat::Mode1_2048) =>
        {
            Some(CdDisc {
                tracks: vec![CdTrack {
                    number: track.number,
                    kind: CdTrackKind::Data,
                    sector_format: CdSectorFormat::Mode1_2048,
                    sector_count: track.sector_count,
                    source: object.source.clone(),
                    source_offset: 0,
                    encoded_content: handle.clone(),
                    logical_content: Some(handle.clone()),
                    indexes: vec![CdIndex {
                        number: track.index.0,
                        sector: track.index.1,
                    }],
                    file_backed_pregap_sectors: 0,
                    declared_pregap_sectors: 0,
                    subchannel_content: None,
                    subchannel_format: None,
                }],
                sbi: None,
            })
        }
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "inconsistent cooked disc track",
            ))
        }
    };
    let logical_disc = match &cd_disc {
        Some(cd) => cd
            .logical_disc()
            .map_err(|reason| io::Error::new(io::ErrorKind::InvalidData, reason))?,
        None => LogicalDisc {
            sector_compatibility: crate::core::content::SectorCompatibility::ByLayout,
            media,
            sector_size: disc.sector_size,
            sector_count: disc.sector_count,
            content: handle.clone(),
        },
    };
    Ok(DecodedDiscContent {
        original: Some(object.content.clone()),
        native_chd: None,
        id: ContentId::new(disc.id),
        source: object.source.clone(),
        title: disc.title,
        disc_number: disc.disc_number,
        consumed_sources: Vec::new(),
        cd_disc,
        logical_disc: Some(logical_disc),
    })
}
