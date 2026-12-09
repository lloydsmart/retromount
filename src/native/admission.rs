//! Reserve one complete dispatch lane per possible endpoint visit. Even when
//! two graph nodes share a generation their lanes are counted separately.
//! All charges are made under one lock before creating the root worker.
use retromount_protocol::native::{serving::MAX_READ, MAX_CONTROL_BYTES};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Condvar, LazyLock, Mutex, OnceLock,
};
use std::time::{Duration, Instant};

/// Covers request/control decoding, transmit and receive buffers, callback
/// and caller reply buffers for one hop, including header overhead.
pub const LANE_BYTES: usize = 12 * (MAX_READ + MAX_CONTROL_BYTES + 25);
/// Permanent release/ack, partial cancellation header, parse buffers and
/// diagnostics per serving generation.
pub const MANAGEMENT_BYTES: usize = 4 * (MAX_CONTROL_BYTES + 25);
const HOST_LANES: usize = 64;
const HOST_BYTES: usize = HOST_LANES * LANE_BYTES + super::process::MAX_CHILDREN * MANAGEMENT_BYTES;
static HOST_USED: LazyLock<Mutex<Usage>> = LazyLock::new(Mutex::default);

pub fn host_usage() -> Usage {
    HOST_USED.lock().unwrap().clone()
}

#[derive(Clone, Copy, Debug, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Budget {
    pub slots: usize,
    pub bytes: usize,
    pub endpoint_slots: u16,
    pub exports_per_endpoint: usize,
    pub leases_per_endpoint: usize,
    pub timeout: Duration,
}
impl Default for Budget {
    fn default() -> Self {
        Self {
            slots: 32,
            bytes: 32 * LANE_BYTES,
            endpoint_slots: 16,
            exports_per_endpoint: 128,
            leases_per_endpoint: 256,
            timeout: Duration::from_secs(2),
        }
    }
}
#[derive(Default, Clone, Debug)]
pub struct Usage {
    pub slots: usize,
    pub peak_slots: usize,
    pub bytes: usize,
    pub peak_bytes: usize,
    /// Scoped extended-render buffers, included in bytes and peak_bytes.
    pub render_bytes: usize,
    peak_reply_capacity: usize,
    pub exports: usize,
    pub leases: usize,
    pub peak_exports: usize,
    pub peak_leases: usize,
    /// Each live generation has an independently serviced release/ack lane.
    pub management_slots: usize,
    pub peak_management_slots: usize,
}
#[derive(Default, Clone, Debug)]
pub struct Accounting {
    pub total: Usage,
    pub endpoints: BTreeMap<u64, Usage>,
}
impl Usage {
    /// Simultaneously reserved terminal/callback body capacity.
    pub fn reply_bytes(&self) -> usize {
        self.slots * 2 * MAX_READ
            + self.render_bytes / TRACK_RENDER_BYTES
                * retromount_protocol::native::artifact::MAX_TRACK_SET_CONTROL
    }
    pub fn peak_reply_bytes(&self) -> usize {
        self.peak_reply_capacity
    }
    /// Application queue entries. Each management slot separately covers four
    /// entries, including the writer's one possible residual cancellation.
    pub fn dispatch_entries(&self) -> usize {
        self.slots * 4
    }
    pub fn peak_dispatch_entries(&self) -> usize {
        self.peak_slots * 4
    }
    fn add_leases(&mut self, n: usize) {
        self.leases += n;
        self.peak_leases = self.peak_leases.max(self.leases);
    }
    fn add_export(&mut self) {
        self.exports += 1;
        self.peak_exports = self.peak_exports.max(self.exports);
    }
    fn management(&mut self) {
        self.bytes += MANAGEMENT_BYTES;
        self.peak_bytes = self.peak_bytes.max(self.bytes);
        self.management_slots += 1;
        self.peak_management_slots = self.peak_management_slots.max(self.management_slots);
    }
    fn lanes(&mut self, n: usize) {
        self.slots += n;
        self.bytes += n * LANE_BYTES;
        self.peak_slots = self.peak_slots.max(self.slots);
        self.peak_reply_capacity = self.peak_reply_capacity.max(self.reply_bytes());
        self.peak_bytes = self.peak_bytes.max(self.bytes);
    }
    fn free(&mut self, n: usize) {
        self.slots -= n;
        self.bytes -= n * LANE_BYTES;
    }
}

