use super::*;
use crate::{
    core::{
        content::*, content_broker::Access, reader_cursor::ReaderCursor,
        reader_handle::ReaderHandle, source::SourceRef, source_resolver::namespace::Preparation,
        vfs_resolver::open_file,
    },
    engine::components::Composer,
    native::Discovery,
    policy::{
        default::{DefaultFormattingPolicy, DefaultNamingPolicy},
        ConflictPolicy,
    },
    readers::inline_reader::InlineReader,
};
use std::{io::Read, path::Path};

struct NumberDuplicates;
impl ConflictPolicy for NumberDuplicates {
    fn resolve_name_conflict(&self, name: &str, existing: &[String]) -> String {
        if existing.iter().any(|s| s == name) {
            (1..)
                .map(|n| format!("{name} ({n})"))
                .find(|p| !existing.contains(p))
                .unwrap()
        } else {
            name.into()
        }
    }
}

#[test]
fn standard_flat_grouped_compare_every_file_extent_name_and_playlist_byte() {
    let prep = Preparation::new().unwrap();
    let bind = |payload: &'static [u8]| {
        // An admitted extent can be a strict prefix of its underlying reader.
        let mut backing = payload.to_vec();
        backing.extend(b"unpublished tail");
        prep.account
            .register(
                ReaderHandle::new("parity", move || {
                    Ok(Box::new(InlineReader::new(backing.clone())))
                }),
                payload.len() as u64,
                Access::Replay,
            )
            .unwrap()
    };
    let original = bind(b"no parts");
    let empty = GameContent {
        original: Some(original),
        id: ContentId::new("game"),
        source: SourceRef::new("game"),
        title: "Empty".into(),
        platform: Platform::Ps1,
        parts: vec![],
        consumed_sources: vec![],
    };
    let mut game = empty.clone();
    game.title = "Title".into();
    for (num, label, bytes) in [
        (10, "ten.chd", &b"ten"[..]),
        (2, "two.cue", b"first two"),
        (2, "other.iso", b"next two"),
    ] {
        game.parts.push(GamePart::Disc(DiscPart {
            original: Some(bind(bytes)),
            native_chd: None,
            source: SourceRef::new(label),
            disc_number: num,
            cd_disc: None,
            logical_disc: None,
            consumed_sources: vec![],
        }));
    }
    let mut single = game.clone();
    single.parts.truncate(1);
    let items = [
        NormalizedContent::Game(empty),
        NormalizedContent::Game(game),
        NormalizedContent::Game(single),
    ];
    let composer = Composer {
        discovery: Discovery {
            explicit_only: true,
            extra_roots: vec![std::env::var_os("RETROMOUNT_PROVIDER_ROOT").unwrap().into()],
            catalogue_roots: vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("catalog")],
            ..Default::default()
        },
        ..Default::default()
    };
    let inventory = composer.inventory().unwrap();
    let session = composer.session(&inventory, None).unwrap();
    let policy = PolicySet::new(
        Box::new(DefaultNamingPolicy),
        Box::new(DefaultFormattingPolicy),
        Box::new(NumberDuplicates),
    );
    for (name, parent, empty, single) in [
        ("flat", "", "Empty", "Title (Disc 10).cue (1)"),
        (
            "grouped",
            "ps1/Title/",
            "ps1/Empty/Empty",
            "ps1/Title (1)/Title (Disc 10).cue",
        ),
    ] {
        let doc = inventory.catalogue().presentation(name).unwrap();
        let plan = PresentationPlan::compile(&doc, &items, inventory.catalogue(), &policy).unwrap();
        let mut reports = vec![];
        let mut publication = prep.account.publication();
        let tree = plan
            .materialize(
                &session,
                &|_| Default::default(),
                &prep.account,
                &mut publication,
                &mut reports,
            )
            .unwrap();
        publication.check_providers().unwrap();
        let mut expected = BTreeMap::from([
            (empty.to_string(), &b"no parts"[..]),
            (single.to_string(), &b"ten"[..]),
        ]);
        for (path, bytes) in [
            ("Title (Disc 2).cue", &b"first two"[..]),
            ("Title (Disc 2).cue (1)", b"next two"),
            ("Title (Disc 10).cue", b"ten"),
            (
                "Title.m3u",
                b"Title (Disc 2).cue\nTitle (Disc 2).cue (1)\nTitle (Disc 10).cue\n",
            ),
        ] {
            expected.insert(format!("{parent}{path}"), bytes);
        }
        assert_eq!(
            plan.occurrences()
                .iter()
                .map(Occurrence::primary_path)
                .collect::<BTreeSet<_>>(),
            expected.keys().cloned().collect()
        );
        for (path, bytes) in expected {
            if let crate::core::vfs::FileBacking::Reader(handle) =
                &tree.find_file(&path).unwrap().backing
            {
                let (owner, grant) = handle.grant().unwrap().credentials();
                let info = owner.describe(grant).unwrap();
                assert_eq!(info.length, bytes.len() as u64);
                assert_eq!(info.policy.access, Access::Replay);
                assert!(info.policy.open && !info.policy.derive && !info.policy.delegate);
            }
            let mut actual = vec![];
            ReaderCursor::new(open_file(&tree, &path).unwrap())
                .read_to_end(&mut actual)
                .unwrap();
            assert_eq!(actual, bytes, "{name}/{path}");
        }
    }
}

