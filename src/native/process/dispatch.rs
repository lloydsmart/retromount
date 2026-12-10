//! Only this reactor touches the pipes. It never calls a reader or waits on
//! an application channel. Each mailbox fits one callback and a terminal. Release
//! acknowledgements have a separate, serial lane even when all slots are used.
use super::*;
use crate::native::admission::{Context, Runtime};
use retromount_protocol::native::{
    serving::{invalid, Frame, Header, Kind, Reply, Request, Upstream, HEADER},
    Limits,
};
use std::collections::{BTreeMap, VecDeque};
use std::sync::{
    atomic::AtomicBool,
    mpsc::{self, Receiver, SyncSender},
    Arc, Mutex,
};
use std::thread::JoinHandle;

enum Command {
    Start(Pending, Vec<u8>),
    Child(Frame),
}
enum Event {
    Child(Header, Upstream, Arc<AtomicBool>),
    Terminal(Frame),
}
struct Pending {
    events: SyncSender<Event>,
    context: Option<Context>,
    deadline: Instant,
    cancel_sent: Option<Instant>,
    expect: Expect,
    last_child: u32,
    callback: Option<Arc<AtomicBool>>,
    sent: bool,
}
#[derive(Clone, Copy)]
enum Expect {
    Identify,
    Decode,
    CookedDisc,
    Optical(bool),
    Projection,
    Archive,
    ArchivePage,
    Member,
    Namespace,
    Render(usize),
    Export,
    Open,
    Read(u32),
    Release,
}

pub(in crate::native) struct Serving {
    pub pid: u32,
    generation: u64,
    limits: Limits,
    commands: SyncSender<Command>,
    checks: SyncSender<SyncSender<()>>,
    stopped: Arc<AtomicBool>,
    reactor: Mutex<Option<JoinHandle<()>>>,
    wake: thread::Thread,
    release: Mutex<()>,
}

