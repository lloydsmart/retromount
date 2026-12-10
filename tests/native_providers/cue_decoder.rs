use super::*;

const OP: &str = "example.cue/cd";
fn setup(root: &Path, case: &str) -> (Composer, FileInputSource, PathBuf) {
    let (mut composer, _) = installation(root);
    let mut signature: Value = serde_json::from_str(include_str!(
        "../../crates/cue-decoder-provider/provider.json"
    ))
    .unwrap();
    let mut operation = signature["provider"]["operations"]
        .as_array_mut()
        .unwrap()
        .pop()
        .unwrap();
    operation["id"] = OP.into();
    let bundle = peer(
        &root.join("providers"),
        "example.cue",
        case,
        vec![operation],
    );
    composer
        .providers
        .decoder_pins
        .insert("cue".into(), OP.into());
    let cue = root.join("Game.cue");
    fs::write(&cue, b"fixture sheet").unwrap();
    fs::write(root.join("track.bin"), [0; 2352 * 2]).unwrap();
    (composer, FileInputSource::new(cue), bundle)
}

#[test]
fn independent_stages_reject_foreign_authority_and_invalid_geometry() {
    let _serial = PROCESS_TEST.lock().unwrap();
    let tmp = TempDir::new().unwrap();
    let (composer, source, bundle) = setup(tmp.path(), "serve-log");
    let trace = composer.prepare(&source, "opl", None).unwrap();
    assert!(trace.output_vfs.find_file("CD/Independent.iso").is_some());
    drop(trace);
    fs::write(tmp.path().join("Game.sbi"), b"SBI\0").unwrap();
    let error = composer
        .prepare(&source, "opl", None)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("ISO cannot preserve SBI") && error.contains(OP),
        "{error}"
    );
    drop(composer.prepare(&source, "duckstation", None).unwrap());
    let faults = [
        ("parse", "/original/offset", json!(1)),
        ("parse", "/original/offer", json!(1)),
        ("parse", "/original/mode", json!("sequential")),
        ("parse", "/disc", json!(0)),
        ("parse", "/files", json!(100)),
        ("parse", "/subchannel", json!(true)),
        ("reference", "/reference", json!("../other.bin")),
        ("reference", "/file", json!(1)),
        ("reference", "/tracks", json!(2)),
        ("reference", "/reference", json!("Game.cue")),
        ("track", "/track/file", json!(1)),
        ("track", "/disc", json!(0)),
        ("track", "/track/offset", json!(1)),
        ("track", "/track/sectors", json!(u64::MAX)),
        ("track", "/track/sectors", json!(0)),
        ("track", "/track/sectors", json!(3)),
        ("track", "/track/number", json!(0)),
        ("track", "/track/number", json!(100)),
        ("track", "/track/indexes", json!([[1, 0], [0, 0]])),
        ("track", "/track/indexes", json!([[1, 0], [2, 2]])),
        ("track", "/track/file_pregap", json!(1)),
        ("track", "/track/subchannel", json!("raw")),
        ("track", "/track/format", json!("mode2_2048")),
        ("track", "/consumed_sources", json!(["track.bin"])),
        ("verify_sbi", "/sibling", json!(99999)),
        ("verify_sbi", "/end", json!(1)),
        ("verify_sbi", "/disc", json!(0)),
        ("siblings", "/selected", json!(99999)),
        ("siblings", "/end", json!(0)),
        ("siblings", "/disc", json!(12345)),
    ];
    for (stage, pointer, value) in faults {
        fs::write(
            bundle.join("optical-fault"),
            json!({ "stage":stage,"pointer":pointer,"value":value}).to_string(),
        )
        .unwrap();
        let error = composer
            .prepare(&source, "duckstation", None)
            .unwrap_err()
            .to_string();
        assert!(
            error.contains(OP) && error.contains("retromount.cue"),
            "{stage} {pointer}: {error}"
        );
        settle(&bundle);
    }
    fs::remove_file(bundle.join("optical-fault")).unwrap();
    for case in [
        "exit-parse",
        "exit-reference",
        "exit-track",
        "exit-siblings",
        "exit-verify_sbi",
    ] {
        fs::write(bundle.join("fixture-case"), format!("serve-{case}")).unwrap();
        let error = composer
            .prepare(&source, "duckstation", None)
            .unwrap_err()
            .to_string();
        assert!(
            error.contains(OP) && error.contains("retromount.cue"),
            "{case}: {error}"
        );
        settle(&bundle);
    }
    fs::write(bundle.join("fixture-case"), "no-intake").unwrap();
    let error = composer
        .prepare(&source, "opl", None)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("UnsatisfiedPin") && error.contains("DecodeScopedCd"),
        "{error}"
    );
    settle(&bundle);
}

