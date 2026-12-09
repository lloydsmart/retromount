mod archive;
use archive::Index;
use retromount_protocol::native::{
    read_frame,
    serving::{invalid, Frame, Header, Kind, Mode, Reply, Request, Upstream, HEADER, MAX_READ},
    write_frame, Advertisement, Control, Descriptor, Limits, RuntimeOp, PROTOCOL,
};
use std::{
    collections::HashMap,
    io::{self, Read, Seek, SeekFrom},
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc::{sync_channel, SyncSender},
        Arc, Mutex,
    },
};

struct PendingRead {
    sequence: u32,
    limit: usize,
    reply: SyncSender<Vec<u8>>,
}
struct Call {
    management: bool,
    cancelled: AtomicBool,
    sequence: AtomicU32,
    pending: Mutex<Option<PendingRead>>,
    output: SyncSender<Frame>,
    generation: u64,
    request: u64,
}
impl Call {
    fn check(&self) -> io::Result<()> {
        if self.cancelled.load(Ordering::Acquire) {
            Err(io::Error::other("ZIP request cancelled"))
        } else {
            Ok(())
        }
    }
    fn fetch(&self, offset: u64, count: usize) -> io::Result<Vec<u8>> {
        self.check()?;
        let sequence = self
            .sequence
            .fetch_add(1, Ordering::Relaxed)
            .checked_add(1)
            .ok_or_else(invalid)?;
        let (send, recv) = sync_channel(1);
        *self.pending.lock().unwrap() = Some(PendingRead {
            sequence,
            limit: count,
            reply: send,
        });
        let up = Upstream {
            dependency: 0,
            offset,
            count: count as u32,
        };
        self.output
            .send(Frame::new(
                Kind::Upstream,
                self.generation,
                self.request,
                sequence,
                serde_json::to_vec(&up)?,
            ))
            .map_err(|_| invalid())?;
        let bytes = recv.recv().map_err(|_| invalid())?;
        self.check()?;
        if bytes.is_empty() {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        Ok(bytes)
    }
}

// A bounded window avoids a pipe round trip for each small header field.
// Each operation has its own cursor(s) and one shared callback sequence.
struct Cursor {
    call: Arc<Call>,
    len: u64,
    pos: u64,
    start: u64,
    bytes: Vec<u8>,
}
impl Cursor {
    fn new(call: &Arc<Call>, len: u64) -> Self {
        Self {
            call: call.clone(),
            len,
            pos: 0,
            start: 0,
            bytes: Vec::new(),
        }
    }
}
impl Read for Cursor {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.call.check()?;
        if buf.is_empty() || self.pos >= self.len {
            return Ok(0);
        }
        if self.pos < self.start || self.pos - self.start >= self.bytes.len() as u64 {
            self.start = self.pos;
            self.bytes = self.call.fetch(
                self.start,
                (self.len - self.start).min(MAX_READ as u64) as usize,
            )?;
        }
        let data = &self.bytes[(self.pos - self.start) as usize..];
        let n = buf.len().min(data.len());
        buf[..n].copy_from_slice(&data[..n]);
        self.pos += n as u64;
        Ok(n)
    }
}
impl Seek for Cursor {
    fn seek(&mut self, seek: SeekFrom) -> io::Result<u64> {
        self.pos = match seek {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::Current(n) => self.pos.checked_add_signed(n),
            SeekFrom::End(n) => self.len.checked_add_signed(n),
        }
        .ok_or_else(invalid)?;
        Ok(self.pos)
    }
}
#[derive(Default)]
struct State {
    // A pending parse occupies its index slot before the first callback.
    archives: HashMap<u64, Option<Arc<Index>>>,
    leases: HashMap<u64, (u64, u32)>,
    active: HashMap<u64, Arc<Call>>,
}
fn work(
    state: &Mutex<State>,
    call: &Arc<Call>,
    request: Request,
    ceiling: usize,
) -> io::Result<(Kind, Vec<u8>)> {
    let id = call.request;
    let index = |ns: u64| {
        state
            .lock()
            .unwrap()
            .archives
            .get(&ns)
            .and_then(Clone::clone)
            .ok_or_else(invalid)
    };
    let reply = match request {
        Request::BindArchive { operation, archive }
            if operation == "retromount.zip/namespace" && archive.mode == Mode::RandomAccess =>
        {
            {
                let mut registry = state.lock().unwrap();
                if registry.archives.len() >= 4 {
                    return Err(io::Error::other("ZIP index budget exhausted"));
                }
                registry.archives.insert(id, None);
            }
            let parsed = Index::parse(
                Cursor::new(call, archive.length),
                Cursor::new(call, archive.length),
                archive.length,
            );
            let mut registry = state.lock().unwrap();
            let parsed = parsed.inspect_err(|_| {
                registry.archives.remove(&id);
            })?;
            let total = parsed.entries.len() as u32;
            registry.archives.insert(id, Some(Arc::new(parsed)));
            Reply::ArchiveBound {
                namespace: id,
                total,
                dependency: 0,
            }
        }
        Request::ArchivePage {
            namespace,
            query,
            offset,
        } => Reply::ArchivePage {
            page: index(namespace)?.page(namespace, query, offset, ceiling)?,
        },
        Request::OpenMember {
            namespace,
            member,
            mode,
        } if mode <= Mode::Replay => {
            let archive = index(namespace)?;
            let meta = &archive
                .entries
                .get(member as usize)
                .ok_or_else(invalid)?
                .member;
            if meta.mode != Mode::Replay {
                return Err(invalid());
            }
            let mut registry = state.lock().unwrap();
            if registry.leases.len() >= 256 {
                return Err(io::Error::other("ZIP lease budget exhausted"));
            }
            registry.leases.insert(id, (namespace, member));
            Reply::MemberOpened {
                namespace,
                member,
                length: meta.length,
                mode,
            }
        }
        Request::Read {
            lease,
            offset,
            count,
        } if count as usize <= MAX_READ => {
            let (ns, member) = *state
                .lock()
                .unwrap()
                .leases
                .get(&lease)
                .ok_or_else(invalid)?;
            let archive = index(ns)?;
            return Ok((
                Kind::Bytes,
                archive.read(
                    member,
                    offset,
                    count,
                    Cursor::new(call, archive.archive_len),
                    || call.check(),
                )?,
            ));
        }
        Request::ReleaseLease { lease } => {
            state
                .lock()
                .unwrap()
                .leases
                .remove(&lease)
                .ok_or_else(invalid)?;
            Reply::Released
        }
        Request::ReleaseExport { export } => {
            state
                .lock()
                .unwrap()
                .archives
                .remove(&export)
                .ok_or_else(invalid)?;
            Reply::Released
        }
        _ => return Err(invalid()),
    };
    Ok((Kind::Reply, serde_json::to_vec(&reply)?))
}

