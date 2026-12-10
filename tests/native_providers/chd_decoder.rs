use super::*;
use retromount::{
    core::{content::DecodedContent, reader_cursor::ReaderCursor, vfs_reader::open_vfs_file},
    input::{
        chd_disc_decoder::ChdDiscDecoder, decode::InputDecoder, identify::InputIdentity,
        source::InputSource,
    },
};
use std::io::{Read, Seek, SeekFrom};

const OP: &str = "example.chd/disc";
fn setup(root: &Path, case: &str) -> (Composer, FileInputSource, PathBuf) {
    let (mut composer, _) = installation(root);
    let signature: Value = serde_json::from_str(include_str!(
        "../../crates/chd-decoder-provider/provider.json"
    ))
    .unwrap();
    let mut op = signature["provider"]["operations"][0].clone();
    op["id"] = OP.into();
    let bundle = peer(&root.join("providers"), "example.chd", case, vec![op]);
    composer
        .providers
        .decoder_pins
        .insert("chd".into(), OP.into());
    let path = root.join("Game.chd");
    fs::write(&path, crate::cd_chd::cd_chd_fixture(true)).unwrap();
    (composer, FileInputSource::new(path), bundle)
}

#[test]
fn independently_selected_chd_requires_complete_original_and_canonical_geometry() {
    let _guard = PROCESS_TEST.lock().unwrap();
    let tmp = TempDir::new().unwrap();
    let (composer, source, bundle) = setup(tmp.path(), "serve-log");
    let trace = composer.prepare(&source, "opl", None).unwrap();
    assert_eq!(
        trace.output_vfs.find_file("DVD/Game.iso").unwrap().size,
        4096
    );
    drop(trace);
    settle(&bundle);
    let track = json!({"number":2,"format":"audio2352","sectors":1,"file_pregap":0,"declared_pregap":0,"subchannel":null});
    for (cd, path, value) in [
        (false, "/disc", json!(0)),
        (false, "/original", Value::Null),
        (false, "/original/offer", json!(1)),
        (false, "/original/offset", json!(1)),
        (false, "/original/length", json!(3)),
        (false, "/original/mode", json!("replay")),
        (false, "/original/path", json!("other")),
        (false, "/unit", json!(2352)),
        (false, "/logical_bytes", json!(u64::MAX)),
        (false, "/logical_bytes", json!(0)),
        (false, "/media/tracks", json!([])),
        (true, "/media/tracks/0/number", json!(0)),
        (true, "/media/tracks/0/number", json!(100)),
        (true, "/media/tracks", json!([track, track])),
        (
            true,
            "/media/tracks",
            json!([track, {"number":1,"format":"audio2352","sectors":1,"file_pregap":0,"declared_pregap":0,"subchannel":null}]),
        ),
        (true, "/media/tracks/0/sectors", json!(u64::MAX)),
        (true, "/media/tracks/0/sectors", json!(5)),
        (true, "/media/tracks/0/file_pregap", json!(4)),
        (true, "/media/tracks/0/declared_pregap", json!(1)),
        (true, "/media/tracks/0/indexes", json!([[1, 1]])),
        (true, "/media/tracks/0/subchannel", json!("unknown")),
        (true, "/media/tracks/0/dependency", json!(1)),
        (true, "/media/tracks/0/length", json!(42)),
    ] {
        if cd {
            fs::write(bundle.join("fixture-chd-cd"), []).unwrap();
        }
        fs::write(
            bundle.join("optical-fault"),
            json!({"stage":"inspect_chd","pointer":path,"value":value}).to_string(),
        )
        .unwrap();
        let err = composer
            .prepare(&source, if cd { "duckstation" } else { "opl" }, None)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains(OP) && err.contains("retromount.chd"),
            "{path}: {err}"
        );
        settle(&bundle);
    }
    // Select another real same-directory leaf. Its valid SBI bytes cannot authorize it.
    fs::write(tmp.path().join("Other.sbi"), b"SBI\0").unwrap();
    let object = source.enumerate().unwrap().remove(0);
    let names = object.namespace.siblings(&object).unwrap();
    let other = names
        .iter()
        .position(|p| p == Path::new("Other.sbi"))
        .unwrap();
    drop(object);
    fs::write(
        bundle.join("optical-fault"),
        json!({"stage":"siblings","pointer":"/selected","value":other}).to_string(),
    )
    .unwrap();
    assert!(composer
        .prepare(&source, "duckstation", None)
        .unwrap_err()
        .to_string()
        .contains(OP));
    settle(&bundle);
    fs::remove_file(bundle.join("optical-fault")).unwrap();
    for case in ["exit-inspect_chd", "denied-chd-inspection", "no-intake"] {
        fs::write(
            bundle.join("fixture-case"),
            if case == "no-intake" {
                case.into()
            } else {
                format!("serve-{case}")
            },
        )
        .unwrap();
        let err = composer
            .prepare(&source, "duckstation", None)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains(OP) && err.contains("retromount.chd"),
            "{case}: {err}"
        );
        settle(&bundle);
    }
    assert_eq!(
        brokered::events(&bundle, "rejected-callback-returning-success"),
        1
    );
}

