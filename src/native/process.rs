//! Direct-child supervision. Negotiation owns all three pipe ends on one thread.
//! A successful serving child transfers to one monitor until exit or shutdown.
use std::io::{self, Read, Write};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use retromount_protocol::native::{read_frame, write_frame, Control};

use super::discovery::Entry;

const TIMEOUT: Duration = Duration::from_secs(2);
const GRACE: Duration = Duration::from_millis(250);
const POLL: Duration = Duration::from_millis(5);
const MAX_CHILDREN: usize = 16;
const STDERR_BYTES: usize = 4096;

static CHILDREN: AtomicUsize = AtomicUsize::new(0);
struct Permit;

impl Permit {
    fn acquire() -> io::Result<Self> {
        CHILDREN
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                (n < MAX_CHILDREN).then_some(n + 1)
            })
            .map(|_| Self)
            .map_err(|_| io::Error::other("native provider process limit reached"))
    }
}
impl Drop for Permit {
    fn drop(&mut self) {
        CHILDREN.fetch_sub(1, Ordering::Relaxed);
    }
}

#[cfg(unix)]
mod pipe {
    use super::*;
    use std::os::fd::AsRawFd;
    fn nonblocking(pipe: &impl AsRawFd) -> io::Result<()> {
        let fd = pipe.as_raw_fd();
        // SAFETY: fd is borrowed for these fcntl calls, which need no pointers.
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
    pub(super) fn prepare(child: &Child) -> io::Result<()> {
        if let Some(stdin) = &child.stdin {
            nonblocking(stdin)?;
        }
        nonblocking(child.stdout.as_ref().unwrap())?;
        nonblocking(child.stderr.as_ref().unwrap())
    }
    pub(super) fn read(reader: &mut impl Read, buf: &mut [u8]) -> io::Result<usize> {
        reader.read(buf)
    }
}

#[cfg(windows)]
mod pipe {
    use super::*;
    use std::os::windows::io::AsRawHandle;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::System::Pipes::{PeekNamedPipe, SetNamedPipeHandleState, PIPE_NOWAIT};

