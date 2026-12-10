//! Compatibility entry point for callers that already have a source object.
use crate::{
    core::{
        content::DecodedContent, source::SourceObject, source_resolver::namespace::Preparation,
    },
    engine::components::{key, Composer},
    input::{decode::InputDecoder, identify::InputIdentity},
};
use std::io;

#[derive(Debug, Clone, Copy, Default)]
pub struct CueDiscDecoder {
    require_logical: bool,
}

impl CueDiscDecoder {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn with_logical_projection(require_logical: bool) -> Self {
        Self { require_logical }
    }
}

impl InputDecoder for CueDiscDecoder {
    fn supports(&self, identity: &InputIdentity) -> bool {
        matches!(identity, InputIdentity::DiscImage)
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
        let recognition = session.identify(&input, Some(&key("cue")?))?;
        let (binding, mut disc) =
            session.cue_decode(&input, &recognition.identified, self.require_logical)?;
        if needs_admission {
            let mut publication = preparation.account.publication();
            if let Some(original) = &mut disc.original {
                original.handle = publication.adopt(&original.handle, original.size)?;
            }
            if let Some(cd) = &mut disc.cd_disc {
                for track in &mut cd.tracks {
                    track.encoded_content =
                        publication.adopt(&track.encoded_content, track.encoded_len().unwrap())?;
                    if let Some(handle) = &track.logical_content {
                        track.logical_content = Some(
                            publication
                                .adopt(handle, track.playable_sector_count().unwrap() * 2048)?,
                        );
                    }
                }
                if let Some(s) = &mut cd.sbi {
                    s.content = publication.adopt(&s.content, s.size)?;
                }
                if let Some(logical) = &mut disc.logical_disc {
                    logical.content = cd
                        .lossless_logical_track()
                        .unwrap()
                        .logical_content
                        .clone()
                        .unwrap();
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
    use std::fs;
    use std::io::Write;

    use super::*;
    use crate::core::{
        cd::{CdSectorFormat, CdTrackKind},
        content::DiscMedia,
    };
    use crate::input::file_source::FileInputSource;
    use crate::input::source::InputSource;
    use std::path::Path;

    const SYNC: [u8; 12] = [
        0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00,
    ];

    fn object_for(path: &Path) -> SourceObject {
        FileInputSource::new(path).enumerate().unwrap().remove(0)
    }

    fn mode1_sector(fill: u8) -> Vec<u8> {
        let mut sector = vec![0; 2352];
        sector[..SYNC.len()].copy_from_slice(&SYNC);
        sector[15] = 1;
        sector[16..16 + 2048].fill(fill);
        sector
    }

    fn mode2_sector(fill: u8, form2: bool) -> Vec<u8> {
        let mut sector = vec![0; 2352];
        sector[..SYNC.len()].copy_from_slice(&SYNC);
        sector[15] = 2;
        let submode = if form2 { 0x20 } else { 0 };
        sector[16..20].copy_from_slice(&[1, 2, submode, 4]);
        sector[20..24].copy_from_slice(&[1, 2, submode, 4]);
        sector[24..24 + if form2 { 2324 } else { 2048 }].fill(fill);
        sector
    }

    #[test]
    fn decodes_a_raw_single_track_as_a_live_logical_cd() {
        let directory = tempfile::tempdir().unwrap();
        let cue_path = directory.path().join("Game.cue");
        let bin_path = directory.path().join("Game.bin");
        fs::write(
            &cue_path,
            "FILE \"Game.bin\" BINARY\n  TRACK 01 MODE1/2352\n    INDEX 01 00:00:00\n",
        )
        .unwrap();
        let mut bin = fs::File::create(&bin_path).unwrap();
        bin.write_all(&mode1_sector(0x11)).unwrap();
        bin.write_all(&mode1_sector(0x22)).unwrap();

        let decoded = CueDiscDecoder::new()
            .decode(&object_for(&cue_path), &InputIdentity::DiscImage)
            .unwrap();
        let DecodedContent::Disc(disc) = &decoded[0] else {
            panic!("expected disc");
        };

        let cd = disc.cd_disc.as_ref().unwrap();
        assert_eq!(cd.tracks.len(), 1);
        assert_eq!(cd.tracks[0].sector_format, CdSectorFormat::Mode1_2352);
        assert_eq!(cd.tracks[0].sector_count, 2);
        let logical = disc.logical_disc.as_ref().unwrap();
        assert_eq!(logical.media, DiscMedia::Cd);
        let mut reader = logical.content.open().unwrap();
        let mut output = [0; 8];
        reader.read_at(2044, &mut output).unwrap();
        assert_eq!(&output, &[0x11, 0x11, 0x11, 0x11, 0x22, 0x22, 0x22, 0x22]);
    }

    #[test]
    fn preserves_mixed_mode_tracks_without_exposing_a_lossy_opl_view() {
        let directory = tempfile::tempdir().unwrap();
        let cue_path = directory.path().join("Mixed.cue");
        fs::write(
            &cue_path,
            concat!(
                "FILE \"data.bin\" BINARY\n",
                "  TRACK 01 MODE1/2048\n",
                "    INDEX 01 00:00:00\n",
                "FILE \"audio.bin\" BINARY\n",
                "  TRACK 02 AUDIO\n",
                "    PREGAP 00:02:00\n",
                "    INDEX 01 00:00:00\n",
            ),
        )
        .unwrap();
        fs::write(directory.path().join("data.bin"), vec![0x44; 4096]).unwrap();
        fs::write(directory.path().join("audio.bin"), vec![0x55; 2352]).unwrap();

        let decoded = CueDiscDecoder::new()
            .decode(&object_for(&cue_path), &InputIdentity::DiscImage)
            .unwrap();
        let DecodedContent::Disc(disc) = &decoded[0] else {
            panic!("expected disc");
        };
        let cd = disc.cd_disc.as_ref().unwrap();

        assert_eq!(cd.tracks.len(), 2);
        assert_eq!(cd.tracks[1].kind, CdTrackKind::Audio);
        assert_eq!(cd.tracks[1].file_backed_pregap_sectors, 0);
        assert_eq!(cd.tracks[1].declared_pregap_sectors, 150);
        assert_eq!(cd.tracks[1].total_pregap_sectors(), Some(150));
        assert!(disc.logical_disc.is_none());
    }

    #[test]
    fn maps_mode2_form1_and_preserves_form2_without_an_iso_projection() {
        for (form2, expected_projection) in [(false, true), (true, false)] {
            let directory = tempfile::tempdir().unwrap();
            let cue_path = directory.path().join("Mode2.cue");
            fs::write(
                &cue_path,
                "FILE \"Mode2.bin\" BINARY\n  TRACK 01 MODE2/2352\n    INDEX 01 00:00:00\n",
            )
            .unwrap();
            fs::write(
                directory.path().join("Mode2.bin"),
                mode2_sector(0x63, form2),
            )
            .unwrap();

            let decoded = CueDiscDecoder::new()
                .decode(&object_for(&cue_path), &InputIdentity::DiscImage)
                .unwrap();
            let DecodedContent::Disc(disc) = &decoded[0] else {
                panic!("expected disc");
            };

            assert_eq!(disc.logical_disc.is_some(), expected_projection);
            assert_eq!(
                disc.cd_disc.as_ref().unwrap().tracks[0]
                    .logical_content
                    .is_some(),
                expected_projection
            );
        }
    }

    #[test]
    fn derives_track_ranges_and_file_backed_pregaps_in_a_single_bin() {
        let directory = tempfile::tempdir().unwrap();
        let cue_path = directory.path().join("Mixed.cue");
        fs::write(
            &cue_path,
            concat!(
                "FILE \"Mixed.bin\" BINARY\n",
                "  TRACK 01 MODE1/2352\n",
                "    INDEX 01 00:00:00\n",
                "  TRACK 02 AUDIO\n",
                "    INDEX 00 00:00:01\n",
                "    INDEX 01 00:00:02\n",
            ),
        )
        .unwrap();
        let mut encoded = mode1_sector(0x41);
        encoded.extend(vec![0x52; 2352]);
        encoded.extend(vec![0x63; 2352]);
        fs::write(directory.path().join("Mixed.bin"), encoded).unwrap();

        let decoded = CueDiscDecoder::new()
            .decode(&object_for(&cue_path), &InputIdentity::DiscImage)
            .unwrap();
        let DecodedContent::Disc(disc) = &decoded[0] else {
            panic!("expected disc");
        };
        let tracks = &disc.cd_disc.as_ref().unwrap().tracks;

        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[0].sector_count, 1);
        assert_eq!(tracks[1].source_offset, 2352);
        let mut second = tracks[1].encoded_content.open().unwrap();
        assert_eq!(second.len(), 4704);
        let mut pair = [0; 2];
        assert_eq!(second.read_at(2351, &mut pair).unwrap(), 2);
        assert_eq!(pair, [0x52, 0x63]);
        assert_eq!(second.read_at(4704, &mut pair).unwrap(), 0);
        assert_eq!(tracks[1].sector_count, 2);
        assert_eq!(tracks[1].file_backed_pregap_sectors, 1);
        assert_eq!(tracks[1].declared_pregap_sectors, 0);
        assert_eq!(tracks[1].index_one_sector(), Some(1));
        assert_eq!(tracks[1].playable_sector_count(), Some(1));
        assert_eq!(tracks[0].source, tracks[1].source);
        assert!(disc.logical_disc.is_none());
    }
}
