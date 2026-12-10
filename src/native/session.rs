use super::admission::{Accounting, Budget, Runtime};
use super::remote::BoundOperation;
use std::collections::BTreeMap;
use std::io;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use retromount_protocol::native::{
    Advertisement, Control, Limits, Operation, Provider, RuntimeOp, Signature, PROTOCOL,
};
use serde::Serialize;

use super::{process, Entry, Inventory, Status};

/// Snapshot describing a successfully checked operation. Process authority stays in Session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Binding {
    pub provider_id: String,
    pub implementation_version: String,
    pub generation: u64,
    pub pid: u32,
    pub protocol: u16,
    pub limits: Limits,
    pub operation: Operation,
}

pub(super) struct Instance {
    pub runtime: Arc<Runtime>,
    pub process: process::Serving,
    pub generation: u64,
    pub limits: Limits,
}

type Startup<T> = OnceLock<io::Result<T>>;

struct Slot<'a> {
    entry: &'a Entry,
    provider: &'a Provider,
    probe: Startup<Advertisement>,
    serving: Startup<Arc<Instance>>,
}

fn check_advertisement(mut ad: Advertisement, provider: &Provider) -> io::Result<Advertisement> {
    ad.provider.normalize().map_err(io::Error::other)?;
    if &ad.provider != provider {
        return Err(io::Error::other("advertisement differs from descriptor"));
    }
    Limits::HOST
        .negotiate(ad.limits)
        .map_err(io::Error::other)?;
    Ok(ad)
}

impl Slot<'_> {
    fn cached<'b, T>(
        &self,
        slot: &'b Startup<T>,
        mode: &str,
        start: impl FnOnce() -> io::Result<T>,
    ) -> io::Result<&'b T> {
        slot.get_or_init(start).as_ref().map_err(|e| {
            io::Error::new(
                e.kind(),
                format!(
                    "{mode} {} at {}: {e}",
                    self.provider.id,
                    self.entry.origin.display()
                ),
            )
        })
    }

    fn probe(&self) -> io::Result<&Advertisement> {
        self.cached(&self.probe, "probe", || {
            let Control::Advertisement { advertisement } = process::probe(self.entry)? else {
                return Err(io::Error::other("expected probe advertisement"));
            };
            check_advertisement(advertisement, self.provider)
        })
    }

    fn start(&self, runtime: Arc<Runtime>) -> io::Result<Arc<Instance>> {
        let probe = self.probe()?;
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let generation = NEXT
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .map_err(|_| io::Error::other("provider generations exhausted"))?;
        let offer = Limits {
            in_flight: runtime.budget.endpoint_slots.min(Limits::HOST.in_flight),
            control_bytes: if probe.runtime_operations.contains(&RuntimeOp::TrackSetUtf8) {
                retromount_protocol::native::artifact::MAX_TRACK_SET_CONTROL as u32
            } else {
                Limits::HOST.control_bytes
            },
        };
        let limits = offer.negotiate(probe.limits).map_err(io::Error::other)?;
        let hello = Control::Hello {
            generation,
            protocol: PROTOCOL,
            limits: offer,
        };
        let process =
            process::Serving::start(self.entry, hello, limits, runtime.clone(), |response| {
                let Control::Ready {
                    generation: echoed,
                    protocol,
                    limits: accepted,
                    advertisement,
                } = response
                else {
                    return Err(io::Error::other("expected serving ready frame"));
                };
                if echoed != generation || protocol != PROTOCOL || accepted != limits {
                    return Err(io::Error::other(
                        "serving generation, protocol or negotiated limits differ",
                    ));
                }
                if &check_advertisement(advertisement, self.provider)? != probe {
                    return Err(io::Error::other("serving advertisement differs from probe"));
                }
                Ok(())
            })?;
        Ok(Arc::new(Instance {
            runtime,
            process,
            generation,
            limits,
        }))
    }
}

/// An inventory supplies immutable metadata. Each session owns its own single-flight
/// slots. Exports can retain an instance after preparation drops the session.
pub struct Session<'a> {
    pub(super) inventory: &'a Inventory,
    pub(crate) decoder_policies: BTreeMap<
        retromount_protocol::native::Contract<
            retromount_protocol::native::contracts::InputFormatId,
        >,
        super::resolution::Policy,
    >,
    pub(crate) container_policy: super::resolution::Policy,
    pub(crate) source_policy: super::resolution::Policy,
    pub(crate) adapters: Vec<crate::output::v2::adapters::Adapter>,
    runtime: Arc<Runtime>,
    slots: BTreeMap<&'a str, Slot<'a>>,
}

impl<'a> Session<'a> {
    pub fn new(inventory: &'a Inventory) -> Self {
        Self::with_budget(inventory, Budget::default())
    }

    /// Standalone decoding may receive a ZIP member admitted by an earlier enumeration.
    /// Join its admission runtime before starting any generation in this session.
    pub(crate) fn use_input_runtime(
        &mut self,
        content: &crate::core::input_content::InputContent,
    ) -> io::Result<()> {
        if let Some(binding) = content.handle.grant() {
            let (recipient, grant) = binding.credentials();
            if let Some(remote) = recipient.dependency(grant, content.mode())?.remote()? {
                self.runtime = remote.runtime();
            }
        }
        Ok(())
    }

