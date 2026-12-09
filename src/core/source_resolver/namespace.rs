//! Scoped namespace authority for admitted filesystem and ZIP objects.
use std::collections::{BTreeMap, HashMap};
#[cfg(test)]
use std::fs;
pub(crate) mod filesystem;
use filesystem::Filesystem;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};

use super::zip_content;
use crate::core::content_broker::{ContentBroker, OwnedAccount};
use crate::core::input_content::{InputAccess, InputContent};
use crate::core::source::{SourceObject, SourceOrigin, SourceRef};
use crate::readers::stable_file::FileIdentity;
use crate::readers::zip_entry::ambiguous_name;
use retromount_protocol::native::source::relative_member;

#[derive(Clone, Debug)]
pub struct SourceNamespace {
    root: Arc<Root>,
    owner: Option<Arc<Filesystem>>,
    admission: Option<Weak<Preparation>>,
}

#[derive(Debug)]
enum Root {
    Filesystem(Weak<Filesystem>),
    Zip {
        path: PathBuf,
        identity: Arc<FileIdentity>,
        members: BTreeMap<String, ZipMember>,
    },
}

#[derive(Debug)]
struct ZipMember {
    decoded: String,
    size: u64,
    access: InputAccess,
}

fn invalid(reason: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, reason)
}

impl SourceNamespace {
    #[cfg(test)]
    pub(crate) fn detached() -> Self {
        Self {
            root: Arc::new(Root::Filesystem(Weak::new())),
            owner: None,
            admission: None,
        }
    }

    fn filesystem(&self) -> io::Result<Option<Arc<Filesystem>>> {
        self.preparation()?;
        match self.root.as_ref() {
            Root::Filesystem(fs) => Ok(Some(
                fs.upgrade()
                    .ok_or_else(|| invalid("source preparation ended"))?,
            )),
            Root::Zip { .. } => Ok(None),
        }
    }

    pub(crate) fn zip(path: &Path) -> io::Result<Self> {
        let identity = Arc::new(FileIdentity::capture(path)?);
        let mut archive = zip::ZipArchive::new(identity.open()?)?;
        let mut members = BTreeMap::new();
        for i in 0..archive.len() {
            let entry = archive.by_index(i)?;
            if entry.is_dir() {
                continue;
            }
            let name = entry
                .name()
                .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?
                .into_owned();
            let key = portable_name(&relative_member(PathBuf::new(), &name)?);
            let access = if entry.compression() == zip::CompressionMethod::Stored {
                InputAccess::RandomAccess
            } else {
                InputAccess::Sequential
            };
            if members.contains_key(&key) {
                return Err(ambiguous_name(&key));
            }
            members.insert(
                key,
                ZipMember {
                    decoded: name,
                    size: entry.size(),
                    access,
                },
            );
        }
        identity.check()?;
        Ok(Self {
            root: Arc::new(Root::Zip {
                path: path.to_owned(),
                identity,
                members,
            }),
            owner: None,
            admission: None,
        })
    }

    pub(crate) fn zip_objects(&self) -> io::Result<Vec<SourceObject>> {
        let Root::Zip { members, .. } = self.root.as_ref() else {
            return Err(invalid("expected archive"));
        };
        let mut objects = members
            .keys()
            .map(|key| self.object(Path::new(key)))
            .collect::<io::Result<Vec<_>>>()?;
        objects.sort_by(|left, right| left.name.cmp(&right.name));
        Ok(objects)
    }

    fn preparation(&self) -> io::Result<Option<Arc<Preparation>>> {
        self.admission
            .as_ref()
            .map(|weak| {
                weak.upgrade().ok_or_else(|| {
                    io::Error::new(io::ErrorKind::PermissionDenied, "source preparation ended")
                })
            })
            .transpose()
    }