#[test]
fn chd_late_resources_and_denied_projection_callbacks_settle() {
    let _guard = PROCESS_TEST.lock().unwrap();
    for (stage, event) in [
        ("parsed", "released-export"),
        ("projection", "released-lease"),
    ] {
        let tmp = TempDir::new().unwrap();
        let (composer, source, bundle) = setup(tmp.path(), &format!("serve-gate-{stage}"));
        let cancel = Cancellation::default();
        thread::scope(|scope| {
            let task = scope.spawn(|| {
                cancel.scope(|| {
                    let trace = composer.prepare(&source, "opl", None)?;
                    open_vfs_file(trace.output_vfs.find_file("DVD/Game.iso").unwrap())
                })
            });
            let until = Instant::now() + Duration::from_secs(5);
            for mark in [stage, "cancel"] {
                while brokered::events(&bundle, mark) == 0 {
                    assert!(Instant::now() < until, "{stage}: {mark}");
                    thread::sleep(Duration::from_millis(1));
                }
                if mark == stage {
                    cancel.cancel();
                }
            }
            assert!(host_usage().slots > 0);
            fs::write(bundle.join("proceed"), []).unwrap();
            assert!(task.join().unwrap().is_err());
        });
        settle(&bundle);
        assert_eq!(brokered::events(&bundle, event), 1);
    }
    for case in [
        "projection-dependency",
        "projection-length",
        "projection-geometry",
        "archive-read-range",
        "archive-read-foreign",
        "archive-read-zero",
        "archive-read-oversized",
    ] {
        let tmp = TempDir::new().unwrap();
        let (composer, source, bundle) = setup(tmp.path(), &format!("serve-{case}"));
        let operation = composer.prepare(&source, "opl", None).and_then(|trace| {
            let mut reader = open_vfs_file(trace.output_vfs.find_file("DVD/Game.iso").unwrap())?;
            reader.read_at(0, &mut [0; 8]).map(|_| ())
        });
        assert!(operation.is_err(), "{case}");
        settle(&bundle);
    }
}

