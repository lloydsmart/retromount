//! Translate the supported YAML v1 language once, before content is enumerated.
use super::schema::*;
use crate::output::{
    capabilities::{ContentType, Format},
    presentation_spec as old,
};
use retromount_protocol::native::contracts::*;
use std::{collections::BTreeSet, io, num::NonZeroU16};

fn field(s: &str) -> Template {
    Template::parse(s).expect("valid semantic field")
}
fn literal(s: &str) -> io::Result<Template> {
    Template::literal(s)
}
fn each(select: Select, rules: Vec<Rule>) -> Rule {
    Rule::ForEach {
        select,
        order: if select == Select::Parts {
            Order::DiscNumber
        } else {
            Order::Input
        },
        rules,
    }
}
fn guard(predicate: Predicate, rules: Vec<Rule>) -> Rule {
    Rule::When { predicate, rules }
}
fn dir(name: Template, mode: DirectoryMode, rules: Vec<Rule>) -> Rule {
    Rule::Directory {
        name,
        mode,
        create: Create::Always,
        rules,
    }
}
fn every(p: Predicate) -> Predicate {
    Predicate::EveryPart {
        predicate: Box::new(p),
    }
}
fn neg(p: Predicate) -> Predicate {
    Predicate::Not {
        predicate: Box::new(p),
    }
}
fn contract(name: &str) -> Contract<RepresentationId> {
    Contract {
        id: format!("retromount.{name}").parse().unwrap(),
        major: NonZeroU16::MIN,
    }
}
fn playlist(stem: Template, label: &str) -> Rule {
    Rule::Emit {
        shape: Shape::File,
        contract: contract("m3u"),
        stem,
        set_directory: None,
        suffix: None,
        suffix_mode: SuffixMode::IfMissing,
        input: Input::Primaries {
            label: label.into(),
            scope: ReferenceScope::Item,
        },
        label: None,
        unique_per_part: false,
        guarantees: BTreeSet::new(),
        legacy: None,
    }
}
/// V1 recognised five source formats. A validated native binding takes
/// precedence over its descriptive filename, including after a rename.
fn source_filter(rule: &old::FileRuleSpec) -> io::Result<Predicate> {
    let known = [
        (Format::Chd, "chd"),
        (Format::Iso, "iso"),
        (Format::CueBin, "cue"),
        (Format::Bin, "bin"),
        (Format::Zip, "zip"),
    ];
    let selected = |f| {
        (rule.source_formats.is_empty() || rule.source_formats.contains(&f))
            && !rule.excluded_source_formats.contains(&f)
    };
    if rule
        .source_formats
        .union(&rule.excluded_source_formats)
        .any(|f| !known.iter().any(|(k, _)| k == f))
    {
        return Err(io::Error::other("unsupported v1 source format in filter"));
    }
    let native = Predicate::HasView {
        view: View::NativeChd {},
    };
    let extensions: BTreeSet<_> = known
        .into_iter()
        .filter(|(f, _)| selected(*f))
        .map(|(_, s)| s.to_owned())
        .collect();
    let empty_game = Predicate::PartCount {
        min: 0,
        max: Some(0),
    };
    if extensions.is_empty() {
        return Ok(empty_game);
    }
    let suffix = Predicate::SourceSuffix { extensions };
    let part = if selected(Format::Chd) {
        Predicate::Any {
            predicates: vec![native, suffix],
        }
    } else {
        Predicate::All {
            predicates: vec![neg(native), suffix],
        }
    };
    Ok(Predicate::Any {
        predicates: vec![empty_game, every(part)],
    })
}

