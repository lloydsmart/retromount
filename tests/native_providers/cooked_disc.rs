//! An independent metadata peer competes with the installed cooked ISO decoder.
use super::*;
use retromount::core::content::{DecodedContent, DiscMedia};

const PROVIDER: &str = "example.cooked";

fn signature(media: &str) -> Value {
    json!({"id": format!("{PROVIDER}/{media}"), "role":"decoder", "signature":{
        "semantic_major":1, "input":{"kind":"identified","format":{"id":"retromount.iso","major":1}},
        "output":{"kind":"semantic","view":{"kind":"cooked_disc","media":media}},
        "access":"random_access","requires":["decode_cooked_disc"],"guarantees":["lossless","original_extent"]}})
}

fn setup(root: &Path, ops: Vec<Value>, case: &str) -> (Composer, FileInputSource, PathBuf) {
    let (mut composer, _) = installation(root);
    let file = root.join("Game.iso");
    fs::write(&file, vec![91; 4096]).unwrap();
    let bundle = peer(&root.join("providers"), PROVIDER, case, ops);
    composer
        .providers
        .preferred_decoders
        .insert("iso".into(), PROVIDER.into());
    (composer, FileInputSource::new(file), bundle)
}

#[test]
fn media_and_identity_qualify_before_preference_and_pin() {
    let _serial = PROCESS_TEST.lock().unwrap();
    let tmp = TempDir::new().unwrap();
    let mut wrong_input = signature("dvd");
    wrong_input["id"] = format!("{PROVIDER}/other").into();
    wrong_input["signature"]["input"]["format"]["id"] = "retromount.file".into();
    let mut wrong_major = signature("dvd");
    wrong_major["id"] = format!("{PROVIDER}/major").into();
    wrong_major["signature"]["input"]["format"]["major"] = 2.into();
    let (mut composer, source, bundle) = setup(
        tmp.path(),
        vec![signature("cd"), wrong_input, wrong_major],
        "serve-log",
    );
    let dvd = composer.prepare(&source, "opl", None).unwrap();
    let binding = serde_json::to_value(&dvd.objects[0].decoder_binding).unwrap();
    assert_eq!(
        binding["native"]["operation"]["id"],
        "retromount.cooked-iso/dvd"
    );
    assert!(launches(&bundle).is_empty());
    drop(dvd);
    for suffix in ["cd", "other", "major"] {
        composer
            .providers
            .decoder_pins
            .insert("iso".into(), format!("{PROVIDER}/{suffix}"));
        let error = composer.prepare(&source, "opl", None).unwrap_err();
        assert!(error.to_string().contains("UnsatisfiedPin"), "{error}");
    }
    assert!(launches(&bundle).is_empty());
    composer
        .providers
        .decoder_pins
        .insert("iso".into(), format!("{PROVIDER}/cd"));
    let cd = composer.prepare(&source, "duckstation", None).unwrap();
    let DecodedContent::Disc(disc) = &cd.objects[0].decoded[0] else {
        panic!("expected disc")
    };
    assert_eq!(disc.title, "Independent");
    assert_eq!(disc.logical_disc.as_ref().unwrap().media, DiscMedia::Cd);
    assert_eq!(
        disc.cd_disc.as_ref().unwrap().tracks[0]
            .logical_content
            .as_ref(),
        Some(&disc.logical_disc.as_ref().unwrap().content)
    );
    assert_eq!(brokered::events(&bundle, "cooked"), 1);
    drop(cd);
    fs::write(bundle.join("fixture-case"), "no-intake").unwrap();
    let error = composer
        .prepare(&source, "duckstation", None)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("UnsatisfiedPin") && error.contains("DecodeCookedDisc"),
        "{error}"
    );
    settle(&bundle);
}

fn valid_reply(media: &str) -> Value {
    let track = (media == "cd")
        .then(|| json!({"number":1,"index":[1,0],"sector_format":"mode1_2048","sector_count":2}));
    json!({"result":"decoded_cooked_disc","disc":{"id":"Game.iso","title":"Independent","disc_number":1,
        "sector_size":2048,"sector_count":2,"media":media,"track":track,
        "backing":{"offer":0,"offset":0,"length":4096,"mode":"random_access"}}})
}

