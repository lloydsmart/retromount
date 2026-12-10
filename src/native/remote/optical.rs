//! A metadata/validation request sees exactly one checked, forward-only byte window.
//! A projection holds a generation and a dependency. Only an open creates provider state.
use super::*;
use retromount_protocol::native::optical::{Action, Result as Outcome};

pub(in crate::native) struct Parsed(Owned);
impl Parsed {
    pub(in crate::native) fn id(&self) -> u64 {
        self.0.id
    }
}
pub(in crate::native) fn outcome(reply: Reply) -> io::Result<Outcome> {
    match reply {
        Reply::Optical {
            outcome:
                Outcome::Rejected {
                    unsupported,
                    message,
                },
        } => Err(io::Error::new(
            if unsupported {
                io::ErrorKind::Unsupported
            } else {
                io::ErrorKind::InvalidData
            },
            message,
        )),
        Reply::Optical { outcome } => Ok(outcome),
        _ => Err(invalid()),
    }
}
fn dependency(handle: &ReaderHandle, access: Access) -> io::Result<Dependency> {
    let (caller, id) = handle.grant().ok_or_else(invalid)?.credentials();
    caller.dependency(id, access)
}
pub(in crate::native) struct Scan {
    reader: Arc<Mutex<Box<dyn Reader>>>,
    dep: Dependency,
}
impl Scan {
    pub(in crate::native) fn new(handle: &ReaderHandle, access: Access) -> io::Result<Self> {
        let dep = dependency(handle, access)?;
        Ok(Self {
            reader: Arc::new(Mutex::new(dep.open()?)),
            dep,
        })
    }
    pub(in crate::native) fn run(
        &self,
        op: &BoundOperation,
        action: Action,
        start: u64,
        length: u64,
    ) -> io::Result<(Option<Parsed>, Outcome)> {
        let end = start
            .checked_add(length)
            .filter(|e| *e <= self.dep.length())
            .ok_or_else(invalid)?;
        let i = op.instance.clone();
        let mut plan = vec![(i.generation, i.limits.in_flight)];
        let mut reader = self.reader.clone();
        let mut base = start;
        if let Some(remote) = self.dep.remote()? {
            if Arc::ptr_eq(&i.runtime, &remote.instance.runtime) {
                if remote.depth >= MAX_DEPTH || remote.plan.len() >= 32 {
                    return Err(invalid());
                }
                plan.extend_from_slice(&remote.plan);
            } else {
                // Standalone API callers can bring a member from an earlier enumeration session.
                // Finish that bounded metadata read before admitting this provider operation.
                if length > retromount_protocol::native::optical::MAX_TEXT as u64 {
                    return Err(invalid());
                }
                let mut bytes = vec![0; length as usize];
                let mut source = reader.lock().map_err(|_| invalid())?;
                let mut n = 0;
                while n < bytes.len() {
                    let read = source.read_at(start + n as u64, &mut bytes[n..])?;
                    if read == 0 || read > bytes.len() - n {
                        return Err(invalid());
                    }
                    n += read;
                }
                source.check_stable()?;
                drop(source);
                reader = Arc::new(Mutex::new(Box::new(
                    crate::readers::inline_reader::InlineReader::new(bytes),
                )));
                base = 0;
            }
        }
        let parse = matches!(action, Action::Parse { .. });
        admission::run(&i.runtime.clone(), &plan, false, move |ctx| {
            let charge = if parse {
                Some(Resource::export(&i.runtime, i.generation)?)
            } else {
                None
            };
            let mut cursor = 0;
            let mut malformed = false;
            let mut source_error = None;
            let mut source = reader.lock().map_err(|_| invalid())?;
            source.check_stable()?;
            let terminal = i.process.call(ctx, Request::Optical { action }, |up| {
                let count = usize::try_from(up.count).map_err(|_| invalid())?;
                if up.dependency != 0
                    || up.offset != cursor
                    || count == 0
                    || count > MAX_READ
                    || u64::from(up.count) > length - cursor
                {
                    malformed = true;
                    return Err(invalid());
                }
                let mut bytes = vec![0; count];
                let n = match source.read_at(base + cursor, &mut bytes) {
                    Ok(n) if n > 0 && n <= count => n,
                    Ok(_) => {
                        source_error = Some(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "optical source ended before its declared size",
                        ));
                        return Err(invalid());
                    }
                    Err(error) => {
                        source_error = Some(error);
                        return Err(invalid());
                    }
                };
                bytes.truncate(n);
                cursor += n as u64;
                Ok(bytes)
            });
            if malformed {
                i.process.stop();
                return Err(invalid());
            }
            let (id, reply) = match terminal
                .and_then(|(id, frame)| Ok((id, outcome(serde_json::from_slice(&frame.body)?)?)))
            {
                Ok(success) => success,
                Err(error) => return Err(source_error.unwrap_or(error)),
            };
            // A successful parse created an export named by the host request ID.
            let parsed = charge.map(|charge| {
                Parsed(Owned {
                    instance: i.clone(),
                    id,
                    lease: false,
                    _charge: charge,
                })
            });
            if let Some(error) = source_error {
                return Err(error);
            }
            if start + cursor != end {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "incomplete optical validation",
                ));
            }
            source.check_stable()?;
            Ok((parsed, reply))
        })
    }
}
pub(in crate::native) fn projection(
    op: &BoundOperation,
    encoded: &ReaderHandle,
    geometry: Projection,
) -> io::Result<ReaderHandle> {
    let dep = dependency(encoded, Access::RandomAccess)?;
    if geometry.playable == 0
        || geometry
            .playable
            .checked_add(geometry.pregap)
            .and_then(|s| s.checked_mul(2352))
            != Some(dep.length())
    {
        return Err(invalid());
    }
    let i = &op.instance;
    let mut plan = vec![(i.generation, i.limits.in_flight)];
    let mut depth = 1;
    if let Some(remote) = dep.remote()? {
        if !Arc::ptr_eq(&i.runtime, &remote.instance.runtime) {
            return Err(invalid());
        }
        remote.live()?;
        plan.extend_from_slice(&remote.plan);
        depth += remote.depth;
    }
    if depth > MAX_DEPTH || plan.len() > 32 {
        return Err(invalid());
    }
    Ok(ReaderHandle::from_remote(Arc::new(RemoteExport {
        instance: i.clone(),
        binding: ReaderBinding::Projection(op.operation.id.clone(), geometry),
        length: geometry.playable * 2048,
        access: Access::RandomAccess,
        plan,
        depth,
        dependencies: [(0, dep)].into(),
    })))
}