impl Serving {
    pub fn start(
        entry: &Entry,
        hello: Control,
        limits: Limits,
        runtime: Arc<Runtime>,
        validate: impl FnOnce(Control) -> io::Result<()>,
    ) -> io::Result<Self> {
        let Control::Hello { generation, .. } = hello else {
            return Err(invalid());
        };
        let deadline = Instant::now() + TIMEOUT;
        let mut process = Process::start(entry, "--serve")?;
        let result = (|| {
            let mut io = Exchange {
                process: &mut process,
                deadline,
            };
            write_frame(&mut io, &hello)?;
            validate(read_frame(&mut io)?)?;
            process.tick(deadline)?;
            process.check_serving()
        })();
        result.map_err(|e| process.diagnose(e))?;
        let (commands, rx) = mpsc::sync_channel(4 * usize::from(limits.in_flight) + 16);
        let (checks, health) = mpsc::sync_channel(16);
        let stopped = Arc::new(AtomicBool::new(false));
        let flag = stopped.clone();
        let pid = process.child.id();
        let budget = runtime.activate(generation)?;
        let handle = thread::Builder::new()
            .name(format!("provider-{pid}"))
            .spawn(move || {
                let mut state = Dispatcher::new(generation, limits);
                let result = state.serve(&mut process, &rx, health, &flag);
                let reason = result.as_ref().err().map_or_else(
                    || "provider shutdown".into(),
                    |e| {
                        process
                            .diagnose(io::Error::new(e.kind(), e.to_string()))
                            .to_string()
                    },
                );
                flag.store(true, Ordering::Release);
                for p in state.pending.values() {
                    if let Some(ctx) = &p.context {
                        ctx.abort(&reason);
                    }
                }
                if result.is_ok() {
                    process.child.stdin.take();
                    let _ = process.wait_until(Instant::now() + GRACE);
                }
                drop(process); // reap before releasing outstanding operations
                drop(budget);
                drop(state);
            })?;
        Ok(Self {
            pid,
            generation,
            limits,
            commands,
            checks,
            stopped,
            wake: handle.thread().clone(),
            reactor: Mutex::new(Some(handle)),
            release: Mutex::new(()),
        })
    }
    fn send(&self, cmd: Command) -> io::Result<()> {
        if self.stopped.load(Ordering::Acquire) {
            return Err(retired());
        }
        self.commands.try_send(cmd).map_err(|e| match e {
            mpsc::TrySendError::Full(_) => super::super::admission::full(),
            mpsc::TrySendError::Disconnected(_) => retired(),
        })?;
        self.wake.unpark();
        Ok(())
    }
    pub fn live(&self) -> io::Result<()> {
        if self.stopped.load(Ordering::Acquire) {
            Err(retired())
        } else {
            Ok(())
        }
    }
    pub fn check(&self) -> io::Result<()> {
        if self.live().is_err() {
            self.stop();
            return Err(retired());
        }
        let (send, recv) = mpsc::sync_channel(1);
        match self.checks.try_send(send) {
            Ok(()) => self.wake.unpark(),
            Err(mpsc::TrySendError::Full(_)) => return Err(super::super::admission::full()),
            Err(mpsc::TrySendError::Disconnected(_)) => {
                self.stop();
                return Err(retired());
            }
        }
        recv.recv_timeout(TIMEOUT).map_err(|_| retired())
    }
    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        self.wake.unpark();
        if let Some(handle) = self.reactor.lock().unwrap().take() {
            let _ = handle.join();
        }
    }
    pub fn call(
        &self,
        ctx: &Context,
        request: Request,
        child: impl FnMut(Upstream) -> io::Result<Vec<u8>>,
    ) -> io::Result<(u64, Frame)> {
        let _visit = ctx.enter(self.generation)?;
        self.exchange(Some(ctx), request, child)
    }
    pub fn release(&self, request: Request) {
        let until = Instant::now() + TIMEOUT;
        let _serial = loop {
            match self.release.try_lock() {
                Ok(guard) => break guard,
                Err(_) if Instant::now() >= until => {
                    self.stop();
                    return;
                }
                Err(_) => {
                    if self.live().is_err() {
                        self.stop();
                        return;
                    }
                    thread::sleep(POLL);
                }
            }
        };
        if self.exchange(None, request, |_| Err(invalid())).is_err() {
            self.stop();
        }
    }
    fn exchange(
        &self,
        ctx: Option<&Context>,
        request: Request,
        mut child: impl FnMut(Upstream) -> io::Result<Vec<u8>>,
    ) -> io::Result<(u64, Frame)> {
        let body = match &request {
            Request::Identify { .. }
            | Request::Optical { .. }
            | Request::DecodeCookedDisc { .. }
            | Request::DecodeOriginal { .. }
            | Request::Render { .. }
            | Request::Namespace { .. }
            | Request::ArchivePage { .. } => {
                // Serialize directly into a fixed, admitted control buffer. Long
                // track/index tables cannot grow it or be transmitted partially.
                let limit = (self.limits.control_bytes as usize).min(match &request {
                    Request::Render { artifact } => artifact.control_ceiling(),
                    _ => retromount_protocol::native::MAX_CONTROL_BYTES,
                });
                let mut buffer = vec![0; limit];
                let mut writer = io::Cursor::new(buffer.as_mut_slice());
                serde_json::to_writer(&mut writer, &request).map_err(|err| {
                    io::Error::other(format!(
                        "metadata request exceeds {limit}-byte control budget: {err}"
                    ))
                })?;
                let used = writer.position() as usize;
                buffer.truncate(used);
                buffer
            }
            _ => {
                let body = serde_json::to_vec(&request)?;
                if body.len()
                    > (self.limits.control_bytes as usize)
                        .min(retromount_protocol::native::MAX_CONTROL_BYTES)
                {
                    return Err(invalid());
                }
                body
            }
        };
        let expect = match request {
            Request::Optical { ref action } => Expect::Optical(matches!(
                action,
                retromount_protocol::native::optical::Action::Parse { .. }
                    | retromount_protocol::native::optical::Action::InspectChd { .. }
                    | retromount_protocol::native::optical::Action::VerifySbi { .. }
            )),
            Request::OpenProjection { .. } | Request::OpenChdProjection { .. } => {
                Expect::Projection
            }
            Request::Identify { .. } => Expect::Identify,
            Request::DecodeCookedDisc { .. } => Expect::CookedDisc,
            Request::DecodeOriginal { .. } => Expect::Decode,
            Request::BindArchive { .. } => Expect::Archive,
            Request::ArchivePage { .. } => Expect::ArchivePage,
            Request::OpenMember { .. } => Expect::Member,
            Request::Namespace { .. } => Expect::Namespace,
            Request::Read { count, .. } => Expect::Read(count),
            Request::Render { artifact } => Expect::Render(artifact.control_ceiling()),
            Request::Open { .. } => Expect::Open,
            Request::Export { .. } => Expect::Export,
            _ => Expect::Release,
        };
        // Cancellation can deliver a terminal while the worker settles its child.
        let (events, rx) = mpsc::sync_channel(2);
        self.send(Command::Start(
            Pending {
                events,
                context: ctx.cloned(),
                deadline: ctx.map_or_else(|| Instant::now() + GRACE, |c| c.deadline),
                cancel_sent: None,
                expect,
                last_child: 0,
                callback: None,
                sent: false,
            },
            body,
        ))?;
        loop {
            match rx.recv().map_err(|_| retired())? {
                Event::Terminal(frame) if frame.header.kind == Kind::Failed => {
                    return Err(io::Error::other("provider operation failed"))
                }
                Event::Terminal(frame) => return Ok((frame.header.request, frame)),
                Event::Child(header, upstream, answered) => {
                    let ctx = ctx.ok_or_else(invalid)?;
                    let result = ctx.reader_call(|| child(upstream));
                    if answered.swap(true, Ordering::AcqRel) {
                        // The dispatcher already failed this callback on cancellation.
                        continue;
                    }
                    let (kind, body) = match result {
                        Ok(data) => (Kind::UpstreamBytes, data),
                        Err(_) => (Kind::UpstreamFailed, Vec::new()),
                    };
                    if let Err(error) = self.send(Command::Child(Frame::new(
                        kind,
                        self.generation,
                        header.request,
                        header.child,
                        body,
                    ))) {
                        // An issued request still owns its reservation. Join the
                        // direct-child reaper before unwinding its worker.
                        self.stop();
                        return Err(error);
                    }
                }
            }
        }
    }
}
impl Drop for Serving {
    fn drop(&mut self) {
        self.stop();
    }
}
fn retired() -> io::Error {
    io::Error::new(
        io::ErrorKind::NotConnected,
        "native provider generation retired",
    )
}

