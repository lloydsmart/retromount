//! The host assigns each resource the identity of its successful creating
//! request. Wire replies cannot select another lease, export or generation.
//! Retained dependencies hold immutable content snapshots, never accounts.
pub(crate) mod archive;
pub(super) mod optical;
use retromount_protocol::native::optical::{ChdProjection, Projection};
use std::collections::BTreeMap;
use std::io;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex, MutexGuard, TryLockError,
};

use super::{
    admission::{self, Context, Plan, Resource},
    session::Instance,
};
use crate::core::{
    content_broker::{Access, Dependency, GrantId, Recipient},
    input_content::InputContent,
    reader::Reader,
    reader_handle::ReaderHandle,
};
use retromount_protocol::native::{
    serving::{
        invalid, Mode, Offer, Reply, Request, Upstream, MAX_DEPENDENCIES, MAX_DEPTH, MAX_READ,
    },
    Operation,
};

impl From<Access> for Mode {
    fn from(a: Access) -> Self {
        match a {
            Access::Sequential => Self::Sequential,
            Access::Replay => Self::Replay,
            Access::RandomAccess => Self::RandomAccess,
        }
    }
}
impl From<Mode> for Access {
    fn from(a: Mode) -> Self {
        match a {
            Mode::Sequential => Self::Sequential,
            Mode::Replay => Self::Replay,
            Mode::RandomAccess => Self::RandomAccess,
        }
    }
}

pub struct BoundOperation {
    pub(super) instance: Arc<Instance>,
    pub(super) operation: Operation,
}

pub struct ExportSpec {
    pub maximum: u64,
    pub access: Access,
    /// Position in this bounded list is the only upstream name on the wire.
    pub dependencies: Vec<(GrantId, Access)>,
}

struct Owned {
    instance: Arc<Instance>,
    id: u64,
    lease: bool,
    _charge: Resource,
}
impl Drop for Owned {
    fn drop(&mut self) {
        let request = if self.lease {
            Request::ReleaseLease { lease: self.id }
        } else {
            Request::ReleaseExport { export: self.id }
        };
        self.instance.process.release(request);
    }
}
impl BoundOperation {
    pub(super) fn new(instance: Arc<Instance>, operation: Operation) -> Self {
        Self {
            instance,
            operation,
        }
    }
    pub fn export(&self, recipient: &Recipient, spec: ExportSpec) -> io::Result<InputContent> {
        use retromount_protocol::native::contracts::{Product, RuntimeOp, Shape};
        if self
            .operation
            .signature
            .requires
            .contains(&RuntimeOp::ContainerNamespace)
            || self
                .operation
                .signature
                .requires
                .contains(&RuntimeOp::DecodeScopedCd)
            || self
                .operation
                .signature
                .requires
                .contains(&RuntimeOp::DecodeChd)
            || !self
                .operation
                .signature
                .requires
                .contains(&RuntimeOp::BrokeredReads)
            || matches!(
                self.operation.signature.output,
                Product::Representation {
                    shape: Shape::AtomicSet,
                    ..
                }
            )
            || self
                .operation
                .signature
                .requires
                .contains(&RuntimeOp::RenderFile)
        {
            return Err(io::Error::other(
                "selected operation does not produce reader exports",
            ));
        }
        if spec.dependencies.len() > MAX_DEPENDENCIES {
            return Err(invalid());
        }
        let i = self.instance.clone();
        let operation = self.operation.id.clone();
        let runtime = i.runtime.clone();
        let caller = recipient.clone();
        admission::run(
            &runtime,
            &[(i.generation, i.limits.in_flight)],
            false,
            move |ctx| {
                let deps = spec
                    .dependencies
                    .iter()
                    .map(|&(id, access)| caller.dependency(id, access))
                    .collect::<io::Result<Vec<_>>>()?;
                for d in &deps {
                    if let Some(remote) = d.remote()? {
                        if !Arc::ptr_eq(&remote.instance.runtime, &i.runtime) {
                            return Err(invalid());
                        }
                        remote.live()?;
                    }
                }
                let request = Request::Export {
                    operation,
                    maximum: spec.maximum,
                    mode: spec.access.into(),
                    offers: deps
                        .iter()
                        .map(|d| Offer {
                            length: d.length(),
                            mode: d.access.into(),
                        })
                        .collect(),
                };
                let charge = Resource::export(&i.runtime, i.generation)?;
                let (id, response) = i.process.call(ctx, request, |_| Err(invalid()))?;
                let owned = Owned {
                    instance: i,
                    id,
                    lease: false,
                    _charge: charge,
                };
                let Reply::Exported {
                    length,
                    mode,
                    dependencies,
                } = serde_json::from_slice(&response.body)?
                else {
                    return Err(invalid());
                };
                let access = Access::from(mode);
                if length > spec.maximum || access > spec.access || dependencies.len() > deps.len()
                {
                    return Err(invalid());
                }
                let mut plan = vec![(owned.instance.generation, owned.instance.limits.in_flight)];
                let mut depth = 1;
                let mut retained = BTreeMap::new();
                for index in dependencies {
                    let d = deps.get(index as usize).ok_or_else(invalid)?;
                    let (id, permission) = spec.dependencies[index as usize];
                    caller.dependency(id, permission)?;
                    if let Some(remote) = d.remote()? {
                        remote.live()?;
                        depth = depth.max(1 + remote.depth);
                        plan.extend_from_slice(&remote.plan);
                    }
                    if depth > MAX_DEPTH
                        || plan.len() > 32
                        || retained.insert(index, d.clone()).is_some()
                    {
                        return Err(invalid());
                    }
                }
                let export = Arc::new(RemoteExport {
                    instance: owned.instance.clone(),
                    binding: ReaderBinding::Export(Arc::new(owned)),
                    length,
                    access,
                    plan,
                    depth,
                    dependencies: retained,
                });
                Ok(InputContent::with_mode(
                    length,
                    access,
                    ReaderHandle::from_remote(export),
                ))
            },
        )
    }
}

