//! An independently advertised source operation exercises the host's admission boundary.
use super::*;
use retromount::input::directory_source::DirectoryInputSource;
use retromount::{
    engine::components::Composer, input::file_source::FileInputSource, native::Cancellation,
};

fn installation(directory: &Path, case: &str) -> (Composer, PathBuf) {
    let providers = directory.join("providers");
    let bundle = install(&providers, "source", ID, case);
    let descriptor: Value = serde_json::from_str(include_str!(
        "../../crates/filesystem-provider/provider.json"
    ))
    .unwrap();
    let sig = &descriptor["provider"]["operations"][0]["signature"];
    edit(&bundle, |d| {
        let ops = d["provider"]["operations"].as_array_mut().unwrap();
        ops.iter_mut().find(|op| op["role"] == "source").unwrap()["signature"] = sig.clone();
    });
    fs::write(bundle.join("fixture-source-signature"), sig.to_string()).unwrap();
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
    composer.providers.source_pin = Some(format!("{ID}/source"));
    (composer, bundle)
}

#[test]
fn malformed_namespace_results_abort_without_rebinding() {
    let _serial = PROCESS_TEST.lock().unwrap();
    for fault in [
        "parent-member",
        "absolute-member",
        #[cfg(unix)]
        "symlink-escape",
        "wrong-member",
        "foreign-namespace",
        "foreign-source-generation",
        "missing-backing",
        "wrong-length",
        "wrong-access",
        "duplicate-member",
        "too-many-members",
        "bad-cursor",
        "stale-offset",
        "empty-page",
        "exit-enumeration",
        "exit-lookup",
    ] {
        let tmp = TempDir::new().unwrap();
        let (composer, bundle) = installation(tmp.path(), &format!("serve-{fault}"));
        let media = tmp.path().join("media");
        fs::create_dir(&media).unwrap();
        let path = media.join(if fault == "exit-lookup" {
            "game.cue"
        } else {
            "sample.dat"
        });
        let contents: &[u8] = if fault == "exit-lookup" {
            b"FILE \"x.bin\" BINARY\n TRACK 01 MODE1/2048\n INDEX 01 00:00:00\n"
        } else {
            b"123456789"
        };
        fs::write(&path, contents).unwrap();
        fs::write(media.join("other.dat"), b"123456789").unwrap();
        fs::write(tmp.path().join("outside"), b"123456789").unwrap();
        #[cfg(unix)]
        if fault == "symlink-escape" {
            std::os::unix::fs::symlink(tmp.path().join("outside"), media.join("outside-link.dat"))
                .unwrap();
        }
        if fault == "too-many-members" {
            // Each returned key is unique, sorted and names a valid backing.
            // Only the per-page cardinality makes this result invalid.
            for i in 0..65 {
                fs::write(media.join(format!("entry-{i:02}.dat")), b"123456789").unwrap();
            }
        }
        let directory = DirectoryInputSource::new(&media);
        let file = FileInputSource::new(&path);
        let source: &dyn retromount::input::source::InputSource = match fault {
            "wrong-member" | "exit-lookup" => &file,
            _ => &directory,
        };
        let error = composer.prepare(source, "flat", None).expect_err(fault);
        let expected = match fault {
            "symlink-escape" => Some("filesystem member escapes admitted root"),
            "wrong-member" => Some("source provider returned a different member"),
            "missing-backing" => Some("missing local file backing"),
            "wrong-length" | "wrong-access" => Some("invalid source extent/access"),
            "duplicate-member" => Some("duplicate, unordered or oversized source membership"),
            "bad-cursor" | "stale-offset" | "empty-page" => {
                // An invalid cursor must be rejected before another call. The
                // fixture would also reject an erroneous continuation itself.
                assert_eq!(brokered::events(&bundle, "continuation"), 0, "{fault}");
                Some("invalid filesystem namespace continuation")
            }
            _ => None,
        };
        if let Some(reason) = expected {
            assert!(error.to_string().contains(reason), "{fault}: {error}");
        }
        assert_eq!(launches(&bundle).len(), 2, "{fault}");
        assert_eq!(brokered::events(&bundle, "enumerate"), 1, "{fault}");
        if fault == "exit-lookup" {
            assert_eq!(brokered::events(&bundle, "lookup"), 1);
        }
        reaped(&bundle);
        assert_clear(retromount::native::host_usage());
    }
}

