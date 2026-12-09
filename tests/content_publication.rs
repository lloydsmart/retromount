#[path = "support/basic_v1.rs"]
mod basic_v1;
#[path = "support/legacy_compile.rs"]
mod legacy_compile;
use std::fs;
use std::io;
use std::sync::{Arc, Mutex, Weak};

use crate::legacy_compile::compile_presentation_spec;
use retromount::core::content::{DiscMedia, LogicalDisc, NormalizedContent};
use retromount::core::reader_handle::ReaderHandle;
use retromount::core::source::SourceObject;
use retromount::core::vfs_reader::open_vfs_file;
use retromount::engine::components::pipeline_components;
use retromount::engine::pipeline::{
    run_pipeline_with_plan_builder, PipelineOptions, PipelineTrace,
};
use retromount::input::directory_source::DirectoryInputSource;
use retromount::input::source::{InputSource, InputSourceKind};
use retromount::output::capabilities::{CapabilityRequirements, ContentType, Format};
use retromount::output::plan::{ContentArtifact, PlanEntry, PlannedArtifactKind, PresentationPlan};
use retromount::policy::PolicySet;

struct TrackedCollection {
    directory: tempfile::TempDir,
    factories: Mutex<Vec<Weak<()>>>,
}

impl TrackedCollection {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        fs::write(directory.path().join("first.dat"), b"first").unwrap();
        fs::write(directory.path().join("second.dat"), b"second").unwrap();
        Self {
            directory,
            factories: Mutex::default(),
        }
    }

    fn run(
        &self,
        plan: impl FnOnce(PresentationPlan) -> PresentationPlan,
    ) -> io::Result<PipelineTrace> {
        let components = pipeline_components("flat").unwrap();
        run_pipeline_with_plan_builder(
            self,
            components.identifier.as_ref(),
            components.decoder.as_ref(),
            &components.policy,
            &PipelineOptions {
                plugin_registry: Some(&basic_v1::registry()),
                ..Default::default()
            },
            |items: &[NormalizedContent], policy: &PolicySet| {
                plan(compile_presentation_spec(
                    &retromount::output::presentation_file::parse_presentation_yaml(include_str!(
                        "support/bytes-v1.yaml"
                    ))
                    .unwrap()
                    .spec,
                    items,
                    policy,
                ))
            },
        )
    }
}

impl InputSource for TrackedCollection {
    fn kind(&self) -> InputSourceKind {
        InputSourceKind::Directory
    }

    fn enumerate(&self) -> io::Result<Vec<SourceObject>> {
        let mut objects = DirectoryInputSource::new(self.directory.path()).enumerate()?;
        for object in &mut objects {
            let lifetime = Arc::new(());
            self.factories
                .lock()
                .unwrap()
                .push(Arc::downgrade(&lifetime));
            let file = object.content.handle.clone();
            object.content.handle = ReaderHandle::new("same display id", move || {
                let _keep = &lifetime;
                file.open()
            });
        }
        Ok(objects)
    }
}

#[test]
fn unopened_output_and_final_lease_retain_only_the_selected_factory() {
    let source = TrackedCollection::new();
    let trace = source
        .run(|mut plan| {
            plan.entries.truncate(1);
            plan
        })
        .unwrap();
    let factories = source.factories.lock().unwrap().clone();
    assert_eq!(factories.len(), 2);
    assert!(factories[1].upgrade().is_none());
    assert!(trace.objects[0].object.content.open().is_err());
    let file = trace.output_vfs.files().next().unwrap().clone();
    drop(trace);
    assert!(factories[0].upgrade().is_some());
    let mut reader = open_vfs_file(&file).unwrap();
    drop(file);
    assert!(factories[0].upgrade().is_some());
    let mut buf = [0; 5];
    assert_eq!(reader.read_at(0, &mut buf).unwrap(), 5);
    assert_eq!(&buf, b"first");
    drop(reader);
    assert!(factories[0].upgrade().is_none());
}

#[test]
fn failed_materialization_validation_or_late_adoption_reclaims_every_factory() {
    for failure in [
        "no encoder",
        "duplicate name",
        "oversized output",
        "unbound locator",
        "late adoption",
    ] {
        let source = TrackedCollection::new();
        let result = source.run(|mut plan| {
            let PlanEntry::File(first) = &plan.entries[0] else {
                panic!()
            };
            let name = first.name.clone();
            let PlanEntry::File(second) = &mut plan.entries[1] else {
                panic!()
            };
            let PlannedArtifactKind::SourceBacked(inputs) = &mut second.artifact.kind else {
                panic!("expected source-backed fixture");
            };
            let input = &mut inputs.inputs[0];
            match failure {
                "no encoder" => second.artifact.requirements.format = Some(Format::Chd),
                "duplicate name" => second.name = name,
                "oversized output" => input.size = Some(1000),
                "unbound locator" => input.original = None,
                "late adoption" => {
                    // The first file adopts successfully. The next materialized
                    // projection advertises a larger extent than its grant.
                    let disc = LogicalDisc {
                        media: DiscMedia::Dvd,
                        sector_size: 2048,
                        sector_count: 1,
                        content: input.original.as_ref().unwrap().handle.clone(),
                    };
                    second.artifact.requirements =
                        CapabilityRequirements::new(ContentType::Disc).with_format(Format::Iso);
                    second.artifact.kind =
                        PlannedArtifactKind::ContentBacked(ContentArtifact::LogicalDisc(disc));
                }
                _ => unreachable!(),
            }
            plan
        });
        assert!(result.is_err(), "{failure}");
        let factories = source.factories.lock().unwrap();
        assert_eq!(factories.len(), 2);
        assert!(
            factories.iter().all(|factory| factory.upgrade().is_none()),
            "{failure}"
        );
    }
}

#[test]
fn replacement_fails_existing_and_future_opens_without_affecting_other_files() {
    let source = TrackedCollection::new();
    let root = source.run(|plan| plan).unwrap().output_vfs;
    let mut files = root.files();
    let first = files.next().unwrap();
    let second = files.next().unwrap();
    let mut reader = open_vfs_file(first).unwrap();
    let path = source.directory.path().join("first.dat");
    let replacement = source.directory.path().join("replacement");
    fs::write(&replacement, b"other").unwrap();
    let file = fs::OpenOptions::new()
        .write(true)
        .open(&replacement)
        .unwrap();
    // Unix compares inode identity even if length and mtime match exactly.
    #[cfg(unix)]
    let timestamp = fs::metadata(&path).unwrap().modified().unwrap();
    #[cfg(not(unix))]
    let timestamp = std::time::SystemTime::UNIX_EPOCH;
    file.set_modified(timestamp).unwrap();
    drop(file);
    fs::rename(replacement, path).unwrap();
    assert!(reader.read_at(1, &mut [0; 2]).is_err());
    assert!(open_vfs_file(first).is_err());
    let mut buf = [0; 6];
    assert_eq!(
        open_vfs_file(second).unwrap().read_at(0, &mut buf).unwrap(),
        6
    );
    assert_eq!(&buf, b"second");
}