#[test]
fn decoded_chd_tracks_and_subchannels_match_complete_independent_frame_oracles() {
    use retromount::input::zip_source::ZipInputSource;
    use std::io::Write;
    use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};
    let _guard = PROCESS_TEST.lock().unwrap();
    let tmp = TempDir::new().unwrap();
    let path = tmp.path().join("Game.chd");
    fs::write(tmp.path().join("gAmE.SBI"), b"SBI\0").unwrap();
    for (format, width, sub) in [
        ("MODE1", 2048, "RW"),
        ("MODE1_RAW", 2352, "RW_RAW"),
        ("MODE2_RAW", 2352, "RW"),
    ] {
        let meta = [
            format!(
                "TRACK:1 TYPE:{format} SUBTYPE:{sub} FRAMES:3 PREGAP:1 PGTYPE:MODE1 POSTGAP:0\0"
            )
            .into_bytes(),
            b"TRACK:2 TYPE:AUDIO SUBTYPE:NONE FRAMES:4 PREGAP:1 PGTYPE:VAUDIO POSTGAP:0\0".to_vec(),
        ];
        let bytes = crate::cd_chd::two_track_image(&meta, true);
        fs::write(&path, &bytes).unwrap();
        let archive = tmp.path().join("Game.zip");
        let mut z = ZipWriter::new(fs::File::create(&archive).unwrap());
        let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        z.start_file("Game.chd", stored).unwrap();
        z.write_all(&bytes).unwrap();
        z.start_file("gAmE.SBI", stored).unwrap();
        z.write_all(b"SBI\0").unwrap();
        z.finish().unwrap();
        let loose = FileInputSource::new(&path).enumerate().unwrap().remove(0);
        let zipped = ZipInputSource::new(archive)
            .enumerate()
            .unwrap()
            .into_iter()
            .find(|o| o.name == "Game.chd")
            .unwrap();
        for obj in [loose, zipped] {
            let DecodedContent::Disc(disc) = ChdDiscDecoder
                .decode(&obj, &InputIdentity::ChdDisc)
                .unwrap()
                .remove(0)
            else {
                panic!()
            };
            let cd = disc.cd_disc.unwrap();
            assert!(disc.logical_disc.is_none());
            assert_eq!(cd.sbi.unwrap().size, 4);
            let [a, b] = cd.tracks.as_slice() else {
                panic!()
            };
            assert_eq!(
                (
                    a.number,
                    a.source_offset,
                    a.sector_count,
                    a.declared_pregap_sectors,
                    a.index_one_sector()
                ),
                (1, 0, 2, 1, Some(0))
            );
            assert_eq!(
                (
                    b.number,
                    b.source_offset,
                    b.sector_count,
                    b.file_backed_pregap_sectors,
                    b.index_one_sector()
                ),
                (2, 0, 4, 1, Some(1))
            );
            assert_eq!(
                format!("{:?}", a.subchannel_format.unwrap()),
                if sub == "RW" { "Normal" } else { "Raw" }
            );
            assert!(b.logical_content.is_none());
            let frames = &bytes[4 * 2448..];
            for (handle, first, count, start, width) in [
                (&a.encoded_content, 0, 2, 0, width),
                (
                    a.logical_content.as_ref().unwrap(),
                    0,
                    2,
                    match format {
                        "MODE1_RAW" => 16,
                        "MODE2_RAW" => 24,
                        _ => 0,
                    },
                    2048,
                ),
                (a.subchannel_content.as_ref().unwrap(), 0, 2, 2352, 96),
                (&b.encoded_content, 4, 4, 0, 2352),
            ] {
                let expected: Vec<_> = (first..first + count)
                    .flat_map(|i| {
                        frames[i * 2448 + start..i * 2448 + start + width]
                            .iter()
                            .copied()
                    })
                    .collect();
                let mut stream = ReaderCursor::new(handle.open().unwrap());
                let mut other = ReaderCursor::new(handle.open().unwrap());
                let mut out = vec![];
                stream.read_to_end(&mut out).unwrap();
                assert_eq!(out, expected);
                other.seek(SeekFrom::Start(width as u64 - 3)).unwrap();
                let mut across = [0; 8];
                other.read_exact(&mut across).unwrap();
                assert_eq!(across, expected[width - 3..width + 5]);
            }
        }
    }
    for (kind, payload) in [("MODE1", 0), ("MODE1_RAW", 16), ("MODE2_RAW", 24)] {
        let image = crate::cd_chd::cd_image(
            &[format!("TRACK:1 TYPE:{kind} FRAMES:4 PREGAP:1 PGTYPE:V{kind}").into_bytes()],
            false,
        );
        fs::write(&path, &image).unwrap();
        let source = FileInputSource::new(&path).enumerate().unwrap().remove(0);
        let DecodedContent::Disc(disc) = ChdDiscDecoder
            .decode(&source, &InputIdentity::ChdDisc)
            .unwrap()
            .remove(0)
        else {
            panic!()
        };
        let cd = disc.cd_disc.unwrap();
        assert!(disc.logical_disc.is_none());
        let track = &cd.tracks[0];
        let expected: Vec<_> = (1..4)
            .flat_map(|n| {
                let at = (4 + n) * 2448 + payload;
                image[at..at + 2048].iter().copied()
            })
            .collect();
        let mut bytes = Vec::new();
        ReaderCursor::new(track.logical_content.as_ref().unwrap().open().unwrap())
            .read_to_end(&mut bytes)
            .unwrap();
        assert_eq!(bytes, expected);
    }
    settle_resources();
}

