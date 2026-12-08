//! A bounded, closed YAML vocabulary. A directory's enclosing iteration or
//! predicate determines when its creation is considered.
use super::component;
use crate::core::content::DiscMedia;
use retromount_protocol::native::contracts::{Contract, Guarantee, RepresentationId, Shape, View};
use serde::{Deserialize, Deserializer};
use std::{collections::BTreeSet, io};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PresentationSpec {
    version: u16,
    pub name: String,
    pub(super) rules: Vec<Rule>,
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

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(super) enum Select {
    Items,
    Parts,
    Sbi,
}
#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Order {
    #[default]
    Input,
    DiscNumber,
}
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Zero {
    Skip,
    Error,
}
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(super) enum DirectoryMode {
    Shared,
    Distinct,
}
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(super) enum Create {
    Always,
    OnOutput,
}
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(super) enum Kind {
    Game,
    Text,
    Bytes,
    Disc,
    Rom,
    Sbi,
}
#[derive(Debug, Deserialize)]
#[serde(tag = "test", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Predicate {
    Kind { is: Kind },
    Platform { is: crate::core::content::Platform },
    Media { is: DiscMedia },
    PartCount { min: usize, max: Option<usize> },
    HasView { view: View },
    EveryPart { predicate: Box<Predicate> },
    All { predicates: Vec<Predicate> },
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Branch {
    pub name: String,
    pub when: Predicate,
    pub rules: Vec<Rule>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum ReferenceScope {
    #[default]
    Item,
    Part,
    Collection,
}

#[derive(Debug, Deserialize)]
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

#[derive(Debug, Deserialize)]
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
    Directory {
        name: Template,
        mode: DirectoryMode,
        create: Create,
        rules: Vec<Rule>,
    },
    Emit {
        shape: Shape,
        contract: Contract<RepresentationId>,
        stem: Template,
        set_directory: Option<Template>,
        suffix: Option<String>,
        input: Input,
        label: Option<String>,
        #[serde(default)]
        guarantees: BTreeSet<Guarantee>,
    },
}

#[derive(Debug)]
pub(super) struct Template(Vec<Token>);
#[derive(Debug)]
pub(super) enum Token {
    Literal(String),
    Title,
    Platform,
    DiscNumber,
    DisplayName,
}
impl<'de> Deserialize<'de> for Template {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::parse(&String::deserialize(deserializer)?).map_err(serde::de::Error::custom)
    }
}
impl Template {
    fn parse(raw: &str) -> Result<Self, &'static str> {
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
    fn validate_scope(&self, scope: Scope) -> io::Result<()> {
        for token in &self.0 {
            if match token {
                Token::Literal(_) => false,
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
        Predicate::EveryPart { .. } if scope != Scope::Item => {
            Err(io::Error::other("every_part requires an item scope"))
        }
        Predicate::EveryPart { predicate } => validate_predicate(predicate, depth + 1, Scope::Part),
        Predicate::All { predicates } if predicates.is_empty() => {
            Err(io::Error::other("empty predicate list"))
        }
        Predicate::All { predicates } => predicates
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
