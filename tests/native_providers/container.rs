//! Separate executable implementing the archive protocol over an ordinary grant.
use super::*;
use retromount::{
    engine::components::Composer,
    input::zip_source::ZipInputSource,
    native::{host_usage, Cancellation},
};

fn installation(directory: &Path, case: &str) -> (Composer, PathBuf, ZipInputSource) {
    let providers = directory.join("providers");
    let bundle = install(&providers, "container", ID, case);
    let descriptor: Value =
        serde_json::from_str(include_str!("../../crates/zip-provider/provider.json")).unwrap();
    let sig = &descriptor["provider"]["operations"][0]["signature"];
    edit(&bundle, |d| {
        let op = d["provider"]["operations"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|op| op["role"] == "source")
            .unwrap();
        op["signature"] = sig.clone();
        op["role"] = "container".into();
    });
    fs::write(bundle.join("fixture-container-signature"), sig.to_string()).unwrap();
    let mut composer = Composer {
        discovery: discovery(&providers),
        ..Default::default()
    };
    composer
        .discovery
        .extra_roots
        .push(std::env::var_os("RETROMOUNT_PROVIDER_ROOT").unwrap().into());
    composer
        .discovery
        .catalogue_roots
        .push(Path::new(env!("CARGO_MANIFEST_DIR")).join("catalog"));
    composer.providers.container_pin = Some(format!("{ID}/source"));
    let path = directory.join("input.ZIP");
    // The fixture interprets the offered archive as one member; the host
    // validates the grant and does not interpret its format.
    fs::write(
        &path,
        b"FILE \"disc.cue\" BINARY\n TRACK 01 MODE1/2048\n INDEX 01 00:00:00\n",
    )
    .unwrap();
    (composer, bundle, ZipInputSource::new(path))
}

// ADR-016 allows the caller to observe failure before the host worker settles.
// PROCESS_TEST excludes other in-process serving sessions during this check.
fn assert_container_settled(case: &str, bundle: &Path) {
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        let usage = host_usage();
        if (usage.slots == 0 && usage.management_slots == 0) || Instant::now() >= deadline {
            eprintln!("{case}: launches={:?}, host={usage:?}", launches(bundle));
            assert_clear(usage);
            reaped(bundle);
            return;
        }
        thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn container_binding_failures_abort_and_release_all_resources() {
    let _serial = PROCESS_TEST.lock().unwrap();
    for case in [
        "foreign-archive",
        "foreign-dependency",
        "missing-dependency",
        "duplicate-dependency",
        "page-namespace",
        "foreign-member",
        "foreign-member-dependency",
        "bad-key",
        "bad-mode",
        "oversized-member",
        "slice-overflow",
        "slice-past-end",
        "changed-lookup",
        "stale-page",
        "no-progress",
        "missing-member",
        "excess-page",
        "duplicate-id",
        "ungranted-archive",
        "exit-archive",
        "exit-archive-page",
        "exit-lease",
        "foreign-lease-member",
        "wrong-lease-length",
    ] {
        let temp = TempDir::new().unwrap();
        let (composer, bundle, source) = installation(temp.path(), &format!("serve-{case}"));
        let error = composer.prepare(&source, "flat", None).expect_err(case);
        eprintln!("{case}: {error}");
        assert_eq!(launches(&bundle).len(), 2, "{case}");
        assert_container_settled(case, &bundle);
    }
}

#[test]
fn archive_creation_and_member_leases_settle_after_cancellation() {
    let _serial = PROCESS_TEST.lock().unwrap();
    for event in ["archive", "archive-page", "member-lease"] {
        let temp = TempDir::new().unwrap();
        let (composer, bundle, source) = installation(temp.path(), &format!("serve-gate-{event}"));
        let token = Cancellation::default();
        thread::scope(|scope| {
            let task = scope.spawn(|| token.scope(|| composer.prepare(&source, "flat", None)));
            let until = Instant::now() + Duration::from_secs(5);
            while brokered::events(&bundle, event) == 0 {
                assert!(Instant::now() < until, "{event}");
                thread::sleep(Duration::from_millis(1));
            }
            token.cancel();
            while brokered::events(&bundle, "cancel") == 0 {
                assert!(Instant::now() < until);
                thread::sleep(Duration::from_millis(1));
            }
            fs::write(bundle.join("proceed"), []).unwrap();
            assert!(task.join().unwrap().is_err());
        });
        assert_container_settled(event, &bundle);
        if event == "member-lease" {
            assert_eq!(brokered::events(&bundle, "released-lease"), 1);
        }
        assert_eq!(brokered::events(&bundle, "released-export"), 1, "{event}");
    }
}

#[test]
fn independent_container_is_ranked_and_must_negotiate_namespace_capability() {
    let _serial = PROCESS_TEST.lock().unwrap();
    let temp = TempDir::new().unwrap();
    let (mut composer, bundle, source) = installation(temp.path(), "serve-log");
    composer.providers.container_pin = None;
    composer.providers.preferred_container = Some(ID.into());
    let trace = composer.prepare(&source, "flat", None).unwrap();
    assert_eq!(trace.source_binding.as_ref().unwrap().provider_id, ID);
    drop(trace);
    fs::write(bundle.join("fixture-case"), "no-container").unwrap();
    composer.providers.container_pin = Some(format!("{ID}/source"));
    let err = composer.prepare(&source, "flat", None).unwrap_err();
    assert!(err.to_string().contains("UnsatisfiedPin"), "{err}");
    reaped(&bundle);
    assert_clear(host_usage());
}

#[test]
fn replay_reader_rejects_invalid_callbacks_even_if_provider_returns_bytes() {
    let _serial = PROCESS_TEST.lock().unwrap();
    for case in [
        "archive-read-oversized",
        "archive-read-foreign",
        "archive-read-zero",
    ] {
        let temp = TempDir::new().unwrap();
        let (composer, bundle, source) = installation(temp.path(), &format!("serve-{case}"));
        // Long content exercises the malicious callback during prefix inspection.
        let error = composer.prepare(&source, "flat", None).unwrap_err();
        assert!(!error.to_string().is_empty());
        assert_container_settled(case, &bundle);
        // This shorter member requires no inspection; exercise the same fault on a published reader.
        fs::write(temp.path().join("input.ZIP"), b"member").unwrap();
        let trace = composer.prepare(&source, "flat", None).unwrap();
        let mut reader =
            retromount::core::vfs_resolver::open_file(&trace.output_vfs, "sample.txt").unwrap();
        let mut byte = [0];
        let result = reader.read_at(0, &mut byte);
        assert_eq!(brokered::events(&bundle, "upstream"), 2, "{case}");
        assert_eq!(
            brokered::events(&bundle, "rejected-callback-returning-bytes"),
            2,
            "{case}"
        );
        assert!(result.is_err(), "{case} returned {result:?} with {byte:?}");
        assert_eq!(byte, [0], "{case}");
        // Retirement must be observable while the published owners are still live.
        reaped(&bundle);
        assert!(reader.read_at(0, &mut byte).is_err(), "{case}");
        drop(reader);
        drop(trace);
        assert_clear(host_usage());
    }
}