#[test]
fn chd_raw_read_uses_one_selected_visit_and_settles_on_failure() {
    let _guard = PROCESS_TEST.lock().unwrap();
    let tmp = TempDir::new().unwrap();
    let (mut composer, source, bundle) = setup(tmp.path(), "serve-log");
    fs::write(bundle.join("fixture-chd-raw"), []).unwrap();
    composer.budget.endpoint_slots = 1;
    for case in [
        "archive-read-foreign",
        "exit-read",
        "wrong-sector-error",
        "short-logical-read",
        "cancel-logical-read",
    ] {
        fs::write(bundle.join("fixture-case"), format!("serve-{case}")).unwrap();
        let trace = composer.prepare(&source, "opl", None).unwrap();
        let file = trace.output_vfs.find_file("CD/Game.iso").unwrap();
        let mut reader = open_vfs_file(file).unwrap();
        let mut output = [42; 4];
        if case == "cancel-logical-read" {
            let token = Cancellation::default();
            thread::scope(|scope| {
                let task = scope.spawn(|| token.scope(|| reader.read_at(0, &mut output)));
                let until = Instant::now() + Duration::from_secs(5);
                while brokered::events(&bundle, "logical-read") == 0 {
                    assert!(Instant::now() < until);
                    thread::sleep(Duration::from_millis(1));
                }
                token.cancel();
                assert!(task.join().unwrap().is_err());
            });
        } else {
            assert!(reader.read_at(0, &mut output).is_err());
        }
        assert_eq!(output, [42; 4]);
        drop((reader, trace));
        settle(&bundle);
    }
    assert_eq!(
        brokered::events(&bundle, "rejected-callback-returning-bytes"),
        1
    );
    fs::write(bundle.join("fixture-case"), "serve-shift-logical-frame").unwrap();
    let result = composer
        .prepare(&source, "opl", None)
        .and_then(|trace| open_vfs_file(trace.output_vfs.find_file("CD/Game.iso").unwrap()));
    assert!(result.is_err());
    settle(&bundle);
    fs::write(bundle.join("fixture-case"), "serve-log").unwrap();
    fs::write(bundle.join("fixture-case"), "single-chd-slot").unwrap();
    let trace = composer.prepare(&source, "opl", None).unwrap();
    assert_eq!(
        trace.output_vfs.find_file("CD/Game.iso").unwrap().size,
        8192
    );
    drop(trace);
    settle(&bundle);
}

#[path = "../support/dvd_chd.rs"]
mod dvd_chd;

