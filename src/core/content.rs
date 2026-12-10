use crate::core::input_content::InputContent;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::sync::Arc;

use crate::core::cd::CdDisc;
use crate::core::reader_handle::ReaderHandle;
use crate::core::source::SourceRef;

pub use retromount_protocol::native::intake::DiscMedia;

/// How the decoder establishes compatibility with the 2048-byte sector layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SectorCompatibility {
    ByLayout,
    CheckOnRead,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LogicalDisc {
    pub sector_compatibility: SectorCompatibility,
    pub media: DiscMedia,
    pub sector_size: u32,
    pub sector_count: u64,
    pub content: ReaderHandle,
}

impl LogicalDisc {
    pub fn byte_len(&self) -> Option<u64> {
        u64::from(self.sector_size).checked_mul(self.sector_count)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum DecodedContentKind {
    Bytes,
    Rom,
    Disc,
    Text,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum NormalizedContentKind {
    Bytes,
    Game,
    Text,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all(deserialize = "snake_case"))]
pub enum Platform {
    Snes,
    Ps1,
    Ps2,
    Nes,
    Megadrive,
    Unknown,
    #[serde(untagged)]
    Catalogue(
        retromount_protocol::native::contracts::Contract<
            retromount_protocol::native::contracts::PlatformId,
        >,
    ),
}

impl Platform {
    pub fn catalogue_key(
        &self,
    ) -> retromount_protocol::native::contracts::Contract<
        retromount_protocol::native::contracts::PlatformId,
    > {
        if let Self::Catalogue(key) = self {
            return key.clone();
        }
        retromount_protocol::native::contracts::Contract {
            id: format!("retromount.{self}")
                .parse()
                .expect("standard platform ID"),
            major: std::num::NonZeroU16::MIN,
        }
    }
}

impl fmt::Display for Platform {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let value = match self {
            Self::Snes => "snes",
            Self::Ps1 => "ps1",
            Self::Ps2 => "ps2",
            Self::Nes => "nes",
            Self::Megadrive => "megadrive",
            Self::Unknown => "unknown",
            Self::Catalogue(key) => return write!(f, "{}", key.id),
        };

        write!(f, "{value}")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ContentId(pub Arc<str>);

impl ContentId {
    pub fn new(value: impl Into<Arc<str>>) -> Self {
        Self(value.into())
    }
}

impl fmt::Display for ContentId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

pub trait ContentMeta {
    fn id(&self) -> &ContentId;
    fn source(&self) -> &SourceRef;
    fn consumed_sources(&self) -> &[SourceRef];
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum DecodedContent {
    Bytes(BytesContent),
    Rom(DecodedRomContent),
    Disc(DecodedDiscContent),
    Text(TextContent),
}

impl DecodedContent {
    pub fn kind(&self) -> DecodedContentKind {
        match self {
            Self::Bytes(_) => DecodedContentKind::Bytes,
            Self::Rom(_) => DecodedContentKind::Rom,
            Self::Disc(_) => DecodedContentKind::Disc,
            Self::Text(_) => DecodedContentKind::Text,
        }
    }
}

impl ContentMeta for DecodedContent {
    fn id(&self) -> &ContentId {
        match self {
            Self::Bytes(v) => &v.id,
            Self::Rom(v) => &v.id,
            Self::Disc(v) => &v.id,
            Self::Text(v) => &v.id,
        }
    }

    fn source(&self) -> &SourceRef {
        match self {
            Self::Bytes(v) => &v.source,
            Self::Rom(v) => &v.source,
            Self::Disc(v) => &v.source,
            Self::Text(v) => &v.source,
        }
    }

    fn consumed_sources(&self) -> &[SourceRef] {
        match self {
            Self::Disc(v) => &v.consumed_sources,
            _ => &[],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum NormalizedContent {
    Bytes(BytesContent),
    Game(GameContent),
    Text(TextContent),
}

impl NormalizedContent {
    pub fn kind(&self) -> NormalizedContentKind {
        match self {
            Self::Bytes(_) => NormalizedContentKind::Bytes,
            Self::Game(_) => NormalizedContentKind::Game,
            Self::Text(_) => NormalizedContentKind::Text,
        }
    }
}

impl ContentMeta for NormalizedContent {
    fn id(&self) -> &ContentId {
        match self {
            Self::Bytes(v) => &v.id,
            Self::Game(v) => &v.id,
            Self::Text(v) => &v.id,
        }
    }

    fn source(&self) -> &SourceRef {
        match self {
            Self::Bytes(v) => &v.source,
            Self::Game(v) => &v.source,
            Self::Text(v) => &v.source,
        }
    }

    fn consumed_sources(&self) -> &[SourceRef] {
        match self {
            Self::Game(v) => &v.consumed_sources,
            _ => &[],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BytesContent {
    pub original: Option<InputContent>,
    pub id: ContentId,
    pub source: SourceRef,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DecodedRomContent {
    pub original: Option<InputContent>,
    pub id: ContentId,
    pub source: SourceRef,
    pub size: u64,
}

/// Complete original grant bound after selected-decoder and canonical media validation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ValidatedChd {
    origin: crate::core::source::SourceOrigin,
    content: InputContent,
}

impl ValidatedChd {
    pub(crate) fn verified(object: &crate::core::source::SourceObject) -> Self {
        Self {
            origin: object.origin.clone(),
            content: object.content.clone(),
        }
    }

    pub(crate) fn adopt(
        &self,
        publication: &mut crate::core::content_broker::Publication<'_>,
    ) -> std::io::Result<Self> {
        let mut result = self.clone();
        result.content.handle = publication.adopt(&self.content.handle, self.content.size)?;
        Ok(result)
    }

    pub fn origin(&self) -> &crate::core::source::SourceOrigin {
        &self.origin
    }

    pub fn content(&self) -> &InputContent {
        &self.content
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DecodedDiscContent {
    pub original: Option<InputContent>,
    pub native_chd: Option<Arc<ValidatedChd>>,
    pub id: ContentId,
    pub source: SourceRef,
    pub title: String,
    pub disc_number: u32,
    pub consumed_sources: Vec<SourceRef>,
    pub cd_disc: Option<CdDisc>,
    pub logical_disc: Option<LogicalDisc>,
}

impl DecodedDiscContent {
    /// Standalone decoder APIs publish the canonical views to their caller.
    /// Pipeline preparation delegates only the extents selected by presentation.
    pub(crate) fn publish_optical_views(
        &mut self,
        publication: &mut crate::core::content_broker::Publication<'_>,
    ) -> std::io::Result<()> {
        use std::io::{Error, ErrorKind};
        if let Some(cd) = &mut self.cd_disc {
            for track in &mut cd.tracks {
                let encoded = track.encoded_len().ok_or(ErrorKind::InvalidData)?;
                track.encoded_content = publication.adopt(&track.encoded_content, encoded)?;
                if let Some(content) = &track.logical_content {
                    let length = track
                        .playable_sector_count()
                        .and_then(|n| n.checked_mul(2048))
                        .ok_or(ErrorKind::InvalidData)?;
                    track.logical_content = Some(publication.adopt(content, length)?);
                }
                if let Some(content) = &track.subchannel_content {
                    let length = track
                        .sector_count
                        .checked_mul(96)
                        .ok_or(ErrorKind::InvalidData)?;
                    track.subchannel_content = Some(publication.adopt(content, length)?);
                }
            }
            if let Some(sbi) = &mut cd.sbi {
                sbi.content = publication.adopt(&sbi.content, sbi.size)?;
            }
            if self.logical_disc.is_some() {
                self.logical_disc = Some(
                    cd.logical_disc()
                        .map_err(|reason| Error::new(ErrorKind::InvalidData, reason))?,
                );
            }
        } else if let Some(dvd) = &mut self.logical_disc {
            let length = dvd.byte_len().ok_or(ErrorKind::InvalidData)?;
            dvd.content = publication.adopt(&dvd.content, length)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GameContent {
    pub original: Option<InputContent>,
    pub id: ContentId,
    pub source: SourceRef,
    pub title: String,
    pub platform: Platform,
    pub parts: Vec<GamePart>,
    pub consumed_sources: Vec<SourceRef>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum GamePart {
    Rom(RomPart),
    Disc(DiscPart),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RomPart {
    pub original: Option<InputContent>,
    pub source: SourceRef,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DiscPart {
    pub original: Option<InputContent>,
    pub native_chd: Option<Arc<ValidatedChd>>,
    pub source: SourceRef,
    pub disc_number: u32,
    pub consumed_sources: Vec<SourceRef>,
    pub cd_disc: Option<CdDisc>,
    pub logical_disc: Option<LogicalDisc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TextContent {
    pub original: Option<InputContent>,
    pub id: ContentId,
    pub source: SourceRef,
    pub size: u64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::source::SourceRef;

    #[test]
    fn returns_decoded_content_kind() {
        let content = DecodedContent::Rom(DecodedRomContent {
            original: None,
            id: ContentId::new("game"),
            source: SourceRef::new("src:game"),
            size: 123,
        });

        assert_eq!(content.kind(), DecodedContentKind::Rom);
        assert_eq!(content.id().to_string(), "game");
    }

    #[test]
    fn returns_normalized_content_kind() {
        let content = NormalizedContent::Game(GameContent {
            original: None,
            id: ContentId::new("game"),
            source: SourceRef::new("file:/roms/game.sfc"),
            title: "game".to_string(),
            platform: Platform::Snes,
            parts: vec![GamePart::Rom(RomPart {
                original: None,
                source: SourceRef::new("file:/roms/game.sfc"),
                size: 123,
            })],
            consumed_sources: vec![],
        });

        assert_eq!(content.kind(), NormalizedContentKind::Game);
        assert_eq!(content.id().to_string(), "game");
        assert_eq!(content.source().to_string(), "file:/roms/game.sfc");
    }

    #[test]
    fn formats_platform_as_expected() {
        assert_eq!(Platform::Snes.to_string(), "snes");
        assert_eq!(Platform::Ps1.to_string(), "ps1");
        assert_eq!(Platform::Ps2.to_string(), "ps2");
        assert_eq!(Platform::Nes.to_string(), "nes");
        assert_eq!(Platform::Megadrive.to_string(), "megadrive");
        assert_eq!(Platform::Unknown.to_string(), "unknown");
    }

    #[test]
    fn returns_decoded_content_metadata_via_trait() {
        let content = DecodedContent::Disc(DecodedDiscContent {
            original: None,
            native_chd: None,
            id: ContentId::new("disc-1"),
            source: SourceRef::new("cue:/roms/game-disc1.cue"),
            title: "Game".to_string(),
            disc_number: 1,
            consumed_sources: vec![SourceRef::new("cue:/roms/game-disc1.bin")],
            cd_disc: None,
            logical_disc: None,
        });

        assert_eq!(content.id().to_string(), "disc-1");
        assert_eq!(content.source().to_string(), "cue:/roms/game-disc1.cue");
        assert_eq!(content.consumed_sources().len(), 1);
    }

    #[test]
    fn returns_normalized_content_metadata_via_trait() {
        let content = NormalizedContent::Game(GameContent {
            original: None,
            id: ContentId::new("game"),
            source: SourceRef::new("cue:/roms/game-disc1.cue"),
            title: "Game".to_string(),
            platform: Platform::Ps1,
            parts: vec![GamePart::Disc(DiscPart {
                original: None,
                native_chd: None,
                source: SourceRef::new("cue:/roms/game-disc1.cue"),
                disc_number: 1,
                consumed_sources: vec![SourceRef::new("cue:/roms/game-disc1.bin")],
                cd_disc: None,
                logical_disc: None,
            })],
            consumed_sources: vec![SourceRef::new("cue:/roms/game-disc1.bin")],
        });

        assert_eq!(content.id().to_string(), "game");
        assert_eq!(content.source().to_string(), "cue:/roms/game-disc1.cue");
        assert_eq!(content.consumed_sources().len(), 1);
    }
}
