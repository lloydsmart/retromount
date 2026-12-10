//! Typed resolution through actual inventory, probe and serving processes.
use super::*;
use retromount::core::{
    cd::{CdDisc, CdIndex, CdSbi, CdSectorFormat, CdTrack, CdTrackKind},
    content::{DiscMedia, LogicalDisc},
    content_broker::{Access, ContentBroker, GrantPolicy},
    source::SourceRef,
};
use retromount::native::{
    catalogue::DefinitionError,
    resolution::{BoundInput, Outcome, Policy, Rejection, Request, Target as OperationTarget},
    ExportSpec,
};
use retromount::output::plan::ContentArtifact;
use retromount_protocol::native::contracts::{Guarantee, Shape};
use std::collections::BTreeSet;

const REP: &str = "independent.payload";
fn policy(access: Access) -> GrantPolicy {
    GrantPolicy {
        access,
        open: true,
        derive: true,
        delegate: true,
    }
}
fn definition(root: &Path, id: &str, input: Value, shape: &str) {
    let dir = root.join("representations");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join(format!("{id}.json")),
        serde_json::to_vec(&json!({
            "schema_version":1, "semantic_major":1, "contract":{"id":id,"major":3},
            "shapes":[shape], "primary_role":"primary", "suffixes":["data"],
            "inputs":[input], "guarantees":["lossless"]
        }))
        .unwrap(),
    )
    .unwrap();
}

fn wrap(bundle: &Path, id: &str, input: Value, shape: &str, adapt: impl FnOnce(&mut Value)) {
    edit(bundle, |d| {
        let op = d["provider"]["operations"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|op| op["role"] == "encoder")
            .unwrap();
        let sig = &mut op["signature"];
        sig["input"] = input;
        sig["output"] =
            json!({"kind":"representation","contract":{"id":id,"major":3},"shape":shape});
        if shape == "atomic_set" {
            sig["requires"] = json!(["complete_set"]);
        }
        adapt(sig);
        fs::write(
            bundle.join("fixture-wrap-signature"),
            serde_json::to_vec(sig).unwrap(),
        )
        .unwrap();
    });
}
fn request(rep: &str, shape: Shape) -> Request {
    Request {
        target: OperationTarget::Representation {
            contract: serde_json::from_value(json!({"id":rep,"major":3})).unwrap(),
            shape,
        },
        guarantees: [Guarantee::Lossless].into(),
    }
}
fn setup(providers: &Path, cat: &Path) -> Discovery {
    let mut discovery = discovery(providers);
    discovery.catalogue_roots.push(cat.to_owned());
    discovery
}
fn selected(outcome: Outcome) -> Binding {
    match outcome {
        Outcome::Bound(b) => b,
        other => panic!("{other:?}"),
    }
}

