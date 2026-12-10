//! Full-duplex request and single-child callback dispatch for brokered providers.
use super::{invalid, Frame, Header, Kind, Request, Upstream, HEADER, MAX_READ};
use crate::native::{read_frame, write_frame, Advertisement, Control, PROTOCOL};
use std::{
    collections::HashMap,
    io::{self, Read},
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
pub struct Call {
    management: bool,
    cancelled: AtomicBool,
    sequence: AtomicU32,
    pending: Mutex<Option<PendingRead>>,
    output: SyncSender<Frame>,
    generation: u64,
    pub request: u64,
}
impl Call {
    pub fn check(&self) -> io::Result<()> {
        if self.cancelled.load(Ordering::Acquire) {
            Err(io::Error::other("provider request cancelled"))
        } else {
            Ok(())
        }
    }
    pub fn fetch(&self, offset: u64, count: usize) -> io::Result<Vec<u8>> {
        self.check()?;
        if count == 0 || count > MAX_READ {
            return Err(invalid());
        }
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

pub fn serve(
    advertisement: Advertisement,
    work: impl Fn(&Arc<Call>, Request, usize) -> io::Result<(Kind, Vec<u8>)> + Send + Sync + 'static,
) -> io::Result<()> {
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
    let active = Arc::new(Mutex::new(HashMap::<u64, Arc<Call>>::new()));
    let work = Arc::new(work);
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
                let mut registry = active.lock().unwrap();
                // The serial release lane is reserved independently of application work.
                let used = registry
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
                registry.insert(h.request, call.clone());
                drop(registry);
                let active = active.clone();
                let work = work.clone();
                std::thread::Builder::new().spawn(move || {
                    let (kind, body) = work(&call, request, limits.control_bytes as usize)
                        .unwrap_or_else(|_| (Kind::Failed, vec![]));
                    let frame = if kind == Kind::Reply && body.len() > limits.control_bytes as usize
                    {
                        Frame::new(Kind::Failed, generation, h.request, 0, vec![])
                    } else {
                        Frame::new(kind, generation, h.request, 0, body)
                    };
                    active.lock().unwrap().remove(&h.request);
                    let _ = call.output.send(frame);
                })?;
            }
            Kind::Cancel if h.request <= previous => {
                if let Some(call) = active.lock().unwrap().get(&h.request) {
                    call.cancelled.store(true, Ordering::Release);
                }
            }
            Kind::UpstreamBytes | Kind::UpstreamFailed => {
                let call = active
                    .lock()
                    .unwrap()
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
