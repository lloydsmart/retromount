#[path = "support/basic_v1.rs"]
mod basic_v1;
#[path = "support/legacy_compile.rs"]
mod legacy_compile;
#[cfg(test)]
mod flat_parity_tests {
    use crate::legacy_compile::compile_presentation_spec;
    use retromount::core::content::{
        BytesContent, ContentId, DiscPart, GameContent, GamePart, NormalizedContent, Platform,
        TextContent,
    };
    use retromount::core::source::SourceRef;
    use retromount::output::capabilities::{ContentType, Format};
    use retromount::output::plan::{PlanEntry, PresentationPlan};
    use retromount::output::presentation_spec::{
        ArtifactSpec, FileRuleSpec, LayoutSpec, NamingSpec, PresentationSpec, SelectSpec,
    };
    use retromount::policy::{
        default::{DefaultConflictPolicy, DefaultFormattingPolicy, DefaultNamingPolicy},
        ConflictPolicy, PolicySet,
    };

    struct SuffixConflictPolicy;

    impl ConflictPolicy for SuffixConflictPolicy {
        fn resolve_name_conflict(&self, proposed: &str, existing: &[String]) -> String {
            if !existing.iter().any(|name| name == proposed) {
                return proposed.to_string();
            }

            let mut suffix = 1;
            loop {
                let candidate = format!("{proposed} ({suffix})");
                if !existing.iter().any(|name| name == &candidate) {
                    return candidate;
                }
                suffix += 1;
            }
        }
    }

    fn test_policy() -> PolicySet {
        PolicySet::new(
            Box::new(DefaultNamingPolicy),
            Box::new(DefaultFormattingPolicy),
            Box::new(DefaultConflictPolicy),
        )
    }

    fn suffix_conflict_policy() -> PolicySet {
        PolicySet::new(
            Box::new(DefaultNamingPolicy),
            Box::new(DefaultFormattingPolicy),
            Box::new(SuffixConflictPolicy),
        )
    }

    fn flat_spec_for_single_disc() -> PresentationSpec {
        PresentationSpec::new(
            LayoutSpec::Flat,
            vec![FileRuleSpec::new(
                SelectSpec::SingleDiscGames,
                NamingSpec::PartName,
                ArtifactSpec::new(ContentType::Disc).with_format(Format::Bin),
            )],
        )
    }

    fn flat_spec_for_bytes() -> PresentationSpec {
        PresentationSpec::new(
            LayoutSpec::Flat,
            vec![FileRuleSpec::new(
                SelectSpec::Bytes,
                NamingSpec::SourceName,
                ArtifactSpec::new(ContentType::Bytes).with_format(Format::Bin),
            )],
        )
    }

    fn flat_spec_for_text() -> PresentationSpec {
        PresentationSpec::new(
            LayoutSpec::Flat,
            vec![FileRuleSpec::new(
                SelectSpec::Text,
                NamingSpec::SourceName,
                ArtifactSpec::new(ContentType::Text).with_format(Format::Text),
            )],
        )
    }

    fn flat_spec_for_multi_disc() -> PresentationSpec {
        PresentationSpec::new(
            LayoutSpec::Flat,
            vec![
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
            ],
        )
    }

    fn multi_disc_game(id: &str) -> NormalizedContent {
        NormalizedContent::Game(GameContent {
            original: None,
            id: ContentId::new(id),
            source: SourceRef::new(format!("file:/roms/{id}-disc1.cue")),
            title: "Final Fantasy VII".to_string(),
            platform: Platform::Ps1,
            parts: vec![
                GamePart::Disc(DiscPart {
                    original: None,
                    native_chd: None,
                    source: SourceRef::new(format!("file:/roms/{id}-disc2.cue")),
                    disc_number: 2,
                    consumed_sources: vec![],
                    cd_disc: None,
                    logical_disc: None,
                }),
                GamePart::Disc(DiscPart {
                    original: None,
                    native_chd: None,
                    source: SourceRef::new(format!("file:/roms/{id}-disc1.cue")),
                    disc_number: 1,
                    consumed_sources: vec![],
                    cd_disc: None,
                    logical_disc: None,
                }),
            ],
            consumed_sources: vec![],
        })
    }

    #[test]
    fn materializes_disc_sources_with_their_published_extents() {
        use retromount::core::vfs_resolver::open_file;
        use retromount::output::materialize::materialize_plan_with_plugins;

        let dir = tempfile::tempdir().unwrap();
        let mut game = multi_disc_game("disc-extents");
        let NormalizedContent::Game(ref mut content) = game else {
            unreachable!()
        };
        for part in &mut content.parts {
            let GamePart::Disc(disc) = part else {
                unreachable!()
            };
            let path = dir.path().join(format!("disc{}", disc.disc_number));
            let bytes = if disc.disc_number == 1 {
                b"first".as_slice()
            } else {
                b""
            };
            std::fs::write(&path, bytes).unwrap();
            disc.source = SourceRef::new(path.to_str().unwrap());
        }
        let plan = compile_presentation_spec(&flat_spec_for_multi_disc(), &[game], &test_policy());
        let root = materialize_plan_with_plugins(&plan, &crate::basic_v1::registry()).unwrap();
        for (number, contents) in [(1, b"first".as_slice()), (2, b"")] {
            let name = format!("Final Fantasy VII (Disc {number}).cue");
            let file = root.find_file(&name).unwrap();
            assert_eq!(file.size, contents.len() as u64);
            let mut reader = open_file(&root, &name).unwrap();
            assert_eq!(reader.len(), file.size);
            let mut buf = [0; 8];
            let count = reader.read_at(0, &mut buf).unwrap();
            assert_eq!(&buf[..count], contents);
        }
    }

