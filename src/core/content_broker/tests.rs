use super::*;
use std::sync::atomic::AtomicUsize;
use std::sync::mpsc;
use std::time::Duration;

const FULL: GrantPolicy = GrantPolicy {
    access: Access::RandomAccess,
    open: true,
    derive: true,
    delegate: true,
};

fn error<T>(result: io::Result<T>) -> ErrorKind {
    result.err().expect("expected operation to fail").kind()
}

#[test]
fn lookup_requires_a_live_grant_or_lease_in_the_callers_account() {
    let broker = ContentBroker::default();
    let owner = broker.recipient().unwrap();
    let peer = broker.recipient().unwrap();
    let other = ContentBroker::default();
    let foreign = other.recipient().unwrap();
    let grant = broker.register_generated(owner.id(), b"abc", FULL).unwrap();
    let lease = owner.open(grant, FULL.access).unwrap();
    let info = owner.describe(grant).unwrap();
    for caller in [&peer, &foreign] {
        assert_eq!(error(caller.describe(grant)), ErrorKind::PermissionDenied);
        assert!(caller.open(grant, FULL.access).is_err());
        assert!(caller.revoke(grant).is_err());
        assert!(caller.alias(grant, FULL).is_err());
        assert!(caller.slice(grant, 0, 1, FULL).is_err());
        assert!(caller.delegate(grant, peer.id(), FULL).is_err());
        assert!(caller.read_at(lease, 0, &mut []).is_err());
        assert!(caller.release(lease).is_err());
    }
    assert!(owner.delegate(grant, foreign.id(), FULL).is_err());
    assert!(other.register_generated(owner.id(), b"xyz", FULL).is_err());
    assert!(other.input_content(owner.id(), grant).is_err());
    assert!(owner.open(GrantId(info.content.0), FULL.access).is_err());
    assert!(owner.read_at(LeaseId(grant.0), 0, &mut []).is_err());

    // Registrations with the same factory display ID and equal bytes are independent.
    let second = broker.register_generated(owner.id(), b"abc", FULL).unwrap();
    assert_ne!(info.content, owner.describe(second).unwrap().content);
    owner.release(lease).unwrap();
    assert!(owner.release(lease).is_err());
    assert!(owner.read_at(lease, u64::MAX, &mut []).is_err());
    owner.revoke(grant).unwrap();
    assert!(owner.revoke(grant).is_err());
    assert!(owner.describe(grant).is_err());
    assert!(owner.open(second, FULL.access).is_ok());
}

#[test]
fn every_operation_and_access_mode_can_only_be_narrowed() {
    let broker = ContentBroker::default();
    let owner = broker.recipient().unwrap();
    let peer = broker.recipient().unwrap();
    let grant = broker.register_generated(owner.id(), b"x", FULL).unwrap();
    let replay = GrantPolicy {
        access: Access::Replay,
        ..FULL
    };
    let alias = owner.alias(grant, replay).unwrap();

    for (policy, upgrade) in [
        (replay, FULL),
        (
            GrantPolicy {
                open: false,
                ..FULL
            },
            FULL,
        ),
        (
            GrantPolicy {
                derive: false,
                ..FULL
            },
            FULL,
        ),
        (
            GrantPolicy {
                delegate: false,
                ..FULL
            },
            FULL,
        ),
    ] {
        let restricted = owner.slice(grant, 0, 1, policy).unwrap();
        assert!(owner.alias(restricted, upgrade).is_err());
        assert!(owner.slice(restricted, 0, 0, upgrade).is_err());
        assert!(owner.delegate(restricted, peer.id(), upgrade).is_err());
        if !policy.derive {
            assert!(owner.alias(restricted, policy).is_err());
            assert!(owner.slice(restricted, 0, 0, policy).is_err());
        }
        if !policy.delegate {
            assert!(owner.delegate(restricted, peer.id(), policy).is_err());
        }
        if !policy.open {
            assert!(owner.open(restricted, Access::Sequential).is_err());
            assert!(broker.input_content(owner.id(), restricted).is_err());
        }
    }
    assert_eq!(
        error(owner.open(alias, Access::RandomAccess)),
        ErrorKind::Unsupported
    );
    let delegated = owner.delegate(alias, peer.id(), replay).unwrap();
    assert_eq!(peer.describe(delegated).unwrap().policy, replay);
    assert_eq!(
        owner.describe(grant).unwrap().content,
        peer.describe(delegated).unwrap().content
    );
}

