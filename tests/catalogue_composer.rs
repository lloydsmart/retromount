//! Cross-entry-point acceptance for the installed catalogue. All discovery in
//! this suite uses explicit roots, including subprocesses launched outside the checkout.
use retromount::{
    core::{reader_cursor::ReaderCursor, vfs_reader::open_vfs_file},
    engine::{components::Composer, mount::prepare_mount},
    mount::session::{MountNodeKind, MountSession},
    native::Discovery,
};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Output},
};

fn standard() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("catalog")
}
fn provider_root() -> PathBuf {
    std::env::var_os("RETROMOUNT_PROVIDER_ROOT").unwrap().into()
}
fn composer() -> Composer {
    Composer {
        discovery: Discovery {
            explicit_only: true,
            catalogue_roots: vec![standard()],
            extra_roots: vec![provider_root()],
            ..Default::default()
        },
        ..Default::default()
    }
}
fn cli(cwd: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_retromount"))
        .current_dir(cwd)
        .env_remove("RETROMOUNT_CATALOGUE_ROOT")
        .env("RUST_LOG", "info")
        .args(args)
        .output()
        .unwrap()
}
fn success(output: Output) -> String {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}
fn failure(output: Output) -> String {
    assert!(!output.status.success());
    String::from_utf8(output.stderr).unwrap()
}
fn snapshot(session: &MountSession) -> BTreeMap<String, Vec<u8>> {
    fn visit(session: &MountSession, id: u64, path: &str, files: &mut BTreeMap<String, Vec<u8>>) {
        for entry in session.children(id).unwrap() {
            let name = format!("{path}/{}", entry.name);
            match &entry.kind {
                MountNodeKind::Directory { .. } => visit(session, entry.inode, &name, files),
                MountNodeKind::File { file } => {
                    let mut bytes = vec![];
                    ReaderCursor::new(open_vfs_file(file).unwrap())
                        .read_to_end(&mut bytes)
                        .unwrap();
                    assert_eq!(file.size, bytes.len() as u64);
                    files.insert(name, bytes);
                }
            }
        }
    }
    let mut files = BTreeMap::new();
    visit(session, session.root_inode(), "", &mut files);
    files
}

#[test]
fn standard_references_across_preview_inspect_configured_and_mount() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().join("config");
    fs::create_dir(&base).unwrap();
    let iso = (0..2048).map(|n| (n % 251) as u8).collect::<Vec<_>>();
    fs::write(base.join("Game.iso"), &iso).unwrap();
    fs::write(base.join("Game.sfc"), b"rom bytes").unwrap();
    for (name, source, target) in [
        ("flat", "Game.sfc", "/Game.sfc"),
        ("grouped", "Game.sfc", "/snes/Game/Game.sfc"),
        ("opl", "Game.iso", "/DVD/Game.iso"),
        (
            "duckstation",
            "Game.iso",
            "/PS1/Game/Game (Disc 1) (Track 01).bin",
        ),
    ] {
        let file = standard()
            .join("presentations")
            .join(format!("{name}.yaml"));
        let expected =
            snapshot(&prepare_mount(&base.join(source), name, &composer(), None).unwrap());
        assert_eq!(
            expected[target],
            if source.ends_with(".iso") {
                iso.clone()
            } else {
                b"rom bytes".to_vec()
            }
        );
        let mut trees = vec![];
        for reference in [
            name.to_string(),
            format!("retromount.{name}@1"),
            file.to_str().unwrap().into(),
        ] {
            let flags = [
                "--explicit-roots-only",
                "--catalogue-root",
                standard().to_str().unwrap_or_default(),
                "--provider-root",
                provider_root().to_str().unwrap(),
                "--presentation",
                &reference,
            ]
            .map(str::to_owned);
            let run = |args: &[&str]| {
                let mut args = args.to_vec();
                args.extend(flags.iter().map(String::as_str));
                success(cli(&base, &args))
            };
            let preview = run(&["phase3-preview", source]);
            let report = run(&["inspect", source]);
            assert_eq!(preview, report.split_once("Output VFS:\n").unwrap().1);
            let config = json!([{"name":"stage","source":source,"mount":"mnt","presentation":reference,
                "catalogue_roots":[standard()],"provider_roots":[provider_root()],"explicit_roots_only":true}]);
            fs::write(base.join("view.yaml"), config.to_string()).unwrap();
            let out = cli(tmp.path(), &["--config", "config/view.yaml"]);
            let log = String::from_utf8(out.stderr).unwrap();
            assert!(out.status.success(), "{log}");
            let logged = log
                .lines()
                .filter_map(|line| line.split_once("  VFS ").map(|(_, v)| v))
                .collect::<Vec<_>>()
                .join("\n");
            assert_eq!(logged, preview.trim_end());
            assert_eq!(
                snapshot(
                    &prepare_mount(&base.join(source), &reference, &composer(), None).unwrap()
                ),
                expected
            );
            trees.push(preview);
        }
        assert_eq!(trees[1..], trees[..2]);
    }
}

