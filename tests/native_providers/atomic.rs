use super::*;
use retromount::{
    core::{vfs::VfsDirectory, vfs_reader::open_vfs_file},
    engine::pipeline::{run_pipeline_v2, NativePresentation},
    input::intake::{DecodeOutcome, DecoderBinding, InputIdentifier, IntakeDecoder},
    native::intake::Recognition,
    native::resolution::{Outcome, Policy, Resolution},
    output::v2::PresentationSpec,
};

// These isolated renderer and saturation fixtures supply their own admitted
// semantic inputs. They deliberately exercise only the selected runtime lanes.
struct FixtureInput;
impl InputIdentifier for FixtureInput {
    fn identify(&self, _: &Session<'_>, object: &SourceObject) -> io::Result<Recognition> {
        let text = object.name.ends_with(".txt");
        let identity = retromount::engine::components::key(if text { "text" } else { "file" })?;
        Ok(Recognition {
            identified: retromount::input::identity_resolution::Identified {
                identity,
                evidence: vec![],
            },
            bindings: vec![],
            product: Some(if text {
                retromount_protocol::native::intake::BasicKind::Text
            } else {
                retromount_protocol::native::intake::BasicKind::Bytes
            }),
        })
    }
}
impl IntakeDecoder for FixtureInput {
    fn decode(
        &self,
        _: &Session<'_>,
        object: &SourceObject,
        recognition: &Recognition,
    ) -> io::Result<DecodeOutcome> {
        use retromount::core::content::*;
        let source = object.source.clone();
        let original = Some(object.content.clone());
        let size = object.content.size;
        let content =
            if recognition.product == Some(retromount_protocol::native::intake::BasicKind::Text) {
                DecodedContent::Text(TextContent {
                    id: ContentId::new(object.name.trim_end_matches(".txt")),
                    source,
                    original,
                    size,
                })
            } else {
                DecodedContent::Bytes(BytesContent {
                    id: ContentId::new(object.name.clone()),
                    source,
                    original,
                    size,
                })
            };
        Ok(DecodeOutcome {
            admission: "admitted",
            binding: Some(DecoderBinding::Transitional("fixture/input".into())),
            decoded: vec![content],
        })
    }
}

