//! Authorize a user selection, verify native member identities and retain the
//! first checked local backing. All discovery goes through the bound operation.
use super::*;
use crate::{
    core::source_resolver::scoped_filesystem_content,
    native::{source::SourceClient, Session},
};
use retromount_protocol::native::{
    serving::Mode,
    source::{Entry, NativePath, Query},
};

#[derive(Debug)]
pub(super) struct Filesystem {
    root: PathBuf,
    canonical: PathBuf,
    pub(super) client: SourceClient,
    known: Mutex<HashMap<PathBuf, InputContent>>,
}

impl Filesystem {
    pub(super) fn check(&self) -> io::Result<()> {
        let known: Vec<_> = self.known.lock().unwrap().values().cloned().collect();
        for content in known {
            content.open()?.check_stable()?;
        }
        self.client.check()
    }

    pub(super) fn member(&self, origin: &SourceOrigin) -> io::Result<PathBuf> {
        if let SourceOrigin::Filesystem(path) = origin {
            if let Ok(member) = path.strip_prefix(&self.root) {
                if self.known.lock().unwrap().contains_key(member) {
                    return Ok(member.to_owned());
                }
            }
        }
        Err(invalid("foreign filesystem object"))
    }

    fn object(
        &self,
        ns: &SourceNamespace,
        entry: Entry,
        expected: Option<&Path>,
    ) -> io::Result<SourceObject> {
        let member = entry.member.member()?;
        if expected.is_some_and(|p| p.as_os_str() != member.as_os_str()) {
            return Err(invalid("source provider returned a different member"));
        }
        let offer = entry
            .backing
            .ok_or_else(|| invalid("missing local file backing"))?;
        let path = self.root.join(&member);
        let canonical = path.canonicalize()?;
        if !canonical.starts_with(&self.canonical) {
            return Err(invalid("filesystem member escapes admitted root"));
        }
        let content = scoped_filesystem_content(&path, &canonical)?;
        if path.canonicalize()? != canonical
            || offer.mode != Mode::RandomAccess
            || offer.length != content.size
        {
            return Err(invalid(
                "filesystem member changed or invalid source extent/access",
            ));
        }
        let mut known = self.known.lock().unwrap();
        // Keep the first identity even for standalone namespace clients.
        let content = match known.entry(member.clone()) {
            std::collections::hash_map::Entry::Occupied(e) => {
                e.get().open()?.check_stable()?;
                e.get().clone()
            }
            std::collections::hash_map::Entry::Vacant(e) => e.insert(content).clone(),
        };
        let mut object = SourceObject {
            source: SourceRef::filesystem(&path),
            origin: SourceOrigin::Filesystem(path),
            name: portable_name(&member),
            content,
            namespace: ns.clone(),
        };
        drop(known);
        if let Some(preparation) = ns.preparation()? {
            preparation.admit(&mut object)?;
        }
        Ok(object)
    }

    pub(super) fn resolve(
        &self,
        ns: &SourceNamespace,
        origin: &SourceOrigin,
        reference: &str,
    ) -> io::Result<SourceObject> {
        let member = self.member(origin)?;
        if reference.len() > retromount_protocol::native::MAX_CONTROL_BYTES {
            return Err(invalid("reference exceeds namespace control frame"));
        }
        let expected = relative_member(member.parent().unwrap().to_owned(), reference)?;
        let query = Query::Resolve {
            root: NativePath::encode(&self.canonical),
            from: NativePath::encode(&member),
            reference: reference.into(),
        };
        self.lookup(ns, query, &expected)
    }

    fn lookup(
        &self,
        ns: &SourceNamespace,
        query: Query,
        expected: &Path,
    ) -> io::Result<SourceObject> {
        let mut entries = self.client.collect(query)?;
        if entries.len() != 1 {
            return Err(invalid("expected one resolved member"));
        }
        self.object(ns, entries.pop().unwrap(), Some(expected))
    }

    pub(super) fn sibling(
        &self,
        ns: &SourceNamespace,
        origin: &SourceOrigin,
        leaf: &Path,
    ) -> io::Result<SourceObject> {
        let member = self.member(origin)?;
        let query = Query::Sibling {
            root: NativePath::encode(&self.canonical),
            from: NativePath::encode(&member),
            leaf: NativePath::encode(leaf),
        };
        self.lookup(ns, query, &member.with_file_name(leaf))
    }

    pub(super) fn siblings(&self, origin: &SourceOrigin) -> io::Result<Vec<PathBuf>> {
        let query = Query::Siblings {
            root: NativePath::encode(&self.canonical),
            from: NativePath::encode(&self.member(origin)?),
        };
        self.client
            .collect(query)?
            .into_iter()
            .map(|e| {
                let member = e.member.member()?;
                if e.backing.is_some() || member.file_name() != Some(member.as_os_str()) {
                    return Err(invalid("invalid sibling leaf"));
                }
                Ok(member)
            })
            .collect()
    }
}

pub(crate) fn enumerate(
    path: &Path,
    directory: bool,
    session: &Session<'_>,
    preparation: Option<&Arc<Preparation>>,
) -> io::Result<(Vec<SourceObject>, crate::native::Binding)> {
    let (root, selected) = if directory {
        (path, None)
    } else {
        (
            path.parent()
                .ok_or_else(|| invalid("missing file parent"))?,
            Some(Path::new(
                path.file_name()
                    .ok_or_else(|| invalid("missing selected file name"))?,
            )),
        )
    };
    let fs = Arc::new(Filesystem {
        root: root.to_owned(),
        canonical: Path::new(".").join(root).canonicalize()?,
        client: SourceClient::bind(session)?,
        known: Mutex::default(),
    });
    let ns = SourceNamespace {
        root: Arc::new(Root::Filesystem(Arc::downgrade(&fs))),
        owner: Some(Owner::Filesystem(fs.clone())),
        admission: None,
    };
    if let Some(preparation) = preparation {
        preparation.retain(fs.clone());
    }
    let entries = fs.client.collect(Query::Enumerate {
        root: NativePath::encode(&fs.canonical),
        selected: selected.map(NativePath::encode),
    })?;
    if selected.is_some() && entries.len() != 1 {
        return Err(invalid("selected file must enumerate exactly once"));
    }
    let mut objects = entries
        .into_iter()
        .map(|entry| {
            crate::native::Cancellation::check_current()?;
            fs.object(&ns, entry, selected)
        })
        .collect::<io::Result<Vec<_>>>()?;
    objects.sort_by(|a, b| a.name.cmp(&b.name));
    Ok((objects, fs.client.binding.clone()))
}
