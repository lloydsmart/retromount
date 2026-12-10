use super::*;
use retromount::{
    engine::components::{key, Composer},
    input::file_source::FileInputSource,
    output::plan::ContentArtifact,
};

const ISO: &str = "retromount.logical-iso";
const NATIVE: &str = "retromount.logical-iso/iso";

fn independently_installed(root: &Path) -> (Discovery, PathBuf) {
    let chosen = install(root, "independent", ID, "serve-log");
    wrap(
        &chosen,
        ISO,
        json!({"kind":"logical_sectors","sector_size":2048}),
        "file",
        |sig| {
            sig["output"]["contract"]["major"] = json!(1);
            sig["requires"] = json!(["render_file"]);
            // Exercise the host contract even with a weaker advertised minimum.
            sig["access"] = json!("sequential");
        },
    );
    let mut config = setup(root, &Path::new(env!("CARGO_MANIFEST_DIR")).join("catalog"));
    config
        .extra_roots
        .push(std::env::var_os("RETROMOUNT_PROVIDER_ROOT").unwrap().into());
    (config, chosen)
}

#[test]
fn complete_sector_primary_requires_valid_geometry_and_an_efficient_grant() {
    let _serial = PROCESS_TEST.lock().unwrap();
    let tmp = TempDir::new().unwrap();
    let (config, _) = independently_installed(&tmp.path().join("providers"));
    let inv = config.scan().unwrap();
    let session = Session::new(&inv);
    let broker = ContentBroker::default();
    let recipient = broker.recipient().unwrap();
    let request = Request {
        target: OperationTarget::Representation {
            contract: key(ISO).unwrap(),
            shape: Shape::File,
        },
        guarantees: [Guarantee::Lossless].into(),
    };
    for access in [Access::Sequential, Access::Replay, Access::RandomAccess] {
        let id = broker
            .register_generated(recipient.id(), &[0; 4096], policy(access))
            .unwrap();
        let input = broker.input_content(recipient.id(), id).unwrap();
        let logical = |sector_size, sector_count| {
            ContentArtifact::LogicalDisc(LogicalDisc {
                sector_compatibility: retromount::core::content::SectorCompatibility::ByLayout,
                sector_size,
                sector_count,
                media: DiscMedia::Cd,
                content: input.handle.clone(),
            })
        };
        let check = |size, count| {
            session.resolve(
                request.clone(),
                BoundInput::Disc(&logical(size, count)),
                Policy::default(),
            )
        };
        for (size, count, reason) in [
            (0, 2, "zero logical"),
            (2048, 0, "empty or overflowing"),
            (2048, u64::MAX, "empty or overflowing"),
            (2048, 1, "broker length"),
        ] {
            assert!(
                matches!(check(size, count).outcome, Outcome::InvalidBinding(msg) if msg.contains(reason))
            );
        }
        for report in [
            check(1024, 4),
            session.resolve(
                request.clone(),
                BoundInput::Bytes(&input),
                Policy::default(),
            ),
        ] {
            assert!(matches!(report.outcome, Outcome::NoEligibleImplementation));
            for op in [NATIVE.to_owned(), format!("{ID}/wrap")] {
                let candidate = report
                    .candidates
                    .iter()
                    .find(|c| c.operation.id == op)
                    .unwrap();
                assert_eq!(candidate.rejection, Some(Rejection::View));
            }
        }
        let report = check(2048, 2);
        for op in [NATIVE.to_owned(), format!("{ID}/wrap")] {
            let candidate = report
                .candidates
                .iter()
                .find(|c| c.operation.id == op)
                .unwrap();
            assert_eq!(
                candidate.rejection,
                (access != Access::RandomAccess).then_some(Rejection::Access)
            );
        }
        if access != Access::RandomAccess {
            assert!(matches!(report.outcome, Outcome::NoEligibleImplementation));
        } else {
            assert!(matches!(report.outcome, Outcome::Bound(_)));
        }
    }
    session.shutdown();
    assert_clear(retromount::native::host_usage());
}

#[test]
fn independently_selected_iso_must_return_only_the_entire_logical_extent() {
    let _serial = PROCESS_TEST.lock().unwrap();
    let tmp = TempDir::new().unwrap();
    let (discovery, chosen) = independently_installed(&tmp.path().join("providers"));
    let mut composer = Composer {
        discovery,
        ..Default::default()
    };
    composer.providers.preferred.insert(ISO.into(), ID.into());
    let path = tmp.path().join("Game.iso");
    let expected: Vec<u8> = (0..4096).map(|i| (i % 251) as u8).collect();
    fs::write(&path, &expected).unwrap();
    let prepare = || composer.prepare(&FileInputSource::new(&path), "opl", None);
    for (case, reason) in [
        ("partial-file", "complete offered content extent"),
        ("offset-file", "complete offered content extent"),
        ("foreign-file", "unoffered dependency"),
        ("log", "complete offered content extent"),
    ] {
        fs::write(chosen.join("fixture-case"), format!("serve-{case}")).unwrap();
        let error = prepare().unwrap_err().to_string();
        assert!(error.contains(reason), "{case}: {error}");
        assert_clear(retromount::native::host_usage());
    }
    fs::write(chosen.join("fixture-case"), "serve-full-file").unwrap();
    let trace = prepare().unwrap();
    assert_eq!(
        trace.native_bindings["DVD/Game.iso"].operation.id,
        format!("{ID}/wrap")
    );
    assert_clear(retromount::native::host_usage());
    reaped(&chosen);
    let file = trace.output_vfs.find_file("DVD/Game.iso").unwrap();
    crate::iso_reads::assert_iso(file, &expected);
    composer.providers.pins.insert(ISO.into(), NATIVE.into());
    let pinned = composer
        .prepare(&FileInputSource::new(path), "opl", None)
        .unwrap();
    assert_eq!(pinned.native_bindings["DVD/Game.iso"].operation.id, NATIVE);
}