    pub(crate) fn object(&self, member: &Path) -> io::Result<SourceObject> {
        let preparation = self.preparation()?;
        if !member
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
            || member.as_os_str().is_empty()
        {
            return Err(invalid("expected relative member name"));
        }
        let (source, origin, content, name) = match self.root.as_ref() {
            Root::Filesystem(_) => return Err(invalid("expected ZIP authority")),
            Root::Zip {
                path,
                identity,
                members,
            } => {
                let name = portable_name(member);
                let member = members.get(&name).ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::NotFound,
                        format!("missing ZIP member '{name}'"),
                    )
                })?;
                let name = member.decoded.clone();
                let content = zip_content(identity.clone(), &name, member.size, member.access);
                (
                    SourceRef::new(format!("zip:{}#{name}", path.display())),
                    SourceOrigin::ZipEntry {
                        archive_path: path.clone(),
                        entry_name: name.clone(),
                    },
                    content,
                    name,
                )
            }
        };
        let mut object = SourceObject {
            name,
            source,
            origin,
            content,
            namespace: self.clone(),
        };
        if let Some(preparation) = preparation {
            preparation.admit(&mut object)?;
        }
        Ok(object)
    }

    fn origin<'a>(&self, object: &'a SourceObject) -> io::Result<&'a SourceOrigin> {
        if !Arc::ptr_eq(&self.root, &object.namespace.root) {
            return Err(invalid("foreign source namespace"));
        }
        self.preparation()?;
        Ok(&object.origin)
    }

    pub(crate) fn member(&self, object: &SourceObject) -> io::Result<PathBuf> {
        let object = self.origin(object)?;
        match (self.root.as_ref(), object) {
            (Root::Filesystem(_), _) => self.filesystem()?.unwrap().member(object),
            (
                Root::Zip { path, members, .. },
                SourceOrigin::ZipEntry {
                    archive_path,
                    entry_name,
                },
            ) if path == archive_path => {
                let member = relative_member(PathBuf::new(), entry_name)?;
                if members
                    .get(&portable_name(&member))
                    .is_none_or(|m| &m.decoded != entry_name)
                {
                    return Err(invalid("foreign ZIP member"));
                }
                Ok(member)
            }
            _ => Err(invalid("foreign source object")),
        }
    }

    pub fn resolve(&self, object: &SourceObject, reference: &Path) -> io::Result<SourceObject> {
        let reference = reference
            .to_str()
            .ok_or_else(|| invalid("invalid companion name"))?;
        if let Some(fs) = self.filesystem()? {
            return fs.resolve(self, self.origin(object)?, reference);
        }
        let mut member = self.member(object)?;
        member.pop();
        self.object(&relative_member(member, reference)?)
    }

    /// Open an enumerated leaf name using its native spelling.
    pub(crate) fn sibling(&self, object: &SourceObject, name: &Path) -> io::Result<SourceObject> {
        if name.file_name() != Some(name.as_os_str()) {
            return Err(invalid("expected a single sibling filename"));
        }
        if let Some(fs) = self.filesystem()? {
            return fs.sibling(self, self.origin(object)?, name);
        }
        self.object(&self.member(object)?.with_file_name(name))
    }

    /// List leaf names only. Content is admitted when the decoder resolves a match.
    pub fn siblings(&self, object: &SourceObject) -> io::Result<Vec<PathBuf>> {
        if let Some(fs) = self.filesystem()? {
            return fs.siblings(self.origin(object)?);
        }
        let mut parent = self.member(object)?;
        parent.pop();
        let Root::Zip { members, .. } = self.root.as_ref() else {
            return Err(invalid("expected archive"));
        };
        Ok(members
            .keys()
            .map(Path::new)
            .filter(|path| path.parent() == Some(&parent))
            .filter_map(|path| path.file_name().map(PathBuf::from))
            .collect())
    }
}