    #[test]
    fn single_disc_game_has_expected_flat_output() {
        let content = vec![NormalizedContent::Game(GameContent {
            original: None,
            id: ContentId::new("ps2:ico"),
            source: SourceRef::new("file:/roms/ico.chd"),
            title: "ICO".to_string(),
            platform: Platform::Unknown,
            parts: vec![GamePart::Disc(DiscPart {
                original: None,
                native_chd: None,
                source: SourceRef::new("file:/roms/ico.chd"),
                disc_number: 1,
                consumed_sources: vec![],
                cd_disc: None,
                logical_disc: None,
            })],
            consumed_sources: vec![],
        })];

        let policy = test_policy();

        let spec = flat_spec_for_single_disc();
        let compiled_plan = compile_presentation_spec(&spec, &content, &policy);

        assert_file_names(&compiled_plan, &["ICO (Disc 1).cue"]);
    }

    fn assert_file_names(plan: &PresentationPlan, expected: &[&str]) {
        let actual: Vec<&str> = plan
            .entries
            .iter()
            .map(|entry| match entry {
                PlanEntry::File(file) => file.name.as_str(),
                PlanEntry::Directory(_) => panic!("flat plan should contain only files"),
                PlanEntry::ArtifactSet(_) => {
                    panic!("this flat fixture should contain only files")
                }
            })
            .collect();
        assert_eq!(actual, expected);
    }

    #[test]
    fn bytes_content_has_expected_flat_output() {
        let content = vec![NormalizedContent::Bytes(BytesContent {
            original: None,
            id: ContentId::new("bytes:manual"),
            source: SourceRef::new("file:/roms/manual"),
            size: 123,
        })];

        let policy = test_policy();

        let spec = flat_spec_for_bytes();
        let compiled_plan = compile_presentation_spec(&spec, &content, &policy);

        assert_file_names(&compiled_plan, &["manual.bin"]);
    }

    #[test]
    fn nested_zip_members_use_a_leaf_in_flat_and_grouped_layouts() {
        let content = NormalizedContent::Bytes(BytesContent {
            original: None,
            id: ContentId::new("inner/payload.bin"),
            source: SourceRef::new("zip:/collection.zip#inner/payload.bin"),
            size: 5,
        });
        for (layout, expected) in [
            (LayoutSpec::Flat, "payload.bin"),
            (LayoutSpec::GroupedByPlatformAndGame, "inner/payload.bin"),
        ] {
            let mut spec = flat_spec_for_bytes();
            spec.layout = layout;
            let plan =
                compile_presentation_spec(&spec, std::slice::from_ref(&content), &test_policy());
            let root = retromount::output::materialize::materialize_plan_with_plugins(
                &plan,
                &crate::basic_v1::registry(),
            )
            .unwrap();
            assert!(root.find_file(expected).is_some());
        }
    }

    #[test]
    fn independent_file_rules_can_emit_the_same_input_twice() {
        let mut spec = flat_spec_for_bytes();
        spec.files
            .push(spec.files[0].clone().in_directory(["copy"]));
        let content = NormalizedContent::Bytes(BytesContent {
            original: None,
            id: ContentId::new("payload"),
            source: SourceRef::new("file:/payload.bin"),
            size: 5,
        });
        let plan = compile_presentation_spec(&spec, &[content], &test_policy());
        let root = retromount::output::materialize::materialize_plan_with_plugins(
            &plan,
            &crate::basic_v1::registry(),
        )
        .unwrap();
        assert!(root.find_file("payload.bin").is_some());
        assert!(root.find_file("copy/payload.bin").is_some());
    }

    #[test]
    fn legacy_playlists_bind_discs_within_each_input_occurrence() {
        let mut game = multi_disc_game("shared");
        let NormalizedContent::Game(content) = &mut game else {
            unreachable!()
        };
        let directory = tempfile::tempdir().unwrap();
        for part in &mut content.parts {
            let GamePart::Disc(disc) = part else {
                unreachable!()
            };
            let path = directory.path().join(format!("disc{}", disc.disc_number));
            std::fs::write(&path, [disc.disc_number as u8]).unwrap();
            disc.source = SourceRef::new(path.to_str().unwrap());
        }
        // Both occurrences share every semantic field and source. The naming policy
        // allocates distinct leaves for the second copy in this flat presentation.
        let plan = compile_presentation_spec(
            &flat_spec_for_multi_disc(),
            &[game.clone(), game],
            &suffix_conflict_policy(),
        );
        let root = retromount::output::materialize::materialize_plan_with_plugins(
            &plan,
            &crate::basic_v1::registry(),
        )
        .unwrap();
        for suffix in ["", " (1)"] {
            let list = root
                .find_file(&format!("Final Fantasy VII.m3u{suffix}"))
                .unwrap();
            let expected = format!(
                "Final Fantasy VII (Disc 1).cue{suffix}\nFinal Fantasy VII (Disc 2).cue{suffix}\n"
            );
            assert_eq!(
                list.backing,
                retromount::core::vfs::FileBacking::Inline(expected.into_bytes())
            );
        }
    }