#[test]
fn retained_slices_grants_and_leases_outlive_the_originating_grant() {
    let broker = ContentBroker::default();
    let owner = broker.recipient().unwrap();
    let peer = broker.recipient().unwrap();
    let backing = Arc::new(InlineReader::new(b"abcde".to_vec()));
    let alive = Arc::downgrade(&backing);
    let factory = ReaderHandle::new("fixture", move || Ok(Box::new((*backing).clone())));
    let root = broker
        .register_reader(owner.id(), factory, 5, FULL.access, FULL)
        .unwrap();
    let stale_adapter = broker.input_content(owner.id(), root).unwrap();
    let delegated = owner.delegate(root, peer.id(), FULL).unwrap();
    let slice = owner.slice(root, 1, 3, FULL).unwrap();
    let alias = owner.alias(slice, FULL).unwrap();
    assert_ne!(slice, alias);
    assert_eq!(
        owner.describe(slice).unwrap().content,
        owner.describe(alias).unwrap().content
    );
    assert_ne!(
        owner.describe(root).unwrap().content,
        owner.describe(slice).unwrap().content
    );
    owner.revoke(root).unwrap();
    assert!(stale_adapter.open().is_err());
    let independent = peer.open(delegated, FULL.access).unwrap();
    peer.revoke(delegated).unwrap();
    owner.revoke(slice).unwrap();
    let lease = owner.open(alias, FULL.access).unwrap();
    owner.revoke(alias).unwrap();
    let mut buf = [0; 5];
    assert_eq!(peer.read_at(independent, 0, &mut buf).unwrap(), 5);
    assert_eq!(&buf, b"abcde");
    peer.release(independent).unwrap();
    assert_eq!(owner.read_at(lease, 0, &mut buf).unwrap(), 3);
    assert_eq!(&buf[..3], b"bcd");
    assert!(alive.upgrade().is_some());
    owner.release(lease).unwrap();
    assert!(alive.upgrade().is_none());
}

#[test]
fn generated_bytes_are_owned_and_bounded_before_copying() {
    let broker = ContentBroker::default();
    let caller = broker.recipient().unwrap();
    let mut bytes = vec![7; MAX_GENERATED_BYTES + 1];
    assert_eq!(
        error(broker.register_generated(caller.id(), &bytes, FULL)),
        ErrorKind::InvalidInput
    );
    bytes.pop();
    let id = broker
        .register_generated(caller.id(), &bytes, FULL)
        .unwrap();
    bytes.fill(0);
    let lease = caller.open(id, FULL.access).unwrap();
    let mut tail = [0; 3];
    assert_eq!(
        caller
            .read_at(lease, (MAX_GENERATED_BYTES - 1) as u64, &mut tail)
            .unwrap(),
        1
    );
    assert_eq!(tail, [7, 0, 0]);
    let empty = broker.register_generated(caller.id(), &[], FULL).unwrap();
    let lease = caller.open(empty, FULL.access).unwrap();
    assert_eq!(caller.read_at(lease, 0, &mut tail).unwrap(), 0);
}

struct VirtualStream;

impl Reader for VirtualStream {
    fn len(&self) -> u64 {
        u64::MAX
    }

    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        for (i, byte) in buf.iter_mut().enumerate() {
            *byte = (offset + i as u64).count_ones() as u8;
        }
        Ok(buf.len())
    }
}

