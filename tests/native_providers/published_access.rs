//! Exercise the published offset-read contract with real provider generations.
use super::*;
use retromount::core::reader::Reader;
use retromount::input::identify::{InputIdentifier, InputIdentity};
use retromount::input::zip_source::ZipInputSource;
use retromount::native::resolution::Rejection;
use std::io::Write;

fn remote_source(
    path: &Path,
    session: &Session<'_>,
    inventory: &Inventory,
    mode: Access,
    length: u64,
) -> PublicationCollection {
    let broker = ContentBroker::default();
    let content = operation(session, inventory, ID, "source")
        .export(
            &broker.recipient().unwrap(),
            ExportSpec {
                maximum: length,
                access: mode,
                dependencies: vec![],
            },
        )
        .unwrap();
    assert_eq!(content.mode(), mode);
    let path = path.join("media");
    fs::create_dir_all(&path).unwrap();
    fs::write(path.join("remote.dat"), b"locator decoy").unwrap();
    PublicationCollection { path, content }
}

fn emission(contract: &str, shape: &str) -> Value {
    json!({"do":"emit", "shape":shape, "contract":{"id":contract,"major":1},
        "stem":"Result", "input":{"from":"view","view":{"kind":"bytes"}}})
}

fn document(emission: Value) -> String {
    json!({"version":2,"name":"offset reads","rules":[
        {"do":"for_each","select":"items","rules":[emission]}
    ]})
    .to_string()
}

// Model an independently installed set encoder accepting sequential inputs.
// Its representation definition determines whether it must return live slices.
fn sequential_set_operation(bundle: &Path, contract: &str) {
    edit(bundle, |doc| {
        let ops = doc["provider"]["operations"].as_array_mut().unwrap();
        let mut sig = ops
            .iter()
            .find(|op| op["id"].as_str().unwrap().ends_with("/wrap-set"))
            .unwrap()["signature"]
            .clone();
        sig["access"] = json!("sequential");
        sig["output"]["contract"]["id"] = json!(contract);
        ops.iter_mut()
            .find(|op| op["id"].as_str().unwrap().ends_with("/wrap"))
            .unwrap()["signature"] = sig.clone();
        fs::write(bundle.join("fixture-wrap-signature"), sig.to_string()).unwrap();
    });
}

#[test]
fn sequential_source_excludes_mandatory_live_outputs_before_ranking() {
    let _serial = PROCESS_TEST.lock().unwrap();
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("providers");
    let src = install(&root, "source", ID, "serve-log");
    let enc = install(&root, "encoder", "fixture.encoder", "serve-log");
    sequential_set_operation(&enc, "fixture.split-set");
    let inv = discovery(&root).scan().unwrap();
    let s = Session::new(&inv);
    let source = remote_source(tmp.path(), &s, &inv, Access::Sequential, 9);
    let mut reader = source.content.open().unwrap();
    assert_eq!(reader.read_at(0, &mut [0]).unwrap(), 1);
    assert!(reader.read_at(3, &mut [0]).is_err());
    drop(reader);

    for (rep, shape, op) in [
        ("fixture.split-set", "atomic_set", "fixture.encoder/wrap"),
        (
            "fixture.wrapped-bytes",
            "file",
            "fixture.retromount.inline-bytes/wrap",
        ),
    ] {
        let mut reports = vec![];
        let result = prepare(
            &source,
            &s,
            &document(emission(rep, shape)),
            "fixture.encoder",
            &mut reports,
        );
        assert!(result.is_err());
        assert!(matches!(
            reports[0].outcome,
            Outcome::NoEligibleImplementation
        ));
        let candidate = reports[0]
            .candidates
            .iter()
            .find(|c| c.operation.id == op)
            .unwrap();
        assert_eq!(
            candidate.operation.signature.access,
            retromount_protocol::native::serving::Mode::Sequential
        );
        assert_eq!(candidate.rejection, Some(Rejection::Access));
    }
    assert!(launches(&enc).is_empty());
    assert_eq!(events(&src, "export"), 1);
    assert_eq!(events(&src, "render"), 0);
    drop(source);
    assert_eq!(s.accounting().total.exports, 0);
    s.shutdown();
    assert_clear(retromount::native::host_usage());
}