    #[test]
    fn equal_disc_numbers_reference_each_allocated_file_in_order() {
        let mut game = multi_disc_game("same-disc-number");
        let NormalizedContent::Game(ref mut content) = game else {
            unreachable!()
        };
        let tmp = tempfile::tempdir().unwrap();
        for (i, part) in content.parts.iter_mut().enumerate() {
            let GamePart::Disc(disc) = part else {
                unreachable!()
            };
            let path = tmp.path().join(i.to_string());
            std::fs::write(&path, [i as u8]).unwrap();
            disc.source = SourceRef::new(path.to_str().unwrap());
            disc.disc_number = 1;
        }
        let plan = compile_presentation_spec(
            &flat_spec_for_multi_disc(),
            &[game],
            &suffix_conflict_policy(),
        );
        let root = retromount::output::materialize::materialize_plan_with_plugins(
            &plan,
            &crate::basic_v1::registry(),
        )
        .unwrap();
        let playlist = root.find_file("Final Fantasy VII.m3u").unwrap();
        assert_eq!(
            playlist.backing,
            retromount::core::vfs::FileBacking::Inline(
                b"Final Fantasy VII (Disc 1).cue\nFinal Fantasy VII (Disc 1).cue (1)\n".to_vec()
            )
        );
    }

    #[test]
    fn text_content_has_expected_flat_output() {
        let content = vec![NormalizedContent::Text(TextContent {
            original: None,
            id: ContentId::new("text:readme"),
            source: SourceRef::new("file:/roms/readme"),
            size: 42,
        })];

        let policy = test_policy();

        let spec = flat_spec_for_text();
        let compiled_plan = compile_presentation_spec(&spec, &content, &policy);

        assert_file_names(&compiled_plan, &["readme.txt"]);
    }

    #[test]
    fn multi_disc_game_with_playlist_has_expected_flat_output() {
        let content = vec![multi_disc_game("ff7")];
        let policy = test_policy();

        let compiled_plan =
            compile_presentation_spec(&flat_spec_for_multi_disc(), &content, &policy);

        assert_file_names(
            &compiled_plan,
            &[
                "Final Fantasy VII (Disc 1).cue",
                "Final Fantasy VII (Disc 2).cue",
                "Final Fantasy VII.m3u",
            ],
        );

        let [PlanEntry::File(first), PlanEntry::File(second), PlanEntry::File(playlist)] =
            compiled_plan.entries.as_slice()
        else {
            panic!("expected two discs and a playlist");
        };
        let retromount::output::plan::PlannedArtifactKind::Generated(
            retromount::output::plan::GeneratedArtifact::Playlist(playlist),
        ) = &playlist.artifact.kind
        else {
            panic!("expected generated playlist artifact");
        };
        let references: Vec<_> = playlist
            .entries
            .iter()
            .map(|entry| &entry.artifact_id)
            .collect();
        assert_eq!(references, [&first.artifact.id, &second.artifact.id]);
    }

    #[test]
    fn separate_playlist_rejects_two_matching_legacy_disc_rules() {
        let mut spec = flat_spec_for_multi_disc();
        spec.files
            .push(spec.files[0].clone().in_directory(["copy"]));
        let plan =
            compile_presentation_spec(&spec, &[multi_disc_game("ambiguous")], &test_policy());
        let err = retromount::output::materialize::materialize_plan_with_plugins(
            &plan,
            &crate::basic_v1::registry(),
        )
        .unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
        assert!(err.to_string().contains("duplicate artifact ID"), "{err}");
        assert!(
            err.to_string()
                .contains("copy/Final Fantasy VII (Disc 1).cue"),
            "{err}"
        );
    }

    #[test]
    fn duplicate_multi_disc_games_apply_flat_conflict_handling() {
        let content = vec![multi_disc_game("ff7-a"), multi_disc_game("ff7-b")];
        let policy = suffix_conflict_policy();

        let compiled_plan =
            compile_presentation_spec(&flat_spec_for_multi_disc(), &content, &policy);

        assert_file_names(
            &compiled_plan,
            &[
                "Final Fantasy VII (Disc 1).cue",
                "Final Fantasy VII (Disc 2).cue",
                "Final Fantasy VII.m3u",
                "Final Fantasy VII (Disc 1).cue (1)",
                "Final Fantasy VII (Disc 2).cue (1)",
                "Final Fantasy VII.m3u (1)",
            ],
        );
    }
}
