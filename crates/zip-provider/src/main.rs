mod archive;
use archive::Index;
use retromount_protocol::native::{
    serving::{
        brokered::{serve, Call},
        invalid, Kind, Mode, Reply, Request, MAX_READ,
    },
    write_frame, Advertisement, Control, Descriptor, Limits, RuntimeOp,
};
use std::{
    collections::HashMap,
    io::{self, Read, Seek, SeekFrom},
    ops::Range,
    sync::{Arc, Mutex},
};
// Outside an explicitly selected region a miss fetches only the requested bytes.
struct Cursor {
    call: Arc<Call>,
    len: u64,
    pos: u64,
    start: u64,
    bytes: Vec<u8>,
    read_ahead: Range<u64>,
}
impl Cursor {
    fn new(call: &Arc<Call>, len: u64) -> Self {
        Self {
            call: call.clone(),
            len,
            pos: 0,
            start: 0,
            bytes: Vec::new(),
            read_ahead: 0..0,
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
            let count = if self.read_ahead.contains(&self.pos) {
                self.read_ahead.end - self.pos
            } else {
                buf.len() as u64
            };
            let count = count.min(self.len - self.pos).min(MAX_READ as u64);
            self.bytes = self.call.fetch(self.pos, count as usize)?;
            self.start = self.pos;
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
        Some("--serve") => {
            let state = Mutex::new(State::default());
            serve(advertisement, move |call, request, ceiling| {
                let metadata = matches!(
                    request,
                    Request::BindArchive { .. } | Request::ArchivePage { .. }
                );
                work(&state, call, request, ceiling).or_else(|err| {
                    if !metadata {
                        return Err(err);
                    }
                    Ok((
                        Kind::Reply,
                        serde_json::to_vec(&Reply::SourceError {
                            kind: if err.kind() == io::ErrorKind::InvalidData {
                                retromount_protocol::native::source::SourceErrorKind::InvalidData
                            } else {
                                err.kind().into()
                            },
                            message: err.to_string(),
                        })?,
                    ))
                })
            })
        }
        _ => Err(invalid()),
    }
}
