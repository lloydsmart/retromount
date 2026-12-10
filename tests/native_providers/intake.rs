//! Independent operational intake implementations on the shared serving transport.
use super::*;
use retromount::{
    engine::components::{key, Composer},
    input::file_source::FileInputSource,
    native::{host_usage, Cancellation},
};

fn operation(provider: &str, format: &str, decoder: bool) -> Value {
    let identity = json!({"kind":"identified","format":{"id":format,"major":1}});
    let (role, cap, input, view) = if decoder {
        (
            "decoder",
            "decode_original",
            identity,
            json!({"kind":"bytes"}),
        )
    } else {
        (
            "identification",
            "identify_prefix",
            json!({"kind":"source_object"}),
            identity,
        )
    };
    json!({"id":format!("{provider}/check"),"role":role,"signature":{"semantic_major":1,"input":input,
        "output":{"kind":"semantic","view":view},"access":"sequential","requires":[cap],
        "guarantees":if decoder { vec!["lossless","original_extent"] } else { vec![] }}})
}

fn peer(root: &Path, id: &str, case: &str, ops: Vec<Value>) -> PathBuf {
    let b = install(root, id, id, case);
    fs::write(b.join("fixture-intake-operations"), json!(ops).to_string()).unwrap();
    edit(&b, |d| d["provider"]["operations"] = json!(ops));
    b
}

fn installation(root: &Path) -> (Composer, FileInputSource) {
    let providers = root.join("providers");
    fs::create_dir_all(&providers).unwrap();
    let mut composer = Composer {
        discovery: discovery(&providers),
        ..Default::default()
    };
    composer
        .discovery
        .catalogue_roots
        .push(Path::new(env!("CARGO_MANIFEST_DIR")).join("catalog"));
    composer
        .discovery
        .extra_roots
        .push(std::env::var_os("RETROMOUNT_PROVIDER_ROOT").unwrap().into());
    let input = root.join("sample.dat");
    fs::write(&input, b"H1INPUT!sample").unwrap();
    (composer, FileInputSource::new(input))
}

fn settle(bundle: &Path) {
    settle_resources();
    reaped(bundle);
}