enum ReaderBinding {
    Export(Arc<Owned>),
    Member(Arc<Owned>, u32),
    Projection(String, Projection),
    Chd(String, ChdProjection),
}

pub(crate) struct RemoteExport {
    instance: Arc<Instance>,
    binding: ReaderBinding,
    pub length: u64,
    pub access: Access,
    plan: Plan,
    depth: usize,
    dependencies: BTreeMap<u8, Dependency>,
}
impl RemoteExport {
    pub(super) fn runtime(&self) -> Arc<admission::Runtime> {
        self.instance.runtime.clone()
    }
    fn live(&self) -> io::Result<()> {
        self.instance.process.live()?;
        for d in self.dependencies.values() {
            if let Some(remote) = d.remote()? {
                remote.live()?;
            }
        }
        Ok(())
    }
    pub fn check(&self) -> io::Result<()> {
        self.instance.process.check()?;
        for d in self.dependencies.values() {
            if let Some(export) = d.remote()? {
                export.check()?;
            }
        }
        Ok(())
    }
    pub fn open_view<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> io::Result<T> + Send + 'static,
    ) -> io::Result<T> {
        admission::run(&self.instance.runtime, &self.plan, true, move |_| work())
    }
    pub fn open(self: &Arc<Self>, access: Access) -> io::Result<Box<dyn Reader>> {
        if access > self.access {
            return Err(invalid());
        }
        let export = self.clone();
        admission::run(&self.instance.runtime, &self.plan, true, move |ctx| {
            let i = &export.instance;
            let charge = ctx.take_lease(i.generation)?;
            let mut readers = BTreeMap::new();
            for (&key, d) in &export.dependencies {
                ctx.check()?;
                readers.insert(key, d.open()?);
            }
            let request = match &export.binding {
                ReaderBinding::Member(owned, member) => Request::OpenMember {
                    namespace: owned.id,
                    member: *member,
                    mode: access.into(),
                },
                ReaderBinding::Export(owned) => Request::Open {
                    export: owned.id,
                    mode: access.into(),
                },
                ReaderBinding::Chd(operation, projection) => Request::OpenChdProjection {
                    operation: operation.clone(),
                    projection: *projection,
                    source: Offer {
                        length: export.dependencies[&0].length(),
                        mode: Mode::RandomAccess,
                    },
                },
                ReaderBinding::Projection(operation, projection) => Request::OpenProjection {
                    operation: operation.clone(),
                    projection: *projection,
                    source: Offer {
                        length: export.dependencies[&0].length(),
                        mode: Mode::RandomAccess,
                    },
                },
            };
            let (id, frame) = i.process.call(ctx, request, |_| Err(invalid()))?;
            let owned = Owned {
                instance: i.clone(),
                id,
                lease: true,
                _charge: charge,
            };
            let reply = serde_json::from_slice(&frame.body)?;
            let valid = match (&export.binding, reply) {
                (
                    ReaderBinding::Member(owner, selector),
                    Reply::MemberOpened {
                        namespace,
                        member,
                        length,
                        mode,
                    },
                ) => {
                    namespace == owner.id
                        && member == *selector
                        && length == export.length
                        && mode == access.into()
                }
                (
                    ReaderBinding::Projection(_, expected),
                    Reply::ProjectionOpened {
                        projection,
                        dependency: 0,
                        length,
                    },
                ) => projection == *expected && length == export.length,
                (
                    ReaderBinding::Chd(_, expected),
                    Reply::ChdProjectionOpened {
                        projection,
                        dependency: 0,
                        length,
                    },
                ) => projection == *expected && length == export.length,
                (ReaderBinding::Export(_), Reply::Opened) => true,
                _ => false,
            };
            if !valid {
                i.process.stop();
                return Err(invalid());
            }
            let state = Arc::new(Lease {
                owned,
                readers: Mutex::new(readers),
                export,
                busy: AtomicBool::new(false),
            });
            Ok(Box::new(RemoteReader {
                state,
                interrupted: false,
                next: (access == Access::Sequential).then_some(0),
            }) as Box<dyn Reader>)
        })
    }
}
struct Lease {
    // Close the provider lease before releasing its private upstream readers and export.
    owned: Owned,
    readers: Mutex<BTreeMap<u8, Box<dyn Reader>>>,
    export: Arc<RemoteExport>,
    busy: AtomicBool,
}
struct Busy(Arc<Lease>);
impl Drop for Busy {
    fn drop(&mut self) {
        self.0.busy.store(false, Ordering::Release);
    }
}
impl Lease {
    fn readers(&self) -> io::Result<MutexGuard<'_, BTreeMap<u8, Box<dyn Reader>>>> {
        // The worker holding Busy has exclusive access. A poisoned guard
        // means one of these private readers unwound during its last use.
        self.readers.try_lock().map_err(|error| match error {
            TryLockError::WouldBlock => admission::full(),
            TryLockError::Poisoned(_) => io::Error::other("upstream reader state poisoned"),
        })
    }

    fn run<T: Send + 'static>(
        self: &Arc<Self>,
        work: impl FnOnce(&Self, &Context) -> io::Result<T> + Send + 'static,
    ) -> io::Result<T> {
        if self.busy.swap(true, Ordering::AcqRel) {
            return Err(admission::full());
        }
        let guard = Busy(self.clone());
        admission::run(
            &self.owned.instance.runtime,
            &self.export.plan,
            false,
            move |ctx| {
                let result = work(&guard.0, ctx);
                drop(guard);
                result
            },
        )
    }

    fn check_stable(&self, ctx: &Context) -> io::Result<()> {
        ctx.reader_call(|| {
            for reader in self.readers()?.values_mut() {
                ctx.check()?;
                reader.check_stable()?;
            }
            self.export.live()
        })
    }

    fn upstream(&self, up: Upstream) -> io::Result<Vec<u8>> {
        let mut readers = self.readers()?;
        let reader = readers.get_mut(&up.dependency).ok_or_else(invalid)?;
        upstream_read(reader.as_mut(), up)
    }
}