const EXAMPLE: &str = include_str!("../../crates/fixture-provider/catalog/example-v2.yaml");
fn media(path: &Path) -> DirectoryInputSource {
    let path = path.join("media");
    fs::create_dir_all(&path).unwrap();
    fs::write(path.join("sample.dat"), b"012345678").unwrap();
    DirectoryInputSource::new(path)
}
fn prepare(
    source: &dyn InputSource,
    session: &Session<'_>,
    doc: &str,
    preferred: &str,
    reports: &mut Vec<Resolution>,
) -> io::Result<VfsDirectory> {
    let spec = PresentationSpec::parse(doc)?;
    let local = |_: &retromount::output::v2::Occurrence| Policy {
        preferred_provider: Some(preferred.into()),
        ..Default::default()
    };
    Ok(run_pipeline_v2(
        source,
        &FixtureInput,
        &FixtureInput,
        &Default::default(),
        &Default::default(),
        NativePresentation {
            spec: &spec,
            session,
            policy: &local,
        },
        reports,
    )?
    .output_vfs)
}
fn read(root: &VfsDirectory, path: &str) -> io::Result<Vec<u8>> {
    let f = root
        .find_file(path)
        .unwrap_or_else(|| panic!("missing {path}"));
    let mut r = open_vfs_file(f)?;
    let mut out = vec![0; f.size as usize];
    let mut pos = 0;
    while pos < out.len() {
        let n = r.read_at(pos as u64, &mut out[pos..])?;
        assert_ne!(n, 0);
        pos += n;
    }
    Ok(out)
}
fn set_after_export() -> String {
    let mut doc: Value = serde_yaml::from_str(EXAMPLE).unwrap();
    let rules = doc["rules"][0]["rules"][0]["branches"][0]["rules"]
        .as_array_mut()
        .unwrap();
    rules.remove(0); // Keep the set, and acquire a provisional reader export first.
    rules.insert(0,json!({"do":"emit","shape":"file","contract":{"id":"fixture.wrapped-bytes","major":1},"stem":"Earlier","input":{"from":"view","view":{"kind":"bytes"}}}));
    doc.to_string()
}
#[test]
fn one_render_publishes_slices_and_forward_reference_for_installed_contract() {
    let _serial = PROCESS_TEST.lock().unwrap();
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("providers");
    let b = install(&root, "encoder", ID, "serve-log");
    let catalogue = tmp.path().join("catalog");
    fs::create_dir_all(catalogue.join("representations")).unwrap();
    let name = "independent.segments";
    let mut def: Value = serde_json::from_str(include_str!(
        "../../crates/fixture-provider/catalog/representations/split-set.json"
    ))
    .unwrap();
    def["contract"]["id"] = json!(name);
    def["suffixes"] = json!(["index"]);
    fs::write(
        catalogue.join("representations/segments.json"),
        def.to_string(),
    )
    .unwrap();
    edit(&b, |doc| {
        let ops = doc["provider"]["operations"].as_array_mut().unwrap();
        let mut signature = ops
            .iter()
            .find(|op| op["id"].as_str().unwrap().ends_with("/wrap-set"))
            .unwrap()["signature"]
            .clone();
        signature["output"]["contract"]["id"] = json!(name);
        ops.iter_mut()
            .find(|op| op["id"].as_str().unwrap().ends_with("/wrap"))
            .unwrap()["signature"] = signature.clone();
        fs::write(b.join("fixture-wrap-signature"), signature.to_string()).unwrap();
    });
    install_filesystem(&root);
    let mut config = discovery(&root);
    config.catalogue_roots.push(catalogue);
    let inv = config.scan().unwrap();
    let session = Session::new(&inv);
    let mut reports = vec![];
    let doc = EXAMPLE.replace("fixture.split-set", name);
    let source = media(tmp.path());
    let vfs = prepare(&source, &session, &doc, ID, &mut reports).unwrap();
    assert_eq!(events(&b, "render"), 2); // One file and one complete set.
    assert_eq!(reports.len(), 2);
    let Outcome::Bound(binding) = &reports[1].outcome else {
        panic!()
    };
    assert!(binding.operation.id.ends_with("/wrap"));
    let set = vfs.find_directory("Media/sample.dat").unwrap();
    assert_eq!(set.files().count(), 3);
    assert_eq!(
        read(set, "sample.dat.index").unwrap(),
        b"sample.dat-a.bin\nsample.dat-b.bin\n"
    );
    assert_eq!(read(set, "sample.dat-a.bin").unwrap(), b"0123");
    assert_eq!(read(set, "sample.dat-b.bin").unwrap(), b"45678");
    assert_eq!(
        read(&vfs, "Lists/sample.dat.m3u").unwrap(),
        b"../Media/sample.dat/sample.dat.index\n"
    );
    drop(session);
    reaped(&b);
    assert_clear(retromount::native::host_usage());
    assert_eq!(read(set, "sample.dat-b.bin").unwrap(), b"45678");
}

