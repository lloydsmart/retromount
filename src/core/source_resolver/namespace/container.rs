//! The provider performs namespace queries. The preparation retains the
//! enumerated bindings so a lookup cannot substitute different content.
use super::*;
use crate::core::source::ContainerMember;
use crate::native::{catalogue::STANDARD_ZIP, Archive, Binding, Session};
use retromount_protocol::native::{
    container::{lookup_key, Member, Query},
    contracts::{ContainerId, Contract},
};
use std::fmt;

pub(super) struct Container {
    archive: Archive,
    contract: Contract<ContainerId>,
    path: PathBuf,
    members: Vec<(Member, InputContent)>,
}
impl fmt::Debug for Container {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Container")
            .field("binding", &self.archive.binding)
            .finish()
    }
}
impl Container {
    pub(super) fn check(&self) -> io::Result<()> {
        self.archive.check()
    }
    pub(super) fn member(&self, origin: &SourceOrigin) -> io::Result<&Member> {
        let (path, name) = match origin {
            SourceOrigin::ZipEntry {
                archive_path,
                entry_name,
            } if self.contract == *STANDARD_ZIP => (archive_path, entry_name),
            SourceOrigin::ContainerEntry(m) if m.contract == self.contract => {
                (&m.archive_path, &m.entry_name)
            }
            _ => return Err(invalid("foreign archive member")),
        };
        if path == &self.path {
            let key = lookup_key("", name)?;
            if let Ok(i) = self.members.binary_search_by(|(m, _)| m.key.cmp(&key)) {
                if self.members[i].0.decoded == *name {
                    return Ok(&self.members[i].0);
                }
            }
        }
        Err(invalid("foreign archive member"))
    }
    fn object(&self, ns: &SourceNamespace, member: &Member) -> io::Result<SourceObject> {
        let content = self.validate(member)?;
        let (source, origin) = if self.contract == *STANDARD_ZIP {
            (
                SourceRef::new(format!("zip:{}#{}", self.path.display(), member.decoded)),
                SourceOrigin::ZipEntry {
                    archive_path: self.path.clone(),
                    entry_name: member.decoded.clone(),
                },
            )
        } else {
            let member = Arc::new(ContainerMember {
                contract: self.contract.clone(),
                archive_path: self.path.clone(),
                entry_name: member.decoded.clone(),
            });
            (
                SourceRef::container(member.clone()),
                SourceOrigin::ContainerEntry(member),
            )
        };
        let mut object = SourceObject {
            name: member.decoded.clone(),
            source,
            origin,
            content: content.clone(),
            namespace: ns.clone(),
        };
        if let Some(p) = ns.preparation()? {
            p.admit(&mut object)?;
        }
        Ok(object)
    }
    fn validate(&self, member: &Member) -> io::Result<&InputContent> {
        self.members
            .get(member.id as usize)
            .filter(|(m, _)| m == member)
            .map(|(_, c)| c)
            .ok_or_else(|| invalid("inconsistent container member binding"))
    }
    pub(super) fn resolve(
        &self,
        ns: &SourceNamespace,
        origin: &SourceOrigin,
        reference: &str,
    ) -> io::Result<SourceObject> {
        let from = self.member(origin)?;
        let parent = from.key.rsplit_once('/').map_or("", |(p, _)| p);
        if reference.len() > retromount_protocol::native::MAX_CONTROL_BYTES {
            return Err(invalid("archive reference exceeds control limit"));
        }
        let expected = lookup_key(parent, reference)?;
        let entries = self.archive.collect(Query::Resolve {
            from: from.id,
            reference: reference.to_owned(),
        })?;
        match entries.as_slice() {
            [member] if member.key == expected => self.object(ns, member),
            _ => Err(invalid("foreign resolved member")),
        }
    }
    pub(super) fn siblings(&self, origin: &SourceOrigin) -> io::Result<Vec<PathBuf>> {
        let from = self.member(origin)?;
        let entries = self.archive.collect(Query::Siblings { from: from.id })?;
        let parent = Path::new(&from.key).parent();
        if self
            .members
            .iter()
            .filter(|(m, _)| Path::new(&m.key).parent() == parent)
            .count()
            != entries.len()
        {
            return Err(invalid("incomplete archive sibling set"));
        }
        entries
            .iter()
            .map(|m| {
                self.validate(m)?;
                let path = Path::new(&m.key);
                if path.parent() != parent {
                    return Err(invalid("foreign archive sibling"));
                }
                Ok(path
                    .file_name()
                    .ok_or_else(|| invalid("missing sibling name"))?
                    .into())
            })
            .collect()
    }
}

pub(crate) fn enumerate(
    path: &Path,
    contract: Contract<ContainerId>,
    session: &Session<'_>,
    preparation: Option<&Arc<Preparation>>,
) -> io::Result<(Vec<SourceObject>, Binding)> {
    let local = crate::core::source_resolver::filesystem_content(path)?;
    let account = OwnedAccount::new(Arc::new(ContentBroker::default()))?;
    let archive = Archive::bind(
        session,
        contract.clone(),
        &account.register(local.handle.clone(), local.size, local.mode())?,
    )?;
    let binding = archive.binding.clone();
    let members = archive
        .collect(Query::All)?
        .into_iter()
        .map(|m| {
            let content = archive.content(&m)?;
            Ok((m, content))
        })
        .collect::<io::Result<Vec<_>>>()?;
    let container = Arc::new(Container {
        archive,
        contract,
        path: path.to_owned(),
        members,
    });
    let ns = SourceNamespace {
        root: Arc::new(Root::Container(Arc::downgrade(&container))),
        owner: preparation
            .is_none()
            .then(|| Owner::Container(container.clone())),
        admission: preparation.map(Arc::downgrade),
    };
    if let Some(prep) = preparation {
        prep.containers.lock().unwrap().push(container.clone());
    }
    let mut objects = container
        .members
        .iter()
        .map(|(m, _)| container.object(&ns, m))
        .collect::<io::Result<Vec<_>>>()?;
    objects.sort_by(|a, b| a.name.cmp(&b.name));
    container.check()?;
    Ok((objects, binding))
}
