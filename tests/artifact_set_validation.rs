#[path = "support/basic_v1.rs"]
mod basic_v1;
use std::io;
use std::sync::{Arc, Mutex};

use retromount::core::reader_handle::ReaderHandle;
use retromount::core::source::SourceRef;
use retromount::core::vfs::FileBacking;
use retromount::core::vfs_reader::open_vfs_file;
use retromount::output::capabilities::{
    CapabilityRequirements, ContentType, EncoderCapability, Format,
};
use retromount::output::encode::{
    MaterializationContext, MaterializedArtifact, MaterializedNamedArtifact, OutputEncoder,
};
use retromount::output::materialize::{materialize_plan, materialize_plan_with_encoders};
use retromount::output::plan::*;
use retromount::readers::inline_reader::InlineReader;

fn request(id: &str) -> ArtifactRequest {
    ArtifactRequest::new(
        ArtifactId::new(id),
        PlannedArtifactKind::SourceBacked(SourceArtifact::single(SourceRef::new("fixture"), 0)),
        CapabilityRequirements::new(ContentType::Bytes).with_format(Format::Bin),
    )
}

fn set(dir: &str, id: &str) -> PlanEntry {
    let mut artifact = request(id);
    artifact.requirements =
        CapabilityRequirements::new(ContentType::Disc).with_format(Format::CueBin);
    PlanEntry::ArtifactSet(PlanArtifactSet::new(dir, "disc", "cue", artifact))
}

fn file(name: &str, id: &str) -> PlanEntry {
    PlanEntry::File(PlanFile::new(name, request(id)))
}

fn dir(name: &str, entries: Vec<PlanEntry>) -> PlanEntry {
    PlanEntry::Directory(PlanDirectory::new(name, entries))
}

fn playlist(targets: &[&str]) -> PlanEntry {
    let references = targets
        .iter()
        .map(|id| ArtifactReference::new(ArtifactId::new(*id)))
        .collect();
    PlanEntry::File(PlanFile::new(
        "list.m3u",
        ArtifactRequest::new(
            ArtifactId::new("list"),
            PlannedArtifactKind::Generated(GeneratedArtifact::Playlist(PlaylistArtifact::new(
                references,
            ))),
            CapabilityRequirements::new(ContentType::Playlist).with_format(Format::M3u),
        ),
    ))
}

fn inline(name: &str) -> MaterializedNamedArtifact {
    MaterializedNamedArtifact::new(name, MaterializedArtifact::Inline(Vec::new()))
}

// Transfer the fixture's handles to the materializer, so a retained owner is observable.
struct SetEncoder(Mutex<Vec<Vec<MaterializedNamedArtifact>>>);

impl OutputEncoder for SetEncoder {
    fn plugin_id(&self) -> &str {
        "set-fixture"
    }

    fn capabilities(&self) -> Vec<EncoderCapability> {
        vec![
            EncoderCapability::new(self.plugin_id(), "fixture", ContentType::Disc)
                .supports_format(Format::CueBin),
        ]
    }

    fn materialize(
        &self,
        _: &str,
        _: &ArtifactRequest,
        _: &str,
        _: &MaterializationContext,
    ) -> io::Result<MaterializedArtifact> {
        Ok(MaterializedArtifact::Inline(Vec::new()))
    }

    fn materialize_set(
        &self,
        _: &str,
        _: &ArtifactRequest,
        _: &str,
        _: &MaterializationContext,
    ) -> io::Result<Vec<MaterializedNamedArtifact>> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .pop()
            .expect("unexpected set operation"))
    }
}

fn encoders(mut sets: Vec<Vec<MaterializedNamedArtifact>>) -> Vec<Box<dyn OutputEncoder>> {
    sets.reverse();
    vec![Box::new(SetEncoder(Mutex::new(sets)))]
}

fn prepare_set(
    members: Vec<MaterializedNamedArtifact>,
) -> io::Result<retromount::core::vfs::VfsDirectory> {
    materialize_plan_with_encoders(
        &PresentationPlan::new(vec![set("Disc", "set")]),
        &encoders(vec![members]),
    )
}

#[test]
fn requires_exactly_one_reserved_primary() {
    for names in [
        vec!["track.bin"],
        vec![],
        vec!["disc.cue", "disc.cue"],
        vec!["disc.cue", "track.bin", "track.bin"],
    ] {
        let err = prepare_set(names.iter().map(|name| inline(name)).collect()).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert!(err.to_string().contains("set-fixture"), "{err}");
        assert!(err.to_string().contains("Disc"), "{err}");
    }
}

#[test]
fn rejects_illegal_member_components() {
    for name in [".", "..", "", "a/b", "a\\b", "a\0b"] {
        let err = prepare_set(vec![inline("disc.cue"), inline(name)]).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData, "{name:?}");
    }
}

