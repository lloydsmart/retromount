//! Session-bound namespace exchange. Only a checked member can reach file admission.
use super::{
    admission,
    resolution::{BoundInput, Outcome, Request as ResolutionRequest, Selected, Target},
    Binding, BoundOperation, Session,
};
use retromount_protocol::native::{
    serving::{invalid, Reply, Request},
    source::{Cursor, Entry, NativePath, Query, MAX_NAME_BYTES, MAX_OBJECTS},
};
use std::{
    fmt, io,
    sync::atomic::{AtomicU64, Ordering},
};

pub(crate) struct SourceClient {
    pub binding: Binding,
    operation: BoundOperation,
    pub namespace: u64,
}

impl fmt::Debug for SourceClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SourceClient")
            .field("namespace", &self.namespace)
            .field("binding", &self.binding)
            .finish()
    }
}

impl SourceClient {
    pub fn bind(session: &Session<'_>) -> io::Result<Self> {
        let (resolution, selected) = session.resolve_execution(
            ResolutionRequest {
                target: Target::FilesystemNamespace,
                guarantees: Default::default(),
            },
            BoundInput::Collection,
            session.source_policy.clone(),
            None,
        );
        let (Outcome::Bound(binding), Some(Selected::Native(execution))) =
            (&resolution.outcome, selected)
        else {
            return Err(io::Error::other(format!(
                "required filesystem_namespace source operation: {:?}; pin {:?}; candidates {:?}",
                resolution.outcome,
                resolution.policy.pin,
                resolution
                    .candidates
                    .iter()
                    .filter(|c| c.operation.role == retromount_protocol::native::Role::Source)
                    .collect::<Vec<_>>()
            )));
        };
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let namespace = NEXT
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .map_err(|_| io::Error::other("source namespace IDs exhausted"))?;
        Ok(Self {
            binding: binding.clone(),
            operation: execution.operation,
            namespace,
        })
    }

    pub fn check(&self) -> io::Result<()> {
        self.operation.instance.process.check()
    }

    pub fn collect(&self, mut query: Query) -> io::Result<Vec<Entry>> {
        let single = matches!(
            query,
            Query::Enumerate {
                selected: Some(_),
                ..
            } | Query::Resolve { .. }
                | Query::Sibling { .. }
        );
        let mut first = None;
        let mut entries: Vec<Entry> = Vec::new();
        let mut bytes = 0;
        let mut previous: Option<NativePath> = None;
        loop {
            let instance = self.operation.instance.clone();
            let request = Request::Namespace {
                operation: self.operation.operation.id.clone(),
                namespace: self.namespace,
                query,
            };
            let result = admission::run(
                &instance.runtime.clone(),
                &[(instance.generation, instance.limits.in_flight)],
                false,
                move |ctx| {
                    let (id, frame) = instance.process.call(ctx, request, |_| Err(invalid()))?;
                    Ok((id, serde_json::from_slice::<Reply>(&frame.body)?))
                },
            );
            // A reported lookup error completes its operation and owns no cursor.
            if let Ok((_, Reply::SourceError { kind, message })) = &result {
                return Err(io::Error::new(
                    (*kind).into(),
                    format!("{}: {message}", self.binding.operation.id),
                ));
            }
            let result = result.and_then(|(id, reply)| {
                let page = match reply {
                    Reply::SourcePage { page } => page,
                    _ => return Err(invalid()),
                };
                if (single && (page.entries.len() != 1 || page.next.is_some()))
                    || page.namespace != self.namespace
                    || entries.len() + page.entries.len() > MAX_OBJECTS
                {
                    return Err(invalid());
                }
                for entry in &page.entries {
                    bytes += entry.member.encoded_len();
                    if bytes > MAX_NAME_BYTES
                        || previous.as_ref().is_some_and(|p| p >= &entry.member)
                    {
                        return Err(io::Error::other(
                            "duplicate, unordered or oversized source membership",
                        ));
                    }
                    previous = Some(entry.member.clone());
                }
                let progress = !page.entries.is_empty();
                entries.extend(page.entries);
                if let Some(cursor) = page.next {
                    if !progress
                        || cursor
                            != (Cursor {
                                first: *first.get_or_insert(id),
                                offset: entries.len() as u32,
                            })
                    {
                        return Err(io::Error::other(
                            "invalid filesystem namespace continuation",
                        ));
                    }
                }
                Ok(page.next)
            });
            match result {
                Ok(None) => return Ok(entries),
                Ok(Some(cursor)) => query = Query::Continue { cursor },
                Err(e) => {
                    // Even cancellation racing the first page can leave a cursor
                    // on that generation. Retire it before reporting failure.
                    // Admission may reject the first visit before sending any
                    // request. There is then no cursor to reclaim.
                    if first.is_some() || e.kind() != io::ErrorKind::WouldBlock {
                        self.operation.instance.process.stop();
                    }
                    return Err(io::Error::new(
                        e.kind(),
                        format!("{}: {e}", self.binding.operation.id),
                    ));
                }
            }
        }
    }
}
