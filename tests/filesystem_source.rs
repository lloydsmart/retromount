//! Run the same source assertions before and after the filesystem cutover.
use retromount::{
    core::{content_broker::Access, source::SourceOrigin},
    engine::preview::build_input_source,
};
use std::{fs, io, path::Path};

#[test]
fn selected_root_preserves_order_native_origins_and_companion_scope() -> io::Result<()> {
    let dir = tempfile::Builder::new().prefix("source-").tempdir_in(".")?;
    let absolute = dir.path().canonicalize()?;
    let relative = Path::new(absolute.file_name().unwrap());
    for sub in ["a/nested", "b", "empty"] {
        fs::create_dir_all(relative.join(sub))?;
    }
    let files: &[(&str, &[u8])] = &[
        ("a/nested/game.cue", b"cue"),
        ("a/track.bin", b"1234"),
        ("b/track.bin", b""),
        ("caf\u{e9}.txt", b"hello"),
    ];
    for (name, data) in files {
        fs::write(relative.join(name), data)?;
    }
    for root in [relative, absolute.as_path()] {
        let enumerate = |p: &Path| build_input_source(p).unwrap().enumerate();
        let objects = enumerate(root)?;
        assert_eq!(objects.len(), files.len());
        for (o, &(name, data)) in objects.iter().zip(files) {
            assert_eq!(o.name, name);
            assert_eq!(o.origin, SourceOrigin::Filesystem(root.join(name)));
            assert_eq!(
                o.source.to_string(),
                root.join(Path::new(name).components().collect::<std::path::PathBuf>())
                    .display()
                    .to_string()
            );
            assert_eq!(o.content.size, data.len() as u64);
            assert_eq!(o.content.mode(), Access::RandomAccess);
            let mut buf = [0; 8];
            let n = o.content.open()?.read_at(0, &mut buf)?;
            assert_eq!(&buf[..n], data);
        }
        let cue = &objects[0];
        let companion = cue.namespace.resolve(cue, Path::new(r"..\.\track.bin"))?;
        assert_eq!(companion.origin, objects[1].origin);
        let single = enumerate(&root.join(files[0].0))?;
        assert_eq!(single.len(), 1);
        let cue = &single[0];
        assert!(cue
            .namespace
            .resolve(cue, Path::new("../track.bin"))
            .is_err());
        assert!(enumerate(&root.join("empty"))?.is_empty());
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn enumeration_preserves_distinct_non_utf8_names_and_rejects_ancestor_loop() -> io::Result<()> {
    use std::os::unix::{ffi::OsStrExt, fs::symlink};
    let dir = tempfile::tempdir()?;
    let names = [b"x\xfe".as_slice(), b"x\xff".as_slice()];
    for name in names {
        fs::write(dir.path().join(std::ffi::OsStr::from_bytes(name)), name)?;
    }
    // A self-link cannot resolve to a regular file or directory.
    symlink("unresolved", dir.path().join("unresolved"))?;
    let source = build_input_source(dir.path()).unwrap();
    let objects = source.enumerate()?;
    assert_eq!(objects[0].namespace.siblings(&objects[0])?.len(), 2);
    assert_eq!(objects.len(), 2);
    assert_ne!(objects[0].source, objects[1].source);
    for object in &objects {
        let encoded = serde_json::to_value(object)?;
        assert!(encoded["origin"]["Filesystem"]["unix_hex"].is_string());
    }
    for name in names {
        let origin = SourceOrigin::Filesystem(dir.path().join(std::ffi::OsStr::from_bytes(name)));
        let object = objects.iter().find(|o| o.origin == origin).unwrap();
        let mut bytes = [0; 2];
        assert_eq!(object.content.open()?.read_at(0, &mut bytes)?, bytes.len());
        assert_eq!(bytes, name);
    }
    symlink(dir.path(), dir.path().join("back"))?;
    assert!(source.enumerate().is_err());
    Ok(())
}

#[test]
fn multiple_pages_include_each_member_once_and_reject_foreign_objects() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let expected: Vec<_> = (0..1025).map(|i| format!("member-{i:04}.dat")).collect();
    for name in expected.iter().rev() {
        fs::write(dir.path().join(name), [])?;
    }
    let source = build_input_source(dir.path()).unwrap();
    let objects = source.enumerate()?;
    assert_eq!(
        objects.iter().map(|o| &o.name).collect::<Vec<_>>(),
        expected.iter().collect::<Vec<_>>()
    );
    let first = &objects[0];
    let mut siblings = first.namespace.siblings(first)?;
    siblings.sort();
    assert_eq!(
        siblings,
        expected
            .iter()
            .map(std::path::PathBuf::from)
            .collect::<Vec<_>>()
    );
    let selected = build_input_source(&dir.path().join(&expected[0]))
        .unwrap()
        .enumerate()?;
    assert!(first.namespace.siblings(&selected[0]).is_err());
    fs::write(dir.path().join(&expected[1]), b"replaced extent")?;
    assert!(first
        .namespace
        .resolve(first, Path::new(&expected[1]))
        .is_err());
    Ok(())
}