fn translate_rule(r: &old::FileRuleSpec, index: usize) -> io::Result<Rule> {
    use old::{NamingSpec as N, SelectSpec as S};
    let multi = matches!(
        r.select,
        S::MultiDiscGames | S::MultiDiscGamesByPlatform { .. }
    );
    let part = matches!(
        r.select,
        S::SingleRomGames
            | S::SingleDiscGames
            | S::SingleDiscGamesByPlatform { .. }
            | S::SingleDiscGamesByPlatformAndMedia { .. }
    ) || multi;
    let named_single_part = r.select == S::Games && matches!(r.naming, N::PartName | N::SourceName);
    let game_selector = !matches!(r.select, S::Bytes | S::Text);
    if (!game_selector && !matches!(r.naming, N::Literal(_) | N::SourceName))
        || (r.select == S::GamesWithoutParts && matches!(r.naming, N::PartName | N::SourceName))
        || (multi
            && r.artifact.content_type == ContentType::Playlist
            && matches!(r.naming, N::PartName | N::SourceName))
    {
        return Err(io::Error::other(format!(
            "naming {:?} unavailable for selector {:?}",
            r.naming, r.select
        )));
    }
    let mut predicates = vec![Predicate::Kind {
        is: match r.select {
            S::Bytes => Kind::Bytes,
            S::Text => Kind::Text,
            _ => Kind::Game,
        },
    }];
    if named_single_part {
        predicates.push(Predicate::PartCount {
            min: 1,
            max: Some(1),
        });
    }
    if r.select == S::GamesWithoutParts {
        predicates.push(Predicate::PartCount {
            min: 0,
            max: Some(0),
        });
    }
    if part {
        predicates.push(Predicate::PartCount {
            min: if multi { 2 } else { 1 },
            max: if multi { None } else { Some(1) },
        });
        predicates.push(every(Predicate::Kind {
            is: if r.select == S::SingleRomGames {
                Kind::Rom
            } else {
                Kind::Disc
            },
        }));
    }
    if let S::SingleDiscGamesByPlatform { platform }
    | S::SingleDiscGamesByPlatformAndMedia { platform, .. }
    | S::MultiDiscGamesByPlatform { platform } = r.select.clone()
    {
        predicates.push(Predicate::Platform {
            is: platform.catalogue_key(),
        });
    }
    if let S::SingleDiscGamesByPlatformAndMedia { media, .. } = r.select {
        predicates.push(every(Predicate::Media { is: media }));
    }
    if !r.source_formats.is_empty() || !r.excluded_source_formats.is_empty() {
        if !game_selector {
            return Err(io::Error::other(
                "v1 source-format filters require a game selector",
            ));
        }
        predicates.push(source_filter(r)?);
    }
    let a = &r.artifact;
    if matches!(r.select, S::MultiDiscGamesByPlatform { .. })
        && !(a.content_type == ContentType::Game
            && matches!(a.format, Some(Format::Chd | Format::CueBin)))
    {
        return Err(io::Error::other(
            "platform-scoped multi-disc rules require a game CHD or CUE/BIN set",
        ));
    }
    if r.select == S::MultiDiscGames
        && !matches!(a.content_type, ContentType::Playlist | ContentType::Disc)
    {
        return Err(io::Error::other(
            "multi-disc rules require disc targets or a playlist",
        ));
    }
    let name = match &r.naming {
        N::Literal(s) => literal(s)?,
        N::PartName if part || named_single_part => field("{display_name}"),
        N::GameTitle => field("{game_title}"),
        N::GameName => field("{title}"),
        N::PlaylistName => field("{playlist_name}"),
        N::SourceName => field("{source_name}"),
        _ => return Err(io::Error::other("part name requires a part selector")),
    };
    let label = "legacy-discs";
    let mut body = if multi
        && a.content_type == ContentType::Playlist
        && a.format.is_none_or(|f| f == Format::M3u)
    {
        let mut output = playlist(name, label);
        if let Rule::Emit {
            legacy,
            suffix_mode,
            ..
        } = &mut output
        {
            if a.format.is_none() {
                *suffix_mode = SuffixMode::None;
            }
            *legacy = Some(std::sync::Arc::new(a.clone()));
        }
        output
    } else {
        let native = r.source_formats.contains(&Format::Chd);
        let owned = multi && a.content_type == ContentType::Game;
        let (rep, view, set) = match (a.content_type, a.format) {
            (ContentType::Rom, None | Some(Format::Bin)) => ("source-rom", View::Bytes {}, false),
            (ContentType::Disc, None | Some(Format::Bin)) => ("source-disc", View::Bytes {}, false),
            (ContentType::Bytes | ContentType::Game, None | Some(Format::Bin)) => {
                ("source-bytes", View::Bytes {}, false)
            }
            (ContentType::Text, None | Some(Format::Text)) => {
                ("source-text", View::Bytes {}, false)
            }
            (ContentType::Disc, Some(Format::Iso)) => (
                "logical-iso",
                View::LogicalSectors {
                    sector_size: 2048u32.try_into().unwrap(),
                },
                false,
            ),
            (ContentType::Disc | ContentType::Game, Some(Format::Chd)) if native || owned => {
                ("native-chd", View::NativeChd {}, true)
            }
            (ContentType::Disc | ContentType::Game, Some(Format::CueBin)) => {
                ("cue-bin", View::CdTracks {}, true)
            }
            (ContentType::Disc, Some(Format::Chd)) => ("encoded-chd", View::Bytes {}, false),
            _ => {
                return Err(io::Error::other(format!(
                    "no encoder could materialize artifact {:?} with {:?}/{:?}",
                    r.naming, a.content_type, a.format
                )))
            }
        };
        if set && !part || owned && !set {
            return Err(io::Error::other("disc sets require a disc selector"));
        }
        let target = if owned {
            format!("owned-{index}")
        } else {
            label.into()
        };
        let stem = if owned {
            field("{display_name}").strip_suffix(".cue")
        } else if set {
            let name = if r.naming == N::SourceName && a.format == Some(Format::Chd) {
                name.strip_suffix(".chd")
            } else {
                name
            };
            name.strip_suffix(".cue")
        } else {
            name
        };
        let emit = Rule::Emit {
            shape: if set { Shape::AtomicSet } else { Shape::File },
            contract: contract(rep),
            stem,
            set_directory: if set && !multi {
                Some(field("{title}"))
            } else {
                None
            },
            suffix: None,
            suffix_mode: if set {
                SuffixMode::Append
            } else if a.format.is_none() {
                SuffixMode::None
            } else {
                SuffixMode::IfMissing
            },
            input: Input::View {
                view,
                optional: false,
            },
            unique_per_part: multi,
            label: multi.then(|| target.clone()),
            guarantees: BTreeSet::new(),
            legacy: Some(std::sync::Arc::new(a.clone())),
        };
        let output = if part || named_single_part {
            each(Select::Parts, vec![emit])
        } else {
            emit
        };
        if owned {
            dir(
                field("{title}"),
                DirectoryMode::Distinct,
                vec![output, playlist(field("{playlist_name}"), &target)],
            )
        } else {
            output
        }
    };
    body = guard(Predicate::All { predicates }, vec![body]);
    for parent in r.directory.iter().rev() {
        body = dir(literal(parent)?, DirectoryMode::Shared, vec![body]);
    }
    Ok(body)
}

