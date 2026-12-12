//! Phase 7D3 uses the same executable, admission counters and publication path as D2.
use super::*;
use retromount::native::host_usage;

const HIGH: u64 = (1 << 32) + 11;

// Independent byte oracle. Bytes at offset 11 and at 4 GiB + 11 differ.
fn expected(offset: u64, n: usize, prior_reads: u8) -> Vec<u8> {
    (offset..offset + n as u64)
        .map(|p| (p.to_le_bytes()[0] ^ p.to_le_bytes()[4]).wrapping_add(prior_reads))
        .collect()
}

#[cfg(target_os = "linux")]
fn check_provider_memory(pid: u32) {
    let status = fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
    for key in ["VmPeak:", "VmHWM:"] {
        let value = status.lines().find_map(|l| l.strip_prefix(key)).unwrap();
        let kib: u64 = value.trim().strip_suffix(" kB").unwrap().parse().unwrap();
        assert!(kib * 1024 < LARGE, "provider {pid} {key} {value}");
        eprintln!("provider {pid} {key} {kib} KiB over virtual content length {LARGE}");
    }
}

#[test]
fn independent_nested_readers_repeat_complete_sessions() {
    let _serial = PROCESS_TEST.lock().unwrap();
    for shared in [false, true] {
        let temp = TempDir::new().unwrap();
        let src = install(temp.path(), "source", ID, "serve-short-state");
        let dec_id = if shared { ID } else { "fixture.decoder" };
        let dec = if shared {
            src.clone()
        } else {
            install(temp.path(), "decoder", dec_id, "serve-short-state")
        };
        let inv = discovery(temp.path()).scan().unwrap();
        // Keep the same broker and recipient alive across all three native sessions.
        let broker = ContentBroker::default();
        let r = broker.recipient().unwrap();
        for round in 1..=3 {
            assert_clear(host_usage());
            let s = Session::with_budget(&inv, budget(4));
            let decoded = grant(&broker, &r, decoded_chain(&s, &inv, dec_id));
            assert_eq!(r.describe(decoded).unwrap().length, LARGE);
            let a = r.open(decoded, RW).unwrap();
            let b = r.open(decoded, RW).unwrap();
            assert_ne!(a, b);
            let u = s.accounting().total;
            assert_eq!(
                (u.leases, u.exports, u.management_slots),
                (4, 2, if shared { 1 } else { 2 })
            );

            // Short replies advance each source lease's private read counter.
            let mut buf = [0xcc; 13];
            for (lease, offset, prior_reads, n) in [
                (a, HIGH, 0, 7),
                (b, HIGH + 2, 0, 7),
                (a, HIGH + 2, 1, 7),
                (b, 11, 1, 7),
                (a, LARGE - 3, 2, 3),
            ] {
                buf.fill(0xcc);
                assert_eq!(r.read_at(lease, offset, &mut buf).unwrap(), n);
                assert_eq!(&buf[..n], expected(offset, n, prior_reads));
                assert!(buf[n..].iter().all(|&v| v == 0xcc));
            }
            for offset in [LARGE, u64::MAX] {
                assert_eq!(r.read_at(a, offset, &mut buf).unwrap(), 0);
            }
            assert_eq!(r.read_at(b, 1, &mut []).unwrap(), 0);
            r.release(a).unwrap();
            assert!(r.read_at(a, HIGH, &mut buf).is_err());
            assert_eq!(s.accounting().total.leases, 2);
            assert_eq!(r.read_at(b, HIGH, &mut buf).unwrap(), 7);
            assert_eq!(&buf[..7], expected(HIGH, 7, 2));
            r.release(b).unwrap();
            assert!(r.release(b).is_err());
            r.revoke(decoded).unwrap();
            assert!(r.describe(decoded).is_err());
            let u = s.accounting().total;
            assert_eq!(
                (u.leases, u.exports, u.slots, u.bytes),
                (0, 0, 0, u.management_slots * MANAGEMENT_BYTES)
            );
            assert_eq!(events(&dec, "upstream"), round * 6);
            assert_eq!(events(&src, "source-read"), round * 6);
            #[cfg(target_os = "linux")]
            {
                check_provider_memory(bind(&s, &inv, ID, 0).unwrap().pid);
                if !shared {
                    check_provider_memory(bind(&s, &inv, dec_id, 1).unwrap().pid);
                }
            }
            s.shutdown();
            reaped(&src);
            assert_eq!(launches(&src).len(), round * 2);
            if !shared {
                reaped(&dec);
                assert_eq!(launches(&dec).len(), round * 2);
            }
            assert_clear(host_usage());
        }
    }
}