pub(super) fn full() -> io::Error {
    io::Error::new(
        io::ErrorKind::WouldBlock,
        "native resource budget exhausted",
    )
}
pub(super) struct Runtime {
    pub budget: Budget,
    pub closed: AtomicBool,
    pub usage: Mutex<Accounting>,
    settled: Condvar,
}
/// Immutable graph expansion. Host-wide hard caps bound even custom budgets.
pub(crate) type Plan = Vec<(u64, u16)>;
impl Runtime {
    pub fn new(budget: Budget) -> Arc<Self> {
        Arc::new(Self {
            budget,
            closed: AtomicBool::new(false),
            usage: Mutex::default(),
            settled: Condvar::new(),
        })
    }
    pub fn activate(self: &Arc<Self>, generation: u64) -> io::Result<GenerationBudget> {
        let mut a = self.usage.lock().unwrap();
        let mut global = HOST_USED.lock().unwrap();
        if global.bytes + MANAGEMENT_BYTES > HOST_BYTES
            || global.management_slots >= super::process::MAX_CHILDREN
            || a.total.bytes + MANAGEMENT_BYTES > self.budget.bytes
        {
            return Err(full());
        }
        a.endpoints.entry(generation).or_default().management();
        a.total.management();
        global.management();
        Ok(GenerationBudget {
            runtime: self.clone(),
            generation,
        })
    }
    pub fn retire(&self, generation: u64) {
        let mut a = self.usage.lock().unwrap();
        let u = a.endpoints.get_mut(&generation).unwrap();
        let (leases, exports) = (
            std::mem::take(&mut u.leases),
            std::mem::take(&mut u.exports),
        );
        u.management_slots = 0;
        u.bytes -= MANAGEMENT_BYTES;
        let mut global = HOST_USED.lock().unwrap();
        for total in [&mut a.total, &mut global] {
            total.management_slots -= 1;
            total.bytes -= MANAGEMENT_BYTES;
            total.leases -= leases;
            total.exports -= exports;
        }
    }
    pub fn wait_settled(&self, timeout: Duration) {
        drop(
            self.settled
                .wait_timeout_while(self.usage.lock().unwrap(), timeout, |a| a.total.slots != 0)
                .unwrap(),
        );
    }
    fn reserve(
        self: &Arc<Self>,
        plan: &[(u64, u16)],
        open: bool,
        track_set: bool,
    ) -> io::Result<Reservation> {
        let mut used = self.usage.lock().unwrap();
        let mut global = HOST_USED.lock().unwrap();
        let mut counts = BTreeMap::new();
        let n = plan.len();
        // Extended renders make one metadata-only endpoint visit.
        if track_set && n != 1 {
            return Err(full());
        }
        let extra = if track_set { TRACK_RENDER_BYTES } else { 0 };
        if self.closed.load(Ordering::Acquire)
            || n == 0
            || n > HOST_LANES - global.slots
            || global.bytes + n * LANE_BYTES + extra > HOST_BYTES
            || used.total.slots + n > self.budget.slots
            || used.total.bytes + n * LANE_BYTES + extra > self.budget.bytes
        {
            return Err(full());
        }
        for &(generation, limit) in plan {
            let need = counts.entry(generation).or_insert(0);
            *need += 1;
            let u = used
                .endpoints
                .get(&generation)
                .filter(|u| u.management_slots != 0)
                .ok_or_else(|| io::Error::new(io::ErrorKind::NotConnected, "retired dependency"))?;
            if open && u.leases + *need > self.budget.leases_per_endpoint.min(256) {
                return Err(full());
            }
            let existing = u.slots;
            if existing + *need > usize::from(limit.min(self.budget.endpoint_slots)) {
                return Err(full());
            }
        }
        let mut leases = Vec::new();
        for (&id, &count) in &counts {
            let u = used.endpoints.get_mut(&id).unwrap();
            u.lanes(count);
            if open {
                u.add_leases(count);
                for _ in 0..count {
                    leases.push(Resource {
                        runtime: self.clone(),
                        generation: id,
                        lease: true,
                    });
                }
            }
        }
        if open {
            used.total.add_leases(n);
            global.add_leases(n);
        }
        used.total.lanes(n);
        global.lanes(n);
        let buffers = track_set.then(|| {
            let generation = plan[0].0;
            used.endpoints.get_mut(&generation).unwrap().charge_render();
            used.total.charge_render();
            global.charge_render();
            RenderBuffers {
                runtime: self.clone(),
                generation,
            }
        });
        Ok(Reservation {
            buffers,
            runtime: self.clone(),
            counts,
            leases,
            n,
        })
    }
}
// Wire, serialization and decoded string copies plus serde's buffered enum
// nodes. The dispatcher limits structural delimiters to 8192 before parsing.
const TRACK_RENDER_BYTES: usize =
    8 * retromount_protocol::native::artifact::MAX_TRACK_SET_CONTROL + 8192 * 512;