#[test]
fn cancellation_with_pending_source_page_releases_generation() {
    let _serial = PROCESS_TEST.lock().unwrap();
    let tmp = TempDir::new().unwrap();
    let (composer, bundle) = installation(tmp.path(), "serve-cancel-continuation");
    let media = tmp.path().join("media");
    fs::create_dir(&media).unwrap();
    let path = media.join("sample.dat");
    fs::write(&path, b"123456789").unwrap();
    let token = Cancellation::default();
    thread::scope(|threads| {
        let task = threads.spawn(|| {
            token.scope(|| composer.prepare(&DirectoryInputSource::new(media), "flat", None))
        });
        let until = Instant::now() + Duration::from_secs(4);
        while brokered::events(&bundle, "continuation") == 0 {
            assert!(Instant::now() < until);
            thread::sleep(Duration::from_millis(1));
        }
        token.cancel();
        assert!(task.join().unwrap().is_err());
    });
    reaped(&bundle);
    assert_clear(retromount::native::host_usage());
}

#[test]
fn preferred_independent_source_delivers_checked_files_and_must_survive_preparation() {
    use retromount::core::vfs_reader::open_vfs_file;
    let _serial = PROCESS_TEST.lock().unwrap();
    let tmp = TempDir::new().unwrap();
    let (mut composer, bundle) = installation(tmp.path(), "serve-log");
    composer.providers.source_pin = None;
    composer.providers.preferred_source = Some(ID.into());
    let path = tmp.path().join("sample.dat");
    fs::write(&path, b"123456789").unwrap();
    let source = FileInputSource::new(&path);
    let trace = composer.prepare(&source, "flat", None).unwrap();
    assert_eq!(
        trace.source_binding.unwrap().operation.id,
        format!("{ID}/source")
    );
    reaped(&bundle);
    let file = trace.output_vfs.find_file("sample.dat").unwrap();
    let mut buf = [0; 9];
    assert_eq!(
        open_vfs_file(file).unwrap().read_at(0, &mut buf).unwrap(),
        9
    );
    assert_eq!(&buf, b"123456789");
    drop(trace.output_vfs);
    assert_clear(retromount::native::host_usage());

    // Stop the required source after intake and before publication on the
    // ordinary composer. The encoder barrier makes the ordering deterministic.
    fs::write(bundle.join("fixture-case"), "serve-die").unwrap();
    let encoder = install(
        &tmp.path().join("providers"),
        "encoder",
        "fixture.renderer",
        "serve-gate-render",
    );
    let document = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("crates/fixture-provider/catalog/example-v2.yaml");
    for contract in ["fixture.split-set", "fixture.primary-list"] {
        composer
            .providers
            .preferred
            .insert(contract.into(), "fixture.renderer".into());
    }
    let result = thread::scope(|scope| {
        let run = scope.spawn(|| composer.prepare(&source, document.to_str().unwrap(), None));
        let until = Instant::now() + Duration::from_secs(4);
        while brokered::events(&encoder, "render") == 0 {
            assert!(Instant::now() < until);
            thread::sleep(Duration::from_millis(1));
        }
        let pid = launches(&bundle).last().unwrap().1;
        fs::write(bundle.join("exit-now"), []).unwrap();
        let marker = File::open(bundle.join(format!("{pid}.live"))).unwrap();
        loop {
            if marker.try_lock().is_ok() {
                break;
            }
            assert!(Instant::now() < until);
            thread::sleep(Duration::from_millis(1));
        }
        fs::write(encoder.join("proceed"), []).unwrap();
        run.join().unwrap()
    });
    assert!(result.is_err());
    reaped(&bundle);
    reaped(&encoder);
    assert_clear(retromount::native::host_usage());
}
