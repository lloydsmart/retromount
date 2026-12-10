//! Local definitions need neither bundle metadata nor a running executable.
use retromount::native::{catalogue::DefinitionError, Discovery};
use retromount_protocol::native::contracts::*;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::tempdir;

fn put(root: &Path, name: &str, value: Value) -> PathBuf {
    let path = root.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
    path
}

fn definition() -> Value {
    json!({"schema_version":1,"semantic_major":1,"contract":{"id":"external.example","major":3},
        "inputs":[{"kind":"bytes"}],"shapes":["file","atomic_set"],"primary_role":"payload",
        "suffixes":["raw","bin"]})
}

fn isolated(roots: &[&Path]) -> Discovery {
    Discovery {
        explicit_only: true,
        catalogue_roots: roots.iter().map(|r| r.to_path_buf()).collect(),
        ..Default::default()
    }
}

#[test]
fn independent_definitions_coalesce_defaults_and_sets_but_preserve_naming_order() {
    let temp = tempdir().unwrap();
    let a = temp.path().join("a");
    let b = temp.path().join("b");
    let d = definition();
    let key = serde_json::from_value(d["contract"].clone()).unwrap();
    let mut equivalent = d.clone();
    equivalent["guarantees"] = json!([]);
    equivalent["shapes"].as_array_mut().unwrap().reverse();
    put(&a, "representations/original.json", d.clone());
    put(&b, "representations/copy.json", equivalent.clone());
    let other = json!({"schema_version":1,"contract":d["contract"],"name":"Example"});
    for dir in ["containers", "inputs", "platforms"] {
        put(&b, &format!("{dir}/same.json"), other.clone());
    }
    let inventory = isolated(&[&b, &a]).scan().unwrap();
    assert!(inventory.entries().is_empty());
    assert!(!inventory.has_errors());
    let cat = inventory.catalogue();
    assert_eq!(
        cat.representations.get(&key).unwrap().suffixes,
        ["raw", "bin"]
    );
    assert_eq!(
        serde_json::to_value(&cat.representations).unwrap()[0]["variants"][0]["origins"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    macro_rules! identity {
        ($table:expr, $id:ty) => {{
            let key: Contract<$id> = serde_json::from_value(d["contract"].clone()).unwrap();
            assert_eq!($table.get(&key).unwrap().name, "Example");
        }};
    }
    identity!(cat.inputs, InputFormatId);
    identity!(cat.platforms, PlatformId);
    identity!(cat.containers, ContainerId);
    for (field, value) in [
        ("suffixes", json!(["bin", "raw"])),
        ("primary_role", json!("index")),
        ("guarantees", json!(["lossless"])),
        ("inputs", json!([{"kind":"cd_tracks"}])),
    ] {
        let mut conflict = equivalent.clone();
        conflict[field] = value;
        put(&b, "representations/third.json", conflict);
        let forward = isolated(&[&a, &b]).catalogue().unwrap();
        let reverse = isolated(&[&b, &a]).catalogue().unwrap();
        assert_eq!(
            forward.representations.get(&key),
            Err(DefinitionError::Conflict)
        );
        assert!(forward.has_errors());
        assert_eq!(
            serde_json::to_value(&forward).unwrap(),
            serde_json::to_value(reverse).unwrap()
        );
        assert_eq!(
            serde_json::to_value(&forward.representations).unwrap()[0]["status"],
            "conflict"
        );
    }
}

#[test]
fn diagnostics_identify_bad_files_missing_roots_and_unsupported_versions() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let mut good = definition();
    let key = serde_json::from_value(good["contract"].clone()).unwrap();
    let path = put(
        root,
        "representations/version.json",
        json!({"schema_version":27}),
    );
    let malformed = put(root, "representations/malformed.json", Value::Null);
    fs::write(&malformed, b"{").unwrap();
    good["executable"] = json!("../../somewhere");
    let executable = put(root, "representations/untrusted.json", good);
    let missing = root.join("absent");
    let inv = isolated(&[root, &missing]).scan().unwrap();
    assert!(inv.has_errors());
    assert!(inv.entries().is_empty());
    let cat = inv.catalogue();
    assert!(
        cat.diagnostics[&path.canonicalize().unwrap()].contains("unsupported definition schema 27")
    );
    assert!(cat
        .diagnostics
        .contains_key(&malformed.canonicalize().unwrap()));
    assert!(cat.diagnostics[&executable.canonicalize().unwrap()].contains("unknown field"));
    assert_eq!(cat.representations.get(&key), Err(DefinitionError::Missing));
    assert!(serde_json::to_value(cat).unwrap()["roots"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["explicit"] == true && r["status"] == "error"));
    for bad in ["iso", "/x.y", "A.b", "a..b", "a.b@1", "a.b/c"] {
        assert!(bad.parse::<ContainerId>().is_err());
        assert!(bad.parse::<InputFormatId>().is_err());
        assert!(bad.parse::<PlatformId>().is_err());
        assert!(bad.parse::<RepresentationId>().is_err());
    }
}

#[cfg(unix)]
#[test]
fn catalogue_directory_and_file_symlinks_cannot_import_definitions() {
    use std::os::unix::fs::symlink;
    let dir = tempdir().unwrap();
    let outer = put(dir.path(), "outside/rep.json", definition());
    let root = dir.path().join("root");
    fs::create_dir(&root).unwrap();
    let directory = root.join("representations");
    symlink(outer.parent().unwrap(), &directory).unwrap();
    let cat = isolated(&[&root]).catalogue().unwrap();
    assert!(cat.has_errors());
    fs::remove_file(&directory).unwrap();
    fs::create_dir(&directory).unwrap();
    symlink(&outer, directory.join("rep.json")).unwrap();
    let cat = isolated(&[&root]).catalogue().unwrap();
    assert!(cat.has_errors());
    assert_eq!(
        cat.representations
            .get(&serde_json::from_value(definition()["contract"].clone()).unwrap()),
        Err(DefinitionError::Missing)
    );
}

#[test]
fn cli_shares_prefix_and_user_rules_and_isolates_catalogue_roots() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let mut d = definition();
    for (path, id) in [
        ("share/retromount/catalog", "example.system"),
        ("xdg/retromount/catalog", "example.user"),
        ("extra", "example.extra"),
    ] {
        d["contract"]["id"] = json!(id);
        put(&root.join(path), "representations/data.json", d.clone());
    }
    let run = |args: &[&str]| {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_retromount"))
            .current_dir(root)
            .env("XDG_DATA_HOME", root.join("xdg"))
            .args([
                "providers",
                "inventory",
                "--system-prefix",
                ".",
                "--catalogue-root",
                "extra",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success());
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["entries"], json!([]));
        report["catalogue"]["representations"]
            .as_array()
            .unwrap()
            .len()
    };
    assert_eq!(run(&[]), 3);
    assert_eq!(run(&["--explicit-roots-only"]), 1);
}

