use retromount::{
    core::{
        content::*,
        content_broker::{Access, ContentBroker, GrantPolicy},
        input_content::InputContent,
        source::SourceRef,
    },
    native::{catalogue::Catalogue, Discovery},
    output::v2::{PresentationPlan, PresentationSpec},
    policy::{
        default::{DefaultFormattingPolicy, DefaultNamingPolicy},
        ConflictPolicy, PolicySet,
    },
};
use serde_json::{json, Value};
use std::{io, path::Path};

fn catalogue() -> Catalogue {
    Discovery {
        explicit_only: true,
        catalogue_roots: vec![
            Path::new(env!("CARGO_MANIFEST_DIR")).join("crates/fixture-provider/catalog")
        ],
        ..Default::default()
    }
    .catalogue()
    .unwrap()
}
fn spec(rules: Value) -> io::Result<PresentationSpec> {
    PresentationSpec::parse(&json!({"version":2,"name":"fixture","rules":rules}).to_string())
}
fn emit(shape: &str, stem: &str) -> Value {
    let rep = if shape == "file" {
        "fixture.wrapped-bytes"
    } else {
        "fixture.split-set"
    };
    json!({"do":"emit","shape":shape,"contract":{"id":rep,"major":1},"stem":stem,"input":{"from":"view","view":{"kind":"bytes"}},"label":"outputs"})
}
fn refs() -> Value {
    json!({"do":"emit","shape":"file","stem":"Index","input":{"from":"primaries","label":"outputs"},"contract":{"id":"fixture.primary-list","major":1}})
}
fn dir(name: &str, mode: &str, rules: Value) -> Value {
    json!({"do":"directory","name":name,"mode":mode,"create":"always","rules":rules})
}
fn each(select: &str, rules: Value) -> Value {
    json!({"do":"for_each","select":select,"rules":rules})
}
fn compile(
    rules: Value,
    items: &[NormalizedContent],
    policy: &PolicySet,
) -> io::Result<PresentationPlan> {
    PresentationPlan::compile(&spec(rules)?, items, &catalogue(), policy)
}
fn input() -> (ContentBroker, InputContent) {
    let broker = ContentBroker::default();
    let recipient = broker.recipient().unwrap();
    let grant = broker
        .register_generated(
            recipient.id(),
            b"part",
            GrantPolicy {
                access: Access::RandomAccess,
                open: true,
                delegate: true,
                derive: true,
            },
        )
        .unwrap();
    let input = broker.input_content(recipient.id(), grant).unwrap();
    (broker, input)
}
fn game(input: &InputContent) -> NormalizedContent {
    let source = SourceRef::new("file:/display-only");
    NormalizedContent::Game(GameContent {
        original: Some(input.clone()),
        id: ContentId::new("same"),
        source: source.clone(),
        title: "Title".into(),
        platform: Platform::Ps1,
        consumed_sources: vec![],
        parts: [10, 2, 2]
            .into_iter()
            .enumerate()
            .map(|(i, disc_number)| {
                GamePart::Disc(DiscPart {
                    original: Some(input.clone()),
                    native_chd: None,
                    source: SourceRef::new(format!("display/{i}")),
                    disc_number,
                    consumed_sources: vec![],
                    cd_disc: None,
                    logical_disc: None,
                })
            })
            .collect(),
    })
}
struct Number;
impl ConflictPolicy for Number {
    fn resolve_name_conflict(&self, name: &str, existing: &[String]) -> String {
        if !existing.iter().any(|n| n == name) {
            return name.into();
        }
        (2..)
            .map(|n| format!("{name}-{n}"))
            .find(|n| !existing.contains(n))
            .unwrap()
    }
}
fn numbering() -> PolicySet {
    PolicySet::new(
        Box::new(DefaultNamingPolicy),
        Box::new(DefaultFormattingPolicy),
        Box::new(Number),
    )
}

