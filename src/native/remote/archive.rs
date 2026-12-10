//! One charged namespace export describes every member. Only an actual open
//! reserves a lease. Stored slices retain the admitted local backing directly.
use super::*;
use crate::native::{
    resolution::{BoundInput, Outcome, Request as Resolve, Selected, Target},
    Binding, Session,
};
use retromount_protocol::native::{
    container::{lookup_key, Backing, Member, Query},
    contracts::{ContainerId, Contract},
    source::{MAX_NAME_BYTES, MAX_OBJECTS},
};

pub(crate) struct Archive {
    owned: Arc<Owned>,
    dependency: Dependency,
    pub binding: Binding,
    total: u32,
}
impl Archive {
    pub fn bind(
        session: &Session<'_>,
        contract: Contract<ContainerId>,
        input: &InputContent,
    ) -> io::Result<Self> {
        let (resolution, selected) = session.resolve_execution(
            Resolve {
                target: Target::Container(contract.clone()),
                guarantees: Default::default(),
            },
            BoundInput::Archive(contract.clone(), input),
            session.container_policy.clone(),
            None,
        );
        let (Outcome::Bound(binding), Some(Selected::Native(execution))) =
            (&resolution.outcome, selected)
        else {
            return Err(io::Error::other(format!(
                "required container {}@{}: {:?}; pin {:?}; candidates {:?}",
                contract.id,
                contract.major,
                resolution.outcome,
                resolution.policy.pin,
                resolution
                    .candidates
                    .iter()
                    .filter(|c| c.operation.role == retromount_protocol::native::Role::Container)
                    .collect::<Vec<_>>()
            )));
        };
        let (caller, grant) = input.handle.grant().ok_or_else(invalid)?.credentials();
        let dependency = caller.dependency(grant, Access::RandomAccess)?;
        // Selected archives are checked local OS content. Nested containers
        // require a separate contract and transitive admission plan.
        if dependency.remote()?.is_some() {
            return Err(invalid());
        }
        let archive = dependency.clone();
        let i = execution.operation.instance;
        let request = Request::BindArchive {
            operation: execution.operation.operation.id,
            archive: Offer {
                length: archive.length(),
                mode: Mode::RandomAccess,
            },
        };
        let (owned, total) = admission::run(
            &i.runtime.clone(),
            &[(i.generation, i.limits.in_flight)],
            false,
            move |ctx| {
                let charge = Resource::export(&i.runtime, i.generation)?;
                let mut reader = archive.open()?;
                reader.check_stable()?;
                let mut invalid_callback = false;
                let (id, frame) = i.process.call(ctx, request, |up| {
                    if up.dependency != 0 || up.count == 0 || up.count as usize > MAX_READ {
                        invalid_callback = true;
                        return Err(invalid());
                    }
                    upstream_read(reader.as_mut(), up)
                })?;
                if invalid_callback {
                    i.process.stop();
                    return Err(invalid());
                }
                match serde_json::from_slice(&frame.body)? {
                    Reply::ArchiveBound {
                        namespace,
                        total,
                        dependency: 0,
                    } if namespace == id && total as usize <= MAX_OBJECTS => {
                        let owned = Arc::new(Owned {
                            id,
                            instance: i,
                            lease: false,
                            _charge: charge,
                        });
                        reader.check_stable()?;
                        Ok((owned, total))
                    }
                    Reply::SourceError { kind, message } => {
                        Err(io::Error::new(io::ErrorKind::from(kind), message))
                    }
                    _ => {
                        i.process.stop();
                        Err(invalid())
                    }
                }
            },
        )?;
        Ok(Self {
            binding: binding.clone(),
            dependency,
            owned,
            total,
        })
    }

    pub fn check(&self) -> io::Result<()> {
        self.dependency.open()?.check_stable()?;
        self.owned.instance.process.check()
    }

    pub fn collect(&self, query: Query) -> io::Result<Vec<Member>> {
        let i = &self.owned.instance;
        let mut entries: Vec<Member> = Vec::new();
        let mut bytes = 0usize;
        let mut expected = match query {
            Query::All => Some(self.total),
            Query::Resolve { .. } => Some(1),
            _ => None,
        };
        loop {
            let offset = entries.len() as u32;
            let request = Request::ArchivePage {
                namespace: self.owned.id,
                query: query.clone(),
                offset,
            };
            let instance = i.clone();
            let reply = admission::run(
                &i.runtime,
                &[(i.generation, i.limits.in_flight)],
                false,
                move |ctx| {
                    let (_, frame) = instance.process.call(ctx, request, |_| Err(invalid()))?;
                    Ok(serde_json::from_slice::<Reply>(&frame.body)?)
                },
            )?;
            let page = match reply {
                Reply::ArchivePage { page } => page,
                Reply::SourceError { kind, message } => {
                    return Err(io::Error::new(io::ErrorKind::from(kind), message))
                }
                _ => return Err(invalid()),
            };
            let end = offset + page.entries.len() as u32;
            if page.namespace != self.owned.id
                || page.offset != offset
                || page.total > self.total
                || *expected.get_or_insert(page.total) != page.total
                || end > page.total
                || page.next != (end < page.total).then_some(end)
                || (page.next.is_some() && offset == end)
            {
                i.process.stop();
                return Err(invalid());
            }
            for member in page.entries {
                bytes += member.key.len() + member.decoded.len();
                if bytes > MAX_NAME_BYTES
                    || member.id >= self.total
                    || member.dependency != 0
                    || lookup_key("", &member.decoded).ok().as_ref() != Some(&member.key)
                    || entries.last().is_some_and(|m| m.key >= member.key)
                    || matches!(query, Query::All) && member.id as usize != entries.len()
                {
                    i.process.stop();
                    return Err(invalid());
                }
                entries.push(member);
            }
            if page.next.is_none() {
                return Ok(entries);
            }
        }
    }

    pub fn content(&self, member: &Member) -> io::Result<InputContent> {
        match (&member.backing, member.mode) {
            (Backing::Slice { offset }, Mode::RandomAccess) => {
                self.dependency.slice_input(*offset, member.length)
            }
            (Backing::Reader {}, Mode::Replay) => {
                let i = &self.owned.instance;
                let export = Arc::new(RemoteExport {
                    instance: i.clone(),
                    binding: ReaderBinding::Member(self.owned.clone(), member.id),
                    length: member.length,
                    access: Access::Replay,
                    depth: 1,
                    plan: vec![(i.generation, i.limits.in_flight)],
                    dependencies: [(0, self.dependency.clone())].into(),
                });
                Ok(InputContent::with_mode(
                    member.length,
                    Access::Replay,
                    ReaderHandle::from_remote(export),
                ))
            }
            _ => Err(invalid()),
        }
    }
}