#[test]
fn last_open_retains_the_published_chain_after_tree_and_session_drop() {
    use retromount::core::vfs_reader::open_vfs_file;

    let _serial = PROCESS_TEST.lock().unwrap();
    for shared in [false, true] {
        assert_clear(host_usage());
        let temp = TempDir::new().unwrap();
        let bundles = temp.path().join("providers");
        let src = install(&bundles, "source", ID, "serve-offset-bytes");
        let dec_id = if shared { ID } else { "fixture.decoder" };
        let mut providers = vec![src.clone()];
        if !shared {
            providers.push(install(&bundles, "decoder", dec_id, "serve-log"));
        }
        let inv = discovery(&bundles).scan().unwrap();
        let media = temp.path().join("media");
        fs::create_dir(&media).unwrap();
        fs::write(media.join("remote.dat"), []).unwrap();

        let session = Session::new(&inv);
        // decoded_chain has already revoked the original upstream grant.
        let root = publish_remote(media, decoded_chain(&session, &inv, dec_id));
        drop(session);
        let file = root.find_file("remote.dat").unwrap();
        let mut first = open_vfs_file(file).unwrap();
        let mut last = open_vfs_file(file).unwrap();
        drop(root);
        let mut buf = [0; 31];
        assert_eq!(first.read_at(HIGH, &mut buf).unwrap(), buf.len());
        assert_eq!(buf.as_slice(), expected(HIGH, buf.len(), 0));
        assert_eq!(host_usage().leases, 4);
        drop(first);

        let u = host_usage();
        assert_eq!(
            (u.leases, u.exports, u.management_slots),
            (2, 2, providers.len())
        );
        for provider in &providers {
            assert_eq!(events(provider, "released-export"), 0);
        }
        let reads = events(&src, "source-read");
        assert_eq!(last.read_at(HIGH + 7, &mut buf).unwrap(), buf.len());
        assert_eq!(buf.as_slice(), expected(HIGH + 7, buf.len(), 0));
        assert!(events(&src, "source-read") > reads);
        drop(last);
        for provider in &providers {
            reaped(provider);
            assert_eq!(launches(provider).len(), 2);
            assert_eq!(
                events(provider, "released-export"),
                if shared { 2 } else { 1 }
            );
        }
        assert_clear(host_usage());
    }
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires a live Linux FUSE mount; run explicitly for the D3 gate"]
fn live_fuse_persistent_readers() {
    use retromount::mount::{fuse_fs::RetromountFuseFs, session::MountSession};
    use std::os::unix::fs::{FileExt, MetadataExt};

    let _serial = PROCESS_TEST.lock().unwrap();
    let temp = TempDir::new().unwrap();
    let bundles = temp.path().join("providers");
    let src = install(&bundles, "source", ID, "serve-offset-bytes");
    let dec = install(&bundles, "decoder", "fixture.decoder", "serve-log");
    let inv = discovery(&bundles).scan().unwrap();
    let media = temp.path().join("media");
    fs::create_dir(&media).unwrap();
    fs::write(media.join("remote.dat"), []).unwrap();
    let mountpoint = temp.path().join("mnt");
    fs::create_dir(&mountpoint).unwrap();
    let unmounted_dev = fs::metadata(&mountpoint).unwrap().dev();
    for round in 1..=2 {
        assert_clear(host_usage());
        let s = Session::new(&inv);
        let root = publish_remote(media.clone(), decoded_chain(&s, &inv, "fixture.decoder"));
        let fs = RetromountFuseFs::new(MountSession::from_root(&root));
        drop(root);
        drop(s); // The published tree now owns both processes.
        let mount = fuser::spawn_mount(fs, &mountpoint, &RetromountFuseFs::config())
            .expect("mandatory live D3 mount failed");
        let dev = fs::metadata(&mountpoint).unwrap().dev();
        assert_ne!(dev, unmounted_dev);
        let path = mountpoint.join("remote.dat");
        let a = File::open(&path).unwrap();
        let b = File::open(&path).unwrap();
        assert_eq!(a.metadata().unwrap().len(), LARGE);
        assert_eq!(host_usage().leases, 4);
        let reads = events(&src, "source-read");
        for (fd, offset, n) in [
            (&a, 4093, 37),
            (&b, 4103, 53),
            (&a, HIGH, 31),
            (&b, LARGE - 5, 5),
            (&a, LARGE, 0),
        ] {
            let mut buf = vec![0xcc; if offset >= LARGE - 5 { 32 } else { n }];
            let count = fd.read_at(&mut buf, offset).unwrap();
            assert_eq!(count, n);
            assert_eq!(&buf[..count], expected(offset, count, 0));
            eprintln!("FUSE round={round} dev={dev} offset={offset} matched={count}");
        }
        assert!(events(&src, "source-read") > reads);
        drop(a);
        wait_until(|| host_usage().leases == 2);
        let offset = HIGH + (1 << 20);
        let mut buf = [0; 17];
        let reads = events(&src, "source-read");
        assert_eq!(b.read_at(&mut buf, offset).unwrap(), buf.len());
        assert_eq!(buf.as_slice(), expected(offset, buf.len(), 0));
        assert!(events(&src, "source-read") > reads);
        eprintln!(
            "FUSE round={round} surviving fd offset={offset} matched={}",
            buf.len()
        );
        drop(b);
        wait_until(|| host_usage().leases == 0);
        assert_eq!(host_usage().exports, 2);
        mount.umount_and_join().unwrap();
        assert_eq!(fs::metadata(&mountpoint).unwrap().dev(), unmounted_dev);
        assert!(!path.try_exists().unwrap());
        reaped(&src);
        reaped(&dec);
        assert_eq!(events(&src, "released-export"), round);
        assert_eq!(events(&dec, "released-export"), round);
        assert_clear(host_usage());
        eprintln!("FUSE round={round} unmounted dev={unmounted_dev}, leases=0 exports=0 slots=0 charged_bytes=0 children=0");
    }
}