impl PresentationSpec {
    pub fn translate(name: &str, spec: &old::PresentationSpec) -> io::Result<Self> {
        let mut rules = vec![];
        for (index, rule) in spec.files.iter().enumerate() {
            rules.push(
                translate_rule(rule, index)
                    .map_err(|e| io::Error::other(format!("files[{index}]: {e}")))?,
            );
        }
        if spec.layout == old::LayoutSpec::GroupedByPlatformAndGame {
            let game = Predicate::Kind { is: Kind::Game };
            rules = vec![
                guard(
                    game.clone(),
                    vec![dir(
                        field("{platform}"),
                        DirectoryMode::Shared,
                        vec![dir(
                            field("{title}"),
                            DirectoryMode::Distinct,
                            rules.clone(),
                        )],
                    )],
                ),
                guard(neg(game), vec![Rule::ItemParents { rules }]),
            ];
        }
        let mut root = each(Select::Items, rules);
        if let old::LayoutSpec::LiteralRoot(name) = &spec.layout {
            root = dir(literal(name)?, DirectoryMode::Shared, vec![root]);
        }
        let document = Self {
            version: 2,
            name: name.into(),
            document: None,
            intake: default_intake(),
            rules: vec![root],
        };
        document.validate()?;
        Ok(document)
    }
}
