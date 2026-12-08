use std::collections::BTreeMap;
use std::io;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;

use retromount_protocol::native::{
    Advertisement, Control, Limits, Operation, Provider, Signature, PROTOCOL,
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

struct Instance {
    process: process::Serving,
    generation: u64,
    limits: Limits,
}

type Startup<T> = OnceLock<io::Result<T>>;

struct Slot<'a> {
    entry: &'a Entry,
    provider: &'a Provider,
    probe: Startup<Advertisement>,
    serving: Startup<Instance>,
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

    fn start(&self) -> io::Result<Instance> {
        let probe = self.probe()?;
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let generation = NEXT
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .map_err(|_| io::Error::other("provider generations exhausted"))?;
        let limits = Limits::HOST
            .negotiate(probe.limits)
            .map_err(io::Error::other)?;
        let hello = Control::Hello {
            generation,
            protocol: PROTOCOL,
            limits: Limits::HOST,
        };
        let process = process::Serving::start(self.entry, hello, |response| {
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
        Ok(Instance {
            process,
            generation,
            limits,
        })
    }
}

/// An inventory supplies immutable metadata. Each session owns its own single-flight
/// slots. Exclusive shutdown waits for all outstanding borrows by construction.
pub struct Session<'a> {
    slots: BTreeMap<&'a str, Slot<'a>>,
}

impl<'a> Session<'a> {
    pub fn new(inventory: &'a Inventory) -> Self {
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
        Self { slots }
    }

    fn slot(&self, id: &str) -> io::Result<&Slot<'a>> {
        self.slots
            .get(id)
            .ok_or_else(|| io::Error::other(format!("no eligible provider {id}")))
    }

    pub fn probe(&self, id: &str) -> io::Result<&Advertisement> {
        self.slot(id)?.probe()
    }

    pub fn bind(&self, id: &str, operation: &str, required: &Signature) -> io::Result<Binding> {
        let slot = self.slot(id)?;
        let op = slot
            .provider
            .operations
            .iter()
            .find(|op| op.id == operation && &op.signature == required)
            .ok_or_else(|| {
                io::Error::other(format!("no matching operation signature for {operation}"))
            })?;
        let instance = slot.cached(&slot.serving, "serve", || slot.start())?;
        instance.process.check()?;
        Ok(Binding {
            provider_id: id.into(),
            implementation_version: slot.provider.implementation_version.clone(),
            generation: instance.generation,
            pid: instance.process.pid,
            limits: instance.limits,
            protocol: PROTOCOL,
            operation: op.clone(),
        })
    }

    /// Close one provider and permanently remove its eligibility from this session.
    pub fn retire(&mut self, id: &str) {
        self.slots.remove(id);
    }

    /// Consume the session and synchronously stop and reap its serving children.
    pub fn shutdown(self) {
        drop(self);
    }
}