#[test]
fn external_definition_bindings_rank_only_eligible_operations_and_serve_bytes() {
    let _serial = PROCESS_TEST.lock().unwrap();
    let temp = TempDir::new().unwrap();
    let root = temp.path().join("providers");
    let cat = temp.path().join("catalog");
    let bytes = json!({"kind":"bytes"});
    definition(&cat, REP, bytes.clone(), "file");
    let broker = ContentBroker::default();
    let caller = broker.recipient().unwrap();
    let grant = broker
        .register_generated(caller.id(), b"payload", policy(Access::Replay))
        .unwrap();
    let input = broker.input_content(caller.id(), grant).unwrap();

    fs::create_dir(&root).unwrap();
    let inv = setup(&root, &cat).scan().unwrap();
    let session = Session::new(&inv);
    let resolve = |s: &Session, policy| {
        s.resolve(request(REP, Shape::File), BoundInput::Bytes(&input), policy)
    };
    assert!(matches!(
        resolve(&session, Policy::default()).outcome,
        Outcome::MissingImplementation
    ));
    assert!(matches!(
        session
            .resolve(
                request("absent.contract", Shape::File),
                BoundInput::Bytes(&input),
                Policy::default()
            )
            .outcome,
        Outcome::Definition(DefinitionError::Missing)
    ));

    for reverse in [false, true] {
        let root = root.join(if reverse { "second" } else { "first" });
        let ids = [
            "impl.alpha",
            "impl.beta",
            "impl.fast",
            "impl.disabled",
            "impl.foreign",
            "impl.no-reads",
        ];
        let mut bundles = Vec::new();
        for (i, id) in ids.iter().enumerate() {
            let bundle = install(
                &root,
                &(if reverse { 6 - i } else { i }).to_string(),
                id,
                if i == 5 { "probe-no-reads" } else { "" },
            );
            wrap(&bundle, REP, bytes.clone(), "file", |sig| {
                if i == 2 {
                    sig["access"] = json!("random_access");
                }
            });
            if i == 4 {
                edit(&bundle, |d| d["target"]["os"] = json!("alien"));
            }
            bundles.push(bundle);
        }
        let mut config = setup(&root, &cat);
        config.disabled.insert(ids[3].into());
        let inv = config.scan().unwrap();
        let session = Session::new(&inv);
        let mut local = Policy {
            preferred_provider: Some(ids[2].into()),
            priority: [(ids[2].into(), 200)].into(),
            ..Default::default()
        };
        let report = resolve(&session, local.clone());
        for (i, expected) in [
            (2, Rejection::Access),
            (5, Rejection::Runtime("provider lacks BrokeredReads".into())),
        ] {
            assert!(report
                .candidates
                .iter()
                .any(|c| c.provider == ids[i] && c.rejection.as_ref() == Some(&expected)));
        }
        let binding = selected(report.outcome);
        assert_eq!(binding.provider_id, ids[0]);
        assert_eq!(binding.operation.id, "impl.alpha/wrap");
        for i in [2, 3, 4] {
            assert!(launches(&bundles[i]).is_empty());
        }
        for i in [1, 5] {
            assert_eq!(launches(&bundles[i]).len(), 1);
        }
        let bound = session
            .operation(
                &binding.provider_id,
                &binding.operation.id,
                &binding.operation.signature,
            )
            .unwrap();
        let result = bound
            .export(
                &caller,
                ExportSpec {
                    maximum: 7,
                    access: Access::Replay,
                    dependencies: vec![(grant, Access::Replay)],
                },
            )
            .unwrap();
        let mut data = [0; 7];
        assert_eq!(result.open().unwrap().read_at(0, &mut data).unwrap(), 7);
        assert_eq!(&data, b"payload");
        drop(result);
        local.pin = Some("impl.fast/wrap".into());
        assert!(matches!(
            resolve(&session, local.clone()).outcome,
            Outcome::UnsatisfiedPin
        ));
        local.pin = None;
        local.priority.insert(ids[1].into(), 1);
        assert_eq!(
            selected(resolve(&session, local.clone()).outcome).provider_id,
            ids[1]
        );
        local.preferred_provider = Some(ids[0].into());
        assert_eq!(
            selected(resolve(&session, local.clone()).outcome).generation,
            binding.generation
        );
        local.pin = Some("impl.beta/wrap".into());
        assert_eq!(
            selected(resolve(&session, local).outcome).provider_id,
            ids[1]
        );
        session.shutdown();
    }
}

#[test]
fn broken_selected_provider_has_one_terminal_binding_failure() {
    let _serial = PROCESS_TEST.lock().unwrap();
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let a = install(root, "one", ID, "serve-signature");
    let b = install(root, "two", "fixture.other", "");
    let inv = discovery(root).scan().unwrap();
    let session = Session::new(&inv);
    let broker = ContentBroker::default();
    let r = broker.recipient().unwrap();
    let id = broker
        .register_generated(r.id(), b"x", policy(Access::RandomAccess))
        .unwrap();
    let input = broker.input_content(r.id(), id).unwrap();
    let mut req = request("fixture.wrapped-bytes", Shape::File);
    let OperationTarget::Representation { contract, .. } = &mut req.target else {
        unreachable!()
    };
    contract.major = 1.try_into().unwrap();
    let local = Policy {
        preferred_provider: Some(ID.into()),
        ..Default::default()
    };
    for _ in 0..2 {
        let report = session.resolve(req.clone(), BoundInput::Bytes(&input), local.clone());
        assert!(
            matches!(report.outcome, Outcome::BrokenProvider { operation, reason } if operation == format!("{ID}/wrap") && reason.contains("advertisement differs"))
        );
    }
    assert_eq!(launches(&a).len(), 2);
    assert_eq!(launches(&b).len(), 1);
    reaped(&a);
}