#[test]
fn collection_publishes_more_chd_views_than_export_slots() {
    use retromount::input::directory_source::DirectoryInputSource;
    let _guard = PROCESS_TEST.lock().unwrap();
    let tmp = TempDir::new().unwrap();
    let bytes = dvd_chd::dvd_chd_fixture();
    for n in 0..129 {
        fs::write(tmp.path().join(format!("Game{n:03}.chd")), &bytes).unwrap();
    }
    let trace = Composer::default()
        .prepare(&DirectoryInputSource::new(tmp.path()), "opl", None)
        .unwrap();
    let usage = host_usage();
    assert_eq!(
        (usage.exports, usage.leases, usage.management_slots),
        (0, 0, 1)
    );
    for n in 0..129 {
        let file = trace
            .output_vfs
            .find_file(&format!("DVD/Game{n:03}.iso"))
            .unwrap();
        let mut reader = open_vfs_file(file).unwrap();
        let mut tail = [0; 4];
        assert_eq!(
            reader
                .read_at(dvd_chd::LOGICAL_SIZE as u64 - 2, &mut tail)
                .unwrap(),
            2
        );
        assert_eq!(tail[..2], bytes[bytes.len() - 2..]);
    }
    drop(trace);
    settle_resources();
}

#[test]
fn raw_cd_collection_publishes_129_logical_views_without_open_exports() {
    use retromount::input::directory_source::DirectoryInputSource;
    let _guard = PROCESS_TEST.lock().unwrap();
    let tmp = TempDir::new().unwrap();
    let bytes = crate::cd_chd::cd_image(&[b"TRACK:1 TYPE:MODE2_RAW FRAMES:4".to_vec()], false);
    for n in 0..129 {
        fs::write(tmp.path().join(format!("Data{n:03}.chd")), &bytes).unwrap();
    }
    let start = Instant::now();
    let trace = Composer::default()
        .prepare(&DirectoryInputSource::new(tmp.path()), "opl", None)
        .unwrap();
    let usage = host_usage();
    eprintln!(
        "129 raw CD projections prepared in {:?}, exports {}, leases {}, generations {}",
        start.elapsed(),
        usage.exports,
        usage.leases,
        usage.management_slots
    );
    assert_eq!(
        (usage.exports, usage.leases, usage.management_slots),
        (0, 0, 1)
    );
    for n in 0..129 {
        let file = trace
            .output_vfs
            .find_file(&format!("CD/Data{n:03}.iso"))
            .unwrap();
        assert_eq!(file.size, 8192);
        let mut output = [0; 16];
        assert_eq!(
            open_vfs_file(file)
                .unwrap()
                .read_at(8187, &mut output)
                .unwrap(),
            5
        );
        let end = 7 * 2448 + 24 + 2048;
        assert_eq!(output[..5], bytes[end - 5..end]);
    }
    drop(trace);
    settle_resources();
}

// A dual-layer-sized v5 image. Its first zlib hunk expands to 32 KiB of 'A'.
// The Huffman map represents the other 260735 hunks as references to hunk zero.
fn compressed_v5() -> Vec<u8> {
    let compressed = [
        237, 193, 129, 0, 0, 0, 0, 128, 32, 182, 253, 165, 22, 169, 10, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 24,
    ];
    let count = 260736;
    let logical = count as u64 * 32768 - 2048;
    let mut bytes = dvd_chd::dvd_chd_fixture();
    bytes.truncate(124);
    bytes[16..20].copy_from_slice(b"zlib");
    bytes[32..40].copy_from_slice(&logical.to_be_bytes());
    let metadata = 124 + compressed.len() as u64;
    bytes[40..48].copy_from_slice(&(metadata + 16).to_be_bytes());
    bytes[48..56].copy_from_slice(&metadata.to_be_bytes());
    bytes[56..60].copy_from_slice(&32768_u32.to_be_bytes());
    bytes.extend(compressed);
    bytes.extend(*b"DVD ");
    bytes.extend([0; 12]);
    bytes.extend(((8 + count / 2 + 3) as u32).to_be_bytes());
    bytes.extend([0, 0, 0, 0, 0, 124, 0xb8, 0x6c, 8, 0, 0, 0]); // first compressed offset, map CRC, field widths
    bytes.extend([0x44; 8]); // all sixteen Huffman symbols have four bits
    bytes.push(0x05);
    bytes.resize(bytes.len() + count / 2 - 1, 0x55);
    bytes.extend([compressed.len() as u8, 0xb9, 0x15]); // packed length and uncompressed CRC16
    bytes
}