fn settle_resources() {
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        let usage = host_usage();
        if usage.slots == 0 && usage.management_slots == 0 || Instant::now() >= deadline {
            assert_clear(usage);
            return;
        }
        thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn equal_structural_identities_require_agreeing_context_before_decoder_policy() {
    let _serial = PROCESS_TEST.lock().unwrap();
    let tmp = TempDir::new().unwrap();
    let (mut composer, source) = installation(tmp.path());
    let root = tmp.path().join("providers");
    let format = "fixture.synthetic-format";
    let a = peer(
        &root,
        "example.header",
        "serve-log",
        vec![operation("example.header", format, false)],
    );
    let b = peer(
        &root,
        "example.other",
        "serve-log",
        vec![operation("example.other", "retromount.text", false)],
    );
    let decoder = peer(
        &root,
        "example.decode",
        "serve-log",
        vec![operation("example.decode", format, true)],
    );
    let alt = peer(
        &root,
        "example.alt",
        "serve-log",
        vec![operation("example.alt", format, true)],
    );
    let cat = tmp.path().join("catalog");
    fs::create_dir_all(cat.join("intake-profiles")).unwrap();
    let mut profile: Value =
        serde_json::from_str(include_str!("../../catalog/intake-profiles/general.json")).unwrap();
    profile["contract"]["id"] = "example.general".into();
    profile["formats"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":format,"major":1}));
    fs::write(
        cat.join("intake-profiles/general.json"),
        profile.to_string(),
    )
    .unwrap();
    composer.discovery.catalogue_roots.push(cat);
    let doc = tmp.path().join("view.yaml");
    fs::write(
        &doc,
        include_str!("../../catalog/presentations/flat.yaml")
            .replace("retromount.general", "example.general"),
    )
    .unwrap();
    let doc = doc.to_str().unwrap();
    composer
        .providers
        .decoder_pins
        .insert(format.into(), "example.decode/check".into());
    let error = composer
        .prepare(&source, doc, None)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("Ambiguous")
            && error.contains("example.header/check")
            && error.contains("example.other/check"),
        "{error}"
    );
    assert!(launches(&decoder).is_empty());
    composer.context.input_format = Some(key("file").unwrap());
    assert!(composer
        .prepare(&source, doc, None)
        .unwrap_err()
        .to_string()
        .contains("conflicts with"));
    composer.context.input_format = Some(key(format).unwrap());
    let trace = composer.prepare(&source, doc, None).unwrap();
    assert_eq!(
        trace.objects[0].recognition.identified.identity,
        key(format).unwrap()
    );
    assert_eq!(brokered::events(&decoder, "decode"), 1);
    assert_eq!(brokered::events(&alt, "decode"), 0);
    let mut bytes = [0; 14];
    let mut reader =
        retromount::core::vfs_resolver::open_file(&trace.output_vfs, "sample.dat").unwrap();
    assert_eq!(reader.read_at(0, &mut bytes).unwrap(), 14);
    assert_eq!(&bytes, b"H1INPUT!sample");
    drop(reader);
    drop(trace);
    composer.context.input_format = None;
    fs::write(b.join("fixture-case"), "serve-hint").unwrap();
    composer.providers.decoder_pins.clear();
    composer
        .providers
        .preferred_decoders
        .insert(format.into(), "example.alt".into());
    let trace = composer.prepare(&source, doc, None).unwrap();
    assert_eq!(
        trace.objects[0].recognition.identified.identity,
        key(format).unwrap()
    );
    assert_eq!(brokered::events(&alt, "decode"), 1);
    drop(trace);
    let excluded = composer.prepare(&source, "flat", None).unwrap();
    assert_eq!(excluded.objects[0].admission, "excluded_by_profile");
    assert!(excluded.objects[0].decoder_binding.is_none());
    drop(excluded);
    composer
        .providers
        .decoder_pins
        .insert(format.into(), "retromount.intake/decode-file-bytes".into());
    assert!(composer
        .prepare(&source, doc, None)
        .unwrap_err()
        .to_string()
        .contains("UnsatisfiedPin"));
    settle(&a);
}

#[test]
fn malformed_and_failed_intake_is_terminal_and_operations_settle() {
    let _serial = PROCESS_TEST.lock().unwrap();
    for (decode, cases) in [
        (
            false,
            &[
                "wrong-major",
                "foreign-identity",
                "forged",
                "bad-strength",
                "oversize",
                "many",
                "callback-identify",
                "fail-identify",
                "exit-identify",
            ][..],
        ),
        (
            true,
            &[
                "foreign-offer",
                "short",
                "long",
                "offset",
                "access",
                "product",
                "fail-decode",
                "exit-decode",
            ][..],
        ),
    ] {
        let tmp = TempDir::new().unwrap();
        let (mut composer, source) = installation(tmp.path());
        let id = "example.fault";
        let b = peer(
            &tmp.path().join("providers"),
            id,
            "serve-log",
            vec![operation(id, "retromount.file", decode)],
        );
        if decode {
            composer
                .providers
                .preferred_decoders
                .insert("file".into(), id.into());
        }
        for case in cases {
            fs::write(b.join("fixture-case"), format!("serve-{case}")).unwrap();
            let err = composer
                .prepare(&source, "flat", None)
                .expect_err(case)
                .to_string();
            assert!(
                err.contains("example.fault/check") && (!decode || err.contains("retromount.file")),
                "{case}: {err}"
            );
            settle(&b);
        }
        fs::write(b.join("fixture-case"), "serve-nonmatch").unwrap();
        let trace = composer.prepare(&source, "flat", None).unwrap();
        assert_eq!(
            trace.objects[0].recognition.identified.identity,
            key("file").unwrap()
        );
        drop(trace);
        settle(&b);
    }
}

#[test]
fn cancellation_reaches_pending_identification_and_decode() {
    let _serial = PROCESS_TEST.lock().unwrap();
    for (event, decode) in [("identify", false), ("decode", true)] {
        let tmp = TempDir::new().unwrap();
        let (mut composer, source) = installation(tmp.path());
        let id = "example.gated";
        let b = peer(
            &tmp.path().join("providers"),
            id,
            &format!("serve-gate-{event}"),
            vec![operation(id, "retromount.file", decode)],
        );
        composer
            .providers
            .preferred_decoders
            .insert("file".into(), id.into());
        let token = Cancellation::default();
        thread::scope(|scope| {
            let task = scope.spawn(|| token.scope(|| composer.prepare(&source, "flat", None)));
            let until = Instant::now() + Duration::from_secs(5);
            while brokered::events(&b, event) == 0 {
                assert!(Instant::now() < until);
                thread::sleep(Duration::from_millis(1));
            }
            token.cancel();
            while brokered::events(&b, "cancel") == 0 {
                assert!(Instant::now() < until);
                thread::sleep(Duration::from_millis(1));
            }
            fs::write(b.join("proceed"), []).unwrap();
            assert!(task.join().unwrap().is_err());
        });
        settle(&b);
    }
}

#[test]
fn ineligible_signatures_and_excess_recognizers_are_rejected_before_execution() {
    let _serial = PROCESS_TEST.lock().unwrap();
    let tmp = TempDir::new().unwrap();
    let (mut composer, source) = installation(tmp.path());
    let root = tmp.path().join("providers");
    let id = "example.incompatible";
    let mut wrong = operation(id, "retromount.file", false);
    wrong["signature"]["output"]["view"]["format"]["major"] = 2.into();
    let folder = peer(&root, id, "serve-fail-identify", vec![wrong]);
    let trace = composer.prepare(&source, "flat", None).unwrap();
    assert_eq!(trace.objects[0].recognition.bindings.len(), 6);
    assert!(launches(&folder).is_empty());
    drop(trace);
    let mut wrong = operation("example.semantic", "retromount.file", true);
    wrong["signature"]["semantic_major"] = 9.into();
    let decoder = peer(&root, "example.semantic", "serve-fail-decode", vec![wrong]);
    composer
        .providers
        .decoder_pins
        .insert("file".into(), "example.semantic/check".into());
    assert!(composer
        .prepare(&source, "flat", None)
        .unwrap_err()
        .to_string()
        .contains("UnsatisfiedPin"));
    assert!(launches(&decoder).is_empty());
    composer.providers.decoder_pins.clear();
    let no_runtime = peer(
        &root,
        "example.unsupported",
        "no-intake",
        vec![operation("example.unsupported", "retromount.file", false)],
    );
    drop(composer.prepare(&source, "flat", None).unwrap());
    assert_eq!(launches(&no_runtime).len(), 1);
    assert_eq!(launches(&no_runtime)[0].0, "--probe");
    let mut many = Vec::new();
    for i in 0..33 {
        let mut check = operation("example.many", "retromount.text", false);
        check["id"] = format!("example.many/check-{i}").into();
        many.push(check);
    }
    let excess = peer(&root, "example.many", "serve-log", many);
    let error = composer.prepare(&source, "flat", None).unwrap_err();
    assert!(error.to_string().contains("recognizer count"), "{error}");
    assert_eq!(brokered::events(&excess, "identify"), 0);
    assert_clear(host_usage());
}

#[test]
fn original_file_replacement_while_basic_decoder_runs_aborts_publication() {
    let _serial = PROCESS_TEST.lock().unwrap();
    let tmp = TempDir::new().unwrap();
    let (mut composer, source) = installation(tmp.path());
    let b = peer(
        &tmp.path().join("providers"),
        "example.gated",
        "serve-gate-decode",
        vec![operation("example.gated", "retromount.file", true)],
    );
    composer
        .providers
        .decoder_pins
        .insert("file".into(), "example.gated/check".into());
    thread::scope(|scope| {
        let run = scope.spawn(|| composer.prepare(&source, "flat", None));
        let until = Instant::now() + Duration::from_secs(4);
        while brokered::events(&b, "decode") == 0 {
            assert!(Instant::now() < until);
            thread::sleep(Duration::from_millis(1));
        }
        fs::write(tmp.path().join("sample.dat"), b"changed").unwrap();
        fs::write(b.join("proceed"), []).unwrap();
        assert!(run.join().unwrap().is_err());
    });
    settle(&b);
}

#[path = "cooked_disc.rs"]
mod cooked_disc;

#[path = "cue_decoder.rs"]
mod cue_decoder;

#[path = "chd_decoder.rs"]
mod chd_decoder;
