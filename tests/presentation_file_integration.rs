use std::fs;
use std::io::Read;
use std::process::Command;

use retromount::core::content::ContentMeta;
use retromount::core::reader_cursor::ReaderCursor;
use retromount::core::vfs_resolver::open_file;
use retromount::engine::components::pipeline_components;
use retromount::engine::pipeline::run_pipeline_with_presentation_trace;
use retromount::input::directory_source::DirectoryInputSource;

#[test]
fn inspect_accepts_an_external_yaml_presentation() {
    let temp_dir = tempfile::tempdir().unwrap();
    let input_path = temp_dir.path().join("payload.dat");
    let presentation_path = temp_dir.path().join("bytes.yaml");

    fs::write(&input_path, b"external presentation bytes").unwrap();
    fs::write(
        &presentation_path,
        r#"
version: 1
name: external-bytes
layout:
  type: literal_root
  path: Files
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

    let output = Command::new(env!("CARGO_BIN_EXE_retromount"))
        .arg("inspect")
        .arg(&input_path)
        .arg("--presentation")
        .arg(&presentation_path)
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "inspect failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("Output VFS:"));
    assert!(stdout.contains("Files/"));
    assert!(
        stdout.contains("payload.dat"),
        "unexpected output:\n{stdout}"
    );
}

#[test]
fn inspect_reports_external_presentation_validation_errors() {
    let temp_dir = tempfile::tempdir().unwrap();
    let input_path = temp_dir.path().join("payload.dat");
    let presentation_path = temp_dir.path().join("invalid.yaml");

    fs::write(&input_path, b"bytes").unwrap();
    fs::write(
        &presentation_path,
        r#"
version: 99
name: invalid
layout:
  type: flat
files: []
"#,
    )
    .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_retromount"))
        .arg("inspect")
        .arg(&input_path)
        .arg("--presentation")
        .arg(&presentation_path)
        .output()
        .unwrap();

    assert!(!output.status.success());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.contains("unsupported schema version 99"));
    assert!(stderr.contains("failed to load presentation"));
    assert!(stderr.contains("invalid.yaml"));
}

#[test]
fn flat_and_grouped_publish_distinct_text_inputs_with_the_same_semantic_id() {
    let directory = tempfile::tempdir().unwrap();
    let files = [
        ("readme.txt", "plain text\n"),
        ("readme.md", "# Markdown\n"),
    ];
    for (name, body) in files {
        fs::write(directory.path().join(name), body).unwrap();
    }
    for layout in ["flat", "grouped"] {
        let components = pipeline_components(layout).unwrap();
        let trace = run_pipeline_with_presentation_trace(
            &DirectoryInputSource::new(directory.path()),
            components.identifier.as_ref(),
            components.decoder.as_ref(),
            &components.presentation,
            &components.policy,
        )
        .unwrap();
        assert_eq!(trace.normalized.len(), 2);
        assert!(trace
            .normalized
            .iter()
            .all(|item| item.id().0.as_ref() == "readme"));
        assert_eq!(trace.output_vfs.files().count(), 2);
        for (name, expected) in files {
            let mut bytes = Vec::new();
            ReaderCursor::new(open_file(&trace.output_vfs, name).unwrap())
                .read_to_end(&mut bytes)
                .unwrap();
            assert_eq!(bytes, expected.as_bytes(), "{layout}/{name}");
        }
    }
}