fn portable_name(path: &Path) -> String {
    path.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

// Two independent admissions of the same locator can describe different
// generations. Keep the scope alive and compare its identity, not its path.
struct NamespaceId(Arc<Root>);

impl PartialEq for NamespaceId {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for NamespaceId {}
impl std::hash::Hash for NamespaceId {
    fn hash<H: std::hash::Hasher>(&self, h: &mut H) {
        Arc::as_ptr(&self.0).hash(h);
    }
}

/// One preparation-wide table shares the grant for repeated references to
/// the same structured source object. Traces hold only a weak lookup context.
pub(crate) struct Preparation {
    pub(crate) account: OwnedAccount,
    sources: Mutex<BTreeMap<u64, Arc<Filesystem>>>,
    admitted: Mutex<HashMap<(NamespaceId, SourceOrigin), InputContent>>,
}

impl Preparation {
    pub(crate) fn new() -> io::Result<Arc<Self>> {
        Ok(Arc::new(Self {
            account: OwnedAccount::new(Arc::new(ContentBroker::default()))?,
            sources: Mutex::default(),
            admitted: Mutex::default(),
        }))
    }

    fn retain(&self, fs: Arc<Filesystem>) {
        self.sources
            .lock()
            .unwrap()
            .entry(fs.client.namespace)
            .or_insert(fs);
    }

    pub(crate) fn check_sources(&self) -> io::Result<()> {
        for source in self.sources.lock().unwrap().values() {
            source.client.check()?;
        }
        Ok(())
    }

    pub(crate) fn admit(self: &Arc<Self>, object: &mut SourceObject) -> io::Result<()> {
        use std::collections::hash_map::Entry;
        if let Some(owner) = object.namespace.owner.take() {
            self.retain(owner);
        }
        let mut admitted = self.admitted.lock().expect("preparation poisoned");
        let content = match admitted.entry((
            NamespaceId(object.namespace.root.clone()),
            object.origin.clone(),
        )) {
            Entry::Occupied(entry) => {
                let input = entry.get();
                if input.size != object.content.size || input.mode() != object.content.mode() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "inconsistent extent or access for admitted source",
                    ));
                }
                input.clone()
            }
            Entry::Vacant(entry) => {
                let input = self.account.register(
                    object.content.handle.clone(),
                    object.content.size,
                    object.content.mode(),
                )?;
                entry.insert(input).clone()
            }
        };
        object.content = content;
        object.namespace.admission = Some(Arc::downgrade(self));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::{
        directory_source::DirectoryInputSource, file_source::FileInputSource, source::InputSource,
    };

    #[test]
    fn relative_lookup_obeys_the_admitted_collection_or_selected_parent() {
        let temp = tempfile::tempdir().unwrap();
        let discs = temp.path().join("discs");
        fs::create_dir(&discs).unwrap();
        fs::write(discs.join("game.cue"), []).unwrap();
        fs::write(temp.path().join("track.bin"), [1]).unwrap();
        let objects = DirectoryInputSource::new(temp.path()).enumerate().unwrap();
        let cue = objects.iter().find(|o| o.name.ends_with(".cue")).unwrap();
        let track = cue
            .namespace
            .resolve(cue, Path::new(".././track.bin"))
            .unwrap();
        assert_eq!(
            track.origin,
            SourceOrigin::Filesystem(temp.path().join("track.bin"))
        );
        let cue = FileInputSource::new(discs.join("game.cue"))
            .enumerate()
            .unwrap()
            .remove(0);
        for reference in [
            "../track.bin",
            "/track.bin",
            r"C:\track.bin",
            r"\\other\track.bin",
        ] {
            assert!(cue.namespace.resolve(&cue, Path::new(reference)).is_err());
        }
    }

    #[test]
    fn zip_keeps_the_decoded_spelling_but_rejects_ambiguous_or_escaping_members() {
        use crate::input::zip_source::ZipInputSource;
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("scope.zip");
        let write = |names: &[&str]| {
            let mut zip = zip::ZipWriter::new(fs::File::create(&path).unwrap());
            for name in names {
                zip.start_file(*name, zip::write::SimpleFileOptions::default())
                    .unwrap();
                zip.write_all(b"member").unwrap();
            }
            zip.finish().unwrap();
        };
        write(&["disc/game.cue", "./data/track.bin"]);
        let objects = ZipInputSource::new(&path).enumerate().unwrap();
        let cue = objects.iter().find(|o| o.name.ends_with(".cue")).unwrap();
        let track = cue
            .namespace
            .resolve(cue, Path::new("../data/track.bin"))
            .unwrap();
        assert_eq!(track.name, "./data/track.bin");
        assert_eq!(track.content.open().unwrap().len(), 6);
        write(&["data/track.bin", "./data/track.bin"]);
        assert_eq!(
            ZipInputSource::new(&path).enumerate().unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        write(&["a/../../outside"]);
        assert!(ZipInputSource::new(&path).enumerate().is_err());
    }

    #[cfg(unix)]
    #[test]
    fn symlink_targets_must_stay_inside_the_root() {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir().unwrap();
        let admitted = temp.path().join("admitted");
        fs::create_dir(&admitted).unwrap();
        fs::write(admitted.join("game.cue"), []).unwrap();
        fs::write(temp.path().join("outside.bin"), [1]).unwrap();
        symlink(temp.path().join("outside.bin"), admitted.join("track.bin")).unwrap();
        let cue = FileInputSource::new(admitted.join("game.cue"))
            .enumerate()
            .unwrap()
            .remove(0);
        assert!(cue.namespace.resolve(&cue, Path::new("track.bin")).is_err());
        assert!(DirectoryInputSource::new(&admitted).enumerate().is_err());
        fs::remove_file(admitted.join("track.bin")).unwrap();
        symlink(temp.path(), admitted.join("outside")).unwrap();
        assert!(cue
            .namespace
            .resolve(&cue, Path::new("outside/outside.bin"))
            .is_err());
        assert!(DirectoryInputSource::new(&admitted).enumerate().is_err());
    }
}