#[test]
fn ordered_scoped_primaries_follow_allocated_ancestors_and_unique_occurrences() {
    let (_broker, input) = input();
    let items = [game(&input), game(&input)];
    let parts = json!({"do":"for_each","select":"parts","order":"disc_number","rules":[emit("atomic_set","D{disc_number}")]});
    let all = json!({"do":"when","predicate":{"test":"all","predicates":[{"test":"platform","is":"ps1"},{"test":"part_count","min":3,"max":3},{"test":"every_part","predicate":{"test":"kind","is":"disc"}}]},"rules":[parts]});
    let scope = dir(
        "{title}",
        "distinct",
        json!([
            dir("Lists", "shared", json!([refs()])),
            dir("Media", "shared", json!([all])),
            dir("Media", "shared", json!([emit("file", "X")]))
        ]),
    );
    let plan = compile(json!([each("items", json!([scope]))]), &items, &numbering()).unwrap();
    let occ = plan.occurrences();
    assert_eq!(occ.len(), 10);
    for (i, o) in occ.iter().enumerate() {
        assert_eq!(i, o.id());
    }
    assert_eq!(occ[0].primary_path(), "Title/Lists/Index.m3u");
    assert_eq!(occ[5].primary_path(), "Title-2/Lists/Index.m3u");
    assert_eq!(
        occ[0].references(),
        [
            "../Media/D2/D2.m3u",
            "../Media/D2-2/D2-2.m3u",
            "../Media/D10/D10.m3u",
            "../Media/X.bin"
        ]
    );
    assert_eq!(occ[5].references(), occ[0].references());
    assert_eq!(occ[7].primary_path(), "Title-2/Media/D2-2/D2-2.m3u");
}

#[test]
fn required_optional_malformed_and_out_of_domain_are_distinct() {
    let (_broker, input) = input();
    let mut game = game(&input);
    let policy = PolicySet::default();
    let mut e = emit("file", "x");
    e["input"]["view"] = json!({"kind":"logical_sectors","sector_size":2048});
    let run = |r: Value, g: &NormalizedContent| {
        compile(
            json!([each("items", json!([each("parts", json!([r]))]))]),
            std::slice::from_ref(g),
            &policy,
        )
    };
    assert!(run(e.clone(), &game)
        .unwrap_err()
        .to_string()
        .contains("required view"));
    e["input"]["optional"] = json!(true);
    assert!(run(e.clone(), &game).unwrap().occurrences().is_empty());
    let NormalizedContent::Game(g) = &mut game else {
        unreachable!()
    };
    let GamePart::Disc(d) = &mut g.parts[0] else {
        unreachable!()
    };
    d.logical_disc = Some(LogicalDisc {
        sector_compatibility: retromount::core::content::SectorCompatibility::ByLayout,
        media: DiscMedia::Cd,
        sector_size: 1024,
        sector_count: 1,
        content: input.handle,
    });
    assert!(run(e.clone(), &game)
        .unwrap_err()
        .to_string()
        .contains("broker length"));
    let rule = json!({"do":"when","predicate":{"test":"kind","is":"rom"},"rules":[e]});
    assert!(run(rule, &game).unwrap().occurrences().is_empty());
}

#[test]
fn alternatives_and_namespace_conflicts_fail_before_resolution() {
    let (_broker, input) = input();
    let items = [game(&input)];
    let policy = PolicySet::default();
    let plan = |rules: Value| compile(json!([each("items", rules)]), &items, &policy);
    let branch = |name: &str, kind: &str| json!({"name":name,"when":{"test":"kind","is":kind},"rules":[emit("file","same")]});
    let ex =
        |zero: &str, branches: Value| json!([{"do":"exclusive","zero":zero,"branches":branches}]);
    assert!(plan(ex("skip", json!([branch("a", "text")])))
        .unwrap()
        .occurrences()
        .is_empty());
    assert!(plan(ex("error", json!([branch("a", "text")]))).is_err());
    assert_eq!(
        plan(ex(
            "error",
            json!([branch("a", "game"), branch("b", "text")])
        ))
        .unwrap()
        .occurrences()
        .len(),
        1
    );
    let error = plan(ex(
        "skip",
        json!([branch("first", "game"), branch("second", "game")]),
    ))
    .unwrap_err()
    .to_string();
    assert!(error.contains("first") && error.contains("second"));
    for other in [
        emit("file", "same"),
        emit("atomic_set", "same.bin"),
        dir("same.bin", "shared", json!([emit("file", "child")])),
    ] {
        assert!(plan(json!([emit("file", "same"), other]))
            .unwrap_err()
            .to_string()
            .contains("conflicting"));
    }
    assert!(plan(json!([refs()]))
        .unwrap_err()
        .to_string()
        .contains("unresolved"));
    let mut self_ref = refs();
    self_ref["label"] = json!("outputs");
    assert!(plan(json!([self_ref])).is_err());
}