    pub(super) fn prepare(child: &Child) -> io::Result<()> {
        if let Some(stdin) = &child.stdin {
            // SAFETY: stdout/stderr use exclusive readers below. The live stdin
            // handle is the outbound end of the standard library's byte pipe.
            if unsafe {
                SetNamedPipeHandleState(stdin.as_raw_handle(), &PIPE_NOWAIT, null(), null())
            } == 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
    }

    pub(super) fn read(
        reader: &mut (impl Read + AsRawHandle),
        buf: &mut [u8],
    ) -> io::Result<usize> {
        let mut available = 0;
        // SAFETY: this is the only reader of this pipe. No call on the same
        // handle can be pending and the peek does not consume the bytes.
        if unsafe {
            PeekNamedPipe(
                reader.as_raw_handle(),
                null_mut(),
                0,
                null_mut(),
                &mut available,
                null_mut(),
            )
        } == 0
        {
            let e = io::Error::last_os_error();
            if e.kind() == io::ErrorKind::BrokenPipe {
                return Ok(0);
            }
            return Err(e);
        }
        if available == 0 {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let count = buf.len().min(available as usize);
        reader.read(&mut buf[..count])
    }
}

struct Process {
    child: Child,
    diagnostic: Vec<u8>,
    _permit: Permit,
}

impl Process {
    fn start(entry: &Entry, mode: &str) -> io::Result<Self> {
        let path = entry.launch_path()?;
        let permit = Permit::acquire()?;
        let child = Command::new(path)
            .arg(mode)
            .current_dir(&entry.origin)
            .stdin(if mode == "--serve" {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let process = Self {
            child,
            diagnostic: Vec::new(),
            _permit: permit,
        };
        pipe::prepare(&process.child)?;
        Ok(process)
    }

    fn drain(&mut self) -> io::Result<()> {
        let Some(stderr) = &mut self.child.stderr else {
            return Ok(());
        };
        let mut buf = [0; 4096];
        // Yield periodically even if the provider writes continuously.
        for _ in 0..16 {
            match pipe::read(stderr, &mut buf) {
                Ok(0) => {
                    self.child.stderr.take();
                    break;
                }
                Ok(n) => {
                    let keep = n.min(STDERR_BYTES - self.diagnostic.len());
                    self.diagnostic.extend_from_slice(&buf[..keep]);
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    fn tick(&mut self, deadline: Instant) -> io::Result<()> {
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "provider deadline exceeded",
            ));
        }
        self.drain()
    }

    fn diagnose(&mut self, e: io::Error) -> io::Error {
        let _ = self.drain();
        let status = self.child.try_wait().ok().flatten();
        io::Error::new(
            e.kind(),
            format!(
                "{e} (pid {}, status {status:?}, stderr {:?})",
                self.child.id(),
                String::from_utf8_lossy(&self.diagnostic)
            ),
        )
    }

    fn check_serving(&mut self) -> io::Result<()> {
        if let Some(status) = self.child.try_wait()? {
            return Err(io::Error::other(format!(
                "serving process exited with {status}"
            )));
        }
        // Until D2, a live ready process keeps its protocol stream open and idle.
        match pipe::read(self.child.stdout.as_mut().unwrap(), &mut [0]) {
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) =>
            {
                Ok(())
            }
            Err(e) => Err(e),
            Ok(0) => Err(io::Error::other("serving process closed stdout")),
            Ok(_) => Err(io::Error::other("unexpected serving output after ready")),
        }
    }

    fn wait_until(&mut self, deadline: Instant) -> io::Result<ExitStatus> {
        loop {
            self.tick(deadline)?;
            if let Some(status) = self.child.try_wait()? {
                return Ok(status);
            }
            thread::sleep(POLL);
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        self.child.stdin.take();
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

struct Exchange<'a> {
    process: &'a mut Process,
    deadline: Instant,
}

impl Exchange<'_> {
    fn transfer(
        &mut self,
        mut f: impl FnMut(&mut Child) -> io::Result<usize>,
    ) -> io::Result<usize> {
        loop {
            self.process.tick(self.deadline)?;
            match f(&mut self.process.child) {
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => thread::sleep(POLL),
                result => return result,
            }
        }
    }
}

impl Read for Exchange<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.transfer(|child| pipe::read(child.stdout.as_mut().unwrap(), buf))
    }
}

impl Write for Exchange<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.transfer(|child| {
            let stdin = child.stdin.as_mut().unwrap();
            match stdin.write(buf)? {
                0 if !buf.is_empty() => Err(io::ErrorKind::WouldBlock.into()),
                n => Ok(n),
            }
        })
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(super) fn probe(entry: &Entry) -> io::Result<Control> {
    let deadline = Instant::now() + TIMEOUT;
    let mut process = Process::start(entry, "--probe")?;
    let result = (|| {
        let mut io = Exchange {
            process: &mut process,
            deadline,
        };
        let response = read_frame(&mut io)?;
        if io.read(&mut [0])? != 0 {
            return Err(io::Error::other("unexpected trailing probe output"));
        }
        let status = process.wait_until(deadline)?;
        if !status.success() {
            return Err(io::Error::other(format!("probe exited with {status}")));
        }
        Ok(response)
    })();
    result.map_err(|e| process.diagnose(e))
}

enum Request {
    Check(SyncSender<()>),
    Stop,
}

pub(super) struct Serving {
    pub pid: u32,
    requests: SyncSender<Request>,
    monitor: Option<JoinHandle<()>>,
}

impl Serving {
    pub fn start(
        entry: &Entry,
        hello: Control,
        validate: impl FnOnce(Control) -> io::Result<()>,
    ) -> io::Result<Self> {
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
        let (requests, rx) = mpsc::sync_channel(1);
        let pid = process.child.id();
        let monitor = thread::Builder::new()
            .name(format!("provider-{pid}"))
            .spawn(move || monitor(process, rx))?;
        Ok(Self {
            pid,
            requests,
            monitor: Some(monitor),
        })
    }

    pub fn check(&self) -> io::Result<()> {
        let retired = || io::Error::other(format!("serving process {} retired", self.pid));
        let (tx, rx) = mpsc::sync_channel(1);
        self.requests
            .send(Request::Check(tx))
            .map_err(|_| retired())?;
        rx.recv_timeout(TIMEOUT).map_err(|_| retired())
    }
}

fn monitor(mut process: Process, requests: Receiver<Request>) {
    loop {
        let request = requests.recv_timeout(POLL);
        if process.check_serving().is_err() || process.drain().is_err() {
            return;
        }
        match request {
            Ok(Request::Check(reply)) => {
                let _ = reply.send(());
            }
            Err(RecvTimeoutError::Timeout) => (),
            Ok(Request::Stop) | Err(RecvTimeoutError::Disconnected) => {
                process.child.stdin.take(); // EOF requests a graceful shutdown.
                let _ = process.wait_until(Instant::now() + GRACE);
                return;
            }
        }
    }
}

impl Drop for Serving {
    fn drop(&mut self) {
        let _ = self.requests.send(Request::Stop);
        if let Some(monitor) = self.monitor.take() {
            let _ = monitor.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // These two unit tests inspect the host-wide permit pool in this test binary.
    static SUPERVISOR_TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn full_stdin_cannot_extend_the_write_deadline() {
        const PEER: &str = "RETROMOUNT_TEST_UNREAD_STDIN";
        if std::env::var_os(PEER).is_some() {
            thread::sleep(Duration::from_secs(8));
            return;
        }
        let _lock = SUPERVISOR_TEST.lock().unwrap();
        let permit = Permit::acquire().unwrap();
        // Run this test as a real child that never reads stdin. Even a broken
        // blocking implementation will return when that short-lived peer exits.
        let child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "native::process::tests::full_stdin_cannot_extend_the_write_deadline",
            ])
            .env(PEER, "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut process = Process {
            child,
            diagnostic: Vec::new(),
            _permit: permit,
        };
        pipe::prepare(&process.child).unwrap();
        let start = Instant::now();
        let mut exchange = Exchange {
            process: &mut process,
            deadline: start + Duration::from_millis(150),
        };
        let error = exchange.write_all(&vec![0; 2 * 1024 * 1024]).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        drop(process);
        assert!(start.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn process_budget_is_shared_and_released() {
        let _lock = SUPERVISOR_TEST.lock().unwrap();
        let permits: Vec<_> = (0..MAX_CHILDREN)
            .map(|_| Permit::acquire().unwrap())
            .collect();
        thread::scope(|scope| {
            scope
                .spawn(|| assert!(Permit::acquire().is_err()))
                .join()
                .unwrap()
        });
        drop(permits);
        assert!(Permit::acquire().is_ok());
    }
}
