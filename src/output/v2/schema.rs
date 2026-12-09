//! A bounded, closed YAML vocabulary. A directory's enclosing iteration or
//! predicate determines when its creation is considered.
use super::component;
use crate::core::content::DiscMedia;
use retromount_protocol::native::contracts::{Contract, Guarantee, RepresentationId, Shape, View};
use retromount_protocol::native::contracts::{IntakeProfileId, PlatformId, PresentationId};
use serde::{Deserialize, Deserializer, Serialize};
use std::{collections::BTreeSet, io};

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PresentationSpec {
    pub(super) version: u16,
    pub document: Option<Contract<PresentationId>>,
    #[serde(default = "default_intake")]
    pub intake: Contract<IntakeProfileId>,
    pub name: String,
    #[serde(skip_serializing)]
    pub(super) rules: Vec<Rule>,
}

pub(super) fn default_intake() -> Contract<IntakeProfileId> {
    Contract {
        id: "retromount.general".parse().expect("standard intake ID"),
        major: std::num::NonZeroU16::MIN,
    }
}

impl PresentationSpec {
    pub fn parse(yaml: &str) -> io::Result<Self> {
        if yaml.len() > 65536 {
            return Err(io::Error::other("presentation exceeds 64 KiB"));
        }
        #[derive(Deserialize)]
        struct Header {
            version: u16,
        }
        let header: Header = serde_yaml::from_str(yaml).map_err(io::Error::other)?;
        if header.version != 2 {
            return Err(io::Error::other(format!(
                "unsupported presentation schema version {}",
                header.version
            )));
        }
        let spec: Self = serde_yaml::from_str(yaml).map_err(io::Error::other)?;
        spec.validate()?;
        Ok(spec)
    }