#[test]
fn independent_replies_must_describe_one_complete_admitted_disc() {
    let _serial = PROCESS_TEST.lock().unwrap();
    let tmp = TempDir::new().unwrap();
    let (composer, source, bundle) = setup(
        tmp.path(),
        vec![signature("cd"), signature("dvd")],
        "serve-reply-cooked",
    );
    let path = bundle.join("cooked-reply");
    for (layout, media, other) in [("opl", "dvd", "cd"), ("duckstation", "cd", "dvd")] {
        let valid = valid_reply(media);
        fs::write(&path, valid.to_string()).unwrap();
        let trace = composer.prepare(&source, layout, None).unwrap();
        let binding = serde_json::to_value(&trace.objects[0].decoder_binding).unwrap();
        assert_eq!(
            binding["native"]["operation"]["id"],
            format!("{PROVIDER}/{media}")
        );
        drop(trace);
        let mut changes = vec![
            ("/disc/media", json!(other)),
            ("/disc/sector_size", json!(2352)),
            ("/disc/sector_count", json!(0)),
            ("/disc/sector_count", json!(u64::MAX)),
            ("/disc/sector_count", json!(1)),
            ("/disc/backing/offer", json!(1)),
            ("/disc/backing/offset", json!(1)),
            ("/disc/backing/length", json!(4095)),
            ("/disc/backing/length", json!(4097)),
            ("/disc/backing/mode", json!("replay")),
            ("/disc/backing", json!({"export":5})),
            ("/disc/backing", json!({"inline":[1,2]})),
            ("/disc/track", valid_reply(other)["disc"]["track"].clone()),
        ];
        if media == "cd" {
            changes.extend([
                ("/disc/track/number", json!(2)),
                ("/disc/track/index", json!([1, 1])),
                ("/disc/track/sector_count", json!(1)),
                ("/disc/track/sector_format", json!("audio2352")),
                ("/disc/track/index", json!([[0, 0], [1, 1]])),
            ]);
        }
        let mut faults = vec![b"{".to_vec()];
        for (field, value) in changes {
            let mut bad = valid.clone();
            *bad.pointer_mut(field).unwrap() = value;
            faults.push(serde_json::to_vec(&bad).unwrap());
        }
        for field in [
            "native_chd",
            "sbi",
            "pregap",
            "subchannel",
            "consumed_sources",
        ] {
            let mut bad = valid.clone();
            bad["disc"][field] = json!(1);
            faults.push(serde_json::to_vec(&bad).unwrap());
        }
        for bad in faults {
            fs::write(&path, &bad).unwrap();
            let error = composer
                .prepare(&source, layout, None)
                .unwrap_err()
                .to_string();
            assert!(
                error.contains(&format!("{PROVIDER}/{media}")) && error.contains("retromount.iso"),
                "{error}: {bad:?}"
            );
            settle(&bundle);
        }
    }
    for case in ["fail-cooked", "exit-cooked"] {
        fs::write(bundle.join("fixture-case"), format!("serve-{case}")).unwrap();
        let error = composer
            .prepare(&source, "opl", None)
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("example.cooked/dvd") && error.contains("retromount.iso"),
            "{error}"
        );
        settle(&bundle);
    }
}

#[test]
fn cancellation_settles_the_selected_optical_exchange() {
    let _serial = PROCESS_TEST.lock().unwrap();
    let tmp = TempDir::new().unwrap();
    let (composer, source, bundle) = setup(tmp.path(), vec![signature("dvd")], "serve-gate-cooked");
    let token = Cancellation::default();
    thread::scope(|scope| {
        let task = scope.spawn(|| token.scope(|| composer.prepare(&source, "opl", None)));
        let until = Instant::now() + Duration::from_secs(5);
        for event in ["cooked", "cancel"] {
            while brokered::events(&bundle, event) == 0 {
                assert!(Instant::now() < until);
                thread::sleep(Duration::from_millis(1));
            }
            if event == "cooked" {
                token.cancel();
            }
        }
        fs::write(bundle.join("proceed"), []).unwrap();
        assert!(task.join().unwrap().is_err());
    });
    settle(&bundle);
}

#[test]
fn decoder_exit_after_decode_aborts_publication() {
    use retromount::input::directory_source::DirectoryInputSource;
    let _serial = PROCESS_TEST.lock().unwrap();
    let tmp = TempDir::new().unwrap();
    let (mut composer, _, bundle) = setup(tmp.path(), vec![signature("dvd")], "serve-die");
    let media = tmp.path().join("media");
    fs::create_dir(&media).unwrap();
    fs::write(media.join("Game.iso"), vec![13; 2048]).unwrap();
    fs::write(media.join("other.dat"), b"independent").unwrap();
    composer.context.media = Some(DiscMedia::Dvd);
    let encoder = install(
        &tmp.path().join("providers"),
        "renderer",
        "fixture.renderer",
        "serve-gate-render",
    );
    for contract in ["fixture.split-set", "fixture.primary-list"] {
        composer
            .providers
            .preferred
            .insert(contract.into(), "fixture.renderer".into());
    }
    let doc = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("crates/fixture-provider/catalog/example-v2.yaml");
    let source = DirectoryInputSource::new(media);
    thread::scope(|scope| {
        let task = scope.spawn(|| composer.prepare(&source, doc.to_str().unwrap(), None));
        let deadline = Instant::now() + Duration::from_secs(4);
        while brokered::events(&encoder, "render") == 0 {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(brokered::events(&bundle, "cooked"), 1);
        let pid = launches(&bundle).last().unwrap().1;
        let marker = File::open(bundle.join(format!("{pid}.live"))).unwrap();
        fs::write(bundle.join("exit-now"), []).unwrap();
        while marker.try_lock().is_err() {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(1));
        }
        fs::write(encoder.join("proceed"), []).unwrap();
        let error = task.join().unwrap().unwrap_err().to_string();
        assert!(
            error.contains("retromount.iso@1") && error.contains("example.cooked/dvd"),
            "{error}"
        );
    });
    settle(&bundle);
    reaped(&encoder);
}