#[test]
fn large_v5_compressed_map_and_high_offsets_use_bounded_reader_state() {
    let _guard = PROCESS_TEST.lock().unwrap();
    let tmp = TempDir::new().unwrap();
    let path = tmp.path().join("Large.chd");
    fs::write(&path, compressed_v5()).unwrap();
    let start = Instant::now();
    let trace = Composer::default()
        .prepare(&FileInputSource::new(&path), "opl", None)
        .unwrap();
    let prepared = start.elapsed();
    let file = trace.output_vfs.find_file("DVD/Large.iso").unwrap();
    assert_eq!(file.size, 8_543_795_200);
    let mut readers = [open_vfs_file(file).unwrap(), open_vfs_file(file).unwrap()];
    let start = Instant::now();
    for (reader, offset, count) in [
        (0, 1_u64 << 32, 17),
        (1, (1_u64 << 32) - 7, 17),
        (0, file.size - 9, 9),
    ] {
        let mut buf = [0; 17];
        assert_eq!(readers[reader].read_at(offset, &mut buf).unwrap(), count);
        assert_eq!(buf[..count], vec![b'A'; count]);
    }
    eprintln!("v5 logical bytes {} encoded bytes {} preparation {:?} two first reads and cached tail {:?}",file.size,fs::metadata(path).unwrap().len(),prepared,start.elapsed());
    drop((readers, trace));
    settle_resources();
}

#[test]
fn cancelling_real_inspection_initialization_and_compressed_hunk_reads_settles() {
    use retromount::core::{
        input_content::{InputAccess, InputContent},
        reader::Reader,
        reader_handle::ReaderHandle,
    };
    use std::{
        io,
        sync::{
            atomic::{AtomicU64, Ordering},
            mpsc, Arc, Mutex,
        },
    };

    struct Gated {
        bytes: Arc<Vec<u8>>,
        at: Arc<AtomicU64>,
        entered: mpsc::SyncSender<()>,
        resume: Arc<Mutex<mpsc::Receiver<()>>>,
    }
    impl Reader for Gated {
        fn len(&self) -> u64 {
            self.bytes.len() as u64
        }
        fn read_at(&mut self, offset: u64, out: &mut [u8]) -> io::Result<usize> {
            if self
                .at
                .compare_exchange(offset, u64::MAX, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
            {
                self.entered.send(()).unwrap();
                self.resume
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(5))
                    .unwrap();
            }
            let start = offset.min(self.len()) as usize;
            let limit = if out.len() < 512 { 7 } else { 4093 };
            let n = (self.bytes.len() - start).min(out.len()).min(limit);
            out[..n].copy_from_slice(&self.bytes[start..start + n]);
            Ok(n)
        }
    }
    let _guard = PROCESS_TEST.lock().unwrap();
    let tmp = TempDir::new().unwrap();
    let path = tmp.path().join("Scoped.chd");
    // This path supplies only namespace identity. All bytes come from the admitted reader.
    fs::write(&path, b"locator decoy").unwrap();
    for (inspection, offset) in [(true, 16), (false, 16), (false, 124)] {
        let (entered, ready) = mpsc::sync_channel(1);
        let (proceed, resume) = mpsc::sync_channel(1);
        let resume = Arc::new(Mutex::new(resume));
        let at = Arc::new(AtomicU64::new(u64::MAX));
        let gate = at.clone();
        let bytes = Arc::new(compressed_v5());
        let len = bytes.len() as u64;
        let handle = ReaderHandle::new("private fixture", move || {
            Ok(Box::new(Gated {
                bytes: bytes.clone(),
                at: gate.clone(),
                entered: entered.clone(),
                resume: resume.clone(),
            }))
        });
        let mut object = FileInputSource::new(&path).enumerate().unwrap().remove(0);
        object.content = InputContent::new(len, InputAccess::RandomAccess, handle);
        let decode = || ChdDiscDecoder.decode(&object, &InputIdentity::ChdDisc);
        let mut reader = if inspection {
            None
        } else {
            let DecodedContent::Disc(d) = decode().unwrap().remove(0) else {
                panic!()
            };
            Some(d.logical_disc.unwrap().content.open().unwrap())
        };
        at.store(offset, Ordering::SeqCst);
        let cancel = Cancellation::default();
        thread::scope(|scope| {
            let task = scope.spawn(|| {
                cancel.scope(|| {
                    if let Some(r) = reader.as_mut() {
                        r.read_at(1, &mut [0; 2]).map(|_| ())
                    } else {
                        decode().map(|_| ())
                    }
                })
            });
            ready.recv_timeout(Duration::from_secs(5)).unwrap();
            cancel.cancel();
            assert!(host_usage().slots > 0);
            proceed.send(()).unwrap();
            assert!(task.join().unwrap().is_err());
        });
        drop((reader, object));
        settle_resources();
    }
}