#[test]
fn independent_document_profile_context_config_paths_and_trust() {
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().join("views");
    fs::create_dir_all(folder.join("data/platforms")).unwrap();
    fs::create_dir(folder.join("data/intake-profiles")).unwrap();
    fs::write(
        folder.join("data/platforms/new.json"),
        json!({"schema_version":1,"name":"My system","contract":{"id":"example.system","major":2}})
            .to_string(),
    )
    .unwrap();
    let profile = json!({"schema_version":1,"contract":{"id":"example.intake","major":1},
        "formats":[{"id":"retromount.iso","major":1}],"defaults":{"platform":{"id":"example.system","major":2},"media":"dvd"},
        "requires":{"input_format":{"id":"retromount.iso","major":1}}});
    fs::write(
        folder.join("data/intake-profiles/custom.json"),
        profile.to_string(),
    )
    .unwrap();
    let v2 = fs::read_to_string(standard().join("presentations/opl.yaml"))
        .unwrap()
        .replace("retromount.logical-optical", "example.intake")
        .replace("retromount.opl", "example.document")
        .replace("retromount.ps2, major: 1", "example.system, major: 2")
        .replace("name: opl", "name: independent");
    fs::write(folder.join("custom.yml"), v2).unwrap();
    fs::write(folder.join("Disc.data"), vec![42; 2048]).unwrap();
    // Paths are relative to this explicitly selected config, including the document.
    let mut config = json!([{"name":"example","source":"Disc.data","mount":"mnt","media":"cd",
        "presenter":"custom.yml","encoder":"old setting","provider_roots":[provider_root()],"catalogue_roots":[standard(),"data"],"explicit_roots_only":true,
        "provider_policy":{"pins":{"retromount.logical-iso":"retromount.logical-iso/iso"}}}]);
    let write =
        |config: &Value| fs::write(folder.join("retromount.yaml"), config.to_string()).unwrap();
    write(&config);
    let out = cli(tmp.path(), &["--config", "views/retromount.yaml"]);
    let log = String::from_utf8(out.stderr).unwrap();
    assert!(out.status.success(), "{log}");
    assert!(
        log.contains("VFS     Disc.iso")
            && log.contains("VFS   CD/")
            && log.contains("Platform: example.system")
            && log.contains("encoder setting 'old setting' is ignored"),
        "{log}"
    );
    assert!(!success(cli(
        &folder,
        &[
            "inspect",
            "Disc.data",
            "--view",
            "custom.yml",
            "--catalogue-root",
            "data",
            "--catalogue-root",
            standard().to_str().unwrap(),
            "--explicit-roots-only",
            "--provider-root",
            provider_root().to_str().unwrap(),
            "--input-format",
            "iso",
            "--media",
            "cd"
        ]
    ))
    .is_empty());
    config[0]["provider_policy"]["enabled"]["retromount.logical-iso"] = json!(false);
    write(&config);
    assert!(failure(cli(&folder, &["--config", "retromount.yaml"])).contains("UnsatisfiedPin"));
    config[0]["provider_roots"] = json!(["providers"]);
    write(&config);
    assert!(failure(cli(&folder, &[])).contains("explicitly selected --config"));
    config[0]["presentation"] = json!("flat");
    write(&config);
    assert!(failure(cli(&folder, &[])).contains("defines both"));
    assert!(failure(cli(
        &folder,
        &[
            "inspect",
            "Disc.data",
            "--presentation",
            "opl",
            "--view",
            "flat"
        ]
    ))
    .contains("only one"));
}