#[test]
fn nested_ranges_rebase_at_zero_and_stay_within_the_immediate_parent() {
    let broker = ContentBroker::default();
    let caller = broker.recipient().unwrap();
    let factory = ReaderHandle::new("virtual", || Ok(Box::new(VirtualStream)));
    let id = broker
        .register_reader(caller.id(), factory, u64::MAX, FULL.access, FULL)
        .unwrap();
    let end = u64::MAX;
    let interior = caller.slice(id, 100, 5, FULL).unwrap();
    let parent = caller.slice(id, end - 16, 16, FULL).unwrap();
    let view = caller.slice(parent, 12, 4, FULL).unwrap();
    let empty = caller.slice(view, 4, 0, FULL).unwrap();
    for (parent, start, len, kind) in [
        // The root has bytes at 105, but this parent ends there.
        (interior, 4, 2, ErrorKind::UnexpectedEof),
        (id, end, 1, ErrorKind::InvalidInput),
        (parent, 1, end, ErrorKind::InvalidInput),
        (view, 5, 0, ErrorKind::UnexpectedEof),
        (view, 3, 2, ErrorKind::UnexpectedEof),
    ] {
        assert_eq!(error(caller.slice(parent, start, len, FULL)), kind);
    }
    caller.revoke(parent).unwrap();
    let lease = caller.open(view, FULL.access).unwrap();
    let mut buf = [0xff; 8];
    assert_eq!(caller.read_at(lease, 0, &mut buf).unwrap(), 4);
    assert_eq!(&buf[4..], &[0xff; 4]);
    assert_eq!(
        &buf[..4],
        &std::array::from_fn::<_, 4, _>(|i| (end - 4 + i as u64).count_ones() as u8)
    );
    assert_eq!(caller.read_at(lease, 3, &mut buf).unwrap(), 1);
    assert_eq!(caller.read_at(lease, 0, &mut []).unwrap(), 0);
    for offset in [4, 5, end] {
        assert_eq!(caller.read_at(lease, offset, &mut buf).unwrap(), 0);
    }
    let lease = caller.open(empty, FULL.access).unwrap();
    assert_eq!(caller.read_at(lease, 0, &mut buf).unwrap(), 0);
    let lease = caller.open(id, FULL.access).unwrap();
    let offset = (1_u64 << 32) + 123;
    assert_eq!(caller.read_at(lease, offset, &mut buf[..1]).unwrap(), 1);
    assert_eq!(buf[0], offset.count_ones() as u8);
}

struct StrictStream {
    position: u64,
}

impl Reader for StrictStream {
    fn len(&self) -> u64 {
        20_000
    }

    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        assert_eq!(offset, self.position);
        let count = buf.len().min(17);
        buf[..count].fill((offset % 251) as u8);
        self.position += count as u64;
        Ok(count)
    }
}

#[test]
fn sequential_slice_positions_each_open_and_advances_by_actual_short_reads() {
    let broker = ContentBroker::default();
    let caller = broker.recipient().unwrap();
    let policy = GrantPolicy {
        access: Access::Sequential,
        ..FULL
    };
    let factory = ReaderHandle::new("stream", || Ok(Box::new(StrictStream { position: 0 })));
    assert_eq!(
        error(broker.register_reader(
            caller.id(),
            factory.clone(),
            20_000,
            Access::Sequential,
            FULL
        )),
        ErrorKind::PermissionDenied
    );
    let grant = broker
        .register_reader(caller.id(), factory, 20_000, policy.access, policy)
        .unwrap();
    let slice = caller.slice(grant, 9000, 20, policy).unwrap();
    assert!(caller.open(slice, Access::Replay).is_err());
    let first = caller.open(slice, policy.access).unwrap();
    let second = caller.open(slice, policy.access).unwrap();
    let mut buf = [0; 20];
    assert_eq!(caller.read_at(first, 0, &mut buf).unwrap(), 17);
    assert_eq!(buf[0], (9000 % 251) as u8);
    assert_eq!(caller.read_at(first, 0, &mut []).unwrap(), 0);
    assert_eq!(caller.read_at(first, u64::MAX, &mut buf).unwrap(), 0);
    assert_eq!(
        error(caller.read_at(first, 0, &mut buf)),
        ErrorKind::Unsupported
    );
    assert_eq!(caller.read_at(first, 17, &mut buf).unwrap(), 3);
    assert_eq!(buf[0], (9017 % 251) as u8);
    assert_eq!(caller.read_at(second, 0, &mut buf).unwrap(), 17);
}

struct BadResponse(usize);

impl Reader for BadResponse {
    fn len(&self) -> u64 {
        10
    }
    fn read_at(&mut self, _: u64, _: &mut [u8]) -> io::Result<usize> {
        Ok(self.0)
    }
}