#[test]
fn competing_chd_contract_must_match_identity_major_and_runtime() {
    let _guard = PROCESS_TEST.lock().unwrap();
    let tmp = TempDir::new().unwrap();
    let (mut composer, source, bundle) = setup(tmp.path(), "serve-log");
    let file = bundle.join("fixture-intake-operations");
    let ops: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    for (pointer, value) in [
        ("/0/signature/input/format/id", json!("retromount.iso")),
        ("/0/signature/input/format/major", json!(2)),
        ("/0/signature/semantic_major", json!(2)),
        (
            "/0/signature/requires",
            json!(["decode_chd", "brokered_reads"]),
        ),
        (
            "/0/signature/requires",
            json!(["decode_chd", "brokered_reads", "chd_projection"]),
        ),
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
            error.contains("retromount.chd@1") && error.contains("UnsatisfiedPin"),
            "{error}"
        );
        settle_resources();
        assert!(
            launches(&bundle).is_empty(),
            "ineligible descriptor launched"
        );
    }
    fs::write(&file, ops.to_string()).unwrap();
    edit(&bundle, |d| d["provider"]["operations"] = ops);
    for case in ["no-chd-raw-logical", "no-read-validated-raw"] {
        fs::write(bundle.join("fixture-case"), case).unwrap();
        let err = composer
            .prepare(&source, "opl", None)
            .unwrap_err()
            .to_string();
        assert!(err.contains("UnsatisfiedPin") && err.contains(OP), "{err}");
        settle(&bundle);
    }
    fs::write(bundle.join("fixture-case"), "serve-log").unwrap();
    composer.providers.decoder_pins.clear();
    composer
        .providers
        .preferred_decoders
        .insert("chd".into(), "example.chd".into());
    let trace = composer.prepare(&source, "opl", None).unwrap();
    assert_eq!(
        trace.output_vfs.find_file("DVD/Game.iso").unwrap().size,
        4096
    );
    drop(trace);
    settle(&bundle);
}

