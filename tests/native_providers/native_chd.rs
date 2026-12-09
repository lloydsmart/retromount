use super::*;
use crate::{brokered::events, cd_chd::cd_chd_fixture};
use retromount::{
    core::content::DecodedContent,
    engine::components::{key, Composer},
    input::{
        chd_disc_decoder::ChdDiscDecoder, decode::InputDecoder, file_source::FileInputSource,
        identify::InputIdentity, source::InputSource,
    },
};

const CONTRACT: &str = "retromount.native-chd";
const OPERATION: &str = "retromount.native-chd/set";

fn independent(root: &Path) -> (Discovery, PathBuf) {
    let bundle = install(root, "independent", ID, "serve-log");
    wrap(
        &bundle,
        CONTRACT,
        json!({"kind":"native_chd"}),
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
    (config, bundle)
}

#[test]
fn malformed_native_sets_fail_atomically_with_the_official_provider_available() {
    let _serial = PROCESS_TEST.lock().unwrap();
    let tmp = TempDir::new().unwrap();
    let (discovery, bundle) = independent(&tmp.path().join("providers"));
    let mut composer = Composer {
        discovery,
        ..Default::default()
    };
    composer
        .providers
        .preferred
        .insert(CONTRACT.into(), ID.into());
    let path = tmp.path().join("Disc.chd");
    let bytes = cd_chd_fixture(true);
    fs::write(&path, &bytes).unwrap();
    let sbi = path.with_extension("sbi");
    let sidecar_bytes = b"SBI\0\x00\x02\x00\x01abcdefghij";
    fs::write(&sbi, sidecar_bytes).unwrap();
    let source = FileInputSource::new(&path);
    for (fault, reason) in [
        ("inline-primary", "complete offered content"),
        ("offset-primary", "complete offered content"),
        ("partial-primary", "complete offered content"),
        ("sbi-primary", "complete offered content"),
        ("foreign-primary", "unoffered dependency"),
        ("missing-primary", "missing reserved primary"),
        ("wrong-primary", "unexpected or duplicate primary"),
        ("multiple-primaries", "duplicate primary"),
        ("missing-sbi", "missing complete extent"),
        ("partial-sbi", "complete extent binding"),
        ("inline-sbi", "complete extent binding"),
        ("content-as-sbi", "complete extent binding"),
        ("wrong-sbi-name", "suffix or stem"),
        ("duplicate-key", "duplicate member key"),
        ("duplicate-name", "suffix or stem"),
        ("invalid-name", "invalid member name"),
        ("undeclared-role", "undeclared member role"),
        ("extra-member", "undeclared member role"),
        ("duplicate-sbi", "duplicate complete extent binding"),
        ("primary-reference", "ordered extent relationships"),
        ("secondary-reference", "only the primary"),
        ("unexpected-sbi", "complete extent binding"),
    ] {
        if fault == "unexpected-sbi" {
            fs::remove_file(&sbi).unwrap();
        }
        fs::write(bundle.join("fixture-case"), format!("serve-{fault}")).unwrap();
        let before = events(&bundle, "render");
        let error = composer.prepare(&source, "duckstation", None).unwrap_err();
        assert!(error.to_string().contains(reason), "{fault}: {error}");
        assert_eq!(events(&bundle, "render"), before + 1);
        assert_clear(retromount::native::host_usage());
        reaped(&bundle);
    }
    fs::write(&sbi, sidecar_bytes).unwrap();
    fs::write(bundle.join("fixture-case"), "serve-log").unwrap();
    let primary = "PS1/Disc/Disc (Disc 1).chd";
    for operation in [format!("{ID}/wrap"), OPERATION.into()] {
        if operation == OPERATION {
            composer
                .providers
                .pins
                .insert(CONTRACT.into(), operation.clone());
        }
        let tree = composer.prepare(&source, "duckstation", None).unwrap();
        assert_eq!(tree.native_bindings[primary].operation.id, operation);
        let files = [
            (primary, bytes.as_slice()),
            ("PS1/Disc/Disc (Disc 1).sbi", sidecar_bytes.as_slice()),
        ]
        .map(|(name, expected)| (tree.output_vfs.find_file(name).unwrap().clone(), expected));
        drop(tree);
        assert_clear(retromount::native::host_usage());
        for (file, expected) in files {
            let mut reader = retromount::core::vfs_reader::open_vfs_file(&file).unwrap();
            assert_eq!(reader.len(), expected.len() as u64);
            let mut output = vec![0; expected.len()];
            assert_eq!(reader.read_at(0, &mut output).unwrap(), expected.len());
            assert_eq!(output, expected);
        }
    }
}

#[test]
fn sequential_sidecar_grant_is_ineligible_before_probe() {
    let _serial = PROCESS_TEST.lock().unwrap();
    let tmp = TempDir::new().unwrap();
    let (config, bundle) = independent(&tmp.path().join("providers"));
    let inventory = config.scan().unwrap();
    let session = Session::new(&inventory);
    let broker = ContentBroker::default();
    let recipient = broker.recipient().unwrap();
    let bind = |bytes: &[u8], access| {
        let id = broker
            .register_generated(recipient.id(), bytes, policy(access))
            .unwrap();
        broker.input_content(recipient.id(), id).unwrap()
    };
    let path = tmp.path().join("Disc.chd");
    fs::write(&path, b"locator decoy").unwrap();
    let mut object = FileInputSource::new(&path).enumerate().unwrap().remove(0);
    object.content = bind(&cd_chd_fixture(true), Access::RandomAccess);
    let DecodedContent::Disc(disc) = ChdDiscDecoder
        .decode(&object, &InputIdentity::ChdDisc)
        .unwrap()
        .remove(0)
    else {
        panic!()
    };
    let binding = disc.native_chd.unwrap();
    for access in [Access::Sequential, Access::Replay] {
        let sidecar = bind(b"SBI\0\x00\x02\x00\x01abcdefghij", access);
        let input = ContentArtifact::NativeChd {
            binding: binding.clone(),
            sbi: Some(CdSbi {
                source: SourceRef::new("sidecar"),
                size: sidecar.size,
                content: sidecar.handle,
            }),
        };
        let request = Request {
            target: OperationTarget::Representation {
                contract: key(CONTRACT).unwrap(),
                shape: Shape::AtomicSet,
            },
            guarantees: [
                Guarantee::Lossless,
                Guarantee::PreserveSbi,
                Guarantee::PreserveSubchannel,
            ]
            .into(),
        };
        let policy = Policy {
            pin: Some(format!("{ID}/wrap")),
            ..Default::default()
        };
        let report = session.resolve(request, BoundInput::Disc(&input), policy);
        if access == Access::Sequential {
            assert!(matches!(report.outcome, Outcome::UnsatisfiedPin));
            assert!(report
                .candidates
                .iter()
                .any(|c| c.provider == ID && c.rejection == Some(Rejection::Access)));
            assert!(launches(&bundle).is_empty());
        } else {
            assert!(matches!(report.outcome, Outcome::Bound(_)), "{report:?}");
        }
    }
}