#[test]
fn open_and_read_enforce_authoritative_extent_and_backing_progress() {
    let broker = ContentBroker::default();
    let caller = broker.recipient().unwrap();
    let unavailable = ReaderHandle::new("missing", || Err(io::Error::from(ErrorKind::NotFound)));
    let short = ReaderHandle::new("too short", || Ok(Box::new(BadResponse(0))));
    for (factory, kind) in [
        (unavailable, ErrorKind::NotFound),
        (short, ErrorKind::UnexpectedEof),
    ] {
        let grant = broker
            .register_reader(caller.id(), factory, 11, FULL.access, FULL)
            .unwrap();
        let slice = caller.slice(grant, 0, 1, FULL).unwrap();
        assert_eq!(error(caller.open(slice, FULL.access)), kind);
        caller
            .with_account(|account| {
                assert!(account.leases.is_empty());
                Ok(())
            })
            .unwrap();
    }
    for (count, kind) in [(0, ErrorKind::UnexpectedEof), (2, ErrorKind::InvalidData)] {
        let factory =
            ReaderHandle::new("invalid response", move || Ok(Box::new(BadResponse(count))));
        let grant = broker
            .register_reader(caller.id(), factory, 5, FULL.access, FULL)
            .unwrap();
        let lease = caller.open(grant, FULL.access).unwrap();
        assert_eq!(error(caller.read_at(lease, 4, &mut [0; 3])), kind);
    }
}

// Test opens, reads and finalizers may inspect the registry like a re-entrant
// backing. try_lock makes an incorrect lock scope fail without a deadlock.
struct DropProbe {
    session: Arc<Session>,
    drops: Arc<AtomicUsize>,
}

impl Drop for DropProbe {
    fn drop(&mut self) {
        assert!(
            self.session.0.try_lock().is_ok(),
            "registry locked during destruction"
        );
        self.drops.fetch_add(1, Ordering::SeqCst);
    }
}

impl Reader for DropProbe {
    fn len(&self) -> u64 {
        1
    }
    fn read_at(&mut self, _: u64, buf: &mut [u8]) -> io::Result<usize> {
        assert!(
            self.session.0.try_lock().is_ok(),
            "registry locked during read"
        );
        buf.fill(5);
        Ok(buf.len())
    }
}

#[test]
fn an_open_retired_by_its_backing_never_publishes_and_drops_outside_the_registry() {
    for shutdown in [false, true] {
        let broker = Arc::new(ContentBroker::default());
        let host = Arc::downgrade(&broker);
        let caller = broker.recipient().unwrap();
        let context = caller.clone();
        let drops = Arc::new(AtomicUsize::new(0));
        let factory_probe = DropProbe {
            session: broker.session.clone(),
            drops: drops.clone(),
        };
        let grant_slot = Arc::new(std::sync::OnceLock::new());
        let slot = grant_slot.clone();
        let factory = ReaderHandle::new("reentrant", move || {
            assert!(
                factory_probe.session.0.try_lock().is_ok(),
                "registry locked during open"
            );
            if shutdown {
                host.upgrade().unwrap().shutdown();
            } else {
                context.revoke(*slot.get().unwrap())?;
            }
            Ok(Box::new(DropProbe {
                session: factory_probe.session.clone(),
                drops: factory_probe.drops.clone(),
            }))
        });
        let grant = broker
            .register_reader(caller.id(), factory, 1, FULL.access, FULL)
            .unwrap();
        grant_slot.set(grant).unwrap();
        assert_eq!(
            error(caller.open(grant, FULL.access)),
            if shutdown {
                ErrorKind::NotConnected
            } else {
                ErrorKind::PermissionDenied
            }
        );
        if !shutdown {
            caller
                .with_account(|account| {
                    assert!(account.leases.is_empty());
                    Ok(())
                })
                .unwrap();
        }
        assert_eq!(drops.load(Ordering::SeqCst), 2);
    }
}