#[test]
fn catalogue_coalescing_alias_ambiguity_conflicts_and_partial_installation() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path();
    for dir in ["aliases", "presentations", "intake-profiles"] {
        fs::create_dir(data.join(dir)).unwrap();
    }
    fs::write(data.join("payload.dat"), b"bytes").unwrap();
    let installed = standard().join("presentations/flat.yaml");
    let text = fs::read_to_string(&installed).unwrap();
    fs::write(
        data.join("presentations/flat.yaml"),
        format!("# mirror\n{text}"),
    )
    .unwrap();
    let root = standard();
    let run = |reference: &str| {
        cli(
            data,
            &[
                "inspect",
                "payload.dat",
                "--explicit-roots-only",
                "--catalogue-root",
                data.to_str().unwrap(),
                "--catalogue-root",
                root.to_str().unwrap(),
                "--provider-root",
                provider_root().to_str().unwrap(),
                "--presentation",
                reference,
            ],
        )
    };
    assert!(success(run("flat")).contains("payload.dat"));
    fs::write(data.join("aliases/extra.json"),json!({"schema_version":1,"contract":{"id":"flat","major":1},"target":{"id":"retromount.grouped","major":1}}).to_string()).unwrap();
    let err = failure(run("flat"));
    assert!(
        err.contains("retromount.flat@1") && err.contains("retromount.grouped@1"),
        "{err}"
    );
    success(run("retromount.flat"));
    fs::write(
        data.join("presentations/odd.yaml"),
        text.replace("retromount.flat", "example.yaml"),
    )
    .unwrap();
    fs::write(data.join("example.yaml"), "version: 999").unwrap();
    success(run("example.yaml"));
    assert!(failure(run("./example.yaml")).contains("unsupported schema version"));

    success(run(installed.to_str().unwrap()));
    fs::write(
        data.join("presentations/flat.yaml"),
        text.replace("{source_name}", "alternate"),
    )
    .unwrap();
    assert!(failure(run("retromount.flat")).contains("Conflict"));
    success(run(installed.to_str().unwrap()));
    assert!(failure(cli(
        data,
        &[
            "inspect",
            "payload.dat",
            "--explicit-roots-only",
            "--view",
            "flat"
        ]
    ))
    .contains("missing presentation alias"));
    assert!(failure(cli(
        data,
        &[
            "inspect",
            "payload.dat",
            "--explicit-roots-only",
            "--view",
            installed.to_str().unwrap()
        ]
    ))
    .contains("Missing representation"));
    let mut profile: Value =
        serde_json::from_slice(&fs::read(root.join("intake-profiles/general.json")).unwrap())
            .unwrap();
    profile["provider_roots"] = json!(["."]);
    fs::write(data.join("intake-profiles/bad.json"), profile.to_string()).unwrap();
    let inventory = success(cli(
        data,
        &[
            "providers",
            "inventory",
            "--explicit-roots-only",
            "--catalogue-root",
            data.to_str().unwrap(),
        ],
    ));
    assert!(inventory.contains("unknown field") && inventory.contains("provider_roots"));
}

#[test]
fn nested_replay_zip_exact_original_names_and_bytes() {
    let tmp = tempfile::tempdir().unwrap();
    let zip = tmp.path().join("set.zip");
    let mut archive = zip::ZipWriter::new(fs::File::create(&zip).unwrap());
    for (name, body) in [
        ("nested/Data.weird", &b"payload"[..]),
        ("nested/README.nfo", b"notes"),
        ("games/Game.nes", b"game"),
    ] {
        archive
            .start_file(
                name,
                zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Deflated),
            )
            .unwrap();
        archive.write_all(body).unwrap();
    }
    archive.finish().unwrap();
    for name in ["flat", "grouped"] {
        let files = snapshot(&prepare_mount(&zip, name, &composer(), None).unwrap());
        let paths = if name == "flat" {
            ["/Data.weird", "/README.nfo", "/Game.nes"]
        } else {
            [
                "/nested/Data.weird",
                "/nested/README.nfo",
                "/nes/Game/Game.nes",
            ]
        };
        assert_eq!(files.len(), 3);
        for (path, bytes) in paths.into_iter().zip([&b"payload"[..], b"notes", b"game"]) {
            assert_eq!(files[path], bytes);
        }
    }
}

#[test]
fn projection_is_required_before_grouping_even_with_a_renamed_document() {
    let tmp = tempfile::tempdir().unwrap();
    let input = tmp.path().join("game");
    fs::create_dir(&input).unwrap();
    fs::write(
        input.join("Game (Disc 1).cue"),
        "FILE \"one.bin\" BINARY\n TRACK 01 MODE1/2048\n INDEX 01 00:00:00\n",
    )
    .unwrap();
    fs::write(input.join("one.bin"), vec![1; 2048]).unwrap();
    fs::write(input.join("Game (Disc 2).cue"),"FILE \"two.bin\" BINARY\n TRACK 01 MODE1/2048\n INDEX 01 00:00:00\n TRACK 02 MODE1/2048\n INDEX 01 00:00:01\n").unwrap();
    fs::write(input.join("two.bin"), vec![2; 4096]).unwrap();
    fs::write(
        tmp.path().join("renamed.yaml"),
        fs::read_to_string(standard().join("presentations/opl.yaml"))
            .unwrap()
            .replace("opl", "other"),
    )
    .unwrap();
    for reference in ["opl", "retromount.opl@1", "renamed.yaml"] {
        let error = failure(cli(
            tmp.path(),
            &[
                "inspect",
                "game",
                "--provider-root",
                provider_root().to_str().unwrap(),
                "--catalogue-root",
                standard().to_str().unwrap(),
                "--explicit-roots-only",
                "--presentation",
                reference,
            ],
        ));
        assert!(
            error.contains("required lossless 2048-byte ISO projection"),
            "{error}"
        );
    }
}

