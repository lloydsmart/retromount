//! Frozen comparisons for the pre-E3 compiler and its original documents.
#[path = "support/legacy_compile.rs"]
mod legacy_compile;
#[path = "support/reference_iso.rs"]
mod reference_iso;
use std::path::Path;

use retromount::output::capabilities::{ContentType, Format};
use retromount::output::presentation_file::{
    load_presentation_file, parse_presentation_yaml, PresentationDocument,
};
use retromount::output::presentation_spec::{
    ArtifactSpec, FileRuleSpec, LayoutSpec, NamingSpec, PresentationSpec, SelectSpec,
};

const BUILT_IN_PRESENTATIONS: [&str; 4] = ["duckstation", "flat", "grouped", "opl"];
const OPL_PRESENTATION: &str = include_str!("../presentations/opl.yaml");
const DUCKSTATION_PRESENTATION: &str = include_str!("../presentations/duckstation.yaml");

pub fn built_in_presentation_names() -> &'static [&'static str] {
    &BUILT_IN_PRESENTATIONS
}

pub fn build_presentation_spec(name: &str) -> Result<PresentationSpec, String> {
    Ok(load_presentation(name)?.spec)
}

pub fn load_presentation(reference: &str) -> Result<PresentationDocument, String> {
    match reference {
        "duckstation" => parse_presentation_yaml(DUCKSTATION_PRESENTATION).map_err(|error| {
            format!("built-in presentation 'duckstation' failed validation: {error}")
        }),
        "flat" => Ok(PresentationDocument {
            name: "flat".to_string(),
            spec: PresentationSpec::new(LayoutSpec::Flat, built_in_file_rules()),
        }),
        "grouped" => Ok(PresentationDocument {
            name: "grouped".to_string(),
            spec: PresentationSpec::new(
                LayoutSpec::GroupedByPlatformAndGame,
                built_in_file_rules(),
            ),
        }),
        "opl" => parse_presentation_yaml(OPL_PRESENTATION)
            .map_err(|error| format!("built-in presentation 'opl' failed validation: {error}")),
        _ if looks_like_presentation_path(reference) => {
            load_presentation_file(Path::new(reference))
                .map_err(|error| format!("failed to load presentation '{}': {error}", reference))
        }
        _ => Err(format!(
            "unsupported view or presentation file '{reference}'; expected one of: {}",
            built_in_presentation_names().join(", ")
        )),
    }
}

fn looks_like_presentation_path(reference: &str) -> bool {
    let path = Path::new(reference);
    path.is_file()
        || path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| {
                extension.eq_ignore_ascii_case("yaml") || extension.eq_ignore_ascii_case("yml")
            })
}