#[test]
fn actual_slice_grants_reject_only_nonempty_sequential_members() {
    let _serial = PROCESS_TEST.lock().unwrap();
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("providers");
    let src = install(&root, "source", ID, "serve-log");
    let enc = install(&root, "encoder", "fixture.encoder", "serve-log");
    let rep = "fixture.optional-slices";
    sequential_set_operation(&enc, rep);
    let mut definition: Value = serde_json::from_str(include_str!(
        "../../crates/fixture-provider/catalog/representations/split-set.json"
    ))
    .unwrap();
    definition["contract"]["id"] = json!(rep);
    definition["member_roles"]["slice"]["partitions_input"] = json!(false);
    let cat = tmp.path().join("catalog");
    fs::create_dir_all(cat.join("representations")).unwrap();
    fs::write(
        cat.join("representations/optional-slices.json"),
        definition.to_string(),
    )
    .unwrap();
    let mut config = discovery(&root);
    config.catalogue_roots.push(cat);
    let inv = config.scan().unwrap();
    let s = Session::new(&inv);

    // Stage a live local export first. The set's second slice is its only
    // nonempty member backed by the remote sequential source.
    let when = |kind: &str, emit: Value| {
        json!({"do":"for_each","select":"items","rules":[
            {"do":"when","predicate":{"test":"kind","is":kind},"rules":[emit]}
        ]})
    };
    let doc = json!({"version":2,"name":"private outputs","rules":[
        when("text", emission("fixture.wrapped-bytes", "file")),
        when("bytes", emission(rep, "atomic_set"))
    ]})
    .to_string();
    for length in [1, 0] {
        let source = remote_source(tmp.path(), &s, &inv, Access::Sequential, length);
        fs::write(source.path.join("local.txt"), b"first").unwrap();
        let mut reports = vec![];
        let result = prepare(&source, &s, &doc, "fixture.encoder", &mut reports);
        assert!(matches!(reports[1].outcome, Outcome::Bound(_)));
        if length == 1 {
            let err = result.unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::Unsupported);
            assert!(err.to_string().contains("Result-b.bin"), "{err}");
        } else {
            let tree = result.unwrap();
            for member in ["Result/Result-a.bin", "Result/Result-b.bin"] {
                let mut reader = open_vfs_file(tree.find_file(member).unwrap()).unwrap();
                assert_eq!(reader.read_at(123, &mut [0]).unwrap(), 0);
            }
        }
        assert_eq!(s.accounting().total.exports, 1); // Only the caller's source remains.
        drop(source);
        assert_eq!(s.accounting().total.exports, 0);
        assert_eq!(s.accounting().total.leases, 0);
    }
    assert_eq!(events(&enc, "render"), 2);
    assert_eq!(events(&src, "released-export"), 4);
    s.shutdown();
    assert_clear(retromount::native::host_usage());
}

// Keep copies of both credentials across preparation teardown.
struct CapturedInput {
    grant: InputContent,
    lease: Box<dyn Reader>,
}

#[derive(Default)]
struct CaptureIdentifier(Mutex<Option<CapturedInput>>);

impl InputIdentifier for CaptureIdentifier {
    fn identify(&self, object: &SourceObject) -> io::Result<InputIdentity> {
        self.0.lock().unwrap().replace(CapturedInput {
            grant: object.content.clone(),
            lease: object.content.open()?,
        });
        BasicInputIdentifier.identify(object)
    }
}