fn upstream_read(reader: &mut dyn Reader, up: Upstream) -> io::Result<Vec<u8>> {
    if up.count as usize > MAX_READ {
        return Err(invalid());
    }
    let count = u64::from(up.count).min(reader.len().saturating_sub(up.offset)) as usize;
    if count == 0 {
        return Ok(Vec::new());
    }
    let mut buf = vec![0; count];
    let n = reader.read_at(up.offset, &mut buf)?;
    if n == 0 || n > count {
        return Err(invalid());
    }
    buf.truncate(n);
    Ok(buf)
}
struct RemoteReader {
    interrupted: bool,
    state: Arc<Lease>,
    next: Option<u64>,
}
impl Reader for RemoteReader {
    fn len(&self) -> u64 {
        self.state.export.length
    }
    fn check_stable(&mut self) -> io::Result<()> {
        self.state.run(Lease::check_stable)
    }
    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        let count = self
            .len()
            .saturating_sub(offset)
            .min(MAX_READ as u64)
            .min(buf.len() as u64) as u32;
        if count == 0 {
            return Ok(0);
        }
        if self.interrupted {
            return Err(io::Error::other(
                "interrupted sequential reader requires reopening",
            ));
        }
        if self.next.is_some_and(|next| next != offset) {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "nonsequential read",
            ));
        }
        let data = self.state.run(move |state, ctx| {
            state.check_stable(ctx)?;
            let mut invalid_callback = false;
            let mut source_error = None;
            let terminal = state.owned.instance.process.call(
                ctx,
                Request::Read {
                    lease: state.owned.id,
                    offset,
                    count,
                },
                |up| {
                    if !matches!(state.export.binding, ReaderBinding::Export(_))
                        && (up.dependency != 0 || up.count == 0 || up.count as usize > MAX_READ)
                    {
                        invalid_callback = true;
                        return Err(invalid());
                    }
                    let projection = matches!(
                        state.export.binding,
                        ReaderBinding::Projection(..) | ReaderBinding::Chd(..)
                    );
                    if projection
                        && up
                            .offset
                            .checked_add(u64::from(up.count))
                            .is_none_or(|end| end > state.export.dependencies[&0].length())
                    {
                        invalid_callback = true;
                        return Err(invalid());
                    }
                    match state.upstream(up) {
                        Err(error) if projection => {
                            source_error = Some(error);
                            Err(invalid())
                        }
                        result => result,
                    }
                },
            );
            if invalid_callback {
                state.owned.instance.process.stop();
                return Err(invalid());
            }
            if let Some(error) = source_error {
                return Err(error);
            }
            let (_, frame) = terminal?;
            let raw = matches!(
                state.export.binding,
                ReaderBinding::Projection(..)
                    | ReaderBinding::Chd(_, ChdProjection::RawLogical { .. })
            );
            if frame.header.kind == retromount_protocol::native::serving::Kind::Reply {
                if let Reply::RawSectorError { sector, reason } =
                    serde_json::from_slice(&frame.body)?
                {
                    if raw
                        && (offset / 2048..=(offset + u64::from(count) - 1) / 2048)
                            .contains(&sector)
                        && !reason.is_empty()
                        && reason.bytes().all(|b| b.is_ascii_graphic() || b == b' ')
                    {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            format!("raw CD sector {sector}: {reason}"),
                        ));
                    }
                }
                state.owned.instance.process.stop();
                return Err(invalid());
            }
            if raw && frame.body.len() != count as usize {
                state.owned.instance.process.stop();
                return Err(invalid());
            }
            // The provider's cursor advanced even if this final check fails.
            Ok(state.check_stable(ctx).map(|()| frame.body))
        });
        let data = data
            .inspect_err(|e| {
                if self.next.is_some() && e.kind() == io::ErrorKind::TimedOut {
                    self.interrupted = true;
                }
            })?
            .inspect_err(|_| {
                if self.next.is_some() {
                    self.interrupted = true;
                }
            })?;
        let n = data.len();
        buf[..n].copy_from_slice(&data);
        if self.next.is_some() {
            self.next = Some(offset + n as u64);
        }
        Ok(n)
    }
}