#[test]
fn optical_signatures_require_bound_sector_geometry_and_complete_set_runtime() {
    let _serial = PROCESS_TEST.lock().unwrap();
    let temp = TempDir::new().unwrap();
    let root = temp.path().join("providers");
    let cat = temp.path().join("catalogue");
    for (rep, view, shape) in [
        (
            "example.iso",
            json!({"kind":"logical_sectors","sector_size":2048}),
            "file",
        ),
        ("example.cue-bin", json!({"kind":"cd_tracks"}), "atomic_set"),
        ("example.native", json!({"kind":"native_chd"}), "file"),
    ] {
        definition(&cat, rep, view.clone(), shape);
        wrap(
            &install(
                &root,
                rep,
                rep,
                if shape == "atomic_set" { "no-sets" } else { "" },
            ),
            rep,
            view,
            shape,
            |sig| {
                if shape == "atomic_set" {
                    sig["sbi"] = json!("optional");
                    sig["guarantees"] = json!(["lossless", "preserve_sbi"]);
                }
            },
        );
    }
    let inv = setup(&root, &cat).scan().unwrap();
    assert!(!inv.has_errors());
    let session = Session::new(&inv);
    let broker = ContentBroker::default();
    let r = broker.recipient().unwrap();
    let id = broker
        .register_generated(r.id(), &[0; 2048], policy(Access::RandomAccess))
        .unwrap();
    let input = broker.input_content(r.id(), id).unwrap();
    let mut logical = LogicalDisc {
        sector_compatibility: retromount::core::content::SectorCompatibility::ByLayout,
        content: input.handle.clone(),
        media: DiscMedia::Dvd,
        sector_count: 1,
        sector_size: 2048,
    };
    let resolve = |rep, shape, disc: &ContentArtifact| {
        session.resolve(
            request(rep, shape),
            BoundInput::Disc(disc),
            Policy::default(),
        )
    };
    let iso = |d| resolve("example.iso", Shape::File, &ContentArtifact::LogicalDisc(d));
    assert_eq!(
        selected(iso(logical.clone()).outcome).provider_id,
        "example.iso"
    );
    logical.sector_size = 1024;
    logical.sector_count = 2;
    assert!(iso(logical.clone())
        .candidates
        .iter()
        .any(|c| c.rejection == Some(Rejection::View)));
    logical.sector_count = 1;
    assert!(
        matches!(iso(logical).outcome,Outcome::InvalidBinding(e) if e.contains("broker length"))
    );
    let mut cue = CdDisc {
        tracks: vec![CdTrack {
            number: 1,
            kind: CdTrackKind::Data,
            sector_format: CdSectorFormat::Mode1_2048,
            sector_count: 1,
            source: SourceRef::new("display.chd"),
            source_offset: 999,
            encoded_content: input.handle.clone(),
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
    let set = |d| {
        resolve(
            "example.cue-bin",
            Shape::AtomicSet,
            &ContentArtifact::CdDisc(d),
        )
    };
    let report = set(cue.clone());
    assert!(report
        .candidates
        .iter()
        .any(|c| matches!(&c.rejection,Some(Rejection::Runtime(e)) if e.contains("CompleteSet"))));
    assert_eq!(launches(&root.join("example.cue-bin")).len(), 1);
    assert!(matches!(
        resolve(
            "example.native",
            Shape::File,
            &ContentArtifact::CdDisc(cue.clone())
        )
        .outcome,
        Outcome::NoEligibleImplementation
    ));
    assert!(matches!(
        resolve(
            "example.cue-bin",
            Shape::File,
            &ContentArtifact::CdDisc(cue.clone())
        )
        .outcome,
        Outcome::UnsupportedRequest(_)
    ));
    let aux = broker
        .register_generated(r.id(), b"SBI\0", policy(Access::Sequential))
        .unwrap();
    cue.sbi = Some(CdSbi {
        source: SourceRef::new("aux"),
        size: 4,
        content: broker.input_content(r.id(), aux).unwrap().handle,
    });
    let evidence = set(cue.clone());
    let facts = evidence.input.unwrap();
    assert!(facts.sbi);
    assert_eq!(
        facts.access,
        retromount_protocol::native::serving::Mode::Sequential
    );
    assert!(evidence.candidates.iter().any(
        |c| c.operation.id == "example.cue-bin/wrap" && c.rejection == Some(Rejection::Access)
    ));
    cue.sbi = Some(CdSbi {
        source: SourceRef::new("display.sbi"),
        size: 4,
        content: input.handle.clone(),
    });
    assert!(matches!(
        set(cue.clone()).outcome,
        Outcome::InvalidBinding(_)
    ));
    cue.sbi = None;
    cue.tracks[0].indexes.clear();
    assert!(matches!(set(cue).outcome, Outcome::InvalidBinding(_)));
    r.revoke(id).unwrap();
    let mut req = request("example.native", Shape::File);
    req.guarantees = BTreeSet::new();
    assert!(matches!(
        session
            .resolve(req, BoundInput::Bytes(&input), Policy::default())
            .outcome,
        Outcome::InvalidBinding(_)
    ));
}

fn fixture_decoder_request() -> (retromount::input::identity_resolution::Identified, Request) {
    use retromount::input::identity_resolution::{recognize, Evidence, Strength};
    use retromount_protocol::native::contracts::View;
    let identified = recognize(
        [Evidence {
            identity: serde_json::from_value(json!({"id":"fixture.synthetic-format","major":1}))
                .unwrap(),
            strength: Strength::Structural,
            source: "fixture.identifier".into(),
            product: None,
            observation: "fixture header".into(),
        }],
        None,
    )
    .unwrap();
    let req = Request {
        target: OperationTarget::Decode {
            identity: identified.identity.clone(),
            output: View::Bytes {},
        },
        guarantees: BTreeSet::new(),
    };
    (identified, req)
}

#[test]
fn brokered_source_and_decoder_requirements_are_checked_at_discovery() {
    for role in ["source", "decoder"] {
        let temp = TempDir::new().unwrap();
        let bundle = install(temp.path(), "invalid", ID, "");
        edit(&bundle, |d| {
            let op = d["provider"]["operations"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|op| op["role"] == role)
                .unwrap();
            op["signature"]["requires"] = json!([]);
        });
        let inv = discovery(temp.path()).scan().unwrap();
        let entry = &inv.entries()[0];
        assert_eq!(entry.status, Status::Rejected);
        assert!(entry.reason.as_ref().unwrap().contains("brokered_reads"));
        assert!(Session::new(&inv).probe(ID).is_err());
        assert!(launches(&bundle).is_empty());
    }
}

#[test]
fn brokered_decoder_eligibility_precedes_preference_and_pin() {
    let _serial = PROCESS_TEST.lock().unwrap();
    let temp = TempDir::new().unwrap();
    let unavailable = "fixture.no-reads";
    let bundle = install(temp.path(), "unavailable", unavailable, "no-reads");
    install(temp.path(), "eligible", ID, "");
    let inv = discovery(temp.path()).scan().unwrap();
    let session = Session::new(&inv);
    let broker = ContentBroker::default();
    let caller = broker.recipient().unwrap();
    let grant = broker
        .register_generated(caller.id(), b"decoded", policy(Access::RandomAccess))
        .unwrap();
    let input = broker.input_content(caller.id(), grant).unwrap();
    let (identified, request) = fixture_decoder_request();
    let resolve = |local| {
        session.resolve(
            request.clone(),
            BoundInput::Identified {
                recognition: &identified,
                content: &input,
            },
            local,
        )
    };
    let mut local = Policy {
        preferred_provider: Some(unavailable.into()),
        ..Default::default()
    };
    let bad_id = format!("{unavailable}/decode");
    let report = resolve(local.clone());
    let rejected = report
        .candidates
        .iter()
        .find(|c| c.operation.id == bad_id)
        .unwrap();
    assert_eq!(
        rejected.rejection,
        Some(Rejection::Runtime("provider lacks BrokeredReads".into()))
    );
    assert!(session
        .bind(unavailable, &bad_id, &rejected.operation.signature)
        .is_err());
    let b = selected(report.outcome);
    assert_eq!(b.operation.id, format!("{ID}/decode"));

    local.pin = Some(bad_id);
    assert!(matches!(resolve(local).outcome, Outcome::UnsatisfiedPin));
    let starts = launches(&bundle);
    assert_eq!(starts.len(), 1);
    assert_eq!(starts[0].0, "--probe");

    let op = session
        .operation(&b.provider_id, &b.operation.id, &b.operation.signature)
        .unwrap();
    let output = op
        .export(
            &caller,
            ExportSpec {
                maximum: 7,
                access: Access::RandomAccess,
                dependencies: vec![(grant, Access::RandomAccess)],
            },
        )
        .unwrap();
    let mut bytes = [0; 7];
    assert_eq!(
        output.open().unwrap().read_at(0, &mut bytes).unwrap(),
        bytes.len()
    );
    assert_eq!(&bytes, b"decoded");
}

#[test]
fn established_identity_constrains_native_decoding_and_survives_execution_failure() {
    let _serial = PROCESS_TEST.lock().unwrap();
    let temp = TempDir::new().unwrap();
    install(temp.path(), "decoder", ID, "serve-foreign-export");
    let inv = discovery(temp.path()).scan().unwrap();
    let session = Session::new(&inv);
    let broker = ContentBroker::default();
    let r = broker.recipient().unwrap();
    let grant = broker
        .register_generated(r.id(), b"x", policy(Access::RandomAccess))
        .unwrap();
    let input = broker.input_content(r.id(), grant).unwrap();
    let (identified, req) = fixture_decoder_request();
    assert!(matches!(
        session
            .resolve(req.clone(), BoundInput::Bytes(&input), Policy::default())
            .outcome,
        Outcome::NoEligibleImplementation
    ));
    let report = session.resolve(
        req,
        BoundInput::Identified {
            recognition: &identified,
            content: &input,
        },
        Policy::default(),
    );
    let b = selected(report.outcome);
    let op = session
        .operation(&b.provider_id, &b.operation.id, &b.operation.signature)
        .unwrap();
    let err = identified
        .decode_with(&b.operation.id, |_| {
            op.export(
                &r,
                ExportSpec {
                    maximum: 1,
                    access: Access::RandomAccess,
                    dependencies: vec![(grant, Access::RandomAccess)],
                },
            )
        })
        .unwrap_err();
    assert_eq!(err.identity, identified.identity);
    assert_eq!(err.operation, format!("{ID}/decode"));
}

#[test]
fn wrong_major_conflicting_and_incomplete_implementations_cannot_bind() {
    let _serial = PROCESS_TEST.lock().unwrap();
    let temp = TempDir::new().unwrap();
    let root = temp.path().join("providers");
    let cat = temp.path().join("catalog");
    let bytes = json!({"kind":"bytes"});
    definition(&cat, REP, bytes.clone(), "file");
    let bundle = install(&root, "encoder", ID, "");
    wrap(&bundle, REP, bytes, "file", |s| s["min_length"] = json!(3));
    let broker = ContentBroker::default();
    let r = broker.recipient().unwrap();
    let id = broker
        .register_generated(r.id(), b"x", policy(Access::RandomAccess))
        .unwrap();
    let input = broker.input_content(r.id(), id).unwrap();
    let resolve = |req| {
        let inv = setup(&root, &cat).scan().unwrap();
        Session::new(&inv).resolve(req, BoundInput::Bytes(&input), Policy::default())
    };
    let req = request(REP, Shape::File);
    assert!(resolve(req.clone())
        .candidates
        .iter()
        .any(|c| c.rejection == Some(Rejection::Length)));
    wrap(&bundle, REP, json!({"kind":"bytes"}), "file", |s| {
        s["min_length"] = json!(0);
    });
    let mut extra = req.clone();
    extra.guarantees.insert(Guarantee::PreserveSubchannel);
    assert!(resolve(extra)
        .candidates
        .iter()
        .any(|c| c.rejection == Some(Rejection::Guarantees)));
    edit(&bundle, |d| {
        d["provider"]["operations"][2]["signature"]["output"]["contract"]["major"] = json!(2)
    });
    let wrong = resolve(req.clone());
    assert!(matches!(wrong.outcome, Outcome::MissingImplementation));
    assert!(wrong
        .candidates
        .iter()
        .any(|c| c.rejection == Some(Rejection::ContractMajor)));
    let inv = setup(&root, &cat).scan().unwrap();
    let entry = &inv.entries()[0];
    let op = entry
        .descriptor
        .as_ref()
        .unwrap()
        .provider
        .operations
        .iter()
        .find(|op| op.id.ends_with("/wrap"))
        .unwrap();
    assert!(entry.operation_errors[&op.id].contains("Missing"));
    assert!(Session::new(&inv).bind(ID, &op.id, &op.signature).is_err());
    wrap(&bundle, REP, json!({"kind":"bytes"}), "file", |s| {
        s["guarantees"] = json!([]);
    });
    assert!(resolve(req.clone())
        .candidates
        .iter()
        .any(|c| matches!(&c.rejection, Some(Rejection::Definition(_)))));
    let dir = cat.join("representations");
    let mut d: Value =
        serde_json::from_slice(&fs::read(dir.join(format!("{REP}.json"))).unwrap()).unwrap();
    d["suffixes"] = json!(["new"]);
    fs::write(dir.join("conflict.json"), serde_json::to_vec(&d).unwrap()).unwrap();
    assert!(matches!(
        resolve(req).outcome,
        Outcome::Definition(DefinitionError::Conflict)
    ));
    assert!(launches(&bundle).is_empty());
}

#[test]
fn check_input_remains_ineligible_for_a_complete_set() {
    let _serial = PROCESS_TEST.lock().unwrap();
    let temp = TempDir::new().unwrap();
    let root = temp.path().join("providers");
    let cat = temp.path().join("catalog");
    definition(&cat, REP, json!({"kind":"bytes"}), "atomic_set");
    let bundle = install(&root, "checked", ID, "");
    wrap(&bundle, REP, json!({"kind":"bytes"}), "atomic_set", |sig| {
        sig["requires"] = json!(["complete_set", "check_input"]);
    });
    let broker = ContentBroker::default();
    let recipient = broker.recipient().unwrap();
    let grant = broker
        .register_generated(recipient.id(), b"checked", policy(Access::Replay))
        .unwrap();
    let bytes = broker.input_content(recipient.id(), grant).unwrap();
    let inventory = setup(&root, &cat).scan().unwrap();
    let resolution = Session::new(&inventory).resolve(
        request(REP, Shape::AtomicSet),
        BoundInput::Bytes(&bytes),
        Policy::default(),
    );
    assert!(matches!(
        resolution.outcome,
        Outcome::NoEligibleImplementation
    ));
    assert!(resolution.candidates.iter().any(
        |c| matches!(&c.rejection,Some(Rejection::Runtime(reason)) if reason.contains("CheckInput"))
    ));
    assert!(launches(&bundle).is_empty());
}

#[path = "logical_iso.rs"]
mod logical_iso;

#[path = "cue_bin.rs"]
mod cue_bin;

#[path = "native_chd.rs"]
mod native_chd;