#[test]
fn real_provider_rejects_allocation_headers_and_unsupported_cd_metadata() {
    let _guard = PROCESS_TEST.lock().unwrap();
    let tmp = TempDir::new().unwrap();
    let path = tmp.path().join("Image.chd");
    let source = FileInputSource::new(&path);
    let fail = |bytes: Vec<u8>, reason: &str| {
        fs::write(&path, bytes).unwrap();
        let error = Composer::default()
            .prepare(&source, "duckstation", None)
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("retromount.chd-decoder/disc") && error.contains(reason),
            "{error}"
        );
        settle_resources();
    };
    for (at, field) in [
        (32, u64::MAX.to_be_bytes().to_vec()),
        (56, (1048577_u32).to_be_bytes().to_vec()),
        (56, 1_u32.to_be_bytes().to_vec()),
        (40, u64::MAX.to_be_bytes().to_vec()),
        (48, u64::MAX.to_be_bytes().to_vec()),
        (60, 0_u32.to_be_bytes().to_vec()),
    ] {
        let mut bytes = compressed_v5();
        bytes[at..at + field.len()].copy_from_slice(&field);
        fail(bytes, "invalid header, map or metadata");
    }
    // The v4/v5 reader historically parses CD metadata even when DVD wins.
    let mut mixed = dvd_chd::dvd_chd_fixture();
    let metadata = u64::from_be_bytes(mixed[48..56].try_into().unwrap()) as usize;
    let extra = mixed.len() as u64;
    mixed[metadata + 8..metadata + 16].copy_from_slice(&extra.to_be_bytes());
    mixed.extend(*b"CHT2");
    mixed.extend(3_u32.to_be_bytes());
    mixed.extend([0; 8]);
    mixed.extend(*b"bad");
    fail(mixed, "malformed CHD CD metadata");
    for (kind, sub, postgap, reason) in [
        ("MODE1", "NONE", 1, "postgap"),
        ("MODE2", "NONE", 0, "track type"),
        ("AUDIO", "Q", 0, "subchannel type"),
    ] {
        let tracks = [
            format!("TRACK:1 TYPE:{kind} SUBTYPE:{sub} FRAMES:4 POSTGAP:{postgap}").into_bytes(),
            b"TRACK:2 TYPE:AUDIO FRAMES:4".to_vec(),
        ];
        fail(crate::cd_chd::two_track_image(&tracks, false), reason);
    }
}

#[test]
fn both_chd_representations_follow_their_admitted_backing() {
    let _guard = PROCESS_TEST.lock().unwrap();
    let tmp = TempDir::new().unwrap();
    let path = tmp.path().join("Shared.chd");
    let bytes = dvd_chd::dvd_chd_fixture();
    fs::write(&path, &bytes).unwrap();
    let source = FileInputSource::new(&path);
    let object = source.enumerate().unwrap().remove(0);
    let DecodedContent::Disc(disc) = ChdDiscDecoder
        .decode(&object, &InputIdentity::ChdDisc)
        .unwrap()
        .remove(0)
    else {
        panic!()
    };
    let original = disc.native_chd.as_ref().unwrap().content();
    let projection = &disc.logical_disc.as_ref().unwrap().content;
    let mut logical = projection.open().unwrap();
    let mut encoded = original.open().unwrap();
    assert_eq!(logical.read_at(1, &mut [0; 5]).unwrap(), 5);
    assert_eq!(encoded.read_at(1, &mut [0; 5]).unwrap(), 5);
    #[cfg(target_os = "linux")]
    {
        // Only signal a verified direct child of this isolated test process.
        let mut decoders = std::collections::BTreeSet::new();
        for task in fs::read_dir("/proc/self/task").unwrap().flatten() {
            for pid in fs::read_to_string(task.path().join("children"))
                .unwrap_or_default()
                .split_whitespace()
            {
                if fs::read_link(format!("/proc/{pid}/exe"))
                    .is_ok_and(|exe| exe.ends_with("retromount-chd-decoder-provider"))
                {
                    decoders.insert(pid.parse::<u32>().unwrap());
                }
            }
        }
        assert_eq!(decoders.len(), 1);
        let pid = decoders.first().unwrap().to_string();
        assert!(Command::new("kill")
            .args(["-KILL", &pid])
            .status()
            .unwrap()
            .success());
        assert!(logical.read_at(1, &mut [0; 5]).is_err());
        let mut all = Vec::new();
        ReaderCursor::new(original.open().unwrap())
            .read_to_end(&mut all)
            .unwrap();
        assert_eq!(all, bytes);
    }
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(64)
        .unwrap();
    assert!(encoded.read_at(1, &mut [0; 5]).is_err());
    assert!(logical.read_at(1, &mut [0; 5]).is_err());
    assert!(original.open().is_err() && projection.open().is_err());
    drop((logical, encoded, disc, object));
    settle_resources();
}