    pub fn with_budget(inventory: &'a Inventory, budget: Budget) -> Self {
        let slots = inventory
            .entries()
            .iter()
            .filter(|e| e.status == Status::Eligible)
            .map(|entry| {
                let provider = &entry.descriptor.as_ref().unwrap().provider;
                (
                    provider.id.as_str(),
                    Slot {
                        entry,
                        provider,
                        probe: OnceLock::new(),
                        serving: OnceLock::new(),
                    },
                )
            })
            .collect();
        Self {
            inventory,
            adapters: vec![],
            decoder_policies: Default::default(),
            container_policy: Default::default(),
            source_policy: Default::default(),
            slots,
            runtime: Runtime::new(budget),
        }
    }

    fn slot(&self, id: &str) -> io::Result<&Slot<'a>> {
        self.slots
            .get(id)
            .ok_or_else(|| io::Error::other(format!("no eligible provider {id}")))
    }

    pub fn probe(&self, id: &str) -> io::Result<&Advertisement> {
        self.slot(id)?.probe()
    }

    pub(super) fn selected(
        &self,
        id: &str,
        operation: &str,
        required: &Signature,
    ) -> io::Result<(&Arc<Instance>, &Operation)> {
        let slot = self.slot(id)?;
        let op = slot
            .provider
            .operations
            .iter()
            .find(|op| op.id == operation && &op.signature == required)
            .ok_or_else(|| {
                io::Error::other(format!("no matching operation signature for {operation}"))
            })?;
        if let Some(reason) = slot.entry.operation_errors.get(operation) {
            return Err(io::Error::other(reason.clone()));
        }
        self.check_runtime(id, required)?;
        let instance = slot.cached(&slot.serving, "serve", || slot.start(self.runtime.clone()))?;
        instance.process.check()?;
        Ok((instance, op))
    }

    /// Probe support before ranking. Serving must repeat the same advertisement.
    pub(super) fn check_runtime(&self, id: &str, signature: &Signature) -> io::Result<()> {
        for op in &signature.requires {
            if *op == RuntimeOp::CheckInput {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    format!("host lacks {op:?}"),
                ));
            }
        }
        let ad = self.probe(id)?;
        if signature.requires.contains(&RuntimeOp::TrackSetUtf8)
            && ad.limits.control_bytes
                < retromount_protocol::native::artifact::MAX_TRACK_SET_CONTROL as u32
        {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "track_set_utf8 control ceiling too small",
            ));
        }
        if let Some(missing) = signature.requires.difference(&ad.runtime_operations).next() {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                format!("provider lacks {missing:?}"),
            ));
        }
        Ok(())
    }

    pub fn catalogue(&self) -> &super::catalogue::Catalogue {
        self.inventory.catalogue()
    }

    pub fn bind(&self, id: &str, operation: &str, required: &Signature) -> io::Result<Binding> {
        let (instance, op) = self.selected(id, operation, required)?;
        self.binding(id, instance, op)
    }

    pub(super) fn binding(
        &self,
        id: &str,
        instance: &Instance,
        op: &Operation,
    ) -> io::Result<Binding> {
        Ok(Binding {
            provider_id: id.into(),
            implementation_version: self.slot(id)?.provider.implementation_version.clone(),
            generation: instance.generation,
            pid: instance.process.pid,
            limits: instance.limits,
            protocol: PROTOCOL,
            operation: op.clone(),
        })
    }

    /// Resolve a live operation independently of the printable Binding snapshot.
    pub fn operation(
        &self,
        id: &str,
        operation: &str,
        required: &Signature,
    ) -> io::Result<BoundOperation> {
        let (instance, operation) = self.selected(id, operation, required)?;
        let slot = self.slot(id)?;
        if !slot
            .probe()?
            .runtime_operations
            .contains(&RuntimeOp::BrokeredReads)
        {
            return Err(io::Error::other("provider lacks brokered reads"));
        }
        Ok(BoundOperation::new(instance.clone(), operation.clone()))
    }

    pub(crate) fn check_binding(&self, binding: &Binding) -> io::Result<()> {
        let slot = self.slot(&binding.provider_id)?;
        let instance = slot
            .serving
            .get()
            .and_then(|r| r.as_ref().ok())
            .filter(|i| i.generation == binding.generation)
            .ok_or_else(|| io::Error::other("intake generation retired"))?;
        instance
            .process
            .check()
            .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", binding.operation.id)))
    }

    pub fn accounting(&self) -> Accounting {
        self.runtime.usage.lock().unwrap().clone()
    }

    /// Close one provider and permanently remove its eligibility from this session.
    pub fn retire(&mut self, id: &str) {
        if let Some(slot) = self.slots.remove(id) {
            if let Some(Ok(instance)) = slot.serving.get() {
                instance.process.stop();
            }
        }
    }

    /// Consume the session and synchronously stop and reap its serving children.
    pub fn shutdown(self) {
        self.runtime.closed.store(true, Ordering::Release);
        self.runtime
            .wait_settled(std::time::Duration::from_millis(250));
        for slot in self.slots.values() {
            if let Some(Ok(instance)) = slot.serving.get() {
                instance.process.stop();
            }
        }
        self.runtime.wait_settled(std::time::Duration::from_secs(1));
    }
}