#[test]
fn validates_every_allocated_plan_component() {
    for name in [".", "..", "", "a/b", "a\\b", "a\0b"] {
        for entry in [file(name, "f"), dir(name, vec![]), set(name, "s")] {
            let err = materialize_plan(&PresentationPlan::new(vec![entry])).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::InvalidData, "{name:?}: {err}");
        }
    }
    for (stem, ext) in [("", ""), (".", ""), ("a", "x/y"), ("a\0b", "x")] {
        let entry =
            PlanEntry::ArtifactSet(PlanArtifactSet::new("Disc", stem, ext, request("disc")));
        let err = materialize_plan(&PresentationPlan::new(vec![entry])).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData, "{err}");
    }
}

#[test]
fn rejects_collisions_across_every_pair_of_sibling_types() {
    for (left, right) in [
        (file("X", "a"), file("X", "b")),
        (dir("X", vec![]), dir("X", vec![])),
        (file("X", "a"), dir("X", vec![])),
        (file("X", "a"), set("X", "b")),
        (dir("X", vec![]), set("X", "b")),
        (set("X", "a"), set("X", "b")),
    ] {
        let err = materialize_plan(&PresentationPlan::new(vec![dir(
            "parent",
            vec![left, right],
        )]))
        .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert!(
            err.to_string().contains("parent") && err.to_string().contains("X"),
            "{err}"
        );
    }
}

#[test]
fn rejects_duplicate_ids_even_for_unreferenced_files() {
    let entries = vec![file("one", "same"), dir("sub", vec![file("two", "same")])];
    let err = materialize_plan(&PresentationPlan::new(entries)).unwrap_err();
    assert!(
        err.to_string().contains("same") && err.to_string().contains("sub/two"),
        "{err}"
    );
}

#[test]
fn rejects_ambiguous_and_dangling_references_before_encoding() {
    for entries in [
        vec![
            playlist(&["shared"]),
            file("one", "shared"),
            dir("sub", vec![set("two", "shared")]),
        ],
        vec![playlist(&["shared"])],
    ] {
        // With no encoders, a resolution error would mask a late reference check.
        let err = materialize_plan_with_encoders(&PresentationPlan::new(entries), &[]).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert!(err.to_string().contains("shared"), "{err}");
    }
}

#[test]
fn resolves_ordered_file_and_set_targets_from_the_playlists_parent() {
    let plan = PresentationPlan::new(vec![dir(
        "library",
        vec![
            dir(
                "lists",
                vec![dir(
                    "nested",
                    vec![
                        playlist(&["remote", "local", "set", "remote"]),
                        file("game.bin", "local"),
                    ],
                )],
            ),
            dir(
                "games",
                vec![file("game.bin", "remote"), set("Disc", "set")],
            ),
        ],
    )]);
    let mut encoders = encoders(vec![vec![inline("disc.cue")]]);
    encoders.extend(basic_v1::registry().build_encoders().unwrap());
    let root = materialize_plan_with_encoders(&plan, &encoders).unwrap();
    let list = root.find_file("library/lists/nested/list.m3u").unwrap();
    assert_eq!(
        list.backing,
        FileBacking::Inline(
            b"../../games/game.bin\ngame.bin\n../../games/Disc/disc.cue\n../../games/game.bin\n"
                .to_vec()
        )
    );
}

fn reader_artifact(size: u64, owner: Arc<()>) -> MaterializedArtifact {
    let handle = ReaderHandle::new("fixture", move || {
        let _keep_alive = &owner;
        Ok(Box::new(InlineReader::new(b"abc".to_vec())))
    });
    MaterializedArtifact::ReaderBacked { handle, size }
}

#[test]
fn rejects_oversized_reader_after_valid_set_and_releases_both_sets() {
    let owner = Arc::new(());
    let primary =
        |size| MaterializedNamedArtifact::new("disc.cue", reader_artifact(size, owner.clone()));
    let encoders = encoders(vec![vec![primary(2)], vec![primary(4)]]);
    let plan = PresentationPlan::new(vec![set("First", "first"), set("Second", "second")]);
    let err = materialize_plan_with_encoders(&plan, &encoders).unwrap_err();
    assert!(
        err.to_string().contains("Second") && err.to_string().contains("disc.cue"),
        "{err}"
    );
    assert_eq!(Arc::strong_count(&owner), 1);
}

#[test]
fn checks_source_extents_and_preserves_bounded_and_empty_members() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("backing");
    std::fs::write(&path, b"abc").unwrap();
    let source = |size| MaterializedArtifact::SourceBacked {
        source: SourceRef::new(path.to_str().unwrap()),
        size,
    };
    let err = prepare_set(vec![MaterializedNamedArtifact::new("disc.cue", source(4))]).unwrap_err();
    assert!(err.to_string().contains("disc.cue"), "{err}");

    for size in [0, 2, 3] {
        let root = prepare_set(vec![
            MaterializedNamedArtifact::new("disc.cue", source(size)),
            MaterializedNamedArtifact::new("track.bin", reader_artifact(size, Arc::new(()))),
        ])
        .unwrap();
        for file in root.find_directory("Disc").unwrap().files() {
            let mut reader = open_vfs_file(file).unwrap();
            let mut bytes = [0; 8];
            assert_eq!(reader.len(), size);
            assert_eq!(reader.read_at(0, &mut bytes).unwrap(), size as usize);
            assert_eq!(&bytes[..size as usize], &b"abc"[..size as usize]);
        }
    }
}