#[test]
fn invalid_complete_results_and_selected_exit_release_earlier_export() {
    let _serial = PROCESS_TEST.lock().unwrap();
    for fault in [
        "invalid-name",
        "duplicate-name",
        "duplicate-key",
        "wrong-primary",
        "missing-primary",
        "multiple-primaries",
        "wrong-reference",
        "missing-slice",
        "foreign-slice",
        "oversized-slice",
        "reversed-slices",
        "exit-render",
    ] {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("providers");
        let selected = install(&root, "broken", ID, &format!("serve-{fault}"));
        let other = install(&root, "alternative", "fixture.other", "serve-log");
        install_filesystem(&root);
        let inv = discovery(&root).scan().unwrap();
        let session = Session::new(&inv);
        let source = media(tmp.path());
        let result = prepare(&source, &session, &set_after_export(), ID, &mut vec![]);
        assert!(
            result.unwrap_err().to_string().contains("materialize"),
            "{fault}"
        );
        assert_eq!(events(&selected, "export"), 1, "{fault}");
        assert_eq!(events(&selected, "render"), 1, "{fault}");
        assert_eq!(launches(&other).len(), 1);
        assert_eq!(session.accounting().total.exports, 0);
        session.shutdown();
        assert_clear(retromount::native::host_usage());
        reaped(&selected);
    }
}
#[test]
fn cancelled_and_late_set_results_settle_with_no_member_resources() {
    let _serial = PROCESS_TEST.lock().unwrap();
    for fault in ["cancel-render", "gate-render", "hang-render"] {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("providers");
        install_filesystem(&root);
        let b = install(&root, "encoder", ID, &format!("serve-{fault}"));
        let inv = discovery(&root).scan().unwrap();
        let s = Session::new(&inv);
        let cancel = Cancellation::default();
        let source = media(tmp.path());
        thread::scope(|threads| {
            let task = threads.spawn(|| {
                cancel.scope(|| prepare(&source, &s, &set_after_export(), ID, &mut vec![]))
            });
            wait_until(|| events(&b, "render") == 1);
            assert_eq!(s.accounting().total.exports, 1);
            cancel.cancel();
            assert!(task.join().unwrap().is_err());
            wait_until(|| events(&b, "cancel") > 0);
            if fault == "gate-render" {
                fs::write(b.join("proceed"), []).unwrap();
            }
        });
        wait_until(|| s.accounting().total.slots == 0);
        assert_eq!(s.accounting().total.exports, 0);
        s.shutdown();
        assert_clear(retromount::native::host_usage());
        reaped(&b);
    }
}
#[test]
fn live_slices_retain_only_actual_source_and_survive_encoder_retirement() {
    let _serial = PROCESS_TEST.lock().unwrap();
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("providers");
    let src = install(&root, "source", "fixture.source", "serve-die");
    let enc = install(&root, "encoder", ID, "serve-log");
    let inv = discovery(&root).scan().unwrap();
    let mut s = Session::new(&inv);
    let broker = ContentBroker::default();
    let r = broker.recipient().unwrap();
    let origin = operation(&s, &inv, "fixture.source", "source")
        .export(
            &r,
            ExportSpec {
                maximum: 9,
                ..spec(&[])
            },
        )
        .unwrap();
    let path = tmp.path().join("media");
    fs::create_dir(&path).unwrap();
    fs::write(path.join("remote.dat"), b"decoy").unwrap();
    fs::write(path.join("local.dat"), b"independent").unwrap();
    let source = PublicationCollection {
        path,
        content: origin,
    };
    let tree = prepare(&source, &s, EXAMPLE, ID, &mut vec![]).unwrap();
    drop(source);
    s.retire(ID);
    reaped(&enc);
    assert_eq!(s.accounting().total.exports, 1);
    assert_eq!(
        read(&tree, "Media/remote.dat/remote.dat-b.bin").unwrap(),
        [4, 5, 6, 7, 8]
    );
    fs::write(src.join("exit-now"), []).unwrap();
    wait_until(|| bind(&s, &inv, "fixture.source", 0).is_err());
    assert!(read(&tree, "Media/remote.dat/remote.dat-a.bin").is_err());
    assert_eq!(
        read(&tree, "Lists/remote.dat.m3u").unwrap(),
        b"../Media/remote.dat/remote.dat.m3u\n"
    );
    assert_eq!(
        read(&tree, "Media/local.dat/local.dat-b.bin").unwrap(),
        b"endent"
    );
    drop(tree);
    s.shutdown();
    assert_clear(retromount::native::host_usage());
}

