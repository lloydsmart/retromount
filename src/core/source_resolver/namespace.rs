//! Local lookup authority supplied by the host to each enumerated object.
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};

use super::zip_content;
use crate::core::content_broker::{ContentBroker, OwnedAccount};
use crate::core::input_content::{InputAccess, InputContent};
use crate::core::source::{SourceObject, SourceOrigin, SourceRef};
use crate::readers::stable_file::FileIdentity;
use crate::readers::zip_entry::ambiguous_name;

#[derive(Clone, Debug)]
pub struct SourceNamespace {
    root: Arc<Root>,
    admission: Option<Weak<Preparation>>,
}

#[derive(Debug)]
enum Root {
    Filesystem {
        path: PathBuf,
        canonical: PathBuf,
    },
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
    pub fn directory(path: &Path) -> io::Result<Self> {
        let canonical = Path::new(".").join(path).canonicalize()?;
        Ok(Self {
            root: Arc::new(Root::Filesystem {
                path: path.to_owned(),
                canonical,
            }),
            admission: None,
        })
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
            Root::Filesystem {
                path: root,
                canonical: admitted_root,
            } => {
                let path = root.join(member);
                let canonical = path.canonicalize()?;
                if !canonical.starts_with(admitted_root) {
                    return Err(invalid("filesystem member escapes admitted root"));
                }
                let content = super::scoped_filesystem_content(&path, &canonical)?;
                if path.canonicalize()? != canonical {
                    return Err(invalid("filesystem member changed during admission"));
                }
                (
                    SourceRef::new(path.to_string_lossy()),
                    SourceOrigin::Filesystem(path),
                    content,
                    portable_name(member),
                )
            }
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

    pub(crate) fn member(&self, object: &SourceOrigin) -> io::Result<PathBuf> {
        match (self.root.as_ref(), object) {
            (Root::Filesystem { path: root, .. }, SourceOrigin::Filesystem(path)) => path
                .strip_prefix(root)
                .map(Path::to_owned)
                .map_err(|_| invalid("foreign filesystem object")),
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

    pub fn resolve(&self, origin: &SourceOrigin, reference: &Path) -> io::Result<SourceObject> {
        let mut member = self.member(origin)?;
        member.pop();
        let reference = reference
            .to_str()
            .ok_or_else(|| invalid("invalid companion name"))?;
        self.object(&relative_member(member, reference)?)
    }

    /// Open an enumerated leaf name using its native spelling.
    pub(crate) fn sibling(&self, origin: &SourceOrigin, name: &Path) -> io::Result<SourceObject> {
        if name.file_name() != Some(name.as_os_str()) {
            return Err(invalid("expected a single sibling filename"));
        }
        self.object(&self.member(origin)?.with_file_name(name))
    }

    /// List leaf names only. Content is admitted when the decoder resolves a match.
    pub fn siblings(&self, origin: &SourceOrigin) -> io::Result<Vec<PathBuf>> {
        let _preparation = self.preparation()?;
        let mut parent = self.member(origin)?;
        parent.pop();
        match self.root.as_ref() {
            Root::Filesystem {
                path: root,
                canonical,
            } => {
                let directory = Path::new(".").join(root).join(parent).canonicalize()?;
                if !directory.starts_with(canonical) {
                    return Err(invalid("sibling directory escapes admitted root"));
                }
                let mut names = Vec::new();
                for entry in fs::read_dir(directory)? {
                    let entry = entry?;
                    if entry.path().is_file() {
                        names.push(PathBuf::from(entry.file_name()));
                    }
                }
                Ok(names)
            }
            Root::Zip { members, .. } => Ok(members
                .keys()
                .map(Path::new)
                .filter(|path| path.parent() == Some(&parent))
                .filter_map(|path| path.file_name().map(PathBuf::from))
                .collect()),
        }
    }
}

/// Resolve both CUE separator conventions against a namespace-relative parent.
fn relative_member(mut parent: PathBuf, reference: &str) -> io::Result<PathBuf> {
    if reference.is_empty() || reference.starts_with(['/', '\\']) {
        return Err(invalid("expected relative member name"));
    }
    for part in reference.split(['/', '\\']) {
        match part {
            "" | "." => (),
            ".." if parent.pop() => (),
            ".." => return Err(invalid("member reference escapes admitted namespace")),
            name if drive_prefix(name) => return Err(invalid("drive-qualified member reference")),
            name => parent.push(name),
        }
    }
    if parent.as_os_str().is_empty() {
        return Err(invalid("reference names the namespace root"));
    }
    Ok(parent)
}

fn portable_name(path: &Path) -> String {
    path.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

fn drive_prefix(name: &str) -> bool {
    let bytes = name.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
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
    required: Mutex<Vec<Arc<crate::native::RemoteExport>>>,
    admitted: Mutex<HashMap<(NamespaceId, SourceOrigin), InputContent>>,
}

impl Preparation {
    pub(crate) fn new() -> io::Result<Arc<Self>> {
        Ok(Arc::new(Self {
            account: OwnedAccount::new(Arc::new(ContentBroker::default()))?,
            admitted: Mutex::default(),
            required: Mutex::default(),
        }))
    }

    /// Check required generations at the publication boundary, including ones
    /// whose bytes have already been materialized into an inline output.
    pub(crate) fn check_providers(&self) -> io::Result<()> {
        let required = self.required.lock().unwrap().clone();
        for export in required {
            export.check()?;
        }
        Ok(())
    }

    pub(crate) fn admit(self: &Arc<Self>, object: &mut SourceObject) -> io::Result<()> {
        use std::collections::hash_map::Entry;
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
                if let Some(export) = object.content.handle.remote() {
                    let mut required = self.required.lock().unwrap();
                    if !required.iter().any(|r| Arc::ptr_eq(r, export)) {
                        required.push(export.clone());
                    }
                }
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
            .resolve(&cue.origin, Path::new(".././track.bin"))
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
            assert!(cue
                .namespace
                .resolve(&cue.origin, Path::new(reference))
                .is_err());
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
            .resolve(&cue.origin, Path::new("../data/track.bin"))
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
        assert!(cue
            .namespace
            .resolve(&cue.origin, Path::new("track.bin"))
            .is_err());
        assert!(DirectoryInputSource::new(&admitted).enumerate().is_err());
        fs::remove_file(admitted.join("track.bin")).unwrap();
        symlink(temp.path(), admitted.join("outside")).unwrap();
        assert!(cue
            .namespace
            .resolve(&cue.origin, Path::new("outside/outside.bin"))
            .is_err());
        assert!(DirectoryInputSource::new(&admitted).enumerate().is_err());
    }
}
