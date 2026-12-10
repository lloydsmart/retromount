//! Synthetic roles share only short-lived registry locks. Waiting for an
//! upstream reply occupies the decoder's worker, leaving stdin dispatch free.
mod optical;
use retromount_protocol::native::{
    serving::{
        invalid, Frame, Header, Kind, Mode, Reply, Request, Upstream, HEADER, MAX_DEPENDENCIES,
        MAX_READ,
    },
    Limits, Operation, Role,
};
use std::collections::HashMap;
use std::fs::OpenOptions;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    mpsc::{self, SyncSender},
    Arc, Mutex,
};
use std::{thread, time::Duration};

// Test installations can describe a small table of slices in the offered archive.
fn fixture_members(
    bundle: &Path,
) -> io::Result<Vec<retromount_protocol::native::container::Member>> {
    Ok(serde_json::from_slice(&std::fs::read(
        bundle.join("fixture-members"),
    )?)?)
}

#[derive(Clone, Copy)]
struct Export {
    length: u64,
    mode: Mode,
    upstream: Option<u8>,
}
struct Lease {
    export: u64,
    mode: Mode,
    next: u64,
    reads: u64,
}
struct Active {
    cancel: Arc<AtomicBool>,
    callback: Option<(u32, u32, SyncSender<Frame>)>,
}
#[derive(Default)]
struct State {
    exports: HashMap<u64, Export>,
    leases: HashMap<u64, Lease>,
    active: HashMap<u64, Active>,
}
struct Peer {
    generation: u64,
    case: String,
    trace_events: AtomicUsize,
    bundle: PathBuf,
    operations: Vec<Operation>,
    output: SyncSender<Frame>,
    state: Mutex<State>,
}
impl Peer {
    fn mark(&self, event: &str, id: u64) -> io::Result<()> {
        if self.case.is_empty()
            || self
                .trace_events
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                    (n < 8192).then_some(n + 1)
                })
                .is_err()
        {
            return Ok(());
        }
        let mut out = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.bundle.join("events"))?;
        out.write_all(format!("{event} {id}\n").as_bytes())
    }
    fn wait(&self, event: &str, id: u64, cancel: &AtomicBool) -> io::Result<()> {
        self.mark(event, id)?;
        let gate = format!("gate-{event}");
        if self.case == gate
            || self.case == format!("hang-{event}")
            || self.case == format!("cancel-{event}")
        {
            while !self.bundle.join("proceed").exists() {
                if self.case.starts_with("cancel-") && cancel.load(Ordering::Acquire) {
                    return Err(invalid());
                }
                thread::sleep(Duration::from_millis(1));
            }
        }
        Ok(())
    }
    // The gate controller releases roots before, and source replies after,
    // nested dispatch. No provider registry lock is held at either barrier.
    fn barrier(&self, event: &str, value: u64, release: &str) -> io::Result<()> {
        self.mark(event, value)?;
        let path = self.bundle.join(release);
        while !path.exists() {
            thread::sleep(Duration::from_millis(1));
        }
        Ok(())
    }
    fn send(&self, kind: Kind, id: u64, child: u32, body: Vec<u8>) -> io::Result<()> {
        self.output
            .try_send(Frame::new(kind, self.generation, id, child, body))
            .map_err(|_| invalid())
    }
    fn projection_lease(&self, id: u64, length: u64, cancel: &AtomicBool) -> io::Result<()> {
        if self.case == "exit-projection" {
            std::process::exit(17);
        }
        let mut state = self.state.lock().unwrap();
        state.exports.insert(
            id,
            Export {
                length,
                mode: Mode::RandomAccess,
                upstream: Some(0),
            },
        );
        state.leases.insert(
            id,
            Lease {
                export: id,
                mode: Mode::RandomAccess,
                next: 0,
                reads: 0,
            },
        );
        drop(state);
        self.wait("projection", id, cancel)
    }
    fn work(&self, id: u64, request: Request, cancel: &AtomicBool) -> io::Result<(Kind, Vec<u8>)> {
        let reply = match request {
            Request::Optical { action } => return self.optical(id, action, cancel),
            Request::OpenChdProjection { projection, .. } => {
                let length = projection.length().ok_or_else(invalid)?;
                self.projection_lease(id, length, cancel)?;
                Reply::ChdProjectionOpened {
                    projection: match projection {
                        _ if self.case == "projection-geometry" => {
                            retromount_protocol::native::optical::ChdProjection::Dvd { sectors: 7 }
                        }
                        retromount_protocol::native::optical::ChdProjection::RawLogical {
                            frame,
                            sectors,
                            mode,
                        } if self.case == "shift-logical-frame" => {
                            retromount_protocol::native::optical::ChdProjection::RawLogical {
                                frame: frame + 1,
                                sectors,
                                mode,
                            }
                        }
                        other => other,
                    },
                    dependency: u8::from(self.case == "projection-dependency"),
                    length: length + u64::from(self.case == "projection-length"),
                }
            }
            Request::OpenProjection { projection, .. } => {
                let length = projection.playable * 2048;
                self.projection_lease(id, length, cancel)?;
                Reply::ProjectionOpened {
                    projection,
                    dependency: u8::from(self.case == "projection-dependency"),
                    length,
                }
            }
            Request::Identify {
                operation, prefix, ..
            } => {
                use retromount_protocol::native::contracts::{Product, View};
                self.wait("identify", id, cancel)?;
                if self.case == "exit-identify" {
                    std::process::exit(17);
                }
                if self.case == "fail-identify" {
                    return Err(invalid());
                }
                if self.case == "callback-identify" {
                    self.send(
                        Kind::Upstream,
                        id,
                        1,
                        serde_json::to_vec(&Upstream {
                            dependency: 0,
                            offset: 0,
                            count: 1,
                        })?,
                    )?;
                }
                let op = self
                    .operations
                    .iter()
                    .find(|op| op.id == operation)
                    .ok_or_else(invalid)?;
                let Product::Semantic {
                    view: View::Identified { format },
                } = &op.signature.output
                else {
                    return Err(invalid());
                };
                // The staged removal gate pins the synthetic observation independently
                // of the decoder inventory, including when testing a missing decoder.
                let canned = if self.case == "file" {
                    Some(serde_json::from_slice::<serde_json::Value>(
                        &std::fs::read(self.bundle.join("fixture-observation"))?,
                    )?)
                } else {
                    None
                };
                if self.case == "nonmatch"
                    || canned.as_ref().map_or(prefix != b"H1INPUT!", |obs| {
                        obs["identity"] != serde_json::json!(format)
                    })
                {
                    Reply::Nonmatch
                } else {
                    let mut observation = canned.unwrap_or_else(|| serde_json::json!({"identity":format,"strength":"structural","observation":"fixture header"}));
                    match self.case.as_str() {
                        "hint" => observation["strength"] = "hint".into(),
                        "bad-strength" => observation["strength"] = "certain".into(),
                        "wrong-major" => observation["identity"]["major"] = 2.into(),
                        "foreign-identity" => {
                            observation["identity"]["id"] = "retromount.iso".into()
                        }
                        "forged" => observation["source"] = "other.provider/check".into(),
                        "oversize" => observation["observation"] = "x".repeat(257).into(),
                        "many" => observation = serde_json::json!(vec![observation; 40]),
                        _ => (),
                    }
                    return Ok((
                        Kind::Reply,
                        serde_json::to_vec(
                            &serde_json::json!({"result":"recognized","evidence":observation}),
                        )?,
                    ));
                }
            }
            Request::DecodeCookedDisc {
                media,
                name,
                original,
                ..
            } => {
                use retromount_protocol::native::intake::DiscMedia;
                use serde_json::json;
                self.wait("cooked", id, cancel)?;
                if self.case == "exit-cooked" {
                    std::process::exit(17);
                }
                if self.case == "fail-cooked" {
                    return Err(invalid());
                }
                if self.case == "reply-cooked" {
                    return Ok((
                        Kind::Reply,
                        std::fs::read(self.bundle.join("cooked-reply"))?,
                    ));
                }
                let sectors = original.length / 2048;
                let track = (media == DiscMedia::Cd).then(|| json!({"number":1,"sector_format":"mode1_2048","sector_count":sectors,"index":[1,0]}));
                let disc = json!({"id":name,"title":"Independent","disc_number":1,"media":media,
                    "sector_size":2048,"sector_count":sectors,"track":track,
                    "backing":{"offer":0,"offset":0,"length":original.length,"mode":original.mode}});
                return Ok((
                    Kind::Reply,
                    serde_json::to_vec(&json!({"result":"decoded_cooked_disc","disc":disc}))?,
                ));
            }
            Request::DecodeOriginal {
                original,
                product,
                name,
                ..
            } => {
                use retromount_protocol::native::intake::{BasicKind, OriginalSlice};
                self.wait("decode", id, cancel)?;
                if self.case == "exit-decode" {
                    std::process::exit(17);
                }
                if self.case == "fail-decode" {
                    return Err(invalid());
                }
                let mut backing = OriginalSlice {
                    offer: 0,
                    offset: 0,
                    length: original.length,
                    mode: original.mode,
                };
                match self.case.as_str() {
                    "foreign-offer" => backing.offer = 1,
                    "short" => backing.length -= 1,
                    "long" => backing.length += 1,
                    "offset" => backing.offset = 1,
                    "access" => backing.mode = Mode::Sequential,
                    _ => (),
                }
                Reply::DecodedOriginal {
                    backing,
                    product: if self.case == "product" {
                        BasicKind::Text
                    } else {
                        product
                    },
                    id: name,
                }
            }
            Request::BindArchive { operation, archive } => {
                if !self
                    .operations
                    .iter()
                    .any(|op| op.id == operation && op.role == Role::Container)
                {
                    return Err(invalid());
                }
                self.wait("archive", id, cancel)?;
                if self.case == "exit-archive" {
                    std::process::exit(17);
                }
                if self.case == "ungranted-archive" {
                    let (send, recv) = mpsc::sync_channel(1);
                    self.state
                        .lock()
                        .unwrap()
                        .active
                        .get_mut(&id)
                        .unwrap()
                        .callback = Some((1, 1, send));
                    self.send(
                        Kind::Upstream,
                        id,
                        1,
                        serde_json::to_vec(&Upstream {
                            dependency: 1,
                            offset: 0,
                            count: 1,
                        })?,
                    )?;
                    if recv.recv().map_err(|_| invalid())?.header.kind != Kind::UpstreamFailed {
                        return Err(invalid());
                    }
                }
                self.state.lock().unwrap().exports.insert(
                    id,
                    Export {
                        length: archive.length,
                        mode: Mode::Replay,
                        upstream: Some(0),
                    },
                );
                if matches!(
                    self.case.as_str(),
                    "missing-dependency" | "duplicate-dependency"
                ) {
                    let extra = if self.case == "duplicate-dependency" {
                        r#","dependency":0,"dependency":0"#
                    } else {
                        ""
                    };
                    return Ok((
                        Kind::Reply,
                        format!(
                            r#"{{"result":"archive_bound","namespace":{id},"total":1{extra}}}"#
                        )
                        .into_bytes(),
                    ));
                }
                Reply::ArchiveBound {
                    namespace: id + u64::from(self.case == "foreign-archive"),
                    total: if self.case == "members" {
                        fixture_members(&self.bundle)?.len() as u32
                    } else {
                        1
                    },
                    dependency: u8::from(self.case == "foreign-dependency"),
                }
            }
            Request::ArchivePage {
                namespace,
                offset,
                query,
            } => {
                use retromount_protocol::native::container::{Backing, Member, Page, Query};
                self.wait("archive-page", id, cancel)?;
                if self.case == "exit-archive-page" {
                    std::process::exit(17);
                }
                let length = self
                    .state
                    .lock()
                    .unwrap()
                    .exports
                    .get(&namespace)
                    .ok_or_else(invalid)?
                    .length;
                if self.case == "members" {
                    use retromount_protocol::native::container::lookup_key;
                    let mut entries = fixture_members(&self.bundle)?;
                    match query {
                        Query::All => (),
                        Query::Resolve { from, reference } => {
                            let source = entries.get(from as usize).ok_or_else(invalid)?;
                            let parent = source.key.rsplit_once('/').map_or("", |(p, _)| p);
                            let key = lookup_key(parent, &reference)?;
                            entries.retain(|m| m.key == key);
                        }
                        Query::Siblings { from } => {
                            let source = entries.get(from as usize).ok_or_else(invalid)?;
                            let parent = Path::new(&source.key).parent().map(Path::to_owned);
                            entries.retain(|m| Path::new(&m.key).parent() == parent.as_deref());
                        }
                    }
                    if offset != 0 || entries.len() > retromount_protocol::native::source::MAX_PAGE
                    {
                        return Err(invalid());
                    }
                    let page = Page {
                        namespace,
                        offset,
                        total: entries.len() as u32,
                        next: None,
                        entries,
                    };
                    return Ok((
                        Kind::Reply,
                        serde_json::to_vec(&Reply::ArchivePage { page })?,
                    ));
                }
                let cue = self.case.contains("lease") || self.case == "changed-lookup";
                let name = if cue { "disc.cue" } else { "sample.txt" };
                let mut member = Member {
                    id: 0,
                    decoded: name.into(),
                    key: name.into(),
                    length,
                    mode: Mode::Replay,
                    dependency: 0,
                    backing: Backing::Reader {},
                };
                match self.case.as_str() {
                    "foreign-member" => member.id = 1,
                    "foreign-member-dependency" => member.dependency = 1,
                    "bad-key" => member.key = "../other".into(),
                    "bad-mode" => member.mode = Mode::RandomAccess,
                    "oversized-member" => member.decoded = "x".repeat(65536),
                    "slice-overflow" | "slice-past-end" => {
                        member.mode = Mode::RandomAccess;
                        member.backing = Backing::Slice {
                            offset: if self.case == "slice-overflow" {
                                u64::MAX
                            } else {
                                1
                            },
                        };
                    }
                    "changed-lookup" if matches!(query, Query::Resolve { .. }) => {
                        member.length += 1
                    }
                    _ => (),
                }
                let mut page = Page {
                    namespace,
                    offset,
                    total: 1,
                    next: None,
                    entries: vec![member],
                };
                match self.case.as_str() {
                    "page-namespace" => page.namespace += 1,
                    "stale-page" => page.offset += 1,
                    "missing-member" => page.entries.clear(),
                    "no-progress" => {
                        page.entries.clear();
                        page.next = Some(0);
                    }
                    "duplicate-id" => page.entries.push(page.entries[0].clone()),
                    "excess-page" => page.entries.resize(65, page.entries[0].clone()),
                    _ => (),
                }
                Reply::ArchivePage { page }
            }
            Request::OpenMember {
                namespace,
                member,
                mode,
            } => {
                self.wait("member-lease", id, cancel)?;
                if self.case == "exit-lease" {
                    std::process::exit(17);
                }
                let mut state = self.state.lock().unwrap();
                let length = state.exports.get(&namespace).ok_or_else(invalid)?.length;
                state.leases.insert(
                    id,
                    Lease {
                        export: namespace,
                        mode,
                        next: 0,
                        reads: 0,
                    },
                );
                Reply::MemberOpened {
                    namespace,
                    member: member + u32::from(self.case == "foreign-lease-member"),
                    length: length + u64::from(self.case == "wrong-lease-length"),
                    mode,
                }
            }
            Request::Namespace {
                operation,
                namespace,
                query,
            } => {
                use retromount_protocol::native::source::{Cursor, Entry, NativePath, Page, Query};
                if !self.operations.iter().any(|op| {
                    op.id == operation
                        && op
                            .signature
                            .requires
                            .contains(&retromount_protocol::native::RuntimeOp::FilesystemNamespace)
                }) {
                    return Err(invalid());
                }
                let (root, member) = match query {
                    Query::Enumerate { root, selected } => (
                        root,
                        selected.unwrap_or_else(|| NativePath::encode(Path::new("sample.dat"))),
                    ),
                    Query::Continue { .. } => {
                        self.wait("continuation", id, cancel)?;
                        return Err(invalid());
                    }
                    _ => {
                        self.mark("lookup", id)?;
                        if self.case == "exit-lookup" {
                            std::process::exit(17);
                        }
                        return Err(invalid());
                    }
                };
                self.mark("enumerate", id)?;
                let mut page = Page {
                    namespace,
                    next: None,
                    entries: vec![Entry {
                        member,
                        backing: Some(retromount_protocol::native::serving::Offer {
                            length: if self.case == "exit-lookup" {
                                b"FILE \"x.bin\" BINARY\n TRACK 01 MODE1/2048\n INDEX 01 00:00:00\n"
                                    .len() as u64
                            } else {
                                9
                            },
                            mode: Mode::RandomAccess,
                        }),
                    }],
                };
                let entry = &mut page.entries[0];
                match self.case.as_str() {
                    "foreign-namespace" => page.namespace += 1,
                    "parent-member" => entry.member = NativePath::encode(Path::new("../outside")),
                    // Even an existing file under the root must use a relative key.
                    "absolute-member" => {
                        entry.member = NativePath::encode(&root.decode()?.join("sample.dat"))
                    }
                    "symlink-escape" => {
                        entry.member = NativePath::encode(Path::new("outside-link.dat"))
                    }
                    "wrong-member" => entry.member = NativePath::encode(Path::new("other.dat")),
                    "missing-backing" => entry.backing = None,
                    "wrong-length" => entry.backing.as_mut().unwrap().length += 1,
                    "wrong-access" => entry.backing.as_mut().unwrap().mode = Mode::Replay,
                    "duplicate-member" => page.entries.push(page.entries[0].clone()),
                    "too-many-members" => {
                        let backing = entry.backing.clone();
                        page.entries = (0..65)
                            .map(|i| Entry {
                                member: NativePath::encode(Path::new(&format!("entry-{i:02}.dat"))),
                                backing: backing.clone(),
                            })
                            .collect();
                    }
                    "bad-cursor" => {
                        page.next = Some(Cursor {
                            first: id + 1,
                            offset: 1,
                        })
                    }
                    "stale-offset" => {
                        page.next = Some(Cursor {
                            first: id,
                            offset: 0,
                        })
                    }
                    "empty-page" => {
                        page.entries.clear();
                        page.next = Some(Cursor {
                            first: id,
                            offset: 0,
                        });
                    }
                    "cancel-continuation" => {
                        page.next = Some(Cursor {
                            first: id,
                            offset: 1,
                        })
                    }
                    "exit-enumeration" => std::process::exit(17),
                    _ => {}
                }
                Reply::SourcePage { page }
            }
            Request::Render { artifact } => {
                self.wait("render", id, cancel)?;
                if self.case == "exit-render" {
                    std::process::exit(17);
                }
                let reply = super::artifact::render(&artifact, &self.operations, &self.case)?;
                self.mark(&format!("rendered:{}", artifact.operation), id)?;
                reply
            }
            Request::Export {
                operation,
                maximum,
                mode,
                offers,
            } => {
                self.wait("export", id, cancel)?;
                if offers.len() > MAX_DEPENDENCIES {
                    return Err(invalid());
                }
                let op = self
                    .operations
                    .iter()
                    .find(|op| op.id == operation)
                    .ok_or_else(invalid)?;
                if !op
                    .signature
                    .requires
                    .contains(&retromount_protocol::native::RuntimeOp::BrokeredReads)
                {
                    return Err(invalid());
                }
                let (length, mode, upstream) = match op.role {
                    Role::Source => (maximum, mode, None),
                    Role::Decoder | Role::Encoder => {
                        let d = offers.first().ok_or_else(invalid)?;
                        (maximum.min(d.length), mode.min(d.mode), Some(0))
                    }
                    _ => return Err(invalid()),
                };
                let mode = if self.case == "sequential-export" && op.role == Role::Encoder {
                    Mode::Sequential
                } else {
                    mode
                };
                let mut state = self.state.lock().unwrap();
                if state.exports.len() >= 128
                    || state
                        .exports
                        .insert(
                            id,
                            Export {
                                length,
                                mode,
                                upstream,
                            },
                        )
                        .is_some()
                {
                    return Err(invalid());
                }
                let dependencies = match self.case.as_str() {
                    "foreign-export" => vec![254],
                    "cycle-export" => vec![255],
                    "duplicate-export" => vec![0, 0],
                    _ => upstream.into_iter().collect(),
                };
                Reply::Exported {
                    length,
                    mode,
                    dependencies,
                }
            }
            Request::Open { export, mode } => {
                self.wait("open", id, cancel)?;
                let mut state = self.state.lock().unwrap();
                if mode > state.exports.get(&export).ok_or_else(invalid)?.mode
                    || state.leases.len() >= 256
                {
                    return Err(invalid());
                }
                state.leases.insert(
                    id,
                    Lease {
                        export,
                        mode,
                        next: 0,
                        reads: 0,
                    },
                );
                Reply::Opened
            }
            Request::Read {
                lease,
                offset,
                count,
            } => {
                if self.case == "cancel-logical-read" {
                    self.wait("logical-read", id, cancel)?;
                }
                if self.case == "short-logical-read" {
                    return Ok((Kind::Bytes, vec![7]));
                }
                if self.case == "wrong-sector-error" {
                    return Ok((
                        Kind::Reply,
                        serde_json::to_vec(&Reply::RawSectorError {
                            sector: 999,
                            reason: "fixture".into(),
                        })?,
                    ));
                }
                if self.case == "read-stderr" {
                    for _ in 0..256 {
                        io::stderr().write_all(&[b'r'; 4096])?;
                    }
                }
                if self.case == "exit-read" {
                    std::process::exit(17);
                }
                let (export, reads) = {
                    let state = self.state.lock().unwrap();
                    let l = state.leases.get(&lease).ok_or_else(invalid)?;
                    if l.mode == Mode::Sequential && l.next != offset {
                        return Err(invalid());
                    }
                    (*state.exports.get(&l.export).ok_or_else(invalid)?, l.reads)
                };
                if self.case == "backpressure" && offset == 1 {
                    self.mark("independent", id)?;
                    while !self.bundle.join("answer").exists() {
                        thread::sleep(Duration::from_millis(1));
                    }
                    return Ok((Kind::Bytes, vec![42]));
                }
                if export.upstream.is_none() {
                    self.mark("source-read", id)?;
                    self.wait("read", id, cancel)?;
                }
                if count == 0
                    || count as usize > MAX_READ
                    || offset
                        .checked_add(count.into())
                        .is_none_or(|e| e > export.length)
                {
                    return Err(invalid());
                }
                let mut upstream = export.upstream;
                if upstream.is_some() && reads > 0 && self.case == "gate-callback-free" {
                    self.wait("callback-free", id, cancel)?;
                    upstream = None; // This fixture can generate the same bytes locally.
                }
                let mut data = if let Some(mut dependency) = upstream {
                    if self.case == "gate-chain" {
                        self.barrier("decoder-ready", id, "callbacks")?;
                    }
                    if matches!(
                        self.case.as_str(),
                        "foreign-callback" | "archive-read-foreign"
                    ) {
                        dependency = 247;
                    }
                    let up = Upstream {
                        dependency,
                        offset: if self.case == "archive-read-range" {
                            u64::MAX
                        } else {
                            offset
                        },
                        count: match self.case.as_str() {
                            "archive-read-oversized" => MAX_READ as u32 + 1,
                            "archive-read-zero" => 0,
                            _ => count,
                        },
                    };
                    let (send, recv) = mpsc::sync_channel(1);
                    self.state
                        .lock()
                        .unwrap()
                        .active
                        .get_mut(&id)
                        .unwrap()
                        .callback = Some((1, up.count, send));
                    self.send(Kind::Upstream, id, 1, serde_json::to_vec(&up)?)?;
                    self.mark("upstream", id)?;
                    if self.case == "overlap-callback" {
                        while !self.bundle.join("overlap-now").exists() {
                            thread::sleep(Duration::from_millis(1));
                        }
                        self.send(Kind::Upstream, id, 2, serde_json::to_vec(&up)?)?;
                    }
                    let frame = recv.recv().map_err(|_| invalid())?;
                    match frame.header.kind {
                        Kind::UpstreamBytes => frame.body,
                        Kind::UpstreamFailed
                            if matches!(
                                self.case.as_str(),
                                "archive-read-foreign"
                                    | "archive-read-oversized"
                                    | "archive-read-range"
                                    | "archive-read-zero"
                            ) =>
                        {
                            self.mark("rejected-callback-returning-bytes", id)?;
                            vec![42; count as usize]
                        }
                        Kind::UpstreamFailed if self.case == "gate-failed-callback" => {
                            // Race a successful fallback against the host's terminal error.
                            self.wait("failed-callback", id, cancel)?;
                            vec![0; count as usize]
                        }
                        _ => return Err(invalid()),
                    }
                } else {
                    let n = if matches!(self.case.as_str(), "short" | "short-state") {
                        count.min(7)
                    } else {
                        count
                    };
                    (offset..offset + u64::from(n))
                        .map(|pos| match self.case.as_str() {
                            // Include the high word so truncating the wire offset changes bytes.
                            "offset-bytes" | "short-state" => (pos ^ (pos >> 32)) as u8,
                            _ => pos as u8,
                        })
                        .collect()
                };
                if self.case == "gate-chain" && export.upstream.is_none() {
                    self.barrier("reply-bytes", data.len() as u64, &format!("reply-{offset}"))?;
                }
                if self.case == "stateful" || (self.case == "short-state" && upstream.is_none()) {
                    for b in &mut data {
                        *b = b.wrapping_add(reads as u8);
                    }
                }
                if self.case == "zero" {
                    data.clear();
                }
                if self.case == "oversize-read" {
                    data.push(0);
                }
                let mut state = self.state.lock().unwrap();
                let l = state.leases.get_mut(&lease).ok_or_else(invalid)?;
                l.next = offset.saturating_add(data.len() as u64);
                l.reads += 1;
                return Ok((Kind::Bytes, data));
            }
            _ => return Err(invalid()),
        };
        Ok((Kind::Reply, serde_json::to_vec(&reply)?))
    }
    fn command(self: &Arc<Self>, frame: Frame, limits: Limits) -> io::Result<()> {
        let h = frame.header;
        let id = h.request;
        match h.kind {
            Kind::Cancel => {
                if let Some(a) = self.state.lock().unwrap().active.get(&id) {
                    a.cancel.store(true, Ordering::Release);
                }
                self.mark("cancel", id)
            }
            Kind::UpstreamBytes | Kind::UpstreamFailed => {
                let (_, _, sender) = self
                    .state
                    .lock()
                    .unwrap()
                    .active
                    .get_mut(&id)
                    .and_then(|a| a.callback.take())
                    .ok_or_else(invalid)?;
                sender.try_send(frame).map_err(|_| invalid())
            }
            Kind::Request => {
                let request: Request = serde_json::from_slice(&frame.body)?;
                let mut s = self.state.lock().unwrap();
                match request {
                    Request::ReleaseLease { lease } => {
                        s.leases.remove(&lease).ok_or_else(invalid)?;
                        // Synthetic projection leases own their private backing slot.
                        s.exports.remove(&lease);
                        self.mark("released-lease", lease)?;
                    }
                    Request::ReleaseExport { export } => {
                        if s.leases.values().any(|l| l.export == export) {
                            return Err(invalid());
                        }
                        s.exports.remove(&export).ok_or_else(invalid)?;
                        self.mark("released-export", export)?;
                    }
                    other => {
                        if s.active.len() >= usize::from(limits.in_flight)
                            || s.active.contains_key(&id)
                        {
                            return Err(invalid());
                        }
                        let cancel = Arc::new(AtomicBool::new(false));
                        s.active.insert(
                            id,
                            Active {
                                cancel: cancel.clone(),
                                callback: None,
                            },
                        );
                        drop(s);
                        let peer = self.clone();
                        thread::Builder::new().spawn(move || {
                            let (kind, body) = peer
                                .work(id, other, &cancel)
                                .unwrap_or((Kind::Failed, Vec::new()));
                            let mut s = peer.state.lock().unwrap();
                            s.active.remove(&id);
                            let mut reply = if kind == Kind::Reply
                                && body.len() > limits.control_bytes as usize
                            {
                                Frame::new(Kind::Failed, peer.generation, id, 0, vec![])
                            } else {
                                Frame::new(kind, peer.generation, id, 0, body)
                            };
                            if peer.case == "foreign-source-generation" {
                                reply.header.generation += 1;
                            }
                            if kind == Kind::Bytes {
                                match peer.case.as_str() {
                                    "wrong-generation" => reply.header.generation += 1,
                                    "unknown-request" => reply.header.request += 10000,
                                    "wrong-direction" => reply.header.kind = Kind::UpstreamBytes,
                                    _ => (),
                                }
                            }
                            if peer.output.try_send(reply).is_err() {
                                std::process::exit(18);
                            }
                        })?;
                        return Ok(());
                    }
                }
                self.send(Kind::Reply, id, 0, serde_json::to_vec(&Reply::Released)?)
            }
            _ => Err(invalid()),
        }
    }
}

