use super::*;
use crate::brokered::events;
use retromount::{
    engine::components::{key, Composer},
    input::file_source::FileInputSource,
    output::encoder_registry::default_encoder_registry,
};

const CONTRACT: &str = "retromount.cue-bin";
const OPERATION: &str = "retromount.cue-bin/set";

fn independent(root: &Path) -> (Discovery, PathBuf) {
    let chosen = install(root, "independent", ID, "serve-log");
    wrap(
        &chosen,
        CONTRACT,
        json!({"kind":"cd_tracks"}),
        "atomic_set",
        |sig| {
            sig["output"]["contract"]["major"] = json!(1);
            sig["sbi"] = json!("optional");
            sig["access"] = json!("sequential");
            sig["guarantees"] = json!(["lossless", "preserve_sbi", "preserve_subchannel"]);
        },
    );
    let mut config = setup(root, &Path::new(env!("CARGO_MANIFEST_DIR")).join("catalog"));
    config
        .extra_roots
        .push(std::env::var_os("RETROMOUNT_PROVIDER_ROOT").unwrap().into());
    (config, chosen)
}

#[test]
fn rejects_malformed_selected_track_sets_before_publication() {
    let _serial = PROCESS_TEST.lock().unwrap();
    let tmp = TempDir::new().unwrap();
    let (discovery, chosen) = independent(&tmp.path().join("providers"));
    let mut composer = Composer {
        discovery,
        ..Default::default()
    };
    composer
        .providers
        .preferred
        .insert(CONTRACT.into(), ID.into());
    let path = tmp.path().join("Mixed.cue");
    fs::write(&path, "FILE \"audio.bin\" BINARY\n TRACK 01 AUDIO\n INDEX 01 00:00:00\n TRACK 02 AUDIO\n INDEX 01 00:00:01\n").unwrap();
    fs::write(tmp.path().join("audio.bin"), vec![0x52; 2 * 2352]).unwrap();
    let sidecar = tmp.path().join("Mixed.sbi");
    fs::write(&sidecar, b"SBI\0\x00\x02\x00\x01abcdefghij").unwrap();
    let source = FileInputSource::new(&path);
    for (fault, reason) in [
        ("missing-track", "missing complete extent"),
        ("duplicate-track", "duplicate complete extent"),
        ("partial-track", "complete extent binding"),
        ("oversized-track", "outside offered extent"),
        ("foreign-track", "unoffered dependency"),
        ("sbi-as-track", "complete extent binding"),
        ("reversed-tracks", "ordered extent relationships"),
        ("missing-sbi", "missing complete extent"),
        ("partial-sbi", "complete extent binding"),
        ("track-as-sbi", "complete extent binding"),
        ("wrong-sbi-name", "suffix or stem"),
        ("wrong-track-suffix", "suffix or stem"),
        ("duplicate-name", "duplicate member"),
        ("invalid-name", "invalid member name"),
        ("wrong-primary", "unexpected or duplicate primary"),
        ("missing-primary", "missing reserved primary"),
        ("multiple-primaries", "duplicate primary"),
        ("slice-primary", "generated set primary"),
        ("empty-primary", "generated set primary"),
        ("unsolicited-text", "inline UTF-8"),
        ("unexpected-sbi", "complete extent binding"),
    ] {
        if fault == "unexpected-sbi" {
            fs::remove_file(&sidecar).unwrap();
        }
        fs::write(chosen.join("fixture-case"), format!("serve-{fault}")).unwrap();
        let before = events(&chosen, "render");
        let err = composer
            .prepare(&source, "duckstation", None)
            .unwrap_err()
            .to_string();
        assert!(err.contains(reason), "{fault}: {err}");
        assert_eq!(events(&chosen, "render"), before + 1);
        assert_clear(retromount::native::host_usage());
        reaped(&chosen);
    }
    fs::write(chosen.join("fixture-case"), "serve-log").unwrap();
    let selected = |composer: &Composer| {
        composer
            .prepare(&source, "duckstation", None)
            .unwrap()
            .native_bindings
            .into_values()
            .next()
            .unwrap()
            .operation
            .id
    };
    assert_eq!(selected(&composer), format!("{ID}/wrap"));
    composer
        .providers
        .pins
        .insert(CONTRACT.into(), OPERATION.into());
    assert_eq!(selected(&composer), OPERATION);
    assert_eq!(default_encoder_registry().names(), ["chd-passthrough"]);
    // The independent implementation can also negotiate the new window.
    // One byte over the primary limit still fits comfortably in its frame.
    edit(&chosen, |d| {
        let op = d["provider"]["operations"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|o| o["id"] == format!("{ID}/wrap"))
            .unwrap();
        op["signature"]["requires"] = json!(["complete_set", "track_set_utf8"]);
        fs::write(
            chosen.join("fixture-wrap-signature"),
            op["signature"].to_string(),
        )
        .unwrap();
    });
    composer.providers.pins.clear();
    fs::write(chosen.join("fixture-case"), "serve-oversized-track-text").unwrap();
    let before = events(&chosen, "render");
    let err = composer
        .prepare(&source, "duckstation", None)
        .unwrap_err()
        .to_string();
    assert!(err.contains("oversized inline UTF-8"), "{err}");
    assert_eq!(events(&chosen, "render"), before + 1);
    assert_clear(retromount::native::host_usage());
    reaped(&chosen);
}