// Internally tagged JSON enums may buffer values before checking their
// schema. Bound the number of parser nodes independently of the long text
// string. A full track set with slice descriptors uses under 4,000 delimiters.
fn check_reply_complexity(body: &[u8], limit: usize) -> io::Result<()> {
    let mut quoted = false;
    let mut escaped = false;
    let mut delimiters = 0;
    for &byte in body {
        if escaped {
            escaped = false;
        } else if byte == b'"' {
            quoted = !quoted;
        } else if quoted {
            escaped = byte == b'\\';
        } else if matches!(byte, b'[' | b'{' | b',' | b':') {
            delimiters += 1;
            if delimiters > limit {
                return Err(invalid());
            }
        }
    }
    Ok(())
}

struct Outgoing {
    frame: Frame,
    written: usize,
}
struct Incoming {
    header: [u8; HEADER],
    filled: usize,
    frame: Option<Frame>,
    received: usize,
    started: Option<Instant>,
}
impl Default for Incoming {
    fn default() -> Self {
        Self {
            header: [0; HEADER],
            filled: 0,
            frame: None,
            received: 0,
            started: None,
        }
    }
}
struct Dispatcher {
    last_request: u64,
    generation: u64,
    limits: Limits,
    pending: BTreeMap<u64, Pending>,
    out: VecDeque<Outgoing>,
    input: Incoming,
}
impl Dispatcher {
    fn new(generation: u64, limits: Limits) -> Self {
        Self {
            generation,
            limits,
            last_request: 0,
            pending: BTreeMap::new(),
            out: VecDeque::new(),
            input: Incoming::default(),
        }
    }
    fn queue(&mut self, frame: Frame) -> io::Result<()> {
        if self.out.len() >= 4 * (usize::from(self.limits.in_flight) + 1) {
            return Err(invalid());
        }
        self.out.push_back(Outgoing { frame, written: 0 });
        Ok(())
    }
    fn command(&mut self, cmd: Command) -> io::Result<()> {
        match cmd {
            Command::Start(p, body) => {
                let id = self.last_request.checked_add(1).ok_or_else(invalid)?;
                self.last_request = id;
                if self.pending.len() > usize::from(self.limits.in_flight)
                    || self.pending.insert(id, p).is_some()
                {
                    return Err(invalid());
                }
                self.queue(Frame::new(Kind::Request, self.generation, id, 0, body))
            }
            Command::Child(frame) => {
                let p = self
                    .pending
                    .get(&frame.header.request)
                    .ok_or_else(invalid)?;
                if p.callback.is_none() || p.last_child != frame.header.child {
                    return Err(invalid());
                }
                self.queue(frame)
            }
        }
    }
    fn deadlines(&mut self) -> io::Result<()> {
        let now = Instant::now();
        if self
            .input
            .started
            .is_some_and(|start| now - start > TIMEOUT)
        {
            return Err(invalid());
        }
        let mut cancels = Vec::new();
        for (&id, p) in &mut self.pending {
            if let Some(start) = p.cancel_sent {
                if now - start >= GRACE {
                    return Err(retired());
                }
            } else if now >= p.deadline || p.context.as_ref().is_some_and(Context::cancelled) {
                if p.context.is_none() {
                    return Err(retired());
                }
                p.cancel_sent = Some(now);
                cancels.push(Frame::new(Kind::Cancel, self.generation, id, 0, Vec::new()));
                if p.callback
                    .as_ref()
                    .is_some_and(|answered| !answered.swap(true, Ordering::AcqRel))
                {
                    cancels.push(Frame::new(
                        Kind::UpstreamFailed,
                        self.generation,
                        id,
                        p.last_child,
                        Vec::new(),
                    ));
                }
            }
        }
        for frame in cancels {
            self.queue(frame)?;
        }
        Ok(())
    }
    fn check_header(&self, h: Header) -> io::Result<()> {
        let p = self.pending.get(&h.request).ok_or_else(invalid)?;
        let ceiling = match p.expect {
            Expect::Identify => 2048,
            Expect::Read(_) if h.kind == Kind::Reply => 256,
            Expect::Render(limit) => limit,
            _ => retromount_protocol::native::MAX_CONTROL_BYTES,
        };
        if matches!(h.kind, Kind::Reply | Kind::Upstream) && h.length as usize > ceiling {
            return Err(invalid());
        }
        if !p.sent || p.callback.is_some() {
            return Err(invalid());
        }
        match (h.kind, p.expect) {
            (Kind::Failed, _)
            | (
                Kind::Reply,
                Expect::Read(_)
                | Expect::Archive
                | Expect::ArchivePage
                | Expect::Member
                | Expect::Namespace
                | Expect::Identify
                | Expect::Optical(_)
                | Expect::Projection
                | Expect::CookedDisc
                | Expect::Decode
                | Expect::Render(_)
                | Expect::Export
                | Expect::Open
                | Expect::Release,
            ) => Ok(()),
            (Kind::Bytes, Expect::Read(n)) if h.length > 0 && h.length <= n => Ok(()),
            (Kind::Upstream, Expect::Read(_) | Expect::Archive | Expect::Optical(true))
                if p.last_child.checked_add(1) == Some(h.child) =>
            {
                Ok(())
            }
            _ => Err(invalid()),
        }
    }
    fn route(&mut self, frame: Frame) -> io::Result<()> {
        let h = frame.header;
        if h.kind == Kind::Upstream {
            let up: Upstream = serde_json::from_slice(&frame.body)?;
            let p = self.pending.get_mut(&h.request).ok_or_else(invalid)?;
            let cancelled = p.cancel_sent.is_some();
            let answered = Arc::new(AtomicBool::new(cancelled));
            p.callback = Some(answered.clone());
            p.last_child = h.child;
            if cancelled {
                return self.queue(Frame::new(
                    Kind::UpstreamFailed,
                    self.generation,
                    h.request,
                    h.child,
                    Vec::new(),
                ));
            }
            p.events
                .try_send(Event::Child(h, up, answered))
                .map_err(|_| invalid())
        } else {
            let p = self.pending.get(&h.request).ok_or_else(invalid)?;
            if h.kind == Kind::Reply {
                if matches!(
                    p.expect,
                    Expect::Render(retromount_protocol::native::artifact::MAX_TRACK_SET_CONTROL)
                ) {
                    check_reply_complexity(&frame.body, 8192)?;
                } else if matches!(
                    p.expect,
                    Expect::Identify | Expect::Decode | Expect::CookedDisc
                ) {
                    check_reply_complexity(&frame.body, 64)?;
                } else if matches!(p.expect, Expect::ArchivePage | Expect::Optical(_)) {
                    check_reply_complexity(&frame.body, 2048)?;
                } else if matches!(p.expect, Expect::Namespace) {
                    check_reply_complexity(&frame.body, 1024)?;
                }
                let reply = serde_json::from_slice::<Reply>(&frame.body)?;
                if !matches!(
                    (p.expect, reply),
                    (
                        Expect::Namespace,
                        Reply::SourcePage { .. } | Reply::SourceError { .. }
                    ) | (
                        Expect::Archive,
                        Reply::ArchiveBound { .. } | Reply::SourceError { .. }
                    ) | (
                        Expect::ArchivePage,
                        Reply::ArchivePage { .. } | Reply::SourceError { .. }
                    ) | (Expect::Read(_), Reply::RawSectorError { .. })
                        | (Expect::Identify, Reply::Nonmatch | Reply::Recognized { .. })
                        | (
                            Expect::CookedDisc,
                            Reply::DecodedCookedDisc { .. } | Reply::CookedRejected { .. }
                        )
                        | (Expect::Optical(_), Reply::Optical { .. })
                        | (
                            Expect::Projection,
                            Reply::ProjectionOpened { .. } | Reply::ChdProjectionOpened { .. }
                        )
                        | (Expect::Decode, Reply::DecodedOriginal { .. })
                        | (Expect::Member, Reply::MemberOpened { .. })
                        | (Expect::Render(_), Reply::Rendered { .. })
                        | (Expect::Export, Reply::Exported { .. })
                        | (Expect::Open, Reply::Opened)
                        | (Expect::Release, Reply::Released)
                ) {
                    return Err(invalid());
                }
            }
            if p.cancel_sent.is_some() {
                // Only the queue head can be partially written. Finish that
                // header on the permanent management lane to preserve framing.
                self.out.retain(|msg| {
                    msg.written != 0
                        || msg.frame.header.kind != Kind::Cancel
                        || msg.frame.header.request != h.request
                });
            }
            let p = self.pending.remove(&h.request).unwrap();
            p.events
                .try_send(Event::Terminal(frame))
                .map_err(|_| invalid())
        }
    }
    fn receive(&mut self, p: &mut Process) -> io::Result<bool> {
        let input = &mut self.input;
        let dst = match input.frame.as_mut() {
            None => &mut input.header[input.filled..],
            Some(f) => &mut f.body[input.received..],
        };
        let n = match pipe::read(p.child.stdout.as_mut().unwrap(), dst) {
            Ok(0) => return Err(retired()),
            Ok(n) => n,
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
                ) =>
            {
                return Ok(false)
            }
            Err(e) => return Err(e),
        };
        input.started.get_or_insert_with(Instant::now);
        if input.frame.is_none() {
            input.filled += n;
            if input.filled < HEADER {
                return Ok(true);
            }
            let h = Header::decode(
                &input.header,
                self.generation,
                self.limits.control_bytes,
                false,
            )?;
            self.check_header(h)?;
            self.input.frame = Some(Frame {
                header: h,
                body: vec![0; h.length as usize],
            });
        } else {
            input.received += n;
        }
        if self.input.frame.as_ref().unwrap().body.len() == self.input.received {
            let frame = std::mem::take(&mut self.input).frame.unwrap();
            self.route(frame)?;
        }
        Ok(true)
    }
    fn write(&mut self, p: &mut Process) -> io::Result<bool> {
        let Some(msg) = self.out.front_mut() else {
            return Ok(false);
        };
        let header = msg.frame.header.encode();
        let data = if msg.written < HEADER {
            &header[msg.written..]
        } else {
            &msg.frame.body[msg.written - HEADER..]
        };
        match p.child.stdin.as_mut().unwrap().write(data) {
            Ok(0) => return Ok(false),
            Ok(n) => msg.written += n,
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
                ) =>
            {
                return Ok(false)
            }
            Err(e) => return Err(e),
        }
        if msg.written == HEADER + msg.frame.body.len() {
            let h = self.out.pop_front().unwrap().frame.header;
            if let Some(p) = self.pending.get_mut(&h.request) {
                match h.kind {
                    Kind::Request => p.sent = true,
                    Kind::UpstreamBytes | Kind::UpstreamFailed => p.callback = None,
                    _ => (),
                }
            }
        }
        Ok(true)
    }
    fn serve(
        &mut self,
        p: &mut Process,
        rx: &Receiver<Command>,
        health: Receiver<SyncSender<()>>,
        stop: &AtomicBool,
    ) -> io::Result<()> {
        while !stop.load(Ordering::Acquire) {
            if p.child.try_wait()?.is_some() {
                return Err(retired());
            }
            for reply in health.try_iter().take(16) {
                let _ = reply.try_send(());
            }
            p.drain()?;
            self.deadlines()?;
            for cmd in rx.try_iter().take(32) {
                self.command(cmd)?;
            }
            let r = self.receive(p)?;
            let w = self.write(p)?;
            if !r && !w {
                thread::park_timeout(Duration::from_millis(1));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extended_reply_complexity_counts_structure_outside_escaped_text() {
        let text = serde_json::to_vec(&r#"{\"[,""#.repeat(10000)).unwrap();
        assert!(check_reply_complexity(&text, 8192).is_ok());
        assert!(check_reply_complexity(&[b'['; 8192], 8192).is_ok());
        assert!(check_reply_complexity(&[b'['; 8193], 8192).is_err());
    }

    #[test]
    fn reply_length_is_checked_against_the_outstanding_operation_before_allocation() {
        use retromount_protocol::native::{
            artifact::{MAX_RENDER_CONTROL, MAX_TRACK_SET_CONTROL},
            MAX_CONTROL_BYTES,
        };
        let mut dispatcher = Dispatcher::new(
            7,
            Limits {
                control_bytes: MAX_TRACK_SET_CONTROL as u32,
                in_flight: 1,
            },
        );
        for (expected, limit) in [
            (Expect::Render(MAX_TRACK_SET_CONTROL), MAX_TRACK_SET_CONTROL),
            (Expect::Render(MAX_CONTROL_BYTES), MAX_CONTROL_BYTES),
            (Expect::Render(MAX_RENDER_CONTROL), MAX_RENDER_CONTROL),
            (Expect::Release, MAX_CONTROL_BYTES),
        ] {
            dispatcher.pending.insert(
                1,
                Pending {
                    events: mpsc::sync_channel(1).0,
                    context: None,
                    deadline: Instant::now(),
                    cancel_sent: None,
                    expect: expected,
                    last_child: 0,
                    callback: None,
                    sent: true,
                },
            );
            let header = Header {
                kind: Kind::Reply,
                generation: 7,
                request: 1,
                child: 0,
                length: limit as u32,
            };
            assert!(dispatcher.check_header(header).is_ok());
            assert!(dispatcher
                .check_header(Header {
                    length: header.length + 1,
                    ..header
                })
                .is_err());
        }
    }

    #[test]
    fn terminal_discards_only_the_unsent_cancel_for_its_request() {
        for written in [0, 1, HEADER - 1] {
            let mut d = Dispatcher::new(7, Limits::HOST);
            let (events, rx) = mpsc::sync_channel(2);
            let now = Instant::now();
            d.pending.insert(
                1,
                Pending {
                    events,
                    context: None,
                    deadline: now,
                    cancel_sent: Some(now),
                    expect: Expect::Read(1),
                    last_child: 0,
                    callback: None,
                    sent: true,
                },
            );
            for request in [1, 2] {
                d.queue(Frame::new(Kind::Cancel, 7, request, 0, vec![]))
                    .unwrap();
            }
            d.out[0].written = written;
            let terminal = Frame::new(Kind::Bytes, 7, 1, 0, vec![42]);
            d.check_header(terminal.header).unwrap();
            d.route(terminal).unwrap();
            assert!(matches!(rx.recv().unwrap(), Event::Terminal(f) if f.body == [42]));
            assert!(rx.recv().is_err());
            if written != 0 {
                let head = d.out.pop_front().unwrap();
                assert_eq!((head.frame.header.request, head.written), (1, written));
            }
            assert_eq!(d.out.len(), 1);
            assert_eq!((d.out[0].frame.header.request, d.out[0].written), (2, 0));
        }
    }
}