// A size report consumes the selected grant metadata and returns independent
// inline bytes. Hold the renderer at a barrier while retiring the source.
#[test]
fn selected_remote_inputs_stay_required_until_inline_publication() {
    let _serial = PROCESS_TEST.lock().unwrap();
    for scenario in ["included", "excluded", "released"] {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("providers");
        let src = install(&root, "source", "fixture.source", "serve-die");
        let enc = install(&root, "encoder", ID, "serve-gate-render");
        let cat = tmp.path().join("catalog");
        fs::create_dir_all(cat.join("representations")).unwrap();
        let contract = json!({"id":"fixture.length","major":1});
        let definition = json!({"schema_version":1,"semantic_major":1,"contract":contract,"primary_role":"length","shapes":["file"],"suffixes":["len"],"inputs":[{"kind":"bytes"}]});
        fs::write(
            cat.join("representations/length.json"),
            definition.to_string(),
        )
        .unwrap();
        edit(&enc, |doc| {
            let sig = &mut doc["provider"]["operations"][2]["signature"];
            sig["output"]["contract"] = contract.clone();
            sig["requires"] = json!(["render_file"]);
            sig["guarantees"] = json!([]);
            fs::write(enc.join("fixture-wrap-signature"), sig.to_string()).unwrap();
        });
        let mut config = discovery(&root);
        config.catalogue_roots.push(cat);
        let inv = config.scan().unwrap();
        let s = Session::new(&inv);
        let broker = ContentBroker::default();
        let r = broker.recipient().unwrap();
        let origin = operation(&s, &inv, "fixture.source", "source")
            .export(
                &r,
                ExportSpec {
                    access: Access::Sequential,
                    maximum: 9,
                    ..spec(&[])
                },
            )
            .unwrap();
        let path = tmp.path().join("media");
        fs::create_dir(&path).unwrap();
        fs::write(path.join("remote.dat"), []).unwrap();
        fs::write(path.join("local.txt"), b"five!").unwrap();
        let source = PublicationCollection {
            path,
            content: origin,
        };
        let domain = if scenario == "excluded" {
            "text"
        } else {
            "bytes"
        };
        let doc=json!({"version":2,"name":"sizes","rules":[{
            "do":"for_each","select":"items","rules":[{"do":"when","predicate":{"test":"kind","is":domain},"rules":[
                {"do":"emit","shape":"file","contract":contract,"stem":"length","input":{"from":"view","view":{"kind":"bytes"}}}
            ]}]
        }]}).to_string();
        let result = thread::scope(|threads| {
            let run = threads.spawn(|| prepare(&source, &s, &doc, ID, &mut vec![]));
            wait_until(|| events(&enc, "render") == 1);
            if scenario != "released" {
                fs::write(src.join("exit-now"), []).unwrap();
                wait_until(|| bind(&s, &inv, "fixture.source", 0).is_err());
            }
            fs::write(enc.join("proceed"), []).unwrap();
            run.join().unwrap()
        });
        drop(source);
        s.shutdown();
        assert_clear(retromount::native::host_usage());
        if scenario == "included" {
            assert!(result.is_err());
        } else {
            assert_eq!(
                read(&result.unwrap(), "length.len").unwrap(),
                if scenario == "released" { b"9" } else { b"5" }
            );
        }
    }
}

#[test]
fn explicit_empty_directories_and_missing_implementation_run_without_an_encoder() {
    let _serial = PROCESS_TEST.lock().unwrap();
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("providers");
    install_filesystem(&root);
    let inv = discovery(&root).scan().unwrap();
    let s = Session::new(&inv);
    let source = media(tmp.path());
    let skip = json!({"do":"when","predicate":{"test":"kind","is":"game"},"rules":[{
        "do":"emit","shape":"file","contract":{"id":"fixture.wrapped-bytes","major":1},
        "stem":"absent","input":{"from":"view","view":{"kind":"bytes"}}
    }]});
    let dir = |name: &str, create: &str| json!({"do":"directory","name":name,"mode":"shared","create":create,"rules":[skip]});
    let doc = json!({"version":2,"name":"dirs","rules":[dir("Always","always"),dir("Never","on_output"),
        {"do":"for_each","select":"items","rules":[dir("{display_name}","always")]}]});
    let mut reports = vec![];
    let tree = prepare(&source, &s, &doc.to_string(), ID, &mut reports).unwrap();
    assert!(tree.find_directory("Always").is_some());
    assert!(tree.find_directory("Never").is_none());
    assert!(tree.find_directory("sample.dat").is_some());
    assert!(reports.is_empty());
    assert!(prepare(&source, &s, EXAMPLE, ID, &mut reports)
        .unwrap_err()
        .to_string()
        .contains("MissingImplementation"));
    assert!(matches!(reports[0].outcome, Outcome::MissingImplementation));
    s.shutdown();
    assert_clear(retromount::native::host_usage());
}