#[test]
fn extent_set_rejects_unrepresented_and_sequential_offers_before_probe() {
    use retromount::core::cd::CdSubchannelFormat;
    let _serial = PROCESS_TEST.lock().unwrap();
    let tmp = TempDir::new().unwrap();
    let (config, chosen) = independent(tmp.path());
    let inv = config.scan().unwrap();
    let session = Session::new(&inv);
    let broker = ContentBroker::default();
    let receiver = broker.recipient().unwrap();
    let bind = |n, mode| {
        let id = broker
            .register_generated(receiver.id(), &vec![0; n], policy(mode))
            .unwrap();
        broker.input_content(receiver.id(), id).unwrap()
    };
    let req = Request {
        target: OperationTarget::Representation {
            contract: key(CONTRACT).unwrap(),
            shape: Shape::AtomicSet,
        },
        guarantees: [Guarantee::Lossless, Guarantee::PreserveSbi].into(),
    };
    let opt = |role, size, access| {
        let track = bind(
            2352,
            if role == "track" {
                access
            } else {
                Access::RandomAccess
            },
        );
        let mut disc = CdDisc {
            tracks: vec![CdTrack {
                number: 1,
                kind: CdTrackKind::Audio,
                sector_format: CdSectorFormat::Audio2352,
                sector_count: 1,
                source: SourceRef::new("description"),
                source_offset: 999,
                encoded_content: track.handle.clone(),
                logical_content: None,
                subchannel_content: None,
                subchannel_format: None,
                indexes: vec![CdIndex {
                    number: 1,
                    sector: 0,
                }],
                file_backed_pregap_sectors: 0,
                declared_pregap_sectors: 0,
            }],
            sbi: None,
        };
        match role {
            "sbi" => {
                disc.sbi = Some(CdSbi {
                    source: SourceRef::new("sidecar"),
                    size: size as u64,
                    content: bind(size, access).handle,
                })
            }
            "subchannel" => {
                disc.tracks[0].subchannel_format = Some(CdSubchannelFormat::Raw);
                disc.tracks[0].subchannel_content = Some(bind(size, access).handle);
            }
            "time" => disc.tracks[0].declared_pregap_sectors = 450000,
            "geometry" => disc.tracks[0].sector_count = 2,
            _ => {}
        }
        let content = ContentArtifact::CdDisc(disc);
        let input = if role == "bytes" {
            BoundInput::Bytes(&track)
        } else {
            BoundInput::Disc(&content)
        };
        session.resolve(req.clone(), input, Policy::default())
    };
    for (role, n, access) in [
        ("track", 2352, Access::Sequential),
        ("sbi", 18, Access::Sequential),
        ("subchannel", 96, Access::RandomAccess),
        ("bytes", 0, Access::RandomAccess),
    ] {
        let report = opt(role, n, access);
        assert!(
            matches!(report.outcome, Outcome::NoEligibleImplementation),
            "{report:?}"
        );
    }
    assert!(matches!(
        opt("geometry", 0, Access::RandomAccess).outcome,
        Outcome::InvalidBinding(_)
    ));
    assert!(matches!(
        opt("time", 0, Access::RandomAccess).outcome,
        Outcome::NoEligibleImplementation
    ));
    assert!(launches(&chosen).is_empty());
    assert!(matches!(
        opt("sbi", 18, Access::Replay).outcome,
        Outcome::Bound(_)
    ));
}

#[test]
fn advertised_track_text_needs_the_feature_and_the_full_control_window() {
    let _serial = PROCESS_TEST.lock().unwrap();
    let tmp = TempDir::new().unwrap();
    let (config, chosen) = independent(tmp.path());
    edit(&chosen, |d| {
        let sig = &mut d["provider"]["operations"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|o| o["id"] == format!("{ID}/wrap"))
            .unwrap()["signature"];
        sig["requires"] = json!(["complete_set", "track_set_utf8"]);
        fs::write(chosen.join("fixture-wrap-signature"), sig.to_string()).unwrap();
    });
    for (case, reason) in [
        ("small-track-window", "control ceiling"),
        ("missing-track-feature", "TrackSetUtf8"),
    ] {
        fs::write(chosen.join("fixture-case"), case).unwrap();
        let inv = config.scan().unwrap();
        let session = Session::new(&inv);
        let provider = &session.probe(ID).unwrap().provider;
        let op = provider
            .operations
            .iter()
            .find(|o| o.id.ends_with("/wrap"))
            .unwrap();
        let err = session.bind(ID, &op.id, &op.signature).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::Unsupported);
        assert!(err.to_string().contains(reason), "{err}");
        assert!(launches(&chosen).iter().all(|(mode, _)| mode == "--probe"));
    }
}