#[path = "../../../tests/support/cd_chd.rs"]
mod cd_chd;

#[test]
fn published_optical_members_retain_each_admitted_grants_access() {
    use crate::{core::vfs::FileBacking, input::zip_source::ZipInputSource};
    use std::{fs::File, io::Write};
    use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("disc.zip");
    let native = cd_chd::cd_chd_fixture(true);
    for (compression, access) in [
        (CompressionMethod::Stored, Access::RandomAccess),
        (CompressionMethod::Deflated, Access::Replay),
    ] {
        let mut zip = ZipWriter::new(File::create(&path).unwrap());
        for (name, bytes, method) in [
            (
                "Demo.cue",
                &b"FILE \"d.bin\" BINARY\n TRACK 01 AUDIO\n INDEX 01 00:00:00\n"[..],
                CompressionMethod::Stored,
            ),
            ("d.bin", &[0x51; 2352], CompressionMethod::Stored),
            ("Demo.sbi", b"SBI\0\x00\x02\x00\x01abcdefghij", compression),
            ("Native.chd", native.as_slice(), CompressionMethod::Stored),
            (
                "Native.sbi",
                b"SBI\0\x00\x02\x00\x01ABCDEFGHIJ",
                compression,
            ),
        ] {
            zip.start_file(
                name,
                SimpleFileOptions::default().compression_method(method),
            )
            .unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
        let trace = Composer::default()
            .prepare(&ZipInputSource::new(&path), "duckstation", None)
            .unwrap();
        for (title, suffix, size, mode) in [
            ("Demo", " (Track 01).bin", 2352, Access::RandomAccess),
            ("Demo", ".sbi", 18, access),
            ("Native", ".chd", native.len() as u64, Access::RandomAccess),
            ("Native", ".sbi", 18, access),
        ] {
            let file = trace
                .output_vfs
                .find_file(&format!("PS1/{title}/{title} (Disc 1){suffix}"))
                .unwrap();
            let FileBacking::Reader(handle) = &file.backing else {
                panic!("expected a live member")
            };
            let (owner, grant) = handle.grant().unwrap().credentials();
            let info = owner.describe(grant).unwrap();
            assert_eq!(
                (file.size, info.length, info.policy.access),
                (size, size, mode)
            );
            assert!(info.policy.open && !info.policy.derive && !info.policy.delegate);
        }
    }
}