#[path = "published_access.rs"]
mod published_access;

#[test]
fn original_byte_contract_rejects_partial_foreign_and_generated_primaries() {
    let _serial = PROCESS_TEST.lock().unwrap();
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("providers");
    let chosen = install(&root, "independent", ID, "serve-log");
    edit(&chosen, |descriptor| {
        let op = descriptor["provider"]["operations"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|op| op["id"] == format!("{ID}/wrap"))
            .unwrap();
        let sig = &mut op["signature"];
        sig["output"]["contract"] = json!({"id":"retromount.source-bytes","major":1});
        sig["requires"] = json!(["render_file"]);
        fs::write(chosen.join("fixture-wrap-signature"), sig.to_string()).unwrap();
    });
    let mut config = discovery(&root);
    config
        .extra_roots
        .push(std::env::var_os("RETROMOUNT_PROVIDER_ROOT").unwrap().into());
    config
        .catalogue_roots
        .push(Path::new(env!("CARGO_MANIFEST_DIR")).join("catalog"));
    let inv = config.scan().unwrap();
    let source = media(tmp.path());
    let doc = r#"{"version":2,"name":"Original","rules":[{"do":"for_each","select":"items","rules":[
        {"do":"emit","shape":"file","contract":{"id":"retromount.source-bytes","major":1},
        "stem":"Result","input":{"from":"view","view":{"kind":"bytes"}}}]}]}"#;
    for (case, error) in [
        ("log", "complete offered content extent"),
        ("partial-file", "complete offered content extent"),
        ("foreign-file", "unoffered dependency"),
        ("unsolicited-text", "invalid or oversized inline UTF-8"),
    ] {
        fs::write(chosen.join("fixture-case"), format!("serve-{case}")).unwrap();
        let session = Session::new(&inv);
        let mut reports = vec![];
        let result = prepare(&source, &session, doc, ID, &mut reports);
        assert!(result.unwrap_err().to_string().contains(error), "{case}");
        let Outcome::Bound(binding) = &reports[0].outcome else {
            panic!("missing binding")
        };
        assert_eq!(binding.operation.id, format!("{ID}/wrap"));
        assert!(reports[0]
            .candidates
            .iter()
            .any(|c| c.operation.id == "retromount.basic/source-bytes" && c.rejection.is_none()));
        session.shutdown();
        assert_clear(retromount::native::host_usage());
    }

    // A reader export cannot demonstrate identity with a complete original
    // grant. Exclude it before ranking even when the administrator prefers it.
    edit(&chosen, |descriptor| {
        let sig = &mut descriptor["provider"]["operations"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|op| op["id"] == format!("{ID}/wrap"))
            .unwrap()["signature"];
        sig["requires"] = json!(["brokered_reads"]);
        fs::write(chosen.join("fixture-wrap-signature"), sig.to_string()).unwrap();
    });
    let inv = config.scan().unwrap();
    let session = Session::new(&inv);
    let mut reports = vec![];
    let tree = prepare(&source, &session, doc, ID, &mut reports).unwrap();
    assert_eq!(read(&tree, "Result.bin").unwrap(), b"012345678");
    assert!(
        matches!(&reports[0].outcome, Outcome::Bound(b) if b.operation.id == "retromount.basic/source-bytes")
    );
    assert!(matches!(
        &reports[0].candidates.iter().find(|c| c.operation.id == format!("{ID}/wrap")).unwrap().rejection,
        Some(retromount::native::resolution::Rejection::Runtime(reason)) if reason.contains("checked render slice")
    ));
}
