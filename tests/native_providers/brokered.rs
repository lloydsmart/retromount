use super::*;
use retromount::core::{
    content_broker::{Access, ContentBroker, GrantId, GrantPolicy, Recipient},
    input_content::InputContent,
    source::SourceObject,
};
use retromount::input::{
    directory_source::DirectoryInputSource,
    source::{InputSource, InputSourceKind},
};
use retromount::native::{Budget, Cancellation, ExportSpec, LANE_BYTES, MANAGEMENT_BYTES};
use std::io;
use std::sync::Mutex;

// Other tests in this binary exercise the process-wide direct-child budget.
static PROCESS_TEST: Mutex<()> = Mutex::new(());
const LARGE: u64 = (1 << 33) + 197;
const RW: Access = Access::RandomAccess;

fn operation(
    session: &Session,
    inv: &Inventory,
    id: &str,
    role: &str,
) -> retromount::native::BoundOperation {
    let name = format!("{id}/{role}");
    let op = inv
        .entries()
        .iter()
        .filter_map(|e| e.descriptor.as_ref())
        .flat_map(|d| &d.provider.operations)
        .find(|o| o.id == name)
        .unwrap();
    session.operation(id, &op.id, &op.signature).unwrap()
}
fn spec(deps: &[(GrantId, Access)]) -> ExportSpec {
    ExportSpec {
        maximum: LARGE,
        access: RW,
        dependencies: deps.to_vec(),
    }
}
fn grant(broker: &ContentBroker, r: &Recipient, input: InputContent) -> GrantId {
    let access = input.mode();
    broker
        .register_reader(
            r.id(),
            input.handle,
            input.size,
            access,
            GrantPolicy {
                access,
                open: true,
                derive: true,
                delegate: true,
            },
        )
        .unwrap()
}
fn wait_until(mut condition: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(4);
    while !condition() {
        assert!(Instant::now() < end, "fixture event deadline");
        thread::sleep(Duration::from_millis(1));
    }
}
fn events(bundle: &Path, event: &str) -> usize {
    fs::read_to_string(bundle.join("events"))
        .unwrap_or_default()
        .lines()
        .filter(|s| s.split_whitespace().next() == Some(event))
        .count()
}
fn budget(slots: usize) -> Budget {
    Budget {
        slots,
        bytes: slots * LANE_BYTES + 2 * MANAGEMENT_BYTES,
        endpoint_slots: slots as u16,
        ..Budget::default()
    }
}

#[test]
fn independent_native_leases_and_bounded_extents() {
    let _serial = PROCESS_TEST.lock().unwrap();
    for case in ["stateful", "short", "fragment", "read-stderr"] {
        let temp = TempDir::new().unwrap();
        let bundle = install(temp.path(), "one", ID, &format!("serve-{case}"));
        let inv = discovery(temp.path()).scan().unwrap();
        let s = Session::new(&inv);
        let broker = ContentBroker::default();
        let r = broker.recipient().unwrap();
        let source = operation(&s, &inv, ID, "source")
            .export(&r, spec(&[]))
            .unwrap();
        let id = grant(&broker, &r, source);
        let input = broker.input_content(r.id(), id).unwrap();
        let mut a = input.open().unwrap();
        let mut b = input.open().unwrap();
        let start = (1 << 32) + 11;
        let mut buf = [0u8; 11];
        let expected = if case == "short" { 7 } else { 11 };
        assert_eq!(a.read_at(start, &mut buf).unwrap(), expected);
        assert_eq!(
            &buf[..expected],
            &(11..11 + expected as u8).collect::<Vec<_>>()
        );
        assert_eq!(a.read_at(start + 2, &mut buf).unwrap(), expected);
        assert_eq!(buf[0], 13 + u8::from(case == "stateful"));
        assert_eq!(b.read_at(start + 2, &mut buf).unwrap(), expected);
        assert_eq!(buf[0], 13);
        assert_eq!(a.read_at(LARGE - 4, &mut buf).unwrap(), 4);
        assert_eq!(a.read_at(u64::MAX, &mut buf).unwrap(), 0);
        assert_eq!(b.read_at(0, &mut []).unwrap(), 0);
        if case == "stateful" {
            let mut large = vec![123; 65537];
            assert_eq!(b.read_at(0, &mut large).unwrap(), 65536);
            assert_eq!(large[65536], 123);
        }
        let sequential = r.open(id, Access::Sequential).unwrap();
        assert!(r.read_at(sequential, 1, &mut buf).is_err());
        assert_eq!(r.read_at(sequential, 0, &mut buf).unwrap(), expected);
        r.release(sequential).unwrap();
        r.revoke(id).unwrap();
        assert!(input.open().is_err());
        drop(a);
        drop(b);
        assert_eq!(events(&bundle, "released-lease"), 3);
        assert_eq!(events(&bundle, "released-export"), 1);
        let u = s.accounting().total;
        assert_eq!((u.slots, u.leases, u.exports), (0, 0, 0));
        s.shutdown();
        reaped(&bundle);
    }
}