impl Usage {
    fn charge_render(&mut self) {
        self.bytes += TRACK_RENDER_BYTES;
        self.render_bytes += TRACK_RENDER_BYTES;
        self.peak_reply_capacity = self.peak_reply_capacity.max(self.reply_bytes());
        self.peak_bytes = self.peak_bytes.max(self.bytes);
    }
    fn release_render(&mut self) {
        self.bytes -= TRACK_RENDER_BYTES;
        self.render_bytes -= TRACK_RENDER_BYTES;
    }
}
pub(super) struct RenderBuffers {
    runtime: Arc<Runtime>,
    generation: u64,
}
impl Drop for RenderBuffers {
    fn drop(&mut self) {
        let mut used = self.runtime.usage.lock().unwrap();
        used.endpoints
            .get_mut(&self.generation)
            .unwrap()
            .release_render();
        used.total.release_render();
        HOST_USED.lock().unwrap().release_render();
    }
}

pub(super) struct GenerationBudget {
    runtime: Arc<Runtime>,
    generation: u64,
}
impl Drop for GenerationBudget {
    fn drop(&mut self) {
        self.runtime.retire(self.generation);
    }
}
struct Reservation {
    buffers: Option<RenderBuffers>,
    runtime: Arc<Runtime>,
    counts: BTreeMap<u64, usize>,
    leases: Vec<Resource>,
    n: usize,
}
impl Drop for Reservation {
    fn drop(&mut self) {
        let mut used = self.runtime.usage.lock().unwrap();
        HOST_USED.lock().unwrap().free(self.n);
        used.total.free(self.n);
        for (id, count) in &self.counts {
            used.endpoints.get_mut(id).unwrap().free(*count);
        }
        self.runtime.settled.notify_all();
    }
}

#[derive(Default, Clone)]
pub struct Cancellation(Arc<AtomicBool>);
thread_local! {
    static TOKEN: RefCell<Cancellation> = RefCell::default();
    static ACTIVE: RefCell<Option<Context>> = const { RefCell::new(None) };
}

impl Cancellation {
    pub(crate) fn check_current() -> io::Result<()> {
        if TOKEN.with_borrow(|token| token.0.load(Ordering::Acquire)) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "presentation cancelled",
            ));
        }
        Ok(())
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }
    /// Apply cancellation to synchronous Reader operations on this calling thread.
    pub fn scope<T>(&self, f: impl FnOnce() -> T) -> T {
        struct Restore(Cancellation);
        impl Drop for Restore {
            fn drop(&mut self) {
                TOKEN.set(self.0.clone());
            }
        }
        let _restore = Restore(TOKEN.replace(self.clone()));
        f()
    }
}

#[derive(Clone)]
pub(super) struct Context {
    token: Cancellation,
    failure: Arc<OnceLock<String>>,
    available: Arc<Mutex<BTreeMap<u64, usize>>>,
    leases: Arc<Mutex<Vec<Resource>>>,
    pub deadline: Instant,
    runtime: Arc<Runtime>,
}
impl Context {
    pub fn abort(&self, reason: &str) {
        let _ = self.failure.set(reason.to_owned());
    }
    /// Keep a trusted reader's unwind inside the worker's settlement loop.
    /// Its private reader lock poisons before we publish the failure.
    pub fn reader_call<T>(&self, read: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
        self.check()?;
        match catch_unwind(AssertUnwindSafe(read)) {
            Ok(result) => {
                self.check()?;
                result
            }
            Err(_) => {
                let reason = "upstream reader panicked";
                self.abort(reason);
                Err(io::Error::other(reason))
            }
        }
    }
    pub fn take_lease(&self, id: u64) -> io::Result<Resource> {
        let mut leases = self.leases.lock().unwrap();
        let position = leases
            .iter()
            .position(|p| p.generation == id)
            .ok_or_else(full)?;
        Ok(leases.swap_remove(position))
    }
    pub fn enter(&self, generation: u64) -> io::Result<Visit<'_>> {
        self.check()?;
        let mut counts = self.available.lock().unwrap();
        let remaining = counts
            .get_mut(&generation)
            .filter(|n| **n > 0)
            .ok_or_else(full)?;
        *remaining -= 1;
        Ok(Visit {
            ctx: self,
            generation,
        })
    }
    pub fn cancelled(&self) -> bool {
        self.failure.get().is_some()
            || self.token.0.load(Ordering::Acquire)
            || self.runtime.closed.load(Ordering::Acquire)
            || Instant::now() >= self.deadline
    }
    pub fn check(&self) -> io::Result<()> {
        if let Some(failure) = self.failure.get() {
            return Err(io::Error::new(io::ErrorKind::NotConnected, failure.clone()));
        }
        if self.cancelled() {
            Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "native operation cancelled or expired",
            ))
        } else {
            Ok(())
        }
    }
}

