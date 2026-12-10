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
pub(super) fn events(bundle: &Path, event: &str) -> usize {
    fs::read_to_string(bundle.join("events"))
        .unwrap_or_default()
        .lines()
        .filter(|s| s.split_whitespace().next() == Some(event))
        .count()
}
// Read only after the fixture has acknowledged reaching the matching barrier.
fn event_values(bundle: &Path, event: &str) -> Vec<u64> {
    fs::read_to_string(bundle.join("events"))
        .unwrap()
        .lines()
        .filter_map(|line| line.split_once(' '))
        .filter(|(name, _)| *name == event)
        .map(|(_, value)| value.parse().unwrap())
        .collect()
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

// Each export retains its selected dependency after the offering grant is revoked.
fn decoded_chain(session: &Session, inv: &Inventory, decoder: &str) -> InputContent {
    let broker = ContentBroker::default();
    let r = broker.recipient().unwrap();
    let source = operation(session, inv, ID, "source")
        .export(&r, spec(&[]))
        .unwrap();
    let id = grant(&broker, &r, source);
    let decoded = operation(session, inv, decoder, "decode")
        .export(&r, spec(&[(id, RW)]))
        .unwrap();
    r.revoke(id).unwrap();
    assert!(r.describe(id).is_err());
    decoded
}

#[test]
fn admitted_callbacks_progress_and_cancellation_keeps_the_chain_charged() {
    use retromount::core::reader::Reader;
    const COUNT: usize = 4097;
    fn read(reader: &mut dyn Reader, offset: u64) -> io::Result<()> {
        let mut bytes = vec![0xcc; COUNT];
        let n = reader.read_at(offset, &mut bytes).inspect_err(|_| {
            assert!(
                bytes.iter().all(|&byte| byte == 0xcc),
                "failed read delivered bytes"
            );
        })?;
        assert_eq!(n, COUNT);
        assert!(bytes
            .iter()
            .enumerate()
            .all(|(i, &b)| b == (offset + i as u64) as u8));
        Ok(())
    }

    let _serial = PROCESS_TEST.lock().unwrap();
    for shared in [false, true] {
        for cancel in [false, true] {
            let temp = TempDir::new().unwrap();
            let src = install(temp.path(), "source", ID, "serve-gate-chain");
            let dec_id = if shared { ID } else { "fixture.decoder" };
            let dec = if shared {
                src.clone()
            } else {
                install(temp.path(), "decoder", dec_id, "serve-gate-chain")
            };
            let endpoints = if shared { 1 } else { 2 };
            let limits = Budget {
                endpoint_slots: (4 / endpoints) as u16,
                bytes: 4 * LANE_BYTES + endpoints * MANAGEMENT_BYTES,
                ..budget(4)
            };
            let inv = discovery(temp.path()).scan().unwrap();
            let s = Session::with_budget(&inv, limits);
            let decoded = decoded_chain(&s, &inv, dec_id);
            let mut a = decoded.open().unwrap();
            let mut b = decoded.open().unwrap();
            let mut extra = decoded.open().unwrap();
            let token = Cancellation::default();
            let first_token = token.clone();
            let mut a = thread::scope(|scope| {
                let deadline = Instant::now() + limits.timeout;
                let t1 = scope.spawn(move || {
                    let result = first_token.scope(|| read(a.as_mut(), 47));
                    (a, result)
                });
                let t2 = scope.spawn(|| read(b.as_mut(), 4));

                wait_until(|| events(&dec, "decoder-ready") == 2);
                assert_eq!(events(&src, "source-read"), 0);
                let charged = s.accounting().total;
                assert_eq!(charged.slots, limits.slots);
                assert_eq!(charged.bytes, limits.bytes);
                for offset in [1, 2, 3] {
                    assert_eq!(
                        extra.read_at(offset, &mut [0]).unwrap_err().kind(),
                        io::ErrorKind::WouldBlock
                    );
                }
                assert_eq!(events(&dec, "decoder-ready"), 2);

                fs::write(dec.join("callbacks"), []).unwrap();
                wait_until(|| events(&src, "reply-bytes") == 2 && events(&dec, "upstream") == 2);
                let bodies = event_values(&src, "reply-bytes");
                assert_eq!(bodies, [COUNT as u64; 2]);
                let held_reply_bytes: u64 = bodies.iter().sum();
                assert!(held_reply_bytes <= charged.reply_bytes() as u64);
                // Both decoder workers still await replies, each with one source worker blocked.
                assert_eq!(
                    extra.read_at(1, &mut [0]).unwrap_err().kind(),
                    io::ErrorKind::WouldBlock
                );
                let actual_visits = events(&dec, "upstream") + bodies.len();
                assert_eq!(actual_visits, charged.slots);
                assert_eq!(bodies.len(), limits.slots / 2);
                eprintln!(
                    "shared={shared} cancel={cancel} visits={actual_visits} downstream={} held_reply_bytes={} \
                     reserved_slots={} reserved_bytes={} reserved_reply_bytes={} \
                     reserved_dispatch_entries={} management_lanes={}",
                    bodies.len(), held_reply_bytes, charged.slots, charged.bytes,
                    charged.reply_bytes(), charged.dispatch_entries(), charged.management_slots
                );

                if cancel {
                    token.cancel();
                    let (mut a, outcome) = t1.join().unwrap();
                    assert_eq!(outcome.unwrap_err().kind(), io::ErrorKind::TimedOut);
                    wait_until(|| events(&src, "cancel") == if shared { 2 } else { 1 });
                    if !shared {
                        wait_until(|| events(&dec, "cancel") == 1);
                    }
                    let held = s.accounting().total;
                    assert_eq!(
                        (held.slots, held.bytes, held.reply_bytes()),
                        (charged.slots, charged.bytes, charged.reply_bytes())
                    );

                    fs::write(src.join("reply-4"), []).unwrap();
                    t2.join().unwrap().unwrap();
                    assert_eq!(s.accounting().total.slots, 2);
                    // A whole chain fits, but the cancelled caller's mutable lease is busy.
                    assert_eq!(
                        a.read_at(99, &mut [0]).unwrap_err().kind(),
                        io::ErrorKind::WouldBlock
                    );
                    let newer = scope.spawn(|| read(extra.as_mut(), 89));
                    wait_until(|| events(&src, "reply-bytes") == 3);
                    fs::write(src.join("reply-47"), []).unwrap();
                    wait_until(|| s.accounting().total.slots == 2);
                    assert!(!newer.is_finished(), "late reply completed the new root");
                    fs::write(src.join("reply-89"), []).unwrap();
                    newer.join().unwrap().unwrap();
                    a
                } else {
                    fs::write(src.join("reply-47"), []).unwrap();
                    fs::write(src.join("reply-4"), []).unwrap();
                    let (a, result) = t1.join().unwrap();
                    result.unwrap();
                    t2.join().unwrap().unwrap();
                    assert!(
                        Instant::now() < deadline,
                        "admitted chains missed the deadline"
                    );
                    a
                }
            });
            let high = (1 << 32) + 42;
            fs::write(src.join(format!("reply-{high}")), []).unwrap();
            read(a.as_mut(), high).unwrap();
            let accounting = s.accounting();
            assert_eq!(accounting.total.slots, 0);
            assert_eq!(accounting.total.peak_slots, limits.slots);
            assert_eq!(accounting.total.peak_bytes, limits.bytes);
            assert_eq!(accounting.total.peak_reply_bytes(), 524288);
            assert_eq!(accounting.total.peak_dispatch_entries(), 16);
            assert_eq!(accounting.total.peak_leases, 6);
            assert_eq!(accounting.total.peak_exports, 2);
            assert_eq!(accounting.endpoints.len(), endpoints);
            for u in accounting.endpoints.values() {
                assert_eq!(u.peak_slots, usize::from(limits.endpoint_slots));
            }
            drop((a, b, extra, decoded));
            assert_eq!(s.accounting().total.leases, 0);
            assert_eq!(s.accounting().total.exports, 0);
            s.shutdown();
            assert_clear(retromount::native::host_usage());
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
        let released = if action == "open" {
            "released-lease"
        } else {
            "released-export"
        };
        let created = event_values(&bundle, action);
        assert_eq!(created.len(), 1);
        assert_eq!(event_values(&bundle, released), created);
        assert_eq!(s.accounting().total.leases, 0);
        assert_eq!(s.accounting().total.exports, usize::from(source.is_some()));
        drop(source);
        assert_eq!(
            (s.accounting().total.exports, s.accounting().total.leases),
            (0, 0)
        );
        s.shutdown();
        assert_clear(retromount::native::host_usage());
        reaped(&bundle);
        assert_eq!(event_values(&bundle, released), created);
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
        let id = grant(&broker, &r, source);
        let source = broker.input_content(r.id(), id).unwrap();
        let mut reader = source.open().unwrap();
        let active = s.accounting().total;
        assert_eq!(
            (active.exports, active.leases, active.management_slots),
            (1, 1, 1)
        );
        let start = Instant::now();
        assert!(reader.read_at(0, &mut [0; 35]).is_err(), "{case}");
        wait_until(|| s.accounting().total.slots == 0 && bind(&s, &inv, ID, 0).is_err());
        assert!(start.elapsed() < Duration::from_secs(2));
        if case == "hang-read" {
            assert_eq!(events(&bundle, "cancel"), 1);
            assert!(start.elapsed() >= Duration::from_millis(200 + 250));
        }
        assert_clear(s.accounting().total);
        assert!(source.open().is_err());
        assert_eq!(launches(&bundle).len(), 2);
        drop(reader);
        r.revoke(id).unwrap();
        assert!(r.describe(id).is_err());
        reaped(&bundle);
        assert_clear(retromount::native::host_usage());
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

fn publish_remote(path: PathBuf, content: InputContent) -> retromount::core::vfs::VfsDirectory {
    let c = retromount::engine::components::pipeline_components("flat").unwrap();
    retromount::engine::pipeline::run_pipeline_with_presentation(
        &PublicationCollection { path, content },
        c.identifier.as_ref(),
        c.decoder.as_ref(),
        &c.presentation,
        &c.policy,
    )
    .unwrap()
}

#[test]
fn c2_publication_adopts_only_required_exports_and_fails_atomically() {
    use retromount::core::vfs_reader::open_vfs_file;
    use retromount::engine::{
        components::pipeline_components,
        pipeline::{run_pipeline_with_plan_builder, PipelineOptions},
    };
    use retromount::output::{
        capabilities::{CapabilityRequirements, ContentType, Format},
        plan::{
            ArtifactId, ArtifactReference, ArtifactRequest, GeneratedArtifact, PlanEntry, PlanFile,
            PlannedArtifactKind, PlaylistArtifact,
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
            &PipelineOptions {
                plugin_registry: Some(&crate::basic_v1::registry()),
                ..Default::default()
            },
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
                let mut plan = crate::legacy_compile::compile_presentation_spec(
                    &retromount::output::presentation_file::parse_presentation_yaml(include_str!(
                        "../support/bytes-v1.yaml"
                    ))
                    .unwrap()
                    .spec,
                    items,
                    policy,
                );
                if failure == "excluded" {
                    plan.entries
                        .retain(|e| matches!(e, PlanEntry::File(f) if f.name == "local.dat"));
                    return plan;
                }
                let remote = plan
                    .entries
                    .iter_mut()
                    .find(|entry| matches!(entry, PlanEntry::File(f) if f.name == "remote.dat"))
                    .unwrap();
                let PlanEntry::File(file) = remote else {
                    unreachable!()
                };
                let id = file.artifact.id.clone();
                let remote = ArtifactReference::new(id);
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
        let mut existing = (failure == "published").then(|| open_vfs_file(&file).unwrap());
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
        if let Some(existing) = existing.as_mut() {
            assert!(open_vfs_file(&file).is_err());
            let mut buf = [0; 11];
            open_vfs_file(&saved).unwrap().read_at(0, &mut buf).unwrap();
            assert_eq!(&buf, b"remote.dat\n");
            assert!(existing.read_at(7, &mut buf).is_err());
            assert_eq!(launches(&src).len(), 2);
            assert_eq!(launches(&decoder).len(), 2);

            // Restore availability, keeping the original published handle and open alive.
            fs::remove_file(src.join("exit-now")).unwrap();
            let fresh = Session::new(&inv);
            let remount = publish_remote(
                temp.path().join("media"),
                decoded_chain(&fresh, &inv, "fixture.decoder"),
            );
            let mut rebound = open_vfs_file(remount.find_file("remote.dat").unwrap()).unwrap();
            assert_eq!(rebound.read_at(31, &mut buf).unwrap(), 11);
            assert_eq!(buf, [31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41]);
            assert!(existing.read_at(31, &mut buf).is_err());
            assert!(open_vfs_file(&file).is_err());
            assert_eq!(launches(&src).len(), 4);
            drop((rebound, remount));
            fresh.shutdown();
            drop(file);
        } else {
            let mut reader = open_vfs_file(&file).unwrap();
            drop(file);
            let mut buf = [0; 3];
            reader.read_at((1 << 32) + 7, &mut buf).unwrap();
            assert_eq!(buf, [7, 8, 9]);
            drop(reader);
        }
        drop(existing);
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
                let mut plan = crate::legacy_compile::compile_presentation_spec(
                    &retromount::output::presentation_file::parse_presentation_yaml(include_str!(
                        "../support/bytes-v1.yaml"
                    ))
                    .unwrap()
                    .spec,
                    items,
                    policy,
                );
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
        // One bounded recognition read and one v1 encoder read.
        assert_eq!(events(&bundle, "source-read"), 2);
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

#[path = "persistent_gate.rs"]
mod persistent_gate;

#[path = "atomic.rs"]
mod atomic;

#[test]
fn published_track_keeps_its_remote_source_after_cue_encoder_exit() {
    use retromount::core::vfs_reader::open_vfs_file;
    use retromount::engine::components::Composer;
    use retromount::input::file_source::FileInputSource;

    struct RemoteIso(FileInputSource, InputContent);
    impl InputSource for RemoteIso {
        fn kind(&self) -> InputSourceKind {
            self.0.kind()
        }
        fn enumerate(&self) -> io::Result<Vec<SourceObject>> {
            let mut objects = self.0.enumerate()?;
            objects[0].content = self.1.clone();
            Ok(objects)
        }
    }

    let _serial = PROCESS_TEST.lock().unwrap();
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("providers");
    let upstream = install(&root, "source", ID, "serve-log");
    let inv = discovery(&root).scan().unwrap();
    let session = Session::new(&inv);
    let input = operation(&session, &inv, ID, "source")
        .export(
            &ContentBroker::default().recipient().unwrap(),
            ExportSpec {
                maximum: 4096,
                access: RW,
                dependencies: vec![],
            },
        )
        .unwrap();
    let path = tmp.path().join("Game.iso");
    fs::write(&path, b"locator decoy").unwrap();
    let trace = Composer::default()
        .prepare(
            &RemoteIso(FileInputSource::new(&path), input),
            "duckstation",
            None,
        )
        .unwrap();
    let primary = "PS1/Game/Game (Disc 1).cue";
    assert_eq!(
        trace.native_bindings[primary].operation.id,
        "retromount.cue-bin/set"
    );
    let cue = trace.output_vfs.find_file(primary).unwrap().clone();
    let bin = trace
        .output_vfs
        .find_file("PS1/Game/Game (Disc 1) (Track 01).bin")
        .unwrap()
        .clone();
    drop(trace);
    drop(session);
    assert_eq!(retromount::native::host_usage().management_slots, 1);
    let mut a = open_vfs_file(&bin).unwrap();
    let mut b = open_vfs_file(&bin).unwrap();
    drop(bin);
    for (i, offset) in [2043, 1, 2043].into_iter().enumerate() {
        let reader = if i == 1 { &mut b } else { &mut a };
        let mut bytes = [0; 17];
        assert_eq!(reader.read_at(offset, &mut bytes).unwrap(), 17);
        assert_eq!(bytes, std::array::from_fn(|i| (offset as usize + i) as u8));
    }
    drop((a, b));
    reaped(&upstream);
    assert_clear(retromount::native::host_usage());
    assert!(matches!(
        cue.backing,
        retromount::core::vfs::FileBacking::Inline(_)
    ));
}