#[test]
fn callback_free_remote_reads_check_the_transformed_backing() {
    use retromount::core::reader_handle::ReaderHandle;
    use retromount::input::{file_source::FileInputSource, source::InputSource};
    use retromount::readers::interleaved_sector_reader::InterleavedSectorReader;

    let _serial = PROCESS_TEST.lock().unwrap();
    let temp = TempDir::new().unwrap();
    let bundle = install(temp.path(), "decoder", ID, "serve-gate-callback-free");
    let inv = discovery(temp.path()).scan().unwrap();
    let s = Session::with_budget(&inv, budget(2));
    let broker = ContentBroker::default();
    let r = broker.recipient().unwrap();
    let path = temp.path().join("disc.bin");
    // Each two-byte sector has a tag followed by one logical data byte.
    fs::write(&path, (0..32).flat_map(|n| [0xff, n]).collect::<Vec<_>>()).unwrap();
    let file = FileInputSource::new(&path).enumerate().unwrap().remove(0);
    let logical = ReaderHandle::new("sector data", move || {
        Ok(Box::new(InterleavedSectorReader::new(
            file.content.open()?,
            0,
            32,
            2,
            1,
            1,
        )?))
    });
    let mut id = broker
        .register_reader(r.id(), logical, 32, RW, policy(RW))
        .unwrap();
    let decode = operation(&s, &inv, ID, "decode");
    for _ in 0..2 {
        let decoded = decode.export(&r, spec(&[(id, RW)])).unwrap();
        r.revoke(id).unwrap();
        id = grant(&broker, &r, decoded);
    }
    let mut reader = broker.input_content(r.id(), id).unwrap().open().unwrap();
    let mut bytes = [0; 2];
    reader.check_stable().unwrap();
    assert_eq!(reader.read_at(3, &mut bytes).unwrap(), 2);
    assert_eq!(bytes, [3, 4]);
    assert_eq!(events(&bundle, "upstream"), 2);

    let gate = bundle.join("proceed");
    fs::write(&gate, []).unwrap();
    assert_eq!(reader.read_at(5, &mut bytes).unwrap(), 2);
    assert_eq!(bytes, [5, 6]);
    assert_eq!(events(&bundle, "callback-free"), 1);
    fs::remove_file(&gate).unwrap();
    thread::scope(|scope| {
        let read = scope.spawn(|| reader.read_at(7, &mut bytes));
        wait_until(|| events(&bundle, "callback-free") == 2);
        File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len(3)
            .unwrap();
        fs::write(gate, []).unwrap();
        assert_eq!(
            read.join().unwrap().unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    });
    assert_eq!(bytes, [5, 6]);
    assert_eq!(
        reader.check_stable().unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
    assert_eq!(
        reader.read_at(0, &mut bytes).unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
    assert_eq!(events(&bundle, "upstream"), 2);
    assert_eq!(events(&bundle, "callback-free"), 2);

    let source = operation(&s, &inv, ID, "source")
        .export(&r, spec(&[]))
        .unwrap();
    assert_eq!(source.open().unwrap().read_at(11, &mut bytes).unwrap(), 2);
    assert_eq!(bytes, [11, 12]);
}

#[test]
fn blocked_stability_check_keeps_its_reservation_after_the_caller_deadline() {
    use retromount::core::{reader::Reader, reader_handle::ReaderHandle};
    use std::sync::{mpsc, Arc};

    struct BlockingCheck {
        entered: mpsc::SyncSender<()>,
        release: Arc<Mutex<mpsc::Receiver<()>>>,
    }
    impl Reader for BlockingCheck {
        fn len(&self) -> u64 {
            1
        }
        fn read_at(&mut self, _: u64, _: &mut [u8]) -> io::Result<usize> {
            unreachable!("explicit stability check must not fetch data")
        }
        fn check_stable(&mut self) -> io::Result<()> {
            self.entered.try_send(()).unwrap();
            self.release
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(4))
                .map_err(io::Error::other)
        }
    }

    let _serial = PROCESS_TEST.lock().unwrap();
    let temp = TempDir::new().unwrap();
    install(temp.path(), "decoder", ID, "serve-log");
    let inv = discovery(temp.path()).scan().unwrap();
    let s = Session::with_budget(
        &inv,
        Budget {
            timeout: Duration::from_secs(1),
            ..budget(2)
        },
    );
    let broker = ContentBroker::default();
    let r = broker.recipient().unwrap();
    let (entered, started) = mpsc::sync_channel(1);
    let (release, wait) = mpsc::sync_channel(1);
    let wait = Arc::new(Mutex::new(wait));
    let local = ReaderHandle::new("blocking check", move || {
        Ok(Box::new(BlockingCheck {
            entered: entered.clone(),
            release: wait.clone(),
        }))
    });
    let id = broker
        .register_reader(r.id(), local, 1, RW, policy(RW))
        .unwrap();
    let mut reader = operation(&s, &inv, ID, "decode")
        .export(&r, spec(&[(id, RW)]))
        .unwrap()
        .open()
        .unwrap();
    let mut independent = operation(&s, &inv, ID, "source")
        .export(&r, spec(&[]))
        .unwrap()
        .open()
        .unwrap();
    thread::scope(|scope| {
        let check = scope.spawn(|| reader.check_stable());
        started.recv_timeout(Duration::from_secs(4)).unwrap();
        let mut byte = [0];
        assert_eq!(independent.read_at(3, &mut byte).unwrap(), 1);
        assert_eq!(byte, [3]);
        assert_eq!(
            check.join().unwrap().unwrap_err().kind(),
            io::ErrorKind::TimedOut
        );
    });
    assert_eq!(s.accounting().total.slots, 1);
    assert_eq!(
        reader.check_stable().unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
    release.send(()).unwrap();
    wait_until(|| s.accounting().total.slots == 0);
}

#[test]
fn callback_panic_retains_lease_and_capacity_until_settlement_or_reap() {
    use retromount::core::{reader::Reader, reader_handle::ReaderHandle};
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

    struct PanicOnFirstRead(Arc<AtomicUsize>);
    impl Reader for PanicOnFirstRead {
        fn len(&self) -> u64 {
            1
        }
        fn read_at(&mut self, _: u64, buf: &mut [u8]) -> io::Result<usize> {
            if self.0.fetch_add(1, Ordering::Relaxed) == 0 {
                panic!("fixture local reader unwind");
            }
            buf[0] = 42;
            Ok(1)
        }
    }

    let _serial = PROCESS_TEST.lock().unwrap();
    for settles in [true, false] {
        let temp = TempDir::new().unwrap();
        let bundle = install(temp.path(), "decoder", ID, "serve-gate-failed-callback");
        let other_id = "fixture.independent";
        let other = install(temp.path(), "source", other_id, "serve-log");
        let inv = discovery(temp.path()).scan().unwrap();
        let s = Session::with_budget(&inv, budget(2));
        let broker = ContentBroker::default();
        let r = broker.recipient().unwrap();
        let attempts = Arc::new(AtomicUsize::new(0));
        let counter = attempts.clone();
        let local = ReaderHandle::new("panic", move || {
            Ok(Box::new(PanicOnFirstRead(counter.clone())))
        });
        let id = broker
            .register_reader(r.id(), local, 1, RW, policy(RW))
            .unwrap();
        let decoded = operation(&s, &inv, ID, "decode")
            .export(&r, spec(&[(id, RW)]))
            .unwrap();
        let independent = operation(&s, &inv, other_id, "source")
            .export(&r, spec(&[]))
            .unwrap();
        let mut reader = decoded.open().unwrap();
        let mut buf = [99];
        assert_eq!(
            reader.read_at(0, &mut buf).unwrap_err().to_string(),
            "upstream reader panicked"
        );
        assert_eq!(buf, [99]);
        wait_until(|| events(&bundle, "failed-callback") == 1 && events(&bundle, "cancel") == 1);
        let u = s.accounting().total;
        assert_eq!(
            (u.slots, u.leases, u.bytes),
            (1, 1, LANE_BYTES + 2 * MANAGEMENT_BYTES)
        );
        // A second lane is free. Only the unsettled lease must reject reuse.
        assert_eq!(
            reader.read_at(0, &mut buf).unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        assert_eq!(
            reader.check_stable().unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        if settles {
            fs::write(bundle.join("proceed"), []).unwrap();
        }
        wait_until(|| s.accounting().total.slots == 0);
        assert_eq!(buf, [99]);
        assert!(reader.check_stable().is_err());
        assert!(reader.read_at(0, &mut buf).is_err());
        assert_eq!(attempts.load(Ordering::Relaxed), 1);
        assert_eq!(events(&bundle, "upstream"), 1);
        if settles {
            assert_eq!(s.accounting().total.management_slots, 2);
            assert_eq!(
                reader.check_stable().unwrap_err().to_string(),
                "upstream reader state poisoned"
            );
            assert_eq!(decoded.open().unwrap().read_at(0, &mut buf).unwrap(), 1);
            assert_eq!(buf, [42]);
        } else {
            reaped(&bundle);
            assert_eq!(s.accounting().total.management_slots, 1);
        }
        assert_eq!(
            independent.open().unwrap().read_at(17, &mut buf).unwrap(),
            1
        );
        assert_eq!(buf, [17]);
        drop((reader, decoded, independent));
        let u = s.accounting().total;
        assert_eq!((u.slots, u.leases, u.exports), (0, 0, 0));
        s.shutdown();
        reaped(&bundle);
        reaped(&other);
    }
}

#[test]
fn admitted_callbacks_progress_and_cancellation_keeps_the_chain_charged() {
    let _serial = PROCESS_TEST.lock().unwrap();
    for shared in [true, false] {
        for cancel in [false, true] {
            let temp = TempDir::new().unwrap();
            let src = install(temp.path(), "source", ID, "serve-gate-read");
            let dec_id = if shared { ID } else { "fixture.decoder" };
            let dec = if shared {
                src.clone()
            } else {
                install(temp.path(), "decoder", dec_id, "serve-log")
            };
            let inv = discovery(temp.path()).scan().unwrap();
            let s = Session::with_budget(&inv, budget(4));
            let broker = ContentBroker::default();
            let r = broker.recipient().unwrap();
            let source = operation(&s, &inv, ID, "source")
                .export(&r, spec(&[]))
                .unwrap();
            let id = grant(&broker, &r, source);
            let decoded = operation(&s, &inv, dec_id, "decode")
                .export(&r, spec(&[(id, RW)]))
                .unwrap();
            r.revoke(id).unwrap();
            let mut a = decoded.open().unwrap();
            let mut b = decoded.open().unwrap();
            let mut extra = decoded.open().unwrap();
            let token = Cancellation::default();
            thread::scope(|scope| {
                let t1 = scope.spawn(|| token.scope(|| a.read_at(47, &mut [0; 17])));
                let t2 = scope.spawn(|| b.read_at(4, &mut [0; 17]));
                wait_until(|| events(&src, "source-read") == 2 && events(&dec, "upstream") == 2);
                assert_eq!(s.accounting().total.slots, 4);
                assert_eq!(
                    extra.read_at(1, &mut [0; 1]).unwrap_err().kind(),
                    io::ErrorKind::WouldBlock
                );
                if cancel {
                    token.cancel();
                    assert!(t1.join().unwrap().is_err());
                    wait_until(|| events(&src, "cancel") >= 1 && events(&dec, "cancel") >= 1);
                    assert_eq!(s.accounting().total.slots, 4);
                    // Even a fresh root on this same lease is rejected.
                    fs::write(src.join("proceed"), []).unwrap();
                } else {
                    fs::write(src.join("proceed"), []).unwrap();
                    assert_eq!(t1.join().unwrap().unwrap(), 17);
                }
                assert_eq!(t2.join().unwrap().unwrap(), 17);
            });
            wait_until(|| s.accounting().total.slots == 0);
            let mut buf = [0; 17];
            assert_eq!(a.read_at((1 << 32) + 42, &mut buf).unwrap(), 17);
            assert_eq!(buf, (42..59).collect::<Vec<_>>().as_slice());
            let accounting = s.accounting();
            assert_eq!(accounting.total.peak_slots, 4);
            assert_eq!(
                accounting.total.peak_bytes,
                4 * LANE_BYTES + accounting.endpoints.len() * MANAGEMENT_BYTES
            );
            assert_eq!(accounting.total.peak_reply_bytes(), 524288);
            assert_eq!(accounting.total.peak_dispatch_entries(), 16);
            assert_eq!(accounting.total.peak_leases, 6);
            assert_eq!(accounting.total.peak_exports, 2);
            for u in accounting.endpoints.values() {
                assert_eq!(u.peak_slots, if shared { 4 } else { 2 });
            }
            drop((a, b, extra, decoded));
            assert_eq!(s.accounting().total.leases, 0);
            assert_eq!(s.accounting().total.exports, 0);
            s.shutdown();
            reaped(&src);
            if !shared {
                reaped(&dec);
            }
        }
    }
}

#[test]
fn late_creations_are_released_before_capacity_returns() {
    let _serial = PROCESS_TEST.lock().unwrap();
    for action in ["open", "export"] {
        let temp = TempDir::new().unwrap();
        let bundle = install(temp.path(), "bundle", ID, &format!("serve-gate-{action}"));
        let inv = discovery(temp.path()).scan().unwrap();
        let s = Session::with_budget(&inv, budget(1));
        let broker = ContentBroker::default();
        let r = broker.recipient().unwrap();
        let op = operation(&s, &inv, ID, "source");
        let source = (action == "open").then(|| op.export(&r, spec(&[])).unwrap());
        let token = Cancellation::default();
        thread::scope(|scope| {
            let t = scope.spawn(|| {
                token.scope(|| match &source {
                    Some(input) => input.open().map(drop),
                    None => op.export(&r, spec(&[])).map(drop),
                })
            });
            wait_until(|| events(&bundle, action) == 1);
            token.cancel();
            assert!(t.join().unwrap().is_err());
            wait_until(|| events(&bundle, "cancel") == 1);
            assert_eq!(s.accounting().total.slots, 1);
            assert!(op.export(&r, spec(&[])).is_err());
            fs::write(bundle.join("proceed"), []).unwrap();
        });
        wait_until(|| s.accounting().total.slots == 0);
        assert_eq!(
            events(
                &bundle,
                if action == "open" {
                    "released-lease"
                } else {
                    "released-export"
                }
            ),
            1
        );
        drop(source);
        assert_eq!(
            (s.accounting().total.exports, s.accounting().total.leases),
            (0, 0)
        );
        s.shutdown();
        reaped(&bundle);
    }
}

#[test]
fn malformed_or_unresponsive_peers_retire_only_their_generation() {
    let _serial = PROCESS_TEST.lock().unwrap();
    for case in [
        "zero",
        "oversize-read",
        "truncated-read",
        "wrong-generation",
        "unknown-request",
        "wrong-direction",
        "exit-read",
        "hang-read",
    ] {
        let temp = TempDir::new().unwrap();
        let bundle = install(temp.path(), "bundle", ID, &format!("serve-{case}"));
        let inv = discovery(temp.path()).scan().unwrap();
        let s = Session::with_budget(
            &inv,
            Budget {
                timeout: Duration::from_millis(200),
                ..budget(2)
            },
        );
        let broker = ContentBroker::default();
        let r = broker.recipient().unwrap();
        let source = operation(&s, &inv, ID, "source")
            .export(&r, spec(&[]))
            .unwrap();
        let mut reader = source.open().unwrap();
        let start = Instant::now();
        assert!(reader.read_at(0, &mut [0; 35]).is_err(), "{case}");
        wait_until(|| s.accounting().total.slots == 0 && bind(&s, &inv, ID, 0).is_err());
        assert!(start.elapsed() < Duration::from_secs(2));
        assert!(source.open().is_err());
        assert_eq!(launches(&bundle).len(), 2);
        assert_eq!(
            (s.accounting().total.exports, s.accounting().total.leases),
            (0, 0)
        );
        reaped(&bundle);
    }
}

#[test]
fn unsettled_lease_rejects_reuse_with_spare_capacity() {
    let _serial = PROCESS_TEST.lock().unwrap();
    let temp = TempDir::new().unwrap();
    let bundle = install(temp.path(), "bundle", ID, "serve-gate-read");
    let inv = discovery(temp.path()).scan().unwrap();
    let s = Session::with_budget(&inv, budget(2));
    let broker = ContentBroker::default();
    let r = broker.recipient().unwrap();
    let source = operation(&s, &inv, ID, "source")
        .export(&r, spec(&[]))
        .unwrap();
    let mut reader = source.open().unwrap();
    let token = Cancellation::default();
    thread::scope(|scope| {
        let t = scope.spawn(|| token.scope(|| reader.read_at(3, &mut [0; 8])));
        wait_until(|| events(&bundle, "source-read") == 1);
        token.cancel();
        assert!(t.join().unwrap().is_err());
    });
    wait_until(|| events(&bundle, "cancel") == 1);
    assert_eq!(s.accounting().total.slots, 1);
    assert_eq!(
        reader.read_at(99, &mut [0; 8]).unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
    assert_eq!(events(&bundle, "source-read"), 1);
    fs::write(bundle.join("proceed"), []).unwrap();
    wait_until(|| s.accounting().total.slots == 0);
    let mut buf = [0; 8];
    assert_eq!(reader.read_at(99, &mut buf).unwrap(), 8);
    assert_eq!(buf, [99, 100, 101, 102, 103, 104, 105, 106]);
}

fn policy(access: Access) -> GrantPolicy {
    GrantPolicy {
        access,
        open: true,
        derive: true,
        delegate: true,
    }
}

#[test]
fn authority_and_actual_dependency_selection() {
    let _serial = PROCESS_TEST.lock().unwrap();
    for case in [
        "foreign-export",
        "duplicate-export",
        "cycle-export",
        "foreign-callback",
        "log",
    ] {
        let temp = TempDir::new().unwrap();
        let bundle = install(temp.path(), "bundle", ID, &format!("serve-{case}"));
        let inv = discovery(temp.path()).scan().unwrap();
        let s = Session::new(&inv);
        let broker = ContentBroker::default();
        let r = broker.recipient().unwrap();
        let g = broker
            .register_generated(r.id(), b"abcde", policy(Access::Replay))
            .unwrap();
        let second = broker
            .register_generated(r.id(), b"private", policy(RW))
            .unwrap();
        let op = operation(&s, &inv, ID, "decode");
        assert!(op
            .export(&broker.recipient().unwrap(), spec(&[(g, Access::Replay)]))
            .is_err());
        assert!(op.export(&r, spec(&[(g, RW)])).is_err());
        let private = r
            .alias(
                g,
                GrantPolicy {
                    delegate: false,
                    ..policy(Access::Replay)
                },
            )
            .unwrap();
        assert!(op
            .export(&r, spec(&[(private, Access::Sequential)]))
            .is_err());
        let decoded = op.export(&r, spec(&[(g, Access::Replay), (second, RW)]));
        if case.ends_with("export") {
            assert!(decoded.is_err());
            assert_eq!(s.accounting().total.exports, 0);
            assert_eq!(events(&bundle, "released-export"), 1);
        } else {
            let decoded = decoded.unwrap();
            assert!(decoded.open_random_access().is_err());
            r.revoke(g).unwrap();
            r.revoke(second).unwrap();
            let mut reader = decoded.open().unwrap();
            let mut buf = [0; 6];
            if case == "foreign-callback" {
                assert!(reader.read_at(1, &mut buf).is_err());
            } else {
                assert_eq!(reader.read_at(1, &mut buf).unwrap(), 4);
                assert_eq!(&buf[..4], b"bcde");
            }
            assert!(op.export(&r, spec(&[(g, Access::Replay)])).is_err());
        }
    }
}

#[test]
fn atomic_admission_rejects_each_exhausted_dimension_before_open() {
    let _serial = PROCESS_TEST.lock().unwrap();
    for limit in [
        Budget {
            endpoint_slots: 1,
            ..budget(4)
        },
        Budget {
            slots: 1,
            ..budget(4)
        },
        Budget {
            bytes: 2 * LANE_BYTES - 1,
            ..budget(4)
        },
        Budget {
            leases_per_endpoint: 1,
            ..budget(4)
        },
    ] {
        let temp = TempDir::new().unwrap();
        let bundle = install(temp.path(), "bundle", ID, "serve-log");
        let inv = discovery(temp.path()).scan().unwrap();
        let s = Session::with_budget(&inv, limit);
        let broker = ContentBroker::default();
        let r = broker.recipient().unwrap();
        let src = operation(&s, &inv, ID, "source")
            .export(&r, spec(&[]))
            .unwrap();
        let id = grant(&broker, &r, src.clone());
        let decoded = operation(&s, &inv, ID, "decode")
            .export(&r, spec(&[(id, RW)]))
            .unwrap();
        assert!(decoded.open().is_err());
        let u = s.accounting().total;
        assert_eq!(
            (u.slots, u.leases, u.peak_leases, u.peak_slots),
            (0, 0, 0, 1)
        );
        assert_eq!(events(&bundle, "open"), 0);
        assert_eq!(src.open().unwrap().read_at(0, &mut [0; 1]).unwrap(), 1);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn full_outbound_pipe_still_routes_an_independent_binary_reply() {
    use std::os::fd::AsRawFd;
    let _serial = PROCESS_TEST.lock().unwrap();
    let temp = TempDir::new().unwrap();
    let bundle = install(temp.path(), "bundle", ID, "serve-backpressure");
    let inv = discovery(temp.path()).scan().unwrap();
    let s = Session::new(&inv);
    let broker = ContentBroker::default();
    let r = broker.recipient().unwrap();
    let g = broker
        .register_generated(r.id(), &vec![11; 65536], policy(RW))
        .unwrap();
    let op = operation(&s, &inv, ID, "decode");
    let input = op.export(&r, spec(&[(g, RW)])).unwrap();
    let mut first = input.open().unwrap();
    let mut second = input.open().unwrap();
    let pid = launches(&bundle).last().unwrap().1;
    let pipe = File::open(format!("/proc/{pid}/fd/0")).unwrap();
    // SAFETY: owned pipe descriptor, integer argument, no pointer.
    assert_eq!(
        unsafe { libc::fcntl(pipe.as_raw_fd(), libc::F_SETPIPE_SZ, 8192) },
        8192
    );
    thread::scope(|scope| {
        let small = scope.spawn(|| {
            let mut b = [0];
            first.read_at(1, &mut b).unwrap();
            b
        });
        wait_until(|| events(&bundle, "independent") == 1);
        let large = scope.spawn(|| {
            let mut b = vec![0; 65536];
            second.read_at(0, &mut b).unwrap();
            b
        });
        wait_until(|| events(&bundle, "upstream") == 1);
        wait_until(|| {
            let mut available: libc::c_int = 0;
            // SAFETY: FIONREAD writes one integer to the supplied live pointer.
            let result = unsafe { libc::ioctl(pipe.as_raw_fd(), libc::FIONREAD, &mut available) };
            assert_eq!(result, 0);
            available >= 4096
        });
        fs::write(bundle.join("answer"), []).unwrap();
        assert_eq!(small.join().unwrap(), [42]);
        fs::write(bundle.join("drain"), []).unwrap();
        assert_eq!(large.join().unwrap(), vec![11; 65536]);
    });
}

#[test]
fn inherited_pipes_do_not_extend_direct_child_shutdown() {
    let _serial = PROCESS_TEST.lock().unwrap();
    let temp = TempDir::new().unwrap();
    let b = install(temp.path(), "bundle", ID, "serve-inherit");
    let inv = discovery(temp.path()).scan().unwrap();
    let s = Session::new(&inv);
    bind(&s, &inv, ID, 0).unwrap();
    wait_until(|| b.join("inherited").exists());
    let start = Instant::now();
    s.shutdown();
    assert!(start.elapsed() < Duration::from_secs(2));
    assert!(!b.join("descendant-done").exists());
    reaped(&b);
    fs::write(b.join("proceed"), []).unwrap();
    wait_until(|| b.join("descendant-done").exists());
}

struct PublicationCollection {
    path: PathBuf,
    content: InputContent,
}
impl InputSource for PublicationCollection {
    fn kind(&self) -> InputSourceKind {
        InputSourceKind::Directory
    }
    fn enumerate(&self) -> io::Result<Vec<SourceObject>> {
        let mut objects = DirectoryInputSource::new(&self.path).enumerate()?;
        objects
            .iter_mut()
            .find(|o| o.name == "remote.dat")
            .unwrap()
            .content = self.content.clone();
        Ok(objects)
    }
}

#[test]
fn c2_publication_adopts_only_required_exports_and_fails_atomically() {
    use retromount::core::content::{DiscMedia, LogicalDisc};
    use retromount::core::vfs_reader::open_vfs_file;
    use retromount::engine::{
        components::pipeline_components,
        pipeline::{run_pipeline_with_plan_builder, PipelineOptions},
    };
    use retromount::output::presentation_compile::compile_presentation_spec;
    use retromount::output::{
        capabilities::{CapabilityRequirements, ContentType, Format},
        plan::{
            ArtifactId, ArtifactReference, ArtifactRequest, ContentArtifact, GeneratedArtifact,
            PlanEntry, PlanFile, PlannedArtifactKind, PlaylistArtifact,
        },
    };
    let _serial = PROCESS_TEST.lock().unwrap();
    for failure in ["excluded", "prepare", "published", "none"] {
        let temp = TempDir::new().unwrap();
        let bundles = temp.path().join("providers");
        let src = install(&bundles, "source", ID, "serve-die");
        let decoder = install(&bundles, "decoder", "fixture.decoder", "serve-die");
        let unused = install(&bundles, "unused", "fixture.unused", "serve-log");
        let inv = discovery(&bundles).scan().unwrap();
        let s = Session::new(&inv);
        let broker = ContentBroker::default();
        let r = broker.recipient().unwrap();
        let origin = operation(&s, &inv, ID, "source")
            .export(&r, spec(&[]))
            .unwrap();
        let id = grant(&broker, &r, origin);
        let unused_id = grant(
            &broker,
            &r,
            operation(&s, &inv, "fixture.unused", "source")
                .export(&r, spec(&[]))
                .unwrap(),
        );
        let content = operation(&s, &inv, "fixture.decoder", "decode")
            .export(&r, spec(&[(id, RW), (unused_id, RW)]))
            .unwrap();
        drop(broker);
        let path = temp.path().join("media");
        fs::create_dir(&path).unwrap();
        fs::write(path.join("remote.dat"), []).unwrap();
        fs::write(path.join("local.dat"), b"independent").unwrap();
        let source = PublicationCollection { path, content };
        let c = pipeline_components("flat").unwrap();
        let result = run_pipeline_with_plan_builder(
            &source,
            c.identifier.as_ref(),
            c.decoder.as_ref(),
            &c.policy,
            &PipelineOptions::default(),
            |items, policy| {
                if matches!(failure, "prepare" | "excluded") {
                    let (bundle, id) = if failure == "excluded" {
                        (&decoder, "fixture.decoder")
                    } else {
                        (&src, ID)
                    };
                    fs::write(bundle.join("exit-now"), []).unwrap();
                    wait_until(|| bind(&s, &inv, id, 0).is_err());
                }
                let mut plan = compile_presentation_spec(&c.presentation, items, policy);
                if failure == "excluded" {
                    plan.entries
                        .retain(|e| matches!(e, PlanEntry::File(f) if f.name == "local.dat"));
                    return plan;
                }
                let remote = plan
                    .entries
                    .iter_mut()
                    .find_map(|entry| match entry {
                        PlanEntry::File(f) if f.name == "remote.dat" => Some(f),
                        _ => None,
                    })
                    .unwrap();
                if failure == "prepare" {
                    // Only the adopted live member carries this dependency.
                    let PlannedArtifactKind::SourceBacked(source) = &remote.artifact.kind else {
                        unreachable!()
                    };
                    let input = source.inputs[0].original.as_ref().unwrap();
                    remote.artifact.kind = PlannedArtifactKind::ContentBacked(
                        ContentArtifact::LogicalDisc(LogicalDisc {
                            media: DiscMedia::Dvd,
                            sector_size: 2048,
                            sector_count: 1,
                            content: input.handle.clone(),
                        }),
                    );
                    remote.artifact.requirements =
                        CapabilityRequirements::new(ContentType::Disc).with_format(Format::Iso);
                }
                let remote = ArtifactReference::new(remote.artifact.id.clone());
                plan.entries.push(PlanEntry::File(PlanFile::new(
                    "saved.m3u",
                    ArtifactRequest::new(
                        ArtifactId::new("fixture.playlist"),
                        PlannedArtifactKind::Generated(GeneratedArtifact::Playlist(
                            PlaylistArtifact::new(vec![remote]),
                        )),
                        CapabilityRequirements::new(ContentType::Playlist).with_format(Format::M3u),
                    ),
                )));
                plan
            },
        );
        drop(source);
        if failure == "excluded" {
            let trace = result.unwrap();
            assert_eq!(trace.output_vfs.files().count(), 1);
            let local = trace.output_vfs.find_file("local.dat").unwrap();
            assert_eq!(s.accounting().total.exports, 0);
            drop(s);
            reaped(&src);
            reaped(&decoder);
            reaped(&unused);
            let mut bytes = [0; 11];
            assert_eq!(
                open_vfs_file(local)
                    .unwrap()
                    .read_at(0, &mut bytes)
                    .unwrap(),
                bytes.len()
            );
            assert_eq!(&bytes, b"independent");
            continue;
        }
        if failure == "prepare" {
            assert_eq!(result.unwrap_err().kind(), io::ErrorKind::NotConnected);
            assert_eq!(s.accounting().total.exports, 0);
            drop(s);
            reaped(&unused);
            reaped(&src);
            reaped(&decoder);
            continue;
        }
        let trace = result.unwrap();
        let file = trace
            .output_vfs
            .files()
            .find(|f| f.name == "remote.dat")
            .unwrap()
            .clone();
        let local = trace
            .output_vfs
            .files()
            .find(|f| f.name == "local.dat")
            .unwrap()
            .clone();
        let saved = trace
            .output_vfs
            .files()
            .find(|f| f.name == "saved.m3u")
            .unwrap()
            .clone();
        drop(trace);
        if failure == "published" {
            fs::write(src.join("exit-now"), []).unwrap();
            wait_until(|| bind(&s, &inv, ID, 0).is_err());
        }
        drop(s);
        reaped(&unused);
        let mut local_bytes = [0; 11];
        open_vfs_file(&local)
            .unwrap()
            .read_at(0, &mut local_bytes)
            .unwrap();
        assert_eq!(&local_bytes, b"independent");
        if failure == "published" {
            assert!(open_vfs_file(&file).is_err());
            let mut buf = [0; 11];
            open_vfs_file(&saved).unwrap().read_at(0, &mut buf).unwrap();
            assert_eq!(&buf, b"remote.dat\n");
            drop(file);
        } else {
            let mut reader = open_vfs_file(&file).unwrap();
            drop(file);
            let mut buf = [0; 3];
            reader.read_at((1 << 32) + 7, &mut buf).unwrap();
            assert_eq!(buf, [7, 8, 9]);
            drop(reader);
        }
        reaped(&src);
        reaped(&decoder);
    }
}

#[test]
fn inline_publication_checks_its_input_after_materialization_then_releases_it() {
    use retromount::core::vfs_reader::open_vfs_file;
    use retromount::engine::{
        components::pipeline_components,
        pipeline::{run_pipeline_with_plan_builder, PipelineOptions},
    };
    use retromount::output::{
        capabilities::{CapabilityRequirements, ContentType, Format},
        plan::{PlanEntry, PlannedArtifactKind},
        plugin_client::EncoderPluginClient,
        plugin_registry::PluginRegistry,
        presentation_compile::compile_presentation_spec,
    };
    use retromount_protocol::{
        MaterializationRequest, MaterializationResponse, PluginManifest, ProtocolContentType,
        ProtocolEncoderCapability, ProtocolError, ProtocolFormat, ProtocolInlineFile,
        ENCODER_PLUGIN_PROTOCOL_V1,
    };
    use std::sync::Arc;

    struct InlineEncoder {
        selected: Mutex<Option<InputContent>>,
        exit_signal: Option<PathBuf>,
    }
    impl EncoderPluginClient for InlineEncoder {
        fn manifest(&self) -> Result<PluginManifest, ProtocolError> {
            Ok(PluginManifest {
                plugin_id: "fixture.inline".into(),
                plugin_version: "1.0.0".into(),
                protocol_version: ENCODER_PLUGIN_PROTOCOL_V1,
                display_name: None,
                description: None,
                capabilities: vec![ProtocolEncoderCapability::new(
                    "bytes.bin",
                    ProtocolContentType::Bytes,
                )
                .supports_format(ProtocolFormat::Bin)
                .with_priority(1000)],
            })
        }
        fn materialize(
            &self,
            _: &MaterializationRequest,
        ) -> Result<MaterializationResponse, ProtocolError> {
            let input = self.selected.lock().unwrap().take().unwrap();
            let mut reader = input.open().unwrap();
            let mut bytes = vec![0; 3];
            assert_eq!(reader.read_at(17, &mut bytes).unwrap(), 3);
            if let Some(signal) = &self.exit_signal {
                fs::write(signal, []).unwrap();
                wait_until(|| reader.check_stable().is_err());
            }
            Ok(MaterializationResponse::Inline(ProtocolInlineFile {
                bytes,
            }))
        }
    }

    let _serial = PROCESS_TEST.lock().unwrap();
    for exit_during_materialization in [true, false] {
        let temp = TempDir::new().unwrap();
        let bundle = install(temp.path(), "source", ID, "serve-die");
        let inv = discovery(temp.path()).scan().unwrap();
        let s = Session::new(&inv);
        let broker = ContentBroker::default();
        let r = broker.recipient().unwrap();
        let path = temp.path().join("media");
        fs::create_dir(&path).unwrap();
        fs::write(path.join("remote.dat"), []).unwrap();
        let source = PublicationCollection {
            path,
            content: operation(&s, &inv, ID, "source")
                .export(&r, spec(&[]))
                .unwrap(),
        };
        let encoder = Arc::new(InlineEncoder {
            selected: Mutex::default(),
            exit_signal: exit_during_materialization.then(|| bundle.join("exit-now")),
        });
        let mut plugins = PluginRegistry::new();
        plugins.register(encoder.clone()).unwrap();
        let options = PipelineOptions {
            plugin_registry: Some(&plugins),
            ..Default::default()
        };
        let c = pipeline_components("flat").unwrap();
        let result = run_pipeline_with_plan_builder(
            &source,
            c.identifier.as_ref(),
            c.decoder.as_ref(),
            &c.policy,
            &options,
            |items, policy| {
                let mut plan = compile_presentation_spec(&c.presentation, items, policy);
                let [PlanEntry::File(file)] = plan.entries.as_mut_slice() else {
                    panic!("expected one file")
                };
                let PlannedArtifactKind::SourceBacked(source) = &file.artifact.kind else {
                    panic!("expected source input")
                };
                // Supply this in-process test encoder with the same authorized
                // bytes as its selected request, independently of wire locators.
                *encoder.selected.lock().unwrap() = source.inputs[0].original.clone();
                file.artifact.requirements =
                    CapabilityRequirements::new(ContentType::Bytes).with_format(Format::Bin);
                plan
            },
        );
        drop(source);
        assert_eq!(events(&bundle, "source-read"), 1);
        assert_eq!(s.accounting().total.exports, 0);
        if exit_during_materialization {
            assert_eq!(result.unwrap_err().kind(), io::ErrorKind::NotConnected);
        } else {
            let trace = result.unwrap();
            fs::write(bundle.join("exit-now"), []).unwrap();
            wait_until(|| bind(&s, &inv, ID, 0).is_err());
            let file = trace.output_vfs.find_file("remote.dat").unwrap();
            let mut bytes = [0; 3];
            assert_eq!(
                open_vfs_file(file).unwrap().read_at(0, &mut bytes).unwrap(),
                3
            );
            assert_eq!(bytes, [17, 18, 19]);
        }
        drop(s);
        reaped(&bundle);
    }
}

#[test]
fn rejecting_overlapping_callbacks_cancels_an_active_child() {
    let _serial = PROCESS_TEST.lock().unwrap();
    let temp = TempDir::new().unwrap();
    let src = install(temp.path(), "source", ID, "serve-cancel-read");
    let dec = install(
        temp.path(),
        "decoder",
        "fixture.decoder",
        "serve-overlap-callback",
    );
    let inv = discovery(temp.path()).scan().unwrap();
    let s = Session::new(&inv);
    let broker = ContentBroker::default();
    let r = broker.recipient().unwrap();
    let origin = operation(&s, &inv, ID, "source")
        .export(&r, spec(&[]))
        .unwrap();
    let id = grant(&broker, &r, origin.clone());
    let decoded = operation(&s, &inv, "fixture.decoder", "decode")
        .export(&r, spec(&[(id, RW)]))
        .unwrap();
    let mut reader = decoded.open().unwrap();
    thread::scope(|scope| {
        let t = scope.spawn(|| reader.read_at(0, &mut [0; 8]));
        wait_until(|| events(&src, "source-read") == 1);
        fs::write(dec.join("overlap-now"), []).unwrap();
        assert!(t.join().unwrap().is_err());
    });
    wait_until(|| events(&src, "cancel") == 1 && s.accounting().total.slots == 0);
    reaped(&dec);
    fs::write(src.join("proceed"), []).unwrap();
    let mut b = [0; 3];
    origin.open().unwrap().read_at(7, &mut b).unwrap();
    assert_eq!(b, [7, 8, 9]);
}

#[test]
fn foreign_generations_and_excess_dependency_depth_are_rejected() {
    let _serial = PROCESS_TEST.lock().unwrap();
    let temp = TempDir::new().unwrap();
    let b = install(temp.path(), "bundle", ID, "serve-log");
    let inv = discovery(temp.path()).scan().unwrap();
    let s = Session::new(&inv);
    let other = Session::new(&inv);
    let broker = ContentBroker::default();
    let r = broker.recipient().unwrap();
    let src = operation(&s, &inv, ID, "source")
        .export(&r, spec(&[]))
        .unwrap();
    let mut id = grant(&broker, &r, src);
    assert!(operation(&other, &inv, ID, "decode")
        .export(&r, spec(&[(id, RW)]))
        .is_err());
    let decoder = operation(&s, &inv, ID, "decode");
    for _ in 1..retromount_protocol::native::serving::MAX_DEPTH {
        let next = decoder.export(&r, spec(&[(id, RW)])).unwrap();
        r.revoke(id).unwrap();
        id = grant(&broker, &r, next);
    }
    assert!(decoder.export(&r, spec(&[(id, RW)])).is_err());
    assert_eq!(events(&b, "released-export"), 1);
    r.revoke(id).unwrap();
    assert_eq!(s.accounting().total.exports, 0);
}

#[test]
fn cancellation_and_completion_race_reclaims_each_open_once() {
    let _serial = PROCESS_TEST.lock().unwrap();
    let temp = TempDir::new().unwrap();
    let b = install(temp.path(), "bundle", ID, "serve-gate-open");
    let inv = discovery(temp.path()).scan().unwrap();
    let s = Session::with_budget(&inv, budget(1));
    let broker = ContentBroker::default();
    let r = broker.recipient().unwrap();
    let input = operation(&s, &inv, ID, "source")
        .export(&r, spec(&[]))
        .unwrap();
    for attempt in 1..=12 {
        let token = Cancellation::default();
        thread::scope(|scope| {
            let open = scope.spawn(|| token.scope(|| input.open()));
            wait_until(|| events(&b, "open") == attempt);
            let start = Barrier::new(2);
            thread::scope(|race| {
                race.spawn(|| {
                    start.wait();
                    token.cancel();
                });
                start.wait();
                fs::write(b.join("proceed"), []).unwrap();
            });
            match open.join().unwrap() {
                Ok(reader) => drop(reader),
                Err(e) => assert_eq!(e.kind(), io::ErrorKind::TimedOut),
            }
        });
        wait_until(|| s.accounting().total.slots == 0);
        assert_eq!(events(&b, "released-lease"), attempt);
        assert_eq!(s.accounting().total.leases, 0);
        fs::remove_file(b.join("proceed")).unwrap();
    }
}

#[test]
fn explicit_shutdown_cancels_root_and_child_with_handles_alive() {
    let _serial = PROCESS_TEST.lock().unwrap();
    let temp = TempDir::new().unwrap();
    let src = install(temp.path(), "source", ID, "serve-cancel-read");
    let dec = install(temp.path(), "decoder", "fixture.decoder", "serve-log");
    let inv = discovery(temp.path()).scan().unwrap();
    let s = Session::new(&inv);
    let broker = ContentBroker::default();
    let r = broker.recipient().unwrap();
    let id = grant(
        &broker,
        &r,
        operation(&s, &inv, ID, "source")
            .export(&r, spec(&[]))
            .unwrap(),
    );
    let input = operation(&s, &inv, "fixture.decoder", "decode")
        .export(&r, spec(&[(id, RW)]))
        .unwrap();
    let mut reader = input.open().unwrap();
    thread::scope(|scope| {
        let read = scope.spawn(|| reader.read_at(0, &mut [0; 7]));
        wait_until(|| events(&src, "source-read") == 1);
        s.shutdown();
        assert!(read.join().unwrap().is_err());
    });
    assert!(events(&src, "cancel") > 0);
    assert!(events(&dec, "cancel") > 0);
    reaped(&src);
    reaped(&dec);
    assert!(input.open().is_err());
}

#[test]
fn a_hung_child_does_not_retire_a_responsive_parent_generation() {
    let _serial = PROCESS_TEST.lock().unwrap();
    let temp = TempDir::new().unwrap();
    let src = install(temp.path(), "source", ID, "serve-hang-read");
    let dec = install(temp.path(), "decoder", "fixture.decoder", "serve-log");
    let inv = discovery(temp.path()).scan().unwrap();
    let s = Session::new(&inv);
    let broker = ContentBroker::default();
    let r = broker.recipient().unwrap();
    let id = grant(
        &broker,
        &r,
        operation(&s, &inv, ID, "source")
            .export(&r, spec(&[]))
            .unwrap(),
    );
    let input = operation(&s, &inv, "fixture.decoder", "decode")
        .export(&r, spec(&[(id, RW)]))
        .unwrap();
    let unrelated = operation(&s, &inv, "fixture.decoder", "source")
        .export(&r, spec(&[]))
        .unwrap();
    let mut reader = input.open().unwrap();
    let token = Cancellation::default();
    thread::scope(|scope| {
        let t = scope.spawn(|| token.scope(|| reader.read_at(4, &mut [0; 7])));
        wait_until(|| events(&src, "source-read") == 1);
        token.cancel();
        assert!(t.join().unwrap().is_err());
    });
    wait_until(|| s.accounting().total.slots == 0);
    reaped(&src);
    assert_eq!(events(&dec, "cancel"), 1);
    assert!(reader.read_at(1, &mut [0; 7]).is_err());
    let mut bytes = [0; 2];
    unrelated.open().unwrap().read_at(27, &mut bytes).unwrap();
    assert_eq!(bytes, [27, 28]);
    assert_eq!(launches(&dec).len(), 2);
}