fn serve(advertisement: Advertisement) -> io::Result<()> {
    let mut input = io::stdin().lock();
    let Control::Hello {
        generation,
        protocol: PROTOCOL,
        limits,
    } = read_frame(&mut input)?
    else {
        return Err(invalid());
    };
    if generation == 0 {
        return Err(invalid());
    }
    let limits = limits
        .negotiate(advertisement.limits)
        .map_err(io::Error::other)?;
    write_frame(
        &mut io::stdout().lock(),
        &Control::Ready {
            generation,
            protocol: PROTOCOL,
            limits,
            advertisement,
        },
    )?;
    let (output, rx) = sync_channel::<Frame>(4 * usize::from(limits.in_flight) + 4);
    std::thread::spawn(move || {
        let mut out = io::stdout().lock();
        for f in rx {
            if f.write(&mut out).is_err() {
                std::process::exit(1);
            }
        }
    });
    let state = Arc::new(Mutex::new(State::default()));
    let mut previous = 0;
    loop {
        let mut buf = [0; HEADER];
        if input.read(&mut buf[..1])? == 0 {
            return Ok(());
        }
        input.read_exact(&mut buf[1..])?;
        let h = Header::decode(&buf, generation, limits.control_bytes, true)?;
        let mut body = vec![0; h.length as usize];
        input.read_exact(&mut body)?;
        match h.kind {
            Kind::Request if h.request > previous => {
                previous = h.request;
                let request = serde_json::from_slice(&body)?;
                let metadata = matches!(
                    request,
                    Request::BindArchive { .. } | Request::ArchivePage { .. }
                );
                let management = matches!(
                    request,
                    Request::ReleaseExport { .. } | Request::ReleaseLease { .. }
                );
                let call = Arc::new(Call {
                    management,
                    generation,
                    request: h.request,
                    cancelled: AtomicBool::new(false),
                    sequence: AtomicU32::new(0),
                    pending: Mutex::default(),
                    output: output.clone(),
                });
                let mut registry = state.lock().unwrap();
                // The serial release lane is reserved independently of application work.
                let used = registry
                    .active
                    .values()
                    .filter(|c| c.management == management)
                    .count();
                let capacity = if management {
                    1
                } else {
                    usize::from(limits.in_flight)
                };
                if used >= capacity {
                    return Err(invalid());
                }
                registry.active.insert(h.request, call.clone());
                drop(registry);
                let state = state.clone();
                std::thread::Builder::new().spawn(move || {
                    let (kind, body) = work(&state, &call, request, limits.control_bytes as usize)
                        .unwrap_or_else(|err| {
                            if metadata {
                                (
                                    Kind::Reply,
                                    serde_json::to_vec(&Reply::SourceError {
                                        kind: if err.kind() == io::ErrorKind::InvalidData {
                                            retromount_protocol::native::source::SourceErrorKind::InvalidData
                                        } else {
                                            err.kind().into()
                                        },
                                        message: err.to_string(),
                                    })
                                    .unwrap(),
                                )
                            } else {
                                (Kind::Failed, vec![])
                            }
                        });
                    let frame = if kind == Kind::Reply && body.len() > limits.control_bytes as usize
                    {
                        Frame::new(Kind::Failed, generation, h.request, 0, vec![])
                    } else {
                        Frame::new(kind, generation, h.request, 0, body)
                    };
                    state.lock().unwrap().active.remove(&h.request);
                    let _ = call.output.send(frame);
                })?;
            }
            Kind::Cancel if h.request <= previous => {
                if let Some(call) = state.lock().unwrap().active.get(&h.request) {
                    call.cancelled.store(true, Ordering::Release);
                }
            }
            Kind::UpstreamBytes | Kind::UpstreamFailed => {
                let call = state
                    .lock()
                    .unwrap()
                    .active
                    .get(&h.request)
                    .cloned()
                    .ok_or_else(invalid)?;
                let pending = call.pending.lock().unwrap().take().ok_or_else(invalid)?;
                if pending.sequence != h.child || body.len() > pending.limit {
                    return Err(invalid());
                }
                pending.reply.try_send(body).map_err(|_| invalid())?;
            }
            _ => return Err(invalid()),
        }
    }
}
fn main() -> io::Result<()> {
    let provider = Descriptor::parse(include_bytes!("../provider.json"))?.provider;
    let advertisement = Advertisement {
        provider,
        limits: Limits::HOST,
        runtime_operations: [RuntimeOp::ContainerNamespace, RuntimeOp::BrokeredReads].into(),
    };
    match std::env::args().nth(1).as_deref() {
        Some("--probe") => write_frame(
            &mut io::stdout().lock(),
            &Control::Advertisement { advertisement },
        ),
        Some("--serve") => serve(advertisement),
        _ => Err(invalid()),
    }
}
