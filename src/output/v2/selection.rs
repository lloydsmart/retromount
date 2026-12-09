use super::{schema::*, PlanInput};
use crate::{
    core::{cd::CdSbi, content::*, input_content::InputContent},
    native::resolution::BoundInput,
    output::plan::ContentArtifact,
    policy::PolicySet,
};
use retromount_protocol::native::contracts::View;
use std::io;

#[derive(Default, Clone, Copy)]
pub(super) struct Selection<'a> {
    pub item: Option<&'a NormalizedContent>,
    pub scope: Option<usize>,
    pub part_index: Option<usize>,
    pub part: Option<&'a GamePart>,
    pub aux: Option<&'a CdSbi>,
}
impl<'a> Selection<'a> {
    pub fn game(self) -> Option<&'a GameContent> {
        match self.item {
            Some(NormalizedContent::Game(g)) => Some(g),
            _ => None,
        }
    }
    fn disc(self) -> Option<&'a DiscPart> {
        match self.part {
            Some(GamePart::Disc(d)) => Some(d),
            _ => None,
        }
    }
    pub fn sbi(self) -> Option<&'a CdSbi> {
        self.disc()?.cd_disc.as_ref()?.sbi.as_ref()
    }
    pub fn view(self, view: &View) -> io::Result<Option<PlanInput>> {
        let disc = self.disc().filter(|_| self.aux.is_none());
        let input = match view {
            View::Bytes {} => self.bytes()?.map(PlanInput::Bytes),
            View::LogicalSectors { .. } => disc
                .and_then(|d| d.logical_disc.clone())
                .map(ContentArtifact::LogicalDisc)
                .map(PlanInput::Disc),
            View::CdTracks {} => disc
                .and_then(|d| d.cd_disc.clone())
                .map(ContentArtifact::CdDisc)
                .map(PlanInput::Disc),
            View::NativeChd {} => disc.and_then(|d| d.native_chd.clone()).map(|binding| {
                PlanInput::Disc(ContentArtifact::NativeChd {
                    binding,
                    sbi: self.sbi().cloned(),
                })
            }),
            _ => return Err(io::Error::other("unsupported selection view")),
        };
        if let Some(input) = &input {
            let facts = input.bound().describe().map_err(io::Error::other)?;
            if &facts.view != view {
                return Ok(None);
            }
        }
        Ok(input)
    }
    fn bytes(self) -> io::Result<Option<InputContent>> {
        if let Some(aux) = self.aux {
            let grant = aux
                .content
                .grant()
                .ok_or_else(|| io::Error::other("SBI lacks broker grant"))?;
            let access = grant.describe_dependency()?.policy.access;
            return Ok(Some(InputContent::with_mode(
                aux.size,
                access,
                aux.content.clone(),
            )));
        }
        let (original, expected) = match (self.part, self.item) {
            (Some(GamePart::Rom(r)), _) => (r.original.as_ref(), Some(r.size)),
            (Some(GamePart::Disc(d)), _) => (d.original.as_ref(), None),
            (_, Some(NormalizedContent::Game(g))) => (g.original.as_ref(), None),
            (_, Some(NormalizedContent::Text(t))) => (t.original.as_ref(), Some(t.size)),
            (_, Some(NormalizedContent::Bytes(b))) => (b.original.as_ref(), Some(b.size)),
            _ => (None, None),
        };
        if original.is_some_and(|input| expected.is_some_and(|n| n != input.size)) {
            return Err(io::Error::other(
                "canonical size differs from original binding",
            ));
        }
        Ok(original.cloned())
    }
    fn kind(self) -> Option<Kind> {
        if self.aux.is_some() {
            return Some(Kind::Sbi);
        }
        Some(match (self.part, self.item?) {
            (Some(GamePart::Rom(_)), _) => Kind::Rom,
            (Some(GamePart::Disc(_)), _) => Kind::Disc,
            (_, NormalizedContent::Bytes(_)) => Kind::Bytes,
            (_, NormalizedContent::Text(_)) => Kind::Text,
            (_, NormalizedContent::Game(_)) => Kind::Game,
        })
    }
    pub fn matches(self, p: &Predicate) -> io::Result<bool> {
        Ok(match p {
            Predicate::Not { predicate } => !self.matches(predicate)?,
            Predicate::SourceSuffix { extensions } => self
                .source()
                .and_then(|source| {
                    std::path::Path::new(&source.file_name())
                        .extension()?
                        .to_str()
                        .map(str::to_ascii_lowercase)
                })
                .is_some_and(|suffix| extensions.contains(&suffix)),
            Predicate::Kind { is } => self.kind() == Some(*is),
            Predicate::Platform { is } => self
                .game()
                .is_some_and(|g| g.platform.catalogue_key() == *is),
            Predicate::Media { is } => self.disc().is_some_and(|d| {
                d.logical_disc
                    .as_ref()
                    .map(|l| l.media)
                    .or(d.cd_disc.as_ref().map(|_| DiscMedia::Cd))
                    == Some(*is)
            }),
            Predicate::PartCount { min, max } => self
                .game()
                .is_some_and(|g| g.parts.len() >= *min && max.is_none_or(|m| g.parts.len() <= m)),
            Predicate::HasView { view } => self.view(view)?.is_some(),
            Predicate::EveryPart { predicate } => {
                let Some(g) = self.game() else {
                    return Ok(false);
                };
                if g.parts.is_empty() {
                    return Ok(false);
                }
                let mut all = true;
                for part in &g.parts {
                    all &= (Self {
                        part: Some(part),
                        aux: None,
                        ..self
                    })
                    .matches(predicate)?;
                }
                all
            }
            Predicate::Any { predicates } => {
                for p in predicates {
                    if self.matches(p)? {
                        return Ok(true);
                    }
                }
                false
            }
            Predicate::All { predicates } => {
                for p in predicates {
                    if !self.matches(p)? {
                        return Ok(false);
                    }
                }
                true
            }
        })
    }
    pub fn source(self) -> Option<&'a crate::core::source::SourceRef> {
        if let Some(aux) = self.aux {
            return Some(&aux.source);
        }
        match self.part {
            Some(GamePart::Rom(r)) => Some(&r.source),
            Some(GamePart::Disc(d)) => Some(&d.source),
            None => self.item.map(ContentMeta::source),
        }
    }

    pub fn field(self, token: &Token, policy: &PolicySet) -> io::Result<String> {
        match token {
            Token::Title => self.game().map(|g| policy.naming().game_name(g)),
            Token::Platform => self
                .game()
                .map(|g| policy.naming().platform_name(&g.platform)),
            Token::DiscNumber => self.disc().map(|d| d.disc_number.to_string()),
            Token::GameTitle => self.game().map(|g| g.title.clone()),
            Token::PlaylistName => self.game().map(|g| policy.naming().playlist_name(g)),
            Token::SourceName => self.source().map(|s| s.file_name()),
            Token::DisplayStem => {
                let name = self.field(&Token::DisplayName, policy)?;
                let stem = name
                    .rsplit_once('.')
                    .filter(|(stem, suffix)| !stem.is_empty() && !suffix.contains(['/', '\\']))
                    .map_or(name.as_str(), |(stem, _)| stem);
                Some(stem.to_owned())
            }
            Token::DisplayName => match (self.game(), self.part, self.aux) {
                (_, _, Some(s)) => Some(s.source.file_name()),
                (Some(g), Some(p), _) => Some(policy.naming().part_name(g, p)),
                _ => self.item.map(|i| i.source().file_name()),
            },
            Token::Literal(_) | Token::StripSuffix(_) => unreachable!(),
        }
        .ok_or_else(|| {
            io::Error::other(format!(
                "template field {token:?} unavailable in selected scope"
            ))
        })
    }
}
impl PlanInput {
    pub(super) fn bound(&self) -> BoundInput<'_> {
        match self {
            Self::Bytes(i) => BoundInput::Bytes(i),
            Self::Disc(c) => BoundInput::Disc(c),
            Self::References(paths) => BoundInput::OrderedPrimaries(paths),
        }
    }
}