pub(super) struct Visit<'a> {
    ctx: &'a Context,
    generation: u64,
}
impl Drop for Visit<'_> {
    fn drop(&mut self) {
        *self
            .ctx
            .available
            .lock()
            .unwrap()
            .get_mut(&self.generation)
            .unwrap() += 1;
    }
}

enum Outcome<T> {
    Waiting,
    Cancelled,
    Finished(io::Result<T>, Reservation),
}

/// One worker owns the reservation through settlement and invokes nested
/// broker reads on its stack. The caller can return while this worker lives.
pub(super) fn run<T: Send + 'static>(
    runtime: &Arc<Runtime>,
    plan: &[(u64, u16)],
    open: bool,
    work: impl FnOnce(&Context) -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    run_with_render_buffers(runtime, plan, open, false, work).map(|(result, _)| result)
}

/// Atomically charge the lane and its optional extended control buffers.
/// On success the caller owns the latter through validation and VFS construction.
pub(super) fn run_with_render_buffers<T: Send + 'static>(
    runtime: &Arc<Runtime>,
    plan: &[(u64, u16)],
    open: bool,
    track_set: bool,
    work: impl FnOnce(&Context) -> io::Result<T> + Send + 'static,
) -> io::Result<(T, Option<RenderBuffers>)> {
    if let Some(ctx) = ACTIVE.with_borrow(Clone::clone) {
        if !Arc::ptr_eq(runtime, &ctx.runtime) {
            return Err(io::Error::other("foreign dependency session"));
        }
        ctx.check()?;
        if track_set {
            return Err(io::Error::other(
                "track set render requires its own admission",
            ));
        }
        return work(&ctx).map(|result| (result, None));
    }
    let mut reservation = runtime.reserve(plan, open, track_set)?;
    let ctx = Context {
        token: TOKEN.with_borrow(Clone::clone),
        failure: Default::default(),
        available: Arc::new(Mutex::new(reservation.counts.clone())),
        leases: Arc::new(Mutex::new(std::mem::take(&mut reservation.leases))),
        deadline: Instant::now() + runtime.budget.timeout.min(Duration::from_secs(30)),
        runtime: runtime.clone(),
    };
    ctx.check()?;
    let worker = ctx.clone();
    let outcome = Arc::new((Mutex::new(Outcome::Waiting), Condvar::new()));
    let completion = outcome.clone();
    std::thread::Builder::new()
        .name("provider-operation".into())
        .spawn(move || {
            ACTIVE.set(Some(worker.clone()));
            let result = worker.check().and_then(|()| work(&worker));
            ACTIVE.set(None);
            worker.leases.lock().unwrap().clear();
            let mut state = completion.0.lock().unwrap();
            if worker.cancelled() || matches!(*state, Outcome::Cancelled) {
                *state = Outcome::Cancelled;
                completion.1.notify_one();
                drop(state);
                // Dispose of any late successful open/export before freeing its reservation.
                drop(result);
                drop(reservation);
            } else {
                *state = Outcome::Finished(result, reservation);
                completion.1.notify_one();
            }
        })?;
    let mut state = outcome.0.lock().unwrap();
    loop {
        match std::mem::replace(&mut *state, Outcome::Waiting) {
            Outcome::Finished(result, mut reservation) => {
                return result.map(|value| (value, reservation.buffers.take()))
            }
            Outcome::Cancelled => return Err(ctx.check().unwrap_err()),
            Outcome::Waiting => (),
        }
        if let Err(e) = ctx.check() {
            *state = Outcome::Cancelled;
            return Err(e);
        }
        state = outcome
            .1
            .wait_timeout(state, Duration::from_millis(2))
            .unwrap()
            .0;
    }
}