pub(super) fn run(
    bundle: &Path,
    case: &str,
    limits: Limits,
    generation: u64,
    operations: Vec<Operation>,
) -> io::Result<()> {
    let (output, rx) = mpsc::sync_channel::<Frame>(4 * usize::from(limits.in_flight) + 4);
    let fragment = case == "fragment";
    let truncated = case == "truncated-read";
    thread::Builder::new().spawn(move || {
        let mut out = io::stdout().lock();
        for frame in rx {
            if truncated && frame.header.kind == Kind::Bytes {
                out.write_all(&frame.header.encode())?;
                out.write_all(&frame.body[..1])?;
                out.flush()?;
                std::process::exit(19);
            }
            if fragment {
                let mut bytes = Vec::new();
                frame.write(&mut bytes)?;
                for part in bytes.chunks(3) {
                    out.write_all(part)?;
                    out.flush()?;
                }
            } else {
                frame.write(&mut out)?;
            }
        }
        io::Result::Ok(())
    })?;
    let peer = Arc::new(Peer {
        generation,
        case: case.into(),
        trace_events: AtomicUsize::new(0),
        bundle: bundle.into(),
        operations,
        output,
        state: Mutex::default(),
    });
    let mut input = io::stdin().lock();
    let mut last_request = 0u64;
    loop {
        let mut buf = [0; HEADER];
        if input.read(&mut buf[..1])? == 0 {
            return Ok(());
        }
        input.read_exact(&mut buf[1..])?;
        let h = Header::decode(&buf, generation, limits.control_bytes, true)?;
        if h.kind == Kind::Request {
            if last_request.checked_add(1) != Some(h.request) {
                return Err(invalid());
            }
            last_request = h.request;
        } else if h.request > last_request {
            return Err(invalid());
        }
        if matches!(h.kind, Kind::UpstreamBytes | Kind::UpstreamFailed) {
            let s = peer.state.lock().unwrap();
            let (seq, count, _) = s
                .active
                .get(&h.request)
                .and_then(|a| a.callback.as_ref())
                .ok_or_else(invalid)?;
            if h.child != *seq || h.length > *count {
                return Err(invalid());
            }
        }
        let mut body = vec![0; h.length as usize];
        input.read_exact(&mut body)?;
        let pause = case == "backpressure"
            && h.kind == Kind::Request
            && matches!(
                serde_json::from_slice::<Request>(&body),
                Ok(Request::Read { offset: 0, .. })
            );
        peer.command(Frame { header: h, body }, limits)?;
        if pause {
            while !bundle.join("drain").exists() {
                thread::sleep(Duration::from_millis(1));
            }
        }
    }
}