#[test]
fn schema_rejects_unportable_fields_versions_and_templates() {
    for field in ["provider", "search_roots", "expression"] {
        let mut e = emit("file", "ok");
        e[field] = json!("anything");
        assert!(spec(json!([e])).is_err());
    }
    for stem in [
        "{arbitrary}",
        "{title",
        "foo}",
        "../escape",
        "C:drive",
        "a\\b",
    ] {
        assert!(spec(json!([emit("file", stem)])).is_err(), "{stem}");
    }
    assert!(spec(json!([{"do":"script"}])).is_err());
    assert!(PresentationSpec::parse("version: 3")
        .unwrap_err()
        .to_string()
        .contains("unsupported"));
    assert!(spec(json!([each("parts", json!([emit("file", "x")]))])).is_err());
}

#[test]
fn collection_and_part_scopes_keep_same_leaf_names_distinct() {
    let (_broker, input) = input();
    let game = game(&input);
    let mut per_part = refs();
    per_part["input"]["scope"] = json!("part");
    let mut all = refs();
    all["input"]["scope"] = json!("collection");
    let mut set = emit("atomic_set", "Data");
    set["set_directory"] = json!("D{disc_number}");
    let each_part = each(
        "parts",
        json!([dir("{disc_number}", "distinct", json!([per_part, set]))]),
    );
    let rules = json!([all, each("items", json!([each_part]))]);
    let plan = compile(rules, &[game], &numbering()).unwrap();
    let occ = plan.occurrences();
    assert_eq!(
        occ[0].references(),
        ["10/D10/Data.m3u", "2/D2/Data.m3u", "2-2/D2/Data.m3u"]
    );
    assert_eq!(occ[1].references(), ["D10/Data.m3u"]);
    assert_eq!(occ[3].references(), ["D2/Data.m3u"]);
    assert_eq!(occ[5].references(), ["D2/Data.m3u"]);
}

#[test]
fn auxiliary_iteration_and_all_parts_guards_preserve_absence_and_malformed_inputs() {
    use retromount::core::cd::{CdDisc, CdSbi};
    let (_broker, input) = input();
    let mut game = game(&input);
    let NormalizedContent::Game(g) = &mut game else {
        unreachable!()
    };
    g.parts.truncate(2);
    let GamePart::Disc(d) = &mut g.parts[0] else {
        unreachable!()
    };
    d.cd_disc = Some(CdDisc {
        tracks: vec![],
        sbi: Some(CdSbi {
            source: SourceRef::new("display/sidecar.sbi"),
            size: input.size,
            content: input.handle.clone(),
        }),
    });
    g.parts.push(GamePart::Rom(RomPart {
        source: SourceRef::new("display-only"),
        size: input.size,
        original: Some(input),
    }));
    let every = json!({"do":"when","predicate":{"test":"every_part","predicate":{"test":"kind","is":"disc"}},"rules":[emit("file","Excluded")]});
    let rules = json!([each(
        "items",
        json!([
            every,
            each(
                "parts",
                json!([each("sbi", json!([emit("file", "{display_name}")]))])
            )
        ])
    )]);
    let plan = compile(rules.clone(), std::slice::from_ref(&game), &numbering()).unwrap();
    assert_eq!(plan.occurrences().len(), 1);
    assert_eq!(plan.occurrences()[0].primary_path(), "sidecar.sbi.bin");
    let NormalizedContent::Game(g) = &mut game else {
        unreachable!()
    };
    let GamePart::Disc(d) = &mut g.parts[0] else {
        unreachable!()
    };
    d.cd_disc.as_mut().unwrap().sbi.as_mut().unwrap().size += 1;
    assert!(compile(rules, &[game], &numbering())
        .unwrap_err()
        .to_string()
        .contains("broker length"));
}

#[test]
fn equal_disc_numbers_preserve_normalized_part_order() {
    struct PartNames;
    impl retromount::policy::NamingPolicy for PartNames {
        fn game_name(&self, g: &GameContent) -> String {
            g.title.clone()
        }
        fn part_name(&self, _: &GameContent, p: &GamePart) -> String {
            match p {
                GamePart::Disc(d) => d.source.file_name(),
                GamePart::Rom(r) => r.source.file_name(),
            }
        }
        fn playlist_name(&self, g: &GameContent) -> String {
            g.title.clone()
        }
        fn platform_name(&self, p: &Platform) -> String {
            p.to_string()
        }
    }
    let (_broker, input) = input();
    let parts = json!({"do":"for_each","select":"parts","order":"disc_number","rules":[emit("file","{display_name}")]});
    let policy = PolicySet::new(
        Box::new(PartNames),
        Box::new(DefaultFormattingPolicy),
        Box::new(Number),
    );
    let plan = compile(
        json!([each("items", json!([parts]))]),
        &[game(&input)],
        &policy,
    )
    .unwrap();
    let paths: Vec<_> = plan
        .occurrences()
        .iter()
        .map(|o| o.primary_path())
        .collect();
    assert_eq!(paths, ["1.bin", "2.bin", "0.bin"]);
}