#[test]
fn late_optical_resources_are_released_after_cancellation() {
    use retromount::core::vfs_reader::open_vfs_file;
    let _serial = PROCESS_TEST.lock().unwrap();
    for (stage, released) in [
        ("parsed", "released-export"),
        ("projection", "released-lease"),
    ] {
        let tmp = TempDir::new().unwrap();
        let (composer, source, bundle) = setup(tmp.path(), &format!("serve-gate-{stage}"));
        let token = Cancellation::default();
        thread::scope(|scope| {
            let task = scope.spawn(|| {
                token.scope(|| {
                    let trace = composer.prepare(&source, "opl", None)?;
                    open_vfs_file(trace.output_vfs.find_file("CD/Independent.iso").unwrap())
                })
            });
            let until = Instant::now() + Duration::from_secs(5);
            for event in [stage, "cancel"] {
                while brokered::events(&bundle, event) == 0 {
                    assert!(Instant::now() < until, "{stage}: {event}");
                    thread::sleep(Duration::from_millis(1));
                }
                if event == stage {
                    token.cancel();
                }
            }
            assert!(host_usage().slots > 0);
            fs::write(bundle.join("proceed"), []).unwrap();
            assert!(task.join().unwrap().is_err());
        });
        settle(&bundle);
        assert_eq!(brokered::events(&bundle, released), 1, "{stage}");
    }
}

#[test]
fn projection_leases_enforce_the_bound_dependency_even_after_successful_bytes() {
    use retromount::core::vfs_reader::open_vfs_file;
    let _serial = PROCESS_TEST.lock().unwrap();
    let tmp = TempDir::new().unwrap();
    let (composer, source, bundle) = setup(tmp.path(), "serve-log");
    for case in [
        "exit-projection",
        "projection-dependency",
        "archive-read-foreign",
        "archive-read-zero",
        "archive-read-oversized",
    ] {
        fs::write(bundle.join("fixture-case"), format!("serve-{case}")).unwrap();
        let rejected_before = brokered::events(&bundle, "rejected-callback-returning-bytes");
        let trace = composer.prepare(&source, "opl", None);
        if let Ok(trace) = trace {
            let file = trace.output_vfs.find_file("CD/Independent.iso").unwrap();
            let result = open_vfs_file(file).and_then(|mut r| r.read_at(0, &mut [0; 8]));
            assert!(result.is_err(), "{case}");
        } else {
            // Some rendering paths open the projection for a stability check.
            assert!(
                matches!(case, "exit-projection" | "projection-dependency"),
                "{case}"
            );
        }
        if case.starts_with("archive-read-") {
            assert_eq!(
                brokered::events(&bundle, "rejected-callback-returning-bytes"),
                rejected_before + 1
            );
        }
        settle(&bundle);
    }
}