fn built_in_file_rules() -> Vec<FileRuleSpec> {
    vec![
        FileRuleSpec::new(
            SelectSpec::GamesWithoutParts,
            NamingSpec::GameName,
            ArtifactSpec::new(ContentType::Game),
        ),
        FileRuleSpec::new(
            SelectSpec::SingleRomGames,
            NamingSpec::PartName,
            ArtifactSpec::new(ContentType::Rom).with_format(Format::Bin),
        ),
        FileRuleSpec::new(
            SelectSpec::SingleDiscGames,
            NamingSpec::PartName,
            ArtifactSpec::new(ContentType::Disc).with_format(Format::Bin),
        ),
        FileRuleSpec::new(
            SelectSpec::MultiDiscGames,
            NamingSpec::PartName,
            ArtifactSpec::new(ContentType::Disc).with_format(Format::Bin),
        ),
        FileRuleSpec::new(
            SelectSpec::MultiDiscGames,
            NamingSpec::PlaylistName,
            ArtifactSpec::new(ContentType::Playlist).with_format(Format::M3u),
        ),
        FileRuleSpec::new(
            SelectSpec::Bytes,
            NamingSpec::SourceName,
            ArtifactSpec::new(ContentType::Bytes).with_format(Format::Bin),
        ),
        FileRuleSpec::new(
            SelectSpec::Text,
            NamingSpec::SourceName,
            ArtifactSpec::new(ContentType::Text).with_format(Format::Text),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::legacy_compile::compile_presentation_spec;
    use retromount::core::content::{
        ContentId, DiscMedia, DiscPart, GameContent, GamePart, LogicalDisc, NormalizedContent,
        Platform,
    };
    use retromount::core::reader_handle::ReaderHandle;
    use retromount::core::source::SourceRef;
    use retromount::core::vfs_reader::open_vfs_file;
    use retromount::output::materialize::materialize_plan_with_encoders;
    use retromount::output::plan::{GeneratedArtifact, PlanEntry, PlannedArtifactKind};
    use retromount::policy::PolicySet;
    use retromount::readers::inline_reader::InlineReader;

    #[test]
    fn exposes_stable_built_in_presentation_names() {
        assert_eq!(
            built_in_presentation_names(),
            &["duckstation", "flat", "grouped", "opl"]
        );
    }

    #[test]
    fn builds_expected_layout_for_each_built_in_presentation() {
        assert_eq!(
            build_presentation_spec("flat").unwrap().layout,
            LayoutSpec::Flat
        );
        assert_eq!(
            build_presentation_spec("grouped").unwrap().layout,
            LayoutSpec::GroupedByPlatformAndGame
        );
        assert_eq!(
            build_presentation_spec("duckstation").unwrap().layout,
            LayoutSpec::LiteralRoot("PS1".to_string())
        );
        assert_eq!(
            build_presentation_spec("opl").unwrap().layout,
            LayoutSpec::Flat
        );
    }

    #[test]
    fn rejects_unknown_built_in_presentation() {
        let error = build_presentation_spec("unknown").unwrap_err();
        assert_eq!(
            error,
            "unsupported view or presentation file 'unknown'; expected one of: duckstation, flat, grouped, opl"
        );
    }

    #[test]
    fn reports_a_missing_presentation_file_as_a_read_error() {
        let error = load_presentation("/missing/presentation.yaml").unwrap_err();

        assert!(error.contains("failed to read presentation"));
        assert!(error.contains("/missing/presentation.yaml"));
    }

    #[test]
    fn loads_an_external_presentation_file() {
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(
            file.path(),
            r#"
version: 1
name: external-flat
layout:
  type: flat
files:
  - select:
      type: bytes
    naming:
      type: source_name
    artifact:
      content_type: bytes
      format: bin
"#,
        )
        .unwrap();

        let document = load_presentation(file.path().to_str().unwrap()).unwrap();

        assert_eq!(document.name, "external-flat");
        assert_eq!(document.spec.layout, LayoutSpec::Flat);
    }

    #[test]
    fn compiled_flat_presentation_emits_multi_disc_playlist() {
        let content = vec![NormalizedContent::Game(GameContent {
            original: None,
            id: ContentId::new("ff7"),
            source: SourceRef::new("file:/roms/ff7-disc1.cue"),
            title: "Final Fantasy VII".to_string(),
            platform: Platform::Ps1,
            parts: vec![
                GamePart::Disc(DiscPart {
                    original: None,
                    native_chd: None,
                    source: SourceRef::new("file:/roms/ff7-disc2.cue"),
                    disc_number: 2,
                    consumed_sources: vec![],
                    cd_disc: None,
                    logical_disc: None,
                }),
                GamePart::Disc(DiscPart {
                    original: None,
                    native_chd: None,
                    source: SourceRef::new("file:/roms/ff7-disc1.cue"),
                    disc_number: 1,
                    consumed_sources: vec![],
                    cd_disc: None,
                    logical_disc: None,
                }),
            ],
            consumed_sources: vec![],
        })];

        let presentation = build_presentation_spec("flat").unwrap();
        let plan = compile_presentation_spec(&presentation, &content, &PolicySet::default());

        assert_eq!(plan.entries.len(), 3);
        let PlanEntry::File(playlist) = &plan.entries[2] else {
            panic!("expected playlist file");
        };
        assert!(matches!(
            playlist.artifact.kind,
            PlannedArtifactKind::Generated(GeneratedArtifact::Playlist(_))
        ));
    }

    #[test]
    fn opl_presentation_materializes_live_ps2_dvd_iso() {
        let disc_bytes = vec![0x5a; 4096];
        let reader_bytes = disc_bytes.clone();
        let content = vec![NormalizedContent::Game(GameContent {
            original: None,
            id: ContentId::new("ps2:game"),
            source: SourceRef::new("file:/roms/ps2/Game.chd"),
            title: "Game".to_string(),
            platform: Platform::Ps2,
            parts: vec![GamePart::Disc(DiscPart {
                original: None,
                native_chd: None,
                source: SourceRef::new("file:/roms/ps2/Game.chd"),
                disc_number: 1,
                consumed_sources: vec![],
                cd_disc: None,
                logical_disc: Some(LogicalDisc {
                    sector_compatibility: retromount::core::content::SectorCompatibility::ByLayout,
                    media: DiscMedia::Dvd,
                    sector_size: 2048,
                    sector_count: 2,
                    content: ReaderHandle::new("test:opl-disc", move || {
                        Ok(Box::new(InlineReader::new(reader_bytes.clone())))
                    }),
                }),
            })],
            consumed_sources: vec![],
        })];

        let presentation = build_presentation_spec("opl").unwrap();
        let plan = compile_presentation_spec(&presentation, &content, &PolicySet::default());
        let root = materialize_plan_with_encoders(
            &plan,
            &[Box::new(crate::reference_iso::LogicalDiscIsoEncoder)],
        )
        .unwrap();
        let file = root.find_file("DVD/Game.iso").unwrap();
        let mut reader = open_vfs_file(file).unwrap();
        let mut bytes = [0; 8];

        assert_eq!(file.size, 4096);
        reader.read_at(2044, &mut bytes).unwrap();
        assert_eq!(&bytes, &[0x5a; 8]);
    }

    #[test]
    fn opl_presentation_separates_media_and_excludes_non_ps2_cds() {
        fn game(title: &str, platform: Platform, media: DiscMedia) -> NormalizedContent {
            let handle_id = format!("test:{title}");
            NormalizedContent::Game(GameContent {
                original: None,
                id: ContentId::new(format!("{platform}:{title}")),
                source: SourceRef::new(format!("file:/roms/{title}.iso")),
                title: title.to_string(),
                platform,
                parts: vec![GamePart::Disc(DiscPart {
                    original: None,
                    native_chd: None,
                    source: SourceRef::new(format!("file:/roms/{title}.iso")),
                    disc_number: 1,
                    consumed_sources: vec![],
                    cd_disc: None,
                    logical_disc: Some(LogicalDisc {
                        sector_compatibility:
                            retromount::core::content::SectorCompatibility::ByLayout,
                        media,
                        sector_size: 2048,
                        sector_count: 1,
                        content: ReaderHandle::new(handle_id, || {
                            Ok(Box::new(InlineReader::new(vec![0; 2048])))
                        }),
                    }),
                })],
                consumed_sources: vec![],
            })
        }

        let content = vec![
            game("PS2 DVD", Platform::Ps2, DiscMedia::Dvd),
            game("PS2 CD", Platform::Ps2, DiscMedia::Cd),
            game("PS1 CD", Platform::Ps1, DiscMedia::Cd),
            game("Unknown CD", Platform::Unknown, DiscMedia::Cd),
        ];
        let presentation = build_presentation_spec("opl").unwrap();
        let plan = compile_presentation_spec(&presentation, &content, &PolicySet::default());
        let root = materialize_plan_with_encoders(
            &plan,
            &[Box::new(crate::reference_iso::LogicalDiscIsoEncoder)],
        )
        .unwrap();

        assert!(root.find_file("DVD/PS2 DVD.iso").is_some());
        assert!(root.find_file("CD/PS2 CD.iso").is_some());
        assert!(root.find_file("CD/PS1 CD.iso").is_none());
        assert!(root.find_file("CD/Unknown CD.iso").is_none());
    }
}

#[cfg(test)]
mod compile_tests {
    use super::legacy_compile::compile_presentation_spec;
    use retromount::core::content::{
        BytesContent, ContentId, DiscPart, GameContent, GamePart, Platform, TextContent,
    };
    use retromount::policy::{
        default::{DefaultConflictPolicy, DefaultFormattingPolicy, DefaultNamingPolicy},
        PolicySet,
    };
    use retromount::{
        core::{content::NormalizedContent, source::SourceRef},
        output::{capabilities::Format, plan::PlanEntry, presentation_spec::*},
    };

    fn test_policy() -> PolicySet {
        PolicySet::new(
            Box::new(DefaultNamingPolicy),
            Box::new(DefaultFormattingPolicy),
            Box::new(DefaultConflictPolicy),
        )
    }

    #[test]
    fn compiles_single_disc_game_to_flat_file() {
        let spec = PresentationSpec::new(
            LayoutSpec::Flat,
            vec![FileRuleSpec::new(
                SelectSpec::SingleDiscGames,
                NamingSpec::PartName,
                ArtifactSpec::new(retromount::output::capabilities::ContentType::Disc)
                    .with_format(Format::Bin),
            )],
        );

        let content = vec![NormalizedContent::Game(GameContent {
            original: None,
            id: ContentId::new("ps2:shadow-of-the-colossus"),
            source: SourceRef::new("file:/roms/Shadow of the Colossus.chd"),
            title: "Shadow of the Colossus".to_string(),
            platform: Platform::Unknown,
            parts: vec![GamePart::Disc(DiscPart {
                original: None,
                native_chd: None,
                source: SourceRef::new("file:/roms/Shadow of the Colossus.chd"),
                disc_number: 1,
                consumed_sources: vec![],
                cd_disc: None,
                logical_disc: None,
            })],
            consumed_sources: vec![],
        })];

        let plan = compile_presentation_spec(&spec, &content, &test_policy());

        assert_eq!(plan.entries.len(), 1);

        let PlanEntry::File(file) = &plan.entries[0] else {
            panic!("expected file entry");
        };

        assert_eq!(file.name, "Shadow of the Colossus (Disc 1).cue");
        assert_eq!(
            file.artifact.requirements.content_type,
            retromount::output::capabilities::ContentType::Disc
        );
        assert_eq!(file.artifact.requirements.format, Some(Format::Bin));
    }

    #[test]
    fn compiles_rule_files_into_a_destination_directory() {
        let spec = PresentationSpec::new(
            LayoutSpec::Flat,
            vec![FileRuleSpec::new(
                SelectSpec::SingleDiscGames,
                NamingSpec::GameTitle,
                ArtifactSpec::new(retromount::output::capabilities::ContentType::Disc)
                    .with_format(Format::Iso),
            )
            .in_directory(["CD"])],
        );
        let content = vec![NormalizedContent::Game(GameContent {
            original: None,
            id: ContentId::new("ps2:game"),
            source: SourceRef::new("file:/roms/Game.iso"),
            title: "Game".to_string(),
            platform: Platform::Ps2,
            parts: vec![GamePart::Disc(DiscPart {
                original: None,
                native_chd: None,
                source: SourceRef::new("file:/roms/Game.iso"),
                disc_number: 1,
                consumed_sources: vec![],
                cd_disc: None,
                logical_disc: None,
            })],
            consumed_sources: vec![],
        })];

        let plan = compile_presentation_spec(&spec, &content, &test_policy());

        let [PlanEntry::Directory(directory)] = plan.entries.as_slice() else {
            panic!("expected destination directory");
        };
        assert_eq!(directory.name, "CD");
        let [PlanEntry::File(file)] = directory.entries.as_slice() else {
            panic!("expected file in destination directory");
        };
        assert_eq!(file.name, "Game.iso");
    }

    #[test]
    fn compiles_bytes_content_using_source_name() {
        let spec = PresentationSpec::new(
            LayoutSpec::Flat,
            vec![FileRuleSpec::new(
                SelectSpec::Bytes,
                NamingSpec::SourceName,
                ArtifactSpec::new(retromount::output::capabilities::ContentType::Bytes)
                    .with_format(Format::Bin),
            )],
        );

        let content = vec![NormalizedContent::Bytes(BytesContent {
            original: None,
            id: ContentId::new("bytes:readme"),
            source: SourceRef::new("file:/roms/manual"),
            size: 123,
        })];

        let plan = compile_presentation_spec(&spec, &content, &test_policy());

        assert_eq!(plan.entries.len(), 1);

        let PlanEntry::File(file) = &plan.entries[0] else {
            panic!("expected file entry");
        };

        assert_eq!(file.name, "manual.bin");
        assert_eq!(file.artifact.requirements.format, Some(Format::Bin));
    }

    #[test]
    fn compiles_text_content_using_source_name() {
        let spec = PresentationSpec::new(
            LayoutSpec::Flat,
            vec![FileRuleSpec::new(
                SelectSpec::Text,
                NamingSpec::SourceName,
                ArtifactSpec::new(retromount::output::capabilities::ContentType::Text)
                    .with_format(Format::Text),
            )],
        );

        let content = vec![NormalizedContent::Text(TextContent {
            original: None,
            id: ContentId::new("text:notes"),
            source: SourceRef::new("file:/roms/readme"),
            size: 42,
        })];

        let plan = compile_presentation_spec(&spec, &content, &test_policy());

        assert_eq!(plan.entries.len(), 1);

        let PlanEntry::File(file) = &plan.entries[0] else {
            panic!("expected file entry");
        };

        assert_eq!(file.name, "readme.txt");
        assert_eq!(file.artifact.requirements.format, Some(Format::Text));
    }
}