pub(super) struct Resource {
    runtime: Arc<Runtime>,
    generation: u64,
    lease: bool,
}
impl Resource {
    pub fn export(runtime: &Arc<Runtime>, generation: u64) -> io::Result<Self> {
        let mut a = runtime.usage.lock().unwrap();
        let u = a
            .endpoints
            .get_mut(&generation)
            .filter(|u| u.management_slots > 0)
            .ok_or_else(full)?;
        if u.exports >= runtime.budget.exports_per_endpoint.min(128) {
            return Err(full());
        }
        u.add_export();
        a.total.add_export();
        HOST_USED.lock().unwrap().add_export();
        Ok(Self {
            runtime: runtime.clone(),
            generation,
            lease: false,
        })
    }
}
impl Drop for Resource {
    fn drop(&mut self) {
        let mut a = self.runtime.usage.lock().unwrap();
        let u = a.endpoints.get_mut(&self.generation).unwrap();
        if self.lease {
            if u.leases > 0 {
                u.leases -= 1;
                a.total.leases -= 1;
                HOST_USED.lock().unwrap().leases -= 1;
            }
        } else if u.exports > 0 {
            u.exports -= 1;
            a.total.exports -= 1;
            HOST_USED.lock().unwrap().exports -= 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_and_host_reservations_rollback_as_one_transaction() {
        // This saturates the real process-wide budget. Other unit tests now
        // enumerate files through live provider sessions in parallel.
        const ISOLATED: &str = "RETROMOUNT_TEST_ADMISSION_BUDGET";
        if std::env::var_os(ISOLATED).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "native::admission::tests::session_and_host_reservations_rollback_as_one_transaction"])
                .env(ISOLATED, "1").output().unwrap();
            assert!(output.status.success(), "{output:?}");
            assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
            return;
        }
        let budget = Budget {
            slots: 64,
            bytes: 65 * LANE_BYTES,
            ..Budget::default()
        };
        let a = Runtime::new(budget);
        let b = Runtime::new(budget);
        let _endpoints: Vec<_> = [(&a, 1), (&a, 2), (&b, 3), (&b, 4), (&b, 5)]
            .into_iter()
            .map(|(runtime, generation)| runtime.activate(generation).unwrap())
            .collect();
        let pair = |x, y| [vec![(x, 16); 16], vec![(y, 16); 16]].concat();
        let first = a.reserve(&pair(1, 2), false, false).unwrap();
        // Endpoint 5 has room, but the last visit would exceed endpoint 3.
        let second = b.reserve(&[(3, 1)], false, false).unwrap();
        assert!(b.reserve(&[(5, 1), (3, 1)], true, false).is_err());
        assert_eq!(b.usage.lock().unwrap().endpoints[&5].peak_leases, 0);
        drop(second);
        let second = b.reserve(&pair(3, 4), false, false).unwrap();
        assert_eq!(host_usage().slots, 64);
        assert!(b.reserve(&[(5, 1)], false, false).is_err());
        assert_eq!(b.usage.lock().unwrap().endpoints[&5].peak_slots, 0);
        drop((first, second));
        assert_eq!(host_usage().slots, 0);
        assert!(b.reserve(&[(5, 1)], false, false).is_ok());
        let small = Runtime::new(Budget {
            bytes: MANAGEMENT_BYTES + LANE_BYTES,
            ..Budget::default()
        });
        let _small = small.activate(6).unwrap();
        assert!(small.reserve(&[(6, 1)], false, true).is_err());
        assert_eq!(small.usage.lock().unwrap().total.peak_slots, 0);
        assert_eq!(small.usage.lock().unwrap().total.bytes, MANAGEMENT_BYTES);
        let mut reserved = b.reserve(&[(5, 1)], false, true).unwrap();
        let buffers = reserved.buffers.take();
        drop(reserved);
        assert_eq!(
            b.usage.lock().unwrap().endpoints[&5].render_bytes,
            TRACK_RENDER_BYTES
        );
        drop(buffers);
        assert_eq!(
            b.usage.lock().unwrap().endpoints[&5].bytes,
            MANAGEMENT_BYTES
        );
    }
}