    pub(super) fn validate(&self) -> io::Result<()> {
        if self.version != 2 || self.name.trim().is_empty() {
            return Err(io::Error::other("invalid presentation header"));
        }
        validate_rules(&self.rules, 0, Scope::Root)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Select {
    Items,
    Parts,
    Sbi,
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Order {
    #[default]
    Input,
    DiscNumber,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Zero {
    Skip,
    Error,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum DirectoryMode {
    Shared,
    Distinct,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Create {
    Always,
    OnOutput,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Kind {
    Game,
    Text,
    Bytes,
    Disc,
    Rom,
    Sbi,
}
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "test", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Predicate {
    Kind {
        is: Kind,
    },
    Platform {
        #[serde(deserialize_with = "platform_key")]
        is: Contract<PlatformId>,
    },
    Not {
        predicate: Box<Predicate>,
    },
    SourceSuffix {
        extensions: BTreeSet<String>,
    },
    Media {
        is: DiscMedia,
    },
    PartCount {
        min: usize,
        max: Option<usize>,
    },
    HasView {
        view: View,
    },
    EveryPart {
        predicate: Box<Predicate>,
    },
    Any {
        predicates: Vec<Predicate>,
    },
    All {
        predicates: Vec<Predicate>,
    },
}
fn platform_key<'de, D: Deserializer<'de>>(d: D) -> Result<Contract<PlatformId>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Key {
        Typed(Contract<PlatformId>),
        Legacy(crate::core::content::Platform),
    }
    Ok(match Key::deserialize(d)? {
        Key::Typed(key) => key,
        Key::Legacy(p) => p.catalogue_key(),
    })
}
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Branch {
    pub name: String,
    pub when: Predicate,
    pub rules: Vec<Rule>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum ReferenceScope {
    #[default]
    Item,
    Part,
    Collection,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "from", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Input {
    View {
        view: View,
        #[serde(default)]
        optional: bool,
    },
    Primaries {
        label: String,
        #[serde(default)]
        scope: ReferenceScope,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum SuffixMode {
    #[default]
    Append,
    IfMissing,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Rule {
    ForEach {
        select: Select,
        #[serde(default)]
        order: Order,
        rules: Vec<Rule>,
    },
    When {
        predicate: Predicate,
        rules: Vec<Rule>,
    },
    Exclusive {
        zero: Zero,
        branches: Vec<Branch>,
    },
    ItemParents {
        rules: Vec<Rule>,
    },
    Directory {
        name: Template,
        mode: DirectoryMode,
        create: Create,
        rules: Vec<Rule>,
    },
    Emit {
        #[serde(skip)]
        legacy: Option<std::sync::Arc<crate::output::presentation_spec::ArtifactSpec>>,
        shape: Shape,
        contract: Contract<RepresentationId>,
        stem: Template,
        set_directory: Option<Template>,
        suffix: Option<String>,
        #[serde(default)]
        suffix_mode: SuffixMode,
        input: Input,
        label: Option<String>,
        #[serde(default)]
        unique_per_part: bool,
        #[serde(default)]
        guarantees: BTreeSet<Guarantee>,
    },
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub(super) struct Template(Vec<Token>);
#[derive(Debug, Clone, Eq, PartialEq)]
pub(super) enum Token {
    // V1 set encoders receive a stem. Strip only a recognised legacy suffix.
    StripSuffix(&'static str),
    Literal(String),
    Title,
    Platform,
    DiscNumber,
    DisplayName,
    DisplayStem,
    SourceName,
    PlaylistName,
    GameTitle,
}
impl<'de> Deserialize<'de> for Template {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::parse(&String::deserialize(deserializer)?).map_err(serde::de::Error::custom)
    }
}
impl Template {
    pub(super) fn literal(s: &str) -> io::Result<Self> {
        if !component(s) {
            return Err(io::Error::other(format!("invalid literal component {s:?}")));
        }
        Ok(Self(vec![Token::Literal(s.into())]))
    }
    pub(super) fn parse(raw: &str) -> Result<Self, &'static str> {
        if !component(raw) {
            return Err("invalid component template");
        }
        let mut rest = raw;
        let mut tokens = vec![];
        while let Some((prefix, field)) = rest.split_once('{') {
            if prefix.contains('}') {
                return Err("unexpected } in template");
            }
            if !prefix.is_empty() {
                tokens.push(Token::Literal(prefix.into()));
            }
            let (name, tail) = field.split_once('}').ok_or("unclosed template field")?;
            tokens.push(match name {
                "title" => Token::Title,
                "platform" => Token::Platform,
                "disc_number" => Token::DiscNumber,
                "display_name" => Token::DisplayName,
                "display_stem" => Token::DisplayStem,
                "source_name" => Token::SourceName,
                "playlist_name" => Token::PlaylistName,
                "game_title" => Token::GameTitle,
                _ => return Err("unknown template field"),
            });
            rest = tail;
        }
        if rest.contains('}') {
            return Err("unexpected } in template");
        }
        if !rest.is_empty() {
            tokens.push(Token::Literal(rest.into()));
        }
        if tokens.len() > 32 {
            return Err("too many template tokens");
        }
        Ok(Self(tokens))
    }
    pub(super) fn strip_suffix(mut self, suffix: &'static str) -> Self {
        self.0.push(Token::StripSuffix(suffix));
        self
    }
    fn validate_scope(&self, scope: Scope) -> io::Result<()> {
        for token in &self.0 {
            if match token {
                Token::Literal(_) | Token::StripSuffix(_) => false,
                Token::DiscNumber => !matches!(scope, Scope::Part | Scope::Sbi),
                _ => scope == Scope::Root,
            } {
                return Err(io::Error::other(format!(
                    "template field {token:?} unavailable in this scope"
                )));
            }
        }
        Ok(())
    }
    pub fn expand(
        &self,
        mut value: impl FnMut(&Token) -> io::Result<String>,
    ) -> io::Result<String> {
        // Canonical fields may need shortening by the formatting policy.
        const MAX_EXPANDED_BYTES: usize = 4096;
        let mut out = String::new();
        for token in &self.0 {
            let segment = match token {
                Token::Literal(s) => s,
                Token::StripSuffix(s) => {
                    if out.ends_with(s) {
                        out.truncate(out.len() - s.len());
                    }
                    continue;
                }
                other => &value(other)?,
            };
            if segment.len() > MAX_EXPANDED_BYTES - out.len() {
                return Err(io::Error::other("template expansion exceeds 4 KiB"));
            }
            out.push_str(segment);
        }
        Ok(out)
    }
}
#[derive(Clone, Copy, PartialEq)]
enum Scope {
    Root,
    Item,
    Part,
    Sbi,
}
fn valid_label(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}
fn validate_predicate(p: &Predicate, depth: usize, scope: Scope) -> io::Result<()> {
    if depth > 24 {
        return Err(io::Error::other("predicate nesting exceeds 24"));
    }
    match p {
        Predicate::PartCount {
            min,
            max: Some(max),
        } if min > max => Err(io::Error::other("invalid part cardinality")),
        Predicate::HasView { view } if !view.is_content() => {
            Err(io::Error::other("expected canonical content view"))
        }
        Predicate::SourceSuffix { extensions }
            if extensions.is_empty()
                || extensions.iter().any(|s| {
                    s.is_empty() || s.len() > 32 || !s.bytes().all(|b| b.is_ascii_alphanumeric())
                }) =>
        {
            Err(io::Error::other("invalid source extension"))
        }
        Predicate::Not { predicate } => validate_predicate(predicate, depth + 1, scope),
        Predicate::EveryPart { .. } if scope != Scope::Item => {
            Err(io::Error::other("every_part requires an item scope"))
        }
        Predicate::EveryPart { predicate } => validate_predicate(predicate, depth + 1, Scope::Part),
        Predicate::All { predicates } | Predicate::Any { predicates } if predicates.is_empty() => {
            Err(io::Error::other("empty predicate list"))
        }
        Predicate::All { predicates } | Predicate::Any { predicates } => predicates
            .iter()
            .try_for_each(|p| validate_predicate(p, depth + 1, scope)),
        _ => Ok(()),
    }
}
fn validate_rules(rules: &[Rule], depth: usize, scope: Scope) -> io::Result<()> {
    if rules.is_empty() || depth > 24 {
        return Err(io::Error::other("empty rules or nesting exceeds 24"));
    }
    for rule in rules {
        match rule {
            Rule::ForEach {
                select,
                order,
                rules,
            } => {
                let next = match (select, scope) {
                    (Select::Items, Scope::Root) => Scope::Item,
                    (Select::Parts, Scope::Item) => Scope::Part,
                    (Select::Sbi, Scope::Part) => Scope::Sbi,
                    _ => return Err(io::Error::other("invalid iteration scope")),
                };
                if matches!(order, Order::DiscNumber) && next != Scope::Part {
                    return Err(io::Error::other("disc order requires parts"));
                }
                validate_rules(rules, depth + 1, next)?;
            }
            Rule::ItemParents { rules } => {
                if scope != Scope::Item {
                    return Err(io::Error::other("item_parents requires item scope"));
                }
                validate_rules(rules, depth + 1, scope)?;
            }
            Rule::Directory { name, rules, .. } => {
                name.validate_scope(scope)?;
                validate_rules(rules, depth + 1, scope)?;
            }
            Rule::When { predicate, rules } => {
                validate_predicate(predicate, 0, scope)?;
                validate_rules(rules, depth + 1, scope)?;
            }
            Rule::Exclusive { branches, .. } => {
                let mut names = BTreeSet::new();
                if branches.is_empty() {
                    return Err(io::Error::other("empty exclusive group"));
                }
                for b in branches {
                    if !valid_label(&b.name) || !names.insert(&b.name) {
                        return Err(io::Error::other("invalid or duplicate alternative name"));
                    }
                    validate_predicate(&b.when, 0, scope)?;
                    validate_rules(&b.rules, depth + 1, scope)?;
                }
            }
            Rule::Emit {
                stem,
                set_directory,
                suffix,
                shape,
                label,
                input,
                ..
            } => {
                if *shape == Shape::AtomicSet
                    && matches!(
                        rule,
                        Rule::Emit {
                            suffix_mode: SuffixMode::None | SuffixMode::IfMissing,
                            ..
                        }
                    )
                {
                    return Err(io::Error::other("suffix_mode requires a file"));
                }
                if matches!(
                    rule,
                    Rule::Emit {
                        unique_per_part: true,
                        ..
                    }
                ) && (label.is_none() || scope != Scope::Part)
                {
                    return Err(io::Error::other(
                        "unique_per_part requires a label in part scope",
                    ));
                }
                stem.validate_scope(scope)?;
                if let Some(dir) = set_directory {
                    if *shape != Shape::AtomicSet {
                        return Err(io::Error::other("set_directory requires atomic_set"));
                    }
                    dir.validate_scope(scope)?;
                }
                if suffix.as_ref().is_some_and(|s| {
                    s.is_empty() || s.len() > 32 || !s.bytes().all(|b| b.is_ascii_alphanumeric())
                }) {
                    return Err(io::Error::other("invalid display suffix"));
                }
                if label.as_ref().is_some_and(|l| !valid_label(l))
                    || match input {
                        Input::View { view, .. } => !view.is_content(),
                        Input::Primaries {
                            label,
                            scope: relation,
                        } => {
                            !valid_label(label)
                                || matches!(
                                    (relation, scope),
                                    (ReferenceScope::Part, Scope::Item | Scope::Root)
                                        | (ReferenceScope::Item, Scope::Root)
                                )
                        }
                    }
                {
                    return Err(io::Error::other(
                        "invalid emission view or relationship label",
                    ));
                }
            }
        }
    }
    Ok(())
}

impl PresentationSpec {
    /// Diagnose a partial installation even when the current input matches no rule.
    pub(crate) fn check_catalogue(
        &self,
        catalogue: &crate::native::catalogue::Catalogue,
    ) -> io::Result<()> {
        fn predicate(p: &Predicate, c: &crate::native::catalogue::Catalogue) -> io::Result<()> {
            match p {
                Predicate::Platform { is } => {
                    c.platforms
                        .get(is)
                        .map_err(|e| io::Error::other(format!("{e:?} platform {is:?}")))?;
                }
                Predicate::EveryPart { predicate: p } | Predicate::Not { predicate: p } => {
                    predicate(p, c)?
                }
                Predicate::All { predicates } | Predicate::Any { predicates } => {
                    for p in predicates {
                        predicate(p, c)?;
                    }
                }
                _ => (),
            }
            Ok(())
        }
        fn visit(rules: &[Rule], c: &crate::native::catalogue::Catalogue) -> io::Result<()> {
            for rule in rules {
                match rule {
                    Rule::ForEach { rules, .. }
                    | Rule::Directory { rules, .. }
                    | Rule::ItemParents { rules } => visit(rules, c)?,
                    Rule::When {
                        predicate: p,
                        rules,
                    } => {
                        predicate(p, c)?;
                        visit(rules, c)?;
                    }
                    Rule::Exclusive { branches, .. } => {
                        for b in branches {
                            predicate(&b.when, c)?;
                            visit(&b.rules, c)?;
                        }
                    }
                    Rule::Emit {
                        contract,
                        shape,
                        input,
                        ..
                    } => {
                        let def = c.representations.get(contract).map_err(|e| {
                            io::Error::other(format!(
                                "{e:?} representation {}@{}",
                                contract.id, contract.major
                            ))
                        })?;
                        let view = match input {
                            Input::View { view, .. } => view,
                            Input::Primaries { .. } => &View::OrderedPrimaries {},
                        };
                        if !def.shapes.contains(shape) || !def.inputs.contains(view) {
                            return Err(io::Error::other(format!(
                                "ineligible view {view:?} or shape {shape:?} for {contract:?}"
                            )));
                        }
                    }
                }
            }
            Ok(())
        }
        visit(&self.rules, catalogue)
    }
}