#[test]
fn release_revoke_and_teardown_run_destructors_outside_the_registry() {
    for shutdown in [false, true] {
        let broker = ContentBroker::default();
        let caller = broker.recipient().unwrap();
        let drops = Arc::new(AtomicUsize::new(0));
        let factory_probe = DropProbe {
            session: broker.session.clone(),
            drops: drops.clone(),
        };
        let factory = ReaderHandle::new("tracked", move || {
            Ok(Box::new(DropProbe {
                session: factory_probe.session.clone(),
                drops: factory_probe.drops.clone(),
            }))
        });
        let grant = broker
            .register_reader(caller.id(), factory, 1, FULL.access, FULL)
            .unwrap();
        let adapter = broker.input_content(caller.id(), grant).unwrap();
        let mut reader = adapter.open().unwrap();
        drop(adapter.handle.clone().open().unwrap());
        assert_eq!(drops.load(Ordering::SeqCst), 1);
        let lease = caller.open(grant, FULL.access).unwrap();
        assert_eq!(reader.read_at(0, &mut [0]).unwrap(), 1);
        caller.release(lease).unwrap();
        assert_eq!(drops.load(Ordering::SeqCst), 2);
        if shutdown {
            broker.shutdown(); // Both the factory and the adapter's lease are live.
            broker.shutdown();
            assert!(broker.recipient().is_err());
        } else {
            caller.revoke(grant).unwrap();
            assert_eq!(drops.load(Ordering::SeqCst), 2);
            drop(broker); // Retire the remaining lease on host drop.
        }
        assert_eq!(drops.load(Ordering::SeqCst), 4);
        assert_eq!(error(reader.read_at(1, &mut [])), ErrorKind::NotConnected);
        assert!(adapter.open().is_err());
        assert!(caller.open(grant, FULL.access).is_err());
        drop(reader);
        assert_eq!(drops.load(Ordering::SeqCst), 4);
    }

    let broker = ContentBroker::default();
    let caller = broker.recipient().unwrap();
    let drops = Arc::new(AtomicUsize::new(0));
    let probe = DropProbe {
        session: broker.session.clone(),
        drops: drops.clone(),
    };
    let factory = ReaderHandle::new("unopened", move || {
        let _keep_alive = &probe;
        Ok(Box::new(VirtualStream))
    });
    let grant = broker
        .register_reader(caller.id(), factory, 1, FULL.access, FULL)
        .unwrap();
    caller.revoke(grant).unwrap();
    assert_eq!(drops.load(Ordering::SeqCst), 1);
}

struct CountingReader {
    reads: u8,
    gate: Option<(mpsc::Sender<()>, Mutex<mpsc::Receiver<()>>)>,
}

impl Reader for CountingReader {
    fn len(&self) -> u64 {
        1
    }
    fn read_at(&mut self, _: u64, buf: &mut [u8]) -> io::Result<usize> {
        if let Some((entered, resume)) = self.gate.take() {
            entered.send(()).unwrap();
            resume
                .into_inner()
                .unwrap()
                .recv_timeout(Duration::from_secs(5))
                .expect("independent reader stalled");
        }
        self.reads += 1;
        buf[0] = self.reads;
        Ok(1)
    }
}

#[test]
fn independent_reads_progress_while_an_admitted_read_finishes_after_release() {
    let broker = ContentBroker::default();
    let caller = broker.recipient().unwrap();
    let (entered_tx, entered) = mpsc::channel();
    let (resume, resume_rx) = mpsc::channel();
    let gate = Mutex::new(Some((entered_tx, Mutex::new(resume_rx))));
    let opens = Arc::new(AtomicUsize::new(0));
    let observed = opens.clone();
    let factory = ReaderHandle::new("gated", move || {
        observed.fetch_add(1, Ordering::SeqCst);
        Ok(Box::new(CountingReader {
            reads: 0,
            gate: gate.lock().unwrap().take(),
        }))
    });
    let grant = broker
        .register_reader(caller.id(), factory, 1, FULL.access, FULL)
        .unwrap();
    let first = caller.open(grant, FULL.access).unwrap();
    let read = |lease| {
        let mut byte = [0];
        caller.read_at(lease, 0, &mut byte).unwrap();
        byte[0]
    };
    std::thread::scope(|scope| {
        let blocked = scope.spawn(|| read(first));
        entered.recv_timeout(Duration::from_secs(5)).unwrap();
        caller.release(first).unwrap();
        assert!(caller.read_at(first, 0, &mut [0]).is_err());
        let second = caller.open(grant, FULL.access).unwrap();
        let concurrent = scope.spawn(move || read(second));
        let mut results = [read(second), concurrent.join().unwrap()];
        results.sort();
        assert_eq!(results, [1, 2]);
        assert_eq!(read(second), 3);
        assert_eq!(opens.load(Ordering::SeqCst), 2);
        broker.shutdown();
        assert!(caller.read_at(second, 0, &mut [0]).is_err());
        resume.send(()).unwrap();
        assert_eq!(blocked.join().unwrap(), 1);
    });
}