#[test]
fn one_generation_publishes_more_raw_projections_than_export_slots() {
    use retromount::{
        core::vfs_reader::open_vfs_file, input::directory_source::DirectoryInputSource,
    };
    let _serial = PROCESS_TEST.lock().unwrap();
    let tmp = TempDir::new().unwrap();
    let media = tmp.path().join("media");
    fs::create_dir(&media).unwrap();
    let mut sector = vec![0; 2352];
    sector[1..11].fill(255);
    sector[15] = 1;
    sector[16..2064].fill(37);
    fs::write(media.join("shared.bin"), sector).unwrap();
    for n in 0..129 {
        fs::write(
            media.join(format!("Game{n:03}.cue")),
            b"FILE shared.bin BINARY\nTRACK 01 MODE1/2352\nINDEX 01 00:00:00\n",
        )
        .unwrap();
    }
    let trace = Composer::default()
        .prepare(&DirectoryInputSource::new(media), "opl", None)
        .unwrap();
    assert_eq!(host_usage().exports, 0);
    assert_eq!(host_usage().management_slots, 1);
    for n in 0..129 {
        let file = trace
            .output_vfs
            .find_file(&format!("CD/Game{n:03}.iso"))
            .unwrap();
        let mut reader = open_vfs_file(file).unwrap();
        let mut tail = [0; 4];
        assert_eq!(reader.read_at(2046, &mut tail).unwrap(), 2);
        assert_eq!(tail, [37, 37, 0, 0]);
    }
    drop(trace);
    settle_resources();
}

#[cfg(unix)]
#[test]
fn decoded_sbi_uses_the_literal_native_leaf() {
    use retromount::core::content::DecodedContent;
    let _serial = PROCESS_TEST.lock().unwrap();
    let tmp = TempDir::new().unwrap();
    let file = tmp.path().join(r"set\Game.cue");
    fs::write(
        &file,
        b"FILE track.bin BINARY\nTRACK 01 AUDIO\nINDEX 01 00:00:00\n",
    )
    .unwrap();
    fs::write(tmp.path().join("track.bin"), [0; 2352]).unwrap();
    fs::create_dir(tmp.path().join("set")).unwrap();
    fs::write(tmp.path().join("set/Game.sbi"), b"bad!").unwrap();
    fs::write(tmp.path().join(r"set\Game.SBI"), b"SBI\0").unwrap();
    use retromount::input::{
        cue_disc_decoder::CueDiscDecoder, decode::InputDecoder, identify::InputIdentity,
        source::InputSource,
    };
    let mut object = FileInputSource::new(file).enumerate().unwrap().remove(0);
    object.name = "Display.cue".into();
    let decoded = CueDiscDecoder::new()
        .decode(&object, &InputIdentity::DiscImage)
        .unwrap();
    let DecodedContent::Disc(d) = &decoded[0] else {
        panic!("missing CD")
    };
    let sidecar = d.cd_disc.as_ref().unwrap().sbi.as_ref().unwrap();
    let mut bytes = [0; 4];
    assert_eq!(
        sidecar
            .content
            .open()
            .unwrap()
            .read_at(0, &mut bytes)
            .unwrap(),
        4
    );
    assert_eq!(&bytes, b"SBI\0");
    assert!(d
        .consumed_sources
        .iter()
        .any(|s| s.display_text().ends_with(r"set\Game.SBI")));
    drop(decoded);
    drop(object);
    settle_resources();
}

#[test]
fn dense_original_and_paged_tracks_survive_full_preparation() {
    use retromount::core::{content::DecodedContent, vfs_reader::open_vfs_file};
    use std::fmt::Write;
    let _serial = PROCESS_TEST.lock().unwrap();
    let tmp = TempDir::new().unwrap();
    let file = tmp.path().join("Album.cue");
    let mut sheet = String::from("FILE track.bin BINARY\n");
    for track in 1..=90 {
        writeln!(sheet, "TRACK {track:02} AUDIO").unwrap();
        for index in 0..100 {
            writeln!(
                sheet,
                "INDEX {index:02} 00:{:02}:{:02}",
                (track - 1) / 75,
                (track - 1) % 75
            )
            .unwrap();
        }
    }
    assert!(sheet.len() > 65536);
    fs::write(&file, sheet).unwrap();
    fs::write(tmp.path().join("track.bin"), vec![55; 90 * 2352]).unwrap();
    let composer = Composer::default();
    let source = FileInputSource::new(&file);
    let trace = composer.prepare(&source, "duckstation", None).unwrap();
    let DecodedContent::Disc(d) = &trace.objects[0].decoded[0] else {
        panic!("expected CD")
    };
    assert_eq!(
        d.cd_disc
            .as_ref()
            .unwrap()
            .tracks
            .iter()
            .map(|t| t.indexes.len())
            .sum::<usize>(),
        9000
    );
    let member = trace
        .output_vfs
        .find_file("PS1/Album/Album (Disc 1) (Track 90).bin")
        .unwrap();
    let mut tail = [0; 4];
    assert_eq!(
        open_vfs_file(member)
            .unwrap()
            .read_at(2350, &mut tail)
            .unwrap(),
        2
    );
    assert_eq!(tail, [55, 55, 0, 0]);
    drop(trace);
    fs::write(&file, vec![b' '; 1024 * 1024 + 1]).unwrap();
    let error = composer
        .prepare(&source, "duckstation", None)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("retromount.cue-decoder/cd") && error.contains("metadata limit"),
        "{error}"
    );
    settle_resources();
}