struct Sanitize;
impl retromount::policy::FormattingPolicy for Sanitize {
    fn format_name(&self, raw: &str) -> String {
        raw.replace(['/', ':'], "_").chars().take(80).collect()
    }
}

fn titled_game(input: &InputContent, title: &str) -> NormalizedContent {
    let NormalizedContent::Game(mut game) = game(input) else {
        unreachable!()
    };
    game.title = title.into();
    game.source = SourceRef::new("file:/media/Disc:One");
    NormalizedContent::Game(game)
}

#[test]
fn formatted_names_share_by_expansion_and_references_follow_allocations() {
    use retromount::policy::default::DefaultConflictPolicy;
    let (_broker, input) = input();
    let items = [titled_game(&input, "A/B"), titled_game(&input, "A:B")];
    let mut set = emit("atomic_set", "{title}");
    set["set_directory"] = json!("Set-{display_name}");
    let mut index = refs();
    index["input"]["scope"] = json!("collection");
    let rules = json!([
        index,
        each(
            "items",
            json!([
                dir("{title}", "shared", json!([emit("file", "{display_name}")])),
                dir("{title}", "shared", json!([set]))
            ])
        )
    ]);
    let policy = |conflict: Box<dyn ConflictPolicy>| {
        PolicySet::new(Box::new(DefaultNamingPolicy), Box::new(Sanitize), conflict)
    };
    let plan = compile(rules.clone(), &items, &policy(Box::new(Number))).unwrap();
    let paths = [
        "A_B/Disc_One.bin",
        "A_B/Set-Disc_One/A_B.m3u",
        "A_B-2/Disc_One.bin",
        "A_B-2/Set-Disc_One/A_B.m3u",
    ];
    assert_eq!(plan.occurrences()[0].references(), paths);
    assert_eq!(
        plan.occurrences()[1..]
            .iter()
            .map(|o| o.primary_path())
            .collect::<Vec<_>>(),
        paths
    );
    assert!(
        compile(rules, &items, &policy(Box::new(DefaultConflictPolicy)))
            .unwrap_err()
            .to_string()
            .contains("conflicting")
    );
}

#[test]
fn long_expansions_can_be_shortened_within_the_intermediate_byte_limit() {
    let (_broker, input) = input();
    let policy = PolicySet::new(
        Box::new(DefaultNamingPolicy),
        Box::new(Sanitize),
        Box::new(Number),
    );
    let rules = json!([each("items", json!([emit("file", "{title}{title}")]))]);
    let run = |length| {
        compile(
            rules.clone(),
            &[titled_game(&input, &"é".repeat(length))],
            &policy,
        )
    };
    assert_eq!(
        run(1024).unwrap().occurrences()[0].primary_path(),
        format!("{}.bin", "é".repeat(80))
    );
    assert!(run(1025)
        .unwrap_err()
        .to_string()
        .contains("expansion exceeds"));
}

#[test]
fn unsafe_formatted_proposals_and_invalid_allocated_primaries_fail() {
    // A conflict policy cannot repair an invalid formatted component.
    struct Rename;
    impl ConflictPolicy for Rename {
        fn resolve_name_conflict(&self, _: &str, _: &[String]) -> String {
            "safe".into()
        }
    }
    let (_broker, input) = input();
    let policy = PolicySet::new(
        Box::new(DefaultNamingPolicy),
        Box::new(DefaultFormattingPolicy),
        Box::new(Rename),
    );
    let mut set = emit("atomic_set", "primary");
    set["set_directory"] = json!("{title}");
    for rule in [
        emit("file", "{title}"),
        dir("{title}", "shared", json!([emit("file", "child")])),
        set,
    ] {
        assert!(compile(
            json!([each("items", json!([rule]))]),
            &[titled_game(&input, "../escape")],
            &policy
        )
        .is_err());
    }
    for shape in ["file", "atomic_set"] {
        let rule = emit(shape, "{title}");
        let run = |length, rules| {
            compile(
                json!([each("items", rules)]),
                &[titled_game(&input, &"x".repeat(length))],
                &numbering(),
            )
        };
        assert!(run(251, json!([rule])).is_ok());
        // Appending the suffix to a valid stem exceeds 255 bytes.
        assert!(run(252, json!([rule])).is_err());
        // The conflict suffix overflows the file name or the set's derived primary.
        assert!(run(251, json!([rule, rule])).is_err());
    }
}