#[test]
fn complete_input_files_require_one_byte_or_logical_view() {
    let tmp = tempdir().unwrap();
    let logical = json!({"kind":"logical_sectors","sector_size":2048});
    for (views, shapes, valid) in [
        (json!([{"kind":"bytes"}]), json!(["file"]), true),
        (json!([logical]), json!(["file"]), true),
        (json!([logical, {"kind":"bytes"}]), json!(["file"]), false),
        (json!([logical]), json!(["file", "atomic_set"]), false),
        (json!([{"kind":"native_chd"}]), json!(["file"]), false),
        (json!([{"kind":"cd_tracks"}]), json!(["file"]), false),
        (
            json!([{"kind":"ordered_primaries"}]),
            json!(["file"]),
            false,
        ),
    ] {
        let mut def = definition();
        def["primary_is_input"] = json!(true);
        def["inputs"] = views;
        def["shapes"] = shapes;
        put(tmp.path(), "representations/image.json", def);
        assert_eq!(!isolated(&[tmp.path()]).scan().unwrap().has_errors(), valid);
    }
}

#[test]
fn complete_extent_definitions_require_unambiguous_role_sources() {
    let tmp = tempdir().unwrap();
    let base: Value =
        serde_json::from_str(include_str!("../catalog/representations/cue-bin.json")).unwrap();
    for (pointer, value) in [
        ("/member_roles/sbi/complete_extent", json!("track")),
        ("/member_roles/sbi/complete_extent", Value::Null),
        ("/member_roles/sbi/suffix", Value::Null),
        ("/member_roles/track/suffix", json!("../bin")),
        ("/member_roles/track/partitions_input", json!(true)),
        ("/member_roles/sbi/max_track_time_sectors", json!(99)),
        ("/inputs", json!([{"kind":"bytes"}])),
        ("/shapes", json!(["atomic_set", "file"])),
    ] {
        let mut def = base.clone();
        match def.pointer_mut(pointer) {
            Some(field) => *field = value,
            None => {
                let (parent, field) = pointer.rsplit_once('/').unwrap();
                def.pointer_mut(parent).unwrap()[field] = value;
            }
        }
        put(tmp.path(), "representations/disc.json", def);
        assert!(
            isolated(&[tmp.path()]).scan().unwrap().has_errors(),
            "{pointer}"
        );
    }
}

#[test]
fn legacy_optical_profiles_coalesce_after_translation_and_reject_conflicts() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let current: Value = serde_json::from_str(include_str!(
        "../catalog/intake-profiles/logical-optical.json"
    ))
    .unwrap();
    let key = serde_json::from_value(current["contract"].clone()).unwrap();
    let mut legacy = current.clone();
    legacy
        .as_object_mut()
        .unwrap()
        .remove("required_optical_view");
    legacy["require_cue_logical_projection"] = true.into();
    put(root, "intake-profiles/current.json", current.clone());
    put(root, "intake-profiles/legacy.json", legacy.clone());
    let catalog = || isolated(&[root]).catalogue().unwrap();
    assert!(catalog()
        .profiles
        .get(&key)
        .unwrap()
        .required_optical_view
        .is_some());
    legacy["require_cue_logical_projection"] = false.into();
    put(root, "intake-profiles/legacy.json", legacy);
    assert_eq!(catalog().profiles.get(&key), Err(DefinitionError::Conflict));
    let mut contradictory = current;
    contradictory["require_cue_logical_projection"] = false.into();
    assert!(
        serde_json::from_value::<retromount::native::catalogue::IntakeProfile>(contradictory)
            .unwrap_err()
            .to_string()
            .contains("conflicts")
    );
}
