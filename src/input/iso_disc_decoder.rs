//! Compatibility entry point for callers that already have a source object.
use crate::{
    core::{
        content::{DecodedContent, DiscMedia},
        source::SourceObject,
        source_resolver::namespace::Preparation,
    },
    engine::components::{key, Composer},
    input::{decode::InputDecoder, identify::InputIdentity},
    native::catalogue::OpticalProduct,
};
use std::io;

#[derive(Debug, Clone, Copy)]
pub struct IsoDiscDecoder {
    media: DiscMedia,
}

impl IsoDiscDecoder {
    pub fn new(media: DiscMedia) -> Self {
        Self { media }
    }
}

impl InputDecoder for IsoDiscDecoder {
    fn supports(&self, identity: &InputIdentity) -> bool {
        matches!(identity, InputIdentity::IsoDisc)
    }

    fn decode(
        &self,
        object: &SourceObject,
        identity: &InputIdentity,
    ) -> io::Result<Vec<DecodedContent>> {
        if !self.supports(identity) {
            return Ok(vec![]);
        }
        let composer = Composer::default();
        let inventory = composer.inventory()?;
        let session = composer.session(&inventory, None)?;
        let mut input = object.clone();
        let preparation = Preparation::new()?;
        let needs_admission = input.content.handle.grant().is_none();
        if needs_admission {
            preparation.admit(&mut input)?;
        }
        let recognition = session.identify(&input, Some(&key("iso")?))?;
        let (binding, mut disc) = session
            .optical_decode(
                &input,
                &recognition.identified,
                Some(OpticalProduct::CookedDisc),
                Some(self.media),
            )?
            .ok_or_else(|| io::Error::other("missing required disc media"))?;
        if needs_admission {
            // The caller owns the returned disc after this preparation retires.
            // Publish one checked grant for all of its original-backed views.
            let mut publication = preparation.account.publication();
            let handle = publication.adopt(&input.content.handle, input.content.size)?;
            if let Some(original) = &mut disc.original {
                original.handle = handle.clone();
            }
            if let Some(logical) = &mut disc.logical_disc {
                logical.content = handle.clone();
            }
            if let Some(cd) = &mut disc.cd_disc {
                for track in &mut cd.tracks {
                    track.encoded_content = handle.clone();
                    track.logical_content = Some(handle.clone());
                }
            }
            publication.check_providers()?;
        }
        preparation.check_sources()?;
        for required in recognition.bindings.iter().chain([&binding]) {
            session.check_binding(required)?;
        }
        Ok(vec![DecodedContent::Disc(disc)])
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::cd::{CdIndex, CdSectorFormat, CdTrackKind};
    use std::{fs, path::Path};
    const ISO_SECTOR_SIZE: u32 = 2048;

    use crate::input::file_source::FileInputSource;
    use crate::input::source::InputSource;

    fn object_for(path: &Path, name: &str) -> SourceObject {
        let mut object = FileInputSource::new(path).enumerate().unwrap().remove(0);
        object.name = name.to_string();
        object
    }

    #[test]
    fn decodes_with_the_explicit_media_hint() {
        let file = tempfile::NamedTempFile::new().unwrap();
        fs::write(file.path(), vec![0; ISO_SECTOR_SIZE as usize]).unwrap();
        let object = object_for(file.path(), "Game.iso");

        let decoded = IsoDiscDecoder::new(DiscMedia::Dvd)
            .decode(&object, &InputIdentity::IsoDisc)
            .unwrap();
        let DecodedContent::Disc(disc) = &decoded[0] else {
            panic!("ISO should decode as a disc");
        };

        assert_eq!(
            disc.logical_disc.as_ref().map(|disc| disc.media),
            Some(DiscMedia::Dvd)
        );
        assert!(disc.cd_disc.is_none());
        let mut sector = [1; 2048];
        assert_eq!(
            disc.logical_disc
                .as_ref()
                .unwrap()
                .content
                .open()
                .unwrap()
                .read_at(0, &mut sector)
                .unwrap(),
            sector.len()
        );
        assert_eq!(sector, [0; 2048]);
    }

    #[test]
    fn decodes_cooked_cd_iso_as_one_mode1_2048_track() {
        let file = tempfile::NamedTempFile::new().unwrap();
        fs::write(file.path(), vec![0x5a; ISO_SECTOR_SIZE as usize * 2]).unwrap();
        let object = object_for(file.path(), "Game (Disc 2).iso");

        let decoded = IsoDiscDecoder::new(DiscMedia::Cd)
            .decode(&object, &InputIdentity::IsoDisc)
            .unwrap();
        let DecodedContent::Disc(disc) = &decoded[0] else {
            panic!("ISO should decode as a disc");
        };
        let cd = disc
            .cd_disc
            .as_ref()
            .expect("CD hint should retain CD semantics");

        assert_eq!(disc.title, "Game");
        assert_eq!(disc.disc_number, 2);
        assert_eq!(cd.tracks.len(), 1);
        assert_eq!(cd.tracks[0].kind, CdTrackKind::Data);
        assert_eq!(cd.tracks[0].sector_format, CdSectorFormat::Mode1_2048);
        assert_eq!(cd.tracks[0].sector_count, 2);
        assert_eq!(
            cd.tracks[0].indexes,
            vec![CdIndex {
                number: 1,
                sector: 0
            }]
        );
        assert_eq!(
            cd.tracks[0].encoded_content,
            disc.logical_disc.as_ref().unwrap().content
        );
    }
}
