use retromount::engine::preview::build_input_source;
use retromount::input::source::InputSourceKind;
use std::{fs::File, io::Write, path::Path};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

#[test]
fn selected_container_and_directory_collection_have_distinct_membership() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("library.ZIP");
    ZipWriter::new(File::create(&path).unwrap())
        .finish()
        .unwrap();
    let source = build_input_source(&path).unwrap();
    assert_eq!(source.kind(), InputSourceKind::Zip);
    assert!(source.enumerate().unwrap().is_empty());
    let mut writer = ZipWriter::new(File::create(&path).unwrap());
    for (name, method, bytes) in [
        ("d/e.txt", CompressionMethod::Deflated, &b""[..]),
        ("./d/a.bin", CompressionMethod::Stored, &b""[..]),
        ("other/e.txt", CompressionMethod::Stored, b"x"),
    ] {
        writer
            .start_file(
                name,
                SimpleFileOptions::default().compression_method(method),
            )
            .unwrap();
        writer.write_all(bytes).unwrap();
    }
    writer.finish().unwrap();
    let objects = source.enumerate().unwrap();
    assert_eq!(
        objects.iter().map(|o| o.name.as_str()).collect::<Vec<_>>(),
        ["./d/a.bin", "d/e.txt", "other/e.txt"]
    );
    for o in &objects[..2] {
        assert_eq!(o.content.size, 0);
        assert_eq!(o.content.open().unwrap().read_at(0, &mut [1]).unwrap(), 0);
    }
    let cue = &objects[1];
    assert_eq!(
        cue.namespace.siblings(cue).unwrap(),
        [Path::new("a.bin"), Path::new("e.txt")]
    );
    assert_eq!(
        cue.namespace
            .resolve(cue, Path::new(r"..\d\a.bin"))
            .unwrap()
            .name,
        "./d/a.bin"
    );
    for bad in ["../../escape", "/a", r"C:\a", r"\\host\file"] {
        assert!(cue.namespace.resolve(cue, Path::new(bad)).is_err());
    }
    let collection = build_input_source(dir.path()).unwrap().enumerate().unwrap();
    assert_eq!(collection.len(), 1);
    assert_eq!(collection[0].name, "library.ZIP");
}

#[test]
fn one_namespace_serves_more_replay_members_than_the_export_budget() {
    use retromount::core::vfs_resolver::open_file;
    use retromount::engine::components::Composer;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("many.zip");
    let mut writer = ZipWriter::new(File::create(&path).unwrap());
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for i in (0..145u16).rev() {
        writer
            .start_file(format!("roms/member{i:03}.nes"), options)
            .unwrap();
        writer.write_all(&i.to_le_bytes()).unwrap();
    }
    writer.finish().unwrap();
    let mut composer = Composer::default();
    composer.budget.exports_per_endpoint = 1;
    let trace = composer
        .prepare(build_input_source(&path).unwrap().as_ref(), "flat", None)
        .unwrap();
    assert_eq!(trace.objects.len(), 145);
    let bound = trace.source_binding.as_ref().unwrap();
    assert_eq!(bound.operation.id, "retromount.zip/namespace");
    for i in [144u16, 0, 64, 128, 63, 1] {
        let mut reader = open_file(&trace.output_vfs, &format!("member{i:03}.nes")).unwrap();
        let mut buf = [0; 3];
        assert_eq!(reader.read_at(0, &mut buf).unwrap(), 2);
        assert_eq!(&buf[..2], &i.to_le_bytes());
    }
}
