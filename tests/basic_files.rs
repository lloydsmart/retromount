//! The same publication and read checks run against the pre-cutover and native encoders.
use retromount::{
    core::{content_broker::Access, vfs::FileBacking, vfs_reader::open_vfs_file},
    engine::{components::Composer, preview::build_input_source},
};
use std::{fs, io::Write};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

#[test]
fn basic_files_preserve_extent_authority_and_independent_offset_reads() {
    let tmp = tempfile::tempdir().unwrap();
    let directory = tmp.path().join("files");
    fs::create_dir(&directory).unwrap();
    let payload: Vec<_> = (0..8197).map(|i| (i % 251) as u8).collect();
    let files = [
        ("Data.odd", payload.as_slice()),
        ("Game.nes", &payload[3..1111]),
        ("README.txt", &b"text\n"[..]),
        ("Empty.dat", &[]),
    ];
    for (name, bytes) in files {
        fs::write(directory.join(name), bytes).unwrap();
    }
    for (method, access) in [
        (None, Access::RandomAccess),
        (Some(CompressionMethod::Stored), Access::RandomAccess),
        (Some(CompressionMethod::Deflated), Access::Replay),
    ] {
        let path = if let Some(method) = method {
            let path = tmp.path().join("sources.zip");
            let mut archive = ZipWriter::new(fs::File::create(&path).unwrap());
            for (name, bytes) in files {
                archive
                    .start_file(
                        name,
                        SimpleFileOptions::default().compression_method(method),
                    )
                    .unwrap();
                archive.write_all(bytes).unwrap();
            }
            archive.finish().unwrap();
            path
        } else {
            directory.clone()
        };
        let source = build_input_source(&path).unwrap();
        let trace = Composer::default()
            .prepare(source.as_ref(), "flat", None)
            .unwrap();
        assert_eq!(trace.output_vfs.files().count(), files.len());
        let binding = &trace.native_bindings["Data.odd"];
        assert_eq!(binding.operation.id, "retromount.basic/source-bytes");
        assert_eq!(binding.protocol, 2);
        #[cfg(target_os = "linux")]
        assert!(!std::path::Path::new("/proc")
            .join(binding.pid.to_string())
            .exists());
        for (name, bytes) in files {
            let file = trace.output_vfs.find_file(name).unwrap();
            assert_eq!(file.size, bytes.len() as u64);
            assert!(matches!(file.backing, FileBacking::Reader(_)));
            assert_eq!(
                trace
                    .objects
                    .iter()
                    .find(|o| o.object.name == name)
                    .unwrap()
                    .object
                    .content
                    .mode(),
                access
            );
            let mut readers = [open_vfs_file(file).unwrap(), open_vfs_file(file).unwrap()];
            for (i, offset) in [
                7,
                bytes.len(),
                1,
                7,
                bytes.len().saturating_sub(2),
                0,
                bytes.len() + 1,
            ]
            .into_iter()
            .enumerate()
            {
                let mut buf = [0; 11];
                let n = readers[i % 2].read_at(offset as u64, &mut buf).unwrap();
                let start = offset.min(bytes.len());
                assert_eq!(
                    &buf[..n],
                    &bytes[start..(start + buf.len()).min(bytes.len())]
                );
            }
            let mut actual = vec![];
            std::io::Read::read_to_end(
                &mut retromount::core::reader_cursor::ReaderCursor::new(
                    readers.into_iter().next().unwrap(),
                ),
                &mut actual,
            )
            .unwrap();
            assert_eq!(actual, bytes);
        }
    }
}

#[test]
fn native_source_contracts_reject_logical_and_nonempty_sequential_inputs() {
    use retromount::{
        core::{
            content::{DiscMedia, LogicalDisc},
            content_broker::{ContentBroker, GrantPolicy},
        },
        engine::components::key,
        native::{
            resolution::{BoundInput, Outcome, Policy, Rejection, Request, Target},
            Discovery, Session,
        },
        output::plan::ContentArtifact,
    };
    use retromount_protocol::native::contracts::Shape;
    let inv = Discovery::default().scan().unwrap();
    let session = Session::new(&inv);
    let broker = ContentBroker::default();
    let recipient = broker.recipient().unwrap();
    let content = |bytes: &[u8], access| {
        let id = broker
            .register_generated(
                recipient.id(),
                bytes,
                GrantPolicy {
                    access,
                    open: true,
                    derive: true,
                    delegate: true,
                },
            )
            .unwrap();
        broker.input_content(recipient.id(), id).unwrap()
    };
    let resolve = |input| {
        session.resolve(
            Request {
                target: Target::Representation {
                    contract: key("source-disc").unwrap(),
                    shape: Shape::File,
                },
                guarantees: Default::default(),
            },
            input,
            Policy::default(),
        )
    };
    let logical = ContentArtifact::LogicalDisc(LogicalDisc {
        media: DiscMedia::Cd,
        sector_size: 2048,
        sector_count: 1,
        content: content(&[0; 2048], Access::RandomAccess).handle,
    });
    let sequential = content(b"x", Access::Sequential);
    let empty = content(b"", Access::Sequential);
    for (input, reason) in [
        (BoundInput::Disc(&logical), Rejection::View),
        (BoundInput::Bytes(&sequential), Rejection::Access),
    ] {
        let report = resolve(input);
        assert!(matches!(report.outcome, Outcome::NoEligibleImplementation));
        assert_eq!(
            report
                .candidates
                .iter()
                .find(|c| c.operation.id == "retromount.basic/source-disc")
                .unwrap()
                .rejection,
            Some(reason)
        );
    }
    assert!(matches!(
        resolve(BoundInput::Bytes(&empty)).outcome,
        Outcome::Bound(_)
    ));
}

#[test]
fn playlist_preserves_the_full_pre_cutover_path_budget_and_lf_bytes() {
    use retromount::core::content::DiscMedia;
    use retromount::engine::components::key;
    let tmp = tempfile::tempdir().unwrap();
    let title = "D".repeat(190);
    let mut expected = Vec::new();
    for number in 1..=80 {
        let stem = format!("{title} (Disc {number})");
        fs::write(tmp.path().join(format!("{stem}.iso")), [0; 2048]).unwrap();
        writeln!(expected, "{stem}.cue").unwrap();
    }
    assert_eq!(expected.len(), 16391);
    let source = build_input_source(tmp.path()).unwrap();
    let mut composer = Composer::default();
    composer.context.media = Some(DiscMedia::Cd);
    composer.context.platform = Some(key("ps1").unwrap());
    let trace = composer.prepare(source.as_ref(), "flat", None).unwrap();
    let path = format!("{title}.m3u");
    assert_eq!(
        trace.native_bindings[&path].operation.id,
        "retromount.basic/m3u"
    );
    assert_eq!(
        trace.output_vfs.find_file(&path).unwrap().backing,
        FileBacking::Inline(expected)
    );
}