#[test]
fn competing_cue_decoder_requires_exact_identity_major_and_capabilities() {
    let _serial = PROCESS_TEST.lock().unwrap();
    let tmp = TempDir::new().unwrap();
    let (mut composer, source, bundle) = setup(tmp.path(), "serve-log");
    let file = bundle.join("fixture-intake-operations");
    let ops: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    for (pointer, value) in [
        ("/0/signature/input/format/id", json!("retromount.iso")),
        ("/0/signature/input/format/major", json!(2)),
        ("/0/signature/semantic_major", json!(2)),
    ] {
        let mut bad = ops.clone();
        *bad.pointer_mut(pointer).unwrap() = value;
        fs::write(&file, bad.to_string()).unwrap();
        edit(&bundle, |d| d["provider"]["operations"] = bad);
        let error = composer
            .prepare(&source, "opl", None)
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("retromount.cue@1") && error.contains("UnsatisfiedPin"),
            "{error}"
        );
        assert!(launches(&bundle).is_empty());
    }
    fs::write(&file, ops.to_string()).unwrap();
    edit(&bundle, |d| d["provider"]["operations"] = ops);
    composer.providers.decoder_pins.clear();
    composer
        .providers
        .preferred_decoders
        .insert("cue".into(), "example.cue".into());
    let trace = composer.prepare(&source, "opl", None).unwrap();
    assert!(trace.output_vfs.find_file("CD/Independent.iso").is_some());
    drop(trace);
    settle(&bundle);
}

#[test]
fn independent_reads_report_the_affected_raw_sector() {
    let _serial = PROCESS_TEST.lock().unwrap();
    let tmp = TempDir::new().unwrap();
    let cue = tmp.path().join("Late.cue");
    fs::write(
        &cue,
        "FILE track.bin BINARY\nTRACK 01 MODE2/2352\nINDEX 01 00:00:00\n",
    )
    .unwrap();
    let mut sector = [0; 2352];
    sector[1..11].fill(255);
    sector[15] = 2;
    sector[18] = 0x20;
    sector[22] = 0x20;
    let mut raw = sector.repeat(512);
    sector[20] = 1;
    raw.extend_from_slice(&sector);
    fs::write(tmp.path().join("track.bin"), raw).unwrap();
    let trace = Composer::default()
        .prepare(&FileInputSource::new(cue), "opl", None)
        .unwrap();
    let file = trace.output_vfs.find_file("CD/Late.iso").unwrap();
    for (offset, expected) in [
        (0, "raw CD sector 0: MODE2 Form 2"),
        (512 * 2048, "raw CD sector 512: MODE2 subheader copies"),
    ] {
        let mut reader = retromount::core::vfs_reader::open_vfs_file(file).unwrap();
        let mut dst = [42; 7];
        for _ in 0..2 {
            let err = reader.read_at(offset, &mut dst).unwrap_err();
            assert!(err.to_string().contains(expected), "{err}");
            assert_eq!(dst, [42; 7]);
        }
    }
    drop(trace);
    settle_resources();
}