#[test]
fn downgraded_reader_export_is_rejected_and_released() {
    let _serial = PROCESS_TEST.lock().unwrap();
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("providers");
    let bundle = install(&root, "renderer", ID, "serve-sequential-export");
    let inv = discovery(&root).scan().unwrap();
    let s = Session::new(&inv);
    let source = remote_source(tmp.path(), &s, &inv, Access::Replay, 9);
    let mut reports = vec![];
    let spec =
        PresentationSpec::parse(&document(emission("fixture.wrapped-bytes", "file"))).unwrap();
    let identifier = CaptureIdentifier::default();
    let result = run_pipeline_v2(
        &source,
        &identifier,
        &BasicInputDecoder,
        &Default::default(),
        &Default::default(),
        NativePresentation {
            session: &s,
            spec: &spec,
            policy: &|_| Policy::default(),
        },
        &mut reports,
    );
    assert!(matches!(reports[0].outcome, Outcome::Bound(_)));
    let err = result.unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::Unsupported);
    assert!(
        err.to_string().contains("Result.bin") && err.to_string().contains("sequential"),
        "{err}"
    );
    assert_eq!(events(&bundle, "released-export"), 1);
    assert_eq!(s.accounting().total.exports, 1);
    assert_eq!(s.accounting().total.leases, 0);
    let mut captured = identifier.0.into_inner().unwrap().unwrap();
    assert!(captured.grant.open().is_err());
    assert!(captured.lease.read_at(1, &mut [0]).is_err());
    assert_eq!(
        source.content.open().unwrap().read_at(1, &mut [0]).unwrap(),
        1
    );
    drop(source);
    assert_eq!(events(&bundle, "released-export"), 2);
    assert_eq!(s.accounting().total.exports, 0);
    assert_eq!(s.accounting().total.leases, 0);
    s.shutdown();
    assert_clear(retromount::native::host_usage());
}

#[test]
fn replay_slices_and_reader_export_support_repeated_noncontiguous_reads() {
    let _serial = PROCESS_TEST.lock().unwrap();
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("providers");
    install(&root, "renderer", ID, "serve-log");
    install_production_bundle(&root, "zip");
    let mut discovery = discovery(&root);
    discovery
        .catalogue_roots
        .push(Path::new(env!("CARGO_MANIFEST_DIR")).join("catalog"));
    let inv = discovery.scan().unwrap();
    let s = Session::new(&inv);
    let remote = remote_source(tmp.path(), &s, &inv, Access::Replay, 9);
    let zip_path = tmp.path().join("source.zip");
    let mut zip = zip::ZipWriter::new(fs::File::create(&zip_path).unwrap());
    zip.start_file(
        "remote.dat",
        zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated),
    )
    .unwrap();
    zip.write_all(&[0, 1, 2, 3, 4, 5, 6, 7, 8]).unwrap();
    zip.finish().unwrap();
    let archive = ZipInputSource::new(zip_path);
    assert_eq!(
        archive.enumerate().unwrap()[0].content.mode(),
        Access::Replay
    );
    let sources: [Box<dyn InputSource>; 2] = [Box::new(remote), Box::new(archive)];
    for source in sources {
        let tree = prepare(source.as_ref(), &s, &set_after_export(), ID, &mut vec![]).unwrap();
        drop(source);
        for (path, start) in [
            ("Earlier.bin", 0),
            ("Media/remote.dat/remote.dat-a.bin", 0),
            ("Media/remote.dat/remote.dat-b.bin", 4),
        ] {
            let mut reader = open_vfs_file(tree.find_file(path).unwrap()).unwrap();
            for offset in [2, 0, 2, 1] {
                let mut bytes = [0; 2];
                assert_eq!(reader.read_at(offset, &mut bytes).unwrap(), 2);
                assert_eq!(bytes, [start + offset as u8, start + offset as u8 + 1]);
            }
        }
    }
    assert_eq!(s.accounting().total.exports, 0);
    assert_eq!(s.accounting().total.leases, 0);
    s.shutdown();
    assert_clear(retromount::native::host_usage());
}