#[test]
fn published_transform_owns_its_bounded_input_after_origin_retires() {
    let broker = Arc::new(ContentBroker::default());
    let preparation = OwnedAccount::new(broker.clone()).unwrap();
    let witness = Arc::new(());
    let lifetime = Arc::downgrade(&witness);
    let source = preparation
        .register(
            ReaderHandle::new("same", move || {
                let _keep = &witness;
                Ok(Box::new(InlineReader::new(b"__012345__".to_vec())))
            }),
            10,
            Access::RandomAccess,
        )
        .unwrap();
    let extent = source.handle.slice(2, 6).unwrap().slice(1, 4).unwrap();
    let transformed = extent
        .transform("project".into(), 2, |input| {
            assert_eq!(input.len(), 4);
            Ok(Box::new(RangeReader::new(input, 1, 2)?))
        })
        .unwrap();

    // Retire the grants used to construct the transform before adopting it.
    for handle in [&source.handle, &extent] {
        preparation
            .recipient
            .revoke(handle.grant().unwrap().grant)
            .unwrap();
        assert!(handle.open().is_err());
    }
    let mut publication = preparation.publication();
    let first = publication.adopt(&transformed, 2).unwrap();
    let second = publication.adopt(&transformed, 1).unwrap();
    publication.check_providers().unwrap();
    drop(preparation);
    assert!(transformed.open().is_err());
    drop(first);
    let mut surviving_lease = second.open().unwrap();
    drop(second);
    let mut bytes = [0; 3];
    assert_eq!(surviving_lease.read_at(0, &mut bytes).unwrap(), 1);
    assert_eq!(bytes, [b'2', 0, 0]);
    assert!(lifetime.upgrade().is_some());
    drop(surviving_lease);
    assert!(lifetime.upgrade().is_none());
    broker
        .session
        .with(|accounts| {
            assert!(accounts.is_empty());
            Ok(())
        })
        .unwrap();
}

#[test]
fn adoption_and_transform_require_live_scoped_authority() {
    let broker = Arc::new(ContentBroker::default());
    let prep = OwnedAccount::new(broker.clone()).unwrap();
    let other = OwnedAccount::new(broker.clone()).unwrap();
    let id = broker
        .register_generated(prep.recipient.id(), b"123", FULL)
        .unwrap();
    let handle = broker
        .input_content(prep.recipient.id(), id)
        .unwrap()
        .handle;
    let impostor = ReaderHandle::new(handle.id(), || unreachable!());
    assert!(prep.publication().adopt(&impostor, 3).is_err());
    assert!(other.publication().adopt(&handle, 3).is_err());
    assert!(prep.publication().adopt(&handle, 4).is_err());
    // Root factories accept local sources only. Derived nodes have one
    // immutable, already-existing parent and there is no edge mutation API.
    assert!(prep.register(handle.clone(), 3, FULL.access).is_err());
    for policy in [
        GrantPolicy {
            derive: false,
            ..FULL
        },
        GrantPolicy {
            access: Access::Replay,
            ..FULL
        },
    ] {
        let alias = prep.recipient.alias(id, policy).unwrap();
        let input = broker.input_content(prep.recipient.id(), alias).unwrap();
        assert!(input.handle.transform("invalid".into(), 3, Ok).is_err());
    }
    let alias = prep
        .recipient
        .alias(
            id,
            GrantPolicy {
                delegate: false,
                ..FULL
            },
        )
        .unwrap();
    let input = broker.input_content(prep.recipient.id(), alias).unwrap();
    assert!(prep.publication().adopt(&input.handle, 3).is_err());
    prep.recipient.revoke(id).unwrap();
    assert!(handle.transform("stale".into(), 3, Ok).is_err());
    assert!(prep.publication().adopt(&handle, 3).is_err());
}