#[test]
fn translated_custom_rules_render_ordered_relative_references_and_reject_ambiguity() {
    let tmp = tempfile::tempdir().unwrap();
    let input = tmp.path().join("games");
    fs::create_dir(&input).unwrap();
    for n in [10, 2] {
        let stem = format!("Example (Disc {n})");
        fs::write(
            input.join(format!("{stem}.cue")),
            format!("FILE \"track{n}.bin\" BINARY\n TRACK 01 MODE1/2048\n INDEX 01 00:00:00\n"),
        )
        .unwrap();
        fs::write(input.join(format!("track{n}.bin")), vec![n; 2048]).unwrap();
    }
    let disc = json!({"directory":"Media","select":{"type":"multi_disc_games"},"naming":{"type":"part_name"},"artifact":{"content_type":"disc","format":"bin"}});
    let mut doc = json!({"version":1,"name":"list","layout":{"type":"literal_root","path":"Collection"},"files":[
        {"directory":"Lists","select":{"type":"multi_disc_games"},"naming":{"type":"playlist_name"},"artifact":{"content_type":"playlist","format":"m3u"}},disc]});
    let path = tmp.path().join("custom.yaml");
    let reference = path.to_str().unwrap();
    fs::write(&path, doc.to_string()).unwrap();
    let files = snapshot(&prepare_mount(&input, reference, &composer(), None).unwrap());
    assert_eq!(
        files["/Collection/Lists/Example.m3u"],
        b"../Media/Example (Disc 2).cue\n../Media/Example (Disc 10).cue\n"
    );
    for n in [2, 10] {
        let file = format!("Example (Disc {n}).cue");
        assert_eq!(
            files[&format!("/Collection/Media/{file}")],
            fs::read(input.join(file)).unwrap()
        );
    }
    let mut duplicate = disc;
    duplicate["directory"] = json!("Other");
    doc["files"].as_array_mut().unwrap().push(duplicate);
    fs::write(&path, doc.to_string()).unwrap();
    assert!(prepare_mount(&input, reference, &composer(), None)
        .unwrap_err()
        .to_string()
        .contains("ambiguous primary label"));
}

#[test]
fn standard_directory_lifetimes_on_an_empty_collection() {
    let tmp = tempfile::tempdir().unwrap();
    for (name, expected) in [
        ("flat", vec![]),
        ("grouped", vec![]),
        ("opl", vec![]),
        ("duckstation", vec!["PS1"]),
    ] {
        let session = prepare_mount(tmp.path(), name, &composer(), None).unwrap();
        let names: Vec<_> = session
            .children(session.root_inode())
            .unwrap()
            .into_iter()
            .map(|e| e.name.as_str())
            .collect();
        assert_eq!(names, expected, "{name}");
    }
}

#[test]
fn context_and_policy_diagnostics_precede_input_preparation() {
    let tmp = tempfile::tempdir().unwrap();
    let root = standard();
    fs::write(tmp.path().join("Game.sfc"), b"rom").unwrap();
    let run = |presentation: &str, flags: &[&str]| {
        let mut args = vec![
            "inspect",
            "Game.sfc",
            "--presentation",
            presentation,
            "--explicit-roots-only",
            "--catalogue-root",
            root.to_str().unwrap(),
        ];
        let root = provider_root();
        args.extend(["--provider-root", root.to_str().unwrap()]);
        args.extend_from_slice(flags);
        cli(tmp.path(), &args)
    };
    assert!(failure(run("duckstation", &["--media", "dvd"]))
        .contains("conflicts with intake requirement"));
    assert!(failure(run("grouped", &["--input-format", "iso"])).contains("requires explicit media"));
    assert!(failure(run("grouped", &["--platform", "example.absent"])).contains("example.absent"));
    assert!(failure(run(
        "flat",
        &[
            "--pin-operation",
            "retromount.source-rom@2=example.encoder/op"
        ]
    ))
    .contains("provider policy representation retromount.source-rom@2"));
    assert!(success(run("grouped", &["--platform", "gc"])).contains("unknown/"));
    fs::write(
        tmp.path().join("retromount.yaml"),
        r#"[{"name":"safe","source":"Game.sfc","mount":"mnt","runtime_limits":{"slots":1}}]"#,
    )
    .unwrap();
    assert!(failure(cli(tmp.path(), &[])).contains("explicitly selected --config"));
}
