use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs::{self, File, Metadata};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::catalogue::Catalogue;
use retromount_protocol::native::{Descriptor, Target, MAX_CONTROL_BYTES, PROTOCOL};
use serde::Serialize;

#[derive(Clone, Default)]
pub struct Discovery {
    pub system_prefix: Option<PathBuf>,
    pub catalogue_roots: Vec<PathBuf>,
    pub extra_roots: Vec<PathBuf>,
    pub explicit_only: bool,
    pub include_test: bool,
    pub disabled: BTreeSet<String>,
    pub enabled: BTreeSet<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Eligible,
    Disabled,
    Incompatible,
    Rejected,
}

#[derive(Debug, Serialize)]
pub struct Entry {
    pub origin: PathBuf,
    pub descriptor: Option<Descriptor>,
    pub status: Status,
    pub reason: Option<String>,
    #[serde(skip)]
    executable: Option<Executable>,
    pub operation_errors: BTreeMap<String, String>,
}

#[derive(Debug, Serialize)]
pub(super) struct Root {
    path: PathBuf,
    explicit: bool,
    status: &'static str,
    diagnostic: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Inventory {
    catalogue: Catalogue,
    target: Target,
    roots: Vec<Root>,
    entries: Vec<Entry>,
}

impl Inventory {
    pub fn catalogue(&self) -> &Catalogue {
        &self.catalogue
    }

    pub(crate) fn check_roots(&self) -> io::Result<()> {
        self.roots
            .iter()
            .chain(self.catalogue.roots.iter())
            .try_for_each(|root| {
                if root.failed() {
                    Err(io::Error::other(format!(
                        "discovery root {}: {}",
                        root.path.display(),
                        root.diagnostic.as_deref().unwrap_or("unreadable")
                    )))
                } else {
                    Ok(())
                }
            })
    }
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn has_errors(&self) -> bool {
        self.catalogue.has_errors()
            || self.roots.iter().any(Root::failed)
            || self
                .entries
                .iter()
                .any(|e| e.status == Status::Eligible && !e.operation_errors.is_empty())
            || self
                .entries
                .iter()
                .any(|e| matches!(e.status, Status::Incompatible | Status::Rejected))
    }
}

impl Discovery {
    fn roots(
        &self,
        system: &str,
        user_path: &str,
        extra: &[PathBuf],
    ) -> io::Result<BTreeMap<PathBuf, bool>> {
        let mut roots = BTreeMap::new();
        if !self.explicit_only {
            let prefix = match &self.system_prefix {
                Some(p) => p.clone(),
                None => env::current_exe()?
                    .parent()
                    .and_then(Path::parent)
                    .ok_or_else(|| io::Error::other("host has no installation prefix"))?
                    .to_owned(),
            };
            roots.insert(prefix.join(system), false);
            let absolute_env = |name| {
                env::var_os(name)
                    .map(PathBuf::from)
                    .filter(|p| p.is_absolute())
            };
            let user = absolute_env("XDG_DATA_HOME").or_else(|| {
                if cfg!(windows) {
                    absolute_env("LOCALAPPDATA")
                } else {
                    absolute_env("HOME").map(|p| p.join(".local/share"))
                }
            });
            if let Some(data) = user {
                roots.insert(data.join(user_path), false);
            }
        }
        for root in extra {
            roots.insert(root.clone(), true);
        }
        Ok(roots)
    }

    pub fn catalogue(&self) -> io::Result<Catalogue> {
        let mut roots = self.roots(
            "share/retromount/catalog",
            "retromount/catalog",
            &self.catalogue_roots,
        )?;
        if !self.explicit_only && self.system_prefix.is_none() {
            if let Some(path) = env::var_os("RETROMOUNT_CATALOGUE_ROOT") {
                roots.insert(PathBuf::from(path), true);
            }
        }
        Ok(Catalogue::scan(roots))
    }

    pub fn scan(&self) -> io::Result<Inventory> {
        let mut roots = self.roots(
            "lib/retromount/providers",
            "retromount/providers",
            &self.extra_roots,
        )?;
        if !self.explicit_only && self.system_prefix.is_none() {
            if let Some(root) = env::var_os("RETROMOUNT_PROVIDER_ROOT") {
                let path = PathBuf::from(root);
                if !path.is_absolute() {
                    return Err(io::Error::other(
                        "RETROMOUNT_PROVIDER_ROOT must be absolute",
                    ));
                }
                roots.insert(path, true);
            }
        }
        let catalogue = self.catalogue()?;
        let mut inventory = Inventory {
            catalogue,
            target: Target::current(),
            roots: Vec::new(),
            entries: Vec::new(),
        };
        let mut seen = BTreeSet::new();
        for (path, explicit) in roots {
            let root = Root::search(path, explicit, &mut seen, |canonical| {
                let mut dirs = vec![];
                for entry in fs::read_dir(canonical)? {
                    let entry = entry?;
                    let kind = entry.file_type()?;
                    if kind.is_dir() || (kind.is_symlink() && entry.path().is_dir()) {
                        dirs.push(entry.path());
                    }
                }
                dirs.sort();
                for origin in dirs {
                    inventory.entries.push(self.inspect(
                        origin,
                        &inventory.target,
                        &inventory.catalogue,
                    ));
                }
                Ok(())
            });
            inventory.roots.push(root);
        }

        let mut active: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (i, e) in inventory
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.status == Status::Eligible)
        {
            active
                .entry(e.descriptor.as_ref().unwrap().provider.id.clone())
                .or_default()
                .push(i);
        }
        for (id, indices) in active.into_iter().filter(|(_, v)| v.len() > 1) {
            for &i in &indices {
                let other = if i == indices[0] {
                    indices[1]
                } else {
                    indices[0]
                };
                let reason = format!(
                    "duplicate active provider {id} at {} and {}",
                    inventory.entries[i].origin.display(),
                    inventory.entries[other].origin.display()
                );
                let entry = &mut inventory.entries[i];
                entry.status = Status::Rejected;
                entry.reason = Some(reason);
            }
        }
        Ok(inventory)
    }

    fn inspect(&self, origin: PathBuf, target: &Target, catalogue: &Catalogue) -> Entry {
        let mut entry = Entry {
            origin,
            descriptor: None,
            executable: None,
            operation_errors: BTreeMap::new(),
            status: Status::Rejected,
            reason: None,
        };
        let result = (|| {
            let d = descriptor(&entry.origin)?;
            entry.descriptor = Some(d);
            let d = entry.descriptor.as_ref().unwrap();
            for op in &d.provider.operations {
                if let Err(reason) = catalogue.check(&op.signature) {
                    entry.operation_errors.insert(op.id.clone(), reason);
                }
            }
            (entry.status, entry.reason) = if self.disabled.contains(&d.provider.id)
                || d.test_only && !self.include_test && !self.enabled.contains(&d.provider.id)
            {
                (
                    Status::Disabled,
                    Some("disabled by local provider policy".into()),
                )
            } else if &d.target != target {
                (
                    Status::Incompatible,
                    Some(format!(
                        "incompatible target {:?}, host {:?}",
                        d.target, target
                    )),
                )
            } else if !(d.provider.protocol.min..=d.provider.protocol.max).contains(&PROTOCOL) {
                (
                    Status::Incompatible,
                    Some(format!(
                        "incompatible protocol range, host requires {PROTOCOL}"
                    )),
                )
            } else {
                (Status::Eligible, None)
            };
            entry.executable = Some(executable(&entry.origin, &d.executable)?);
            Ok::<_, io::Error>(())
        })();
        if let Err(e) = result {
            entry.status = Status::Rejected;
            entry.reason = Some(match entry.reason {
                Some(decision) => format!("{decision}. {e}"),
                None => e.to_string(),
            });
        }
        entry
    }
}

impl Root {
    pub(super) fn failed(&self) -> bool {
        self.status == "error"
    }

    pub(super) fn search(
        path: PathBuf,
        explicit: bool,
        seen: &mut BTreeSet<PathBuf>,
        visit: impl FnOnce(&Path) -> io::Result<()>,
    ) -> Self {
        let mut root = Self {
            path,
            explicit,
            status: "searched",
            diagnostic: None,
        };
        let result = root.path.canonicalize().and_then(|canonical| {
            if seen.contains(&canonical) {
                root.status = "already_searched";
            } else {
                if !canonical.is_dir() {
                    return Err(io::Error::other("expected a discovery root directory"));
                }
                visit(&canonical)?;
                seen.insert(canonical);
            }
            Ok(())
        });
        if let Err(e) = result {
            if !explicit && e.kind() == io::ErrorKind::NotFound {
                root.status = "missing";
            } else {
                root.status = "error";
                root.diagnostic = Some(e.to_string());
            }
        }
        root
    }
}

fn descriptor(bundle: &Path) -> io::Result<Descriptor> {
    // A symlink/junction into another bundle would import a new installation origin.
    if bundle.canonicalize()? != bundle || !fs::symlink_metadata(bundle)?.is_dir() {
        return Err(io::Error::other(
            "expected a bundle directory inside the root",
        ));
    }
    let path = bundle.join("provider.json");
    let read = || {
        if !fs::symlink_metadata(&path)?.is_file() || path.canonicalize()? != path {
            return Err(io::Error::other("expected a regular descriptor file"));
        }
        let mut bytes = vec![];
        File::open(&path)?
            .take(MAX_CONTROL_BYTES as u64 + 1)
            .read_to_end(&mut bytes)?;
        Descriptor::parse(&bytes)
    };
    read().map_err(|e| io::Error::other(format!("{}: {e}", path.display())))
}

#[derive(Debug, PartialEq, Eq)]
struct Executable {
    path: PathBuf,
    len: u64,
    modified: SystemTime,
    identity: (u64, u64),
}

#[cfg(unix)]
fn executable_metadata(path: &Path) -> io::Result<(Metadata, (u64, u64))> {
    use std::ffi::CString;
    use std::os::unix::{ffi::OsStrExt, fs::MetadataExt};
    let meta = fs::metadata(path)?;
    let name = CString::new(path.as_os_str().as_bytes())?;
    // SAFETY: name is a live NUL-terminated absolute path. Let the OS check
    // effective credentials, ACLs and mount permissions, including execute-only files.
    if unsafe { libc::faccessat(libc::AT_FDCWD, name.as_ptr(), libc::X_OK, libc::AT_EACCESS) } != 0
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "execute permission for {}: {}",
                path.display(),
                io::Error::last_os_error()
            ),
        ));
    }
    let id = (meta.dev(), meta.ino());
    Ok((meta, id))
}

#[cfg(windows)]
fn executable_metadata(path: &Path) -> io::Result<(Metadata, (u64, u64))> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };
    if !path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
    {
        return Err(io::Error::other("native executable requires .exe"));
    }
    let file = File::open(path)?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: file owns a live handle and info is writable for the call.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let id = (
        info.dwVolumeSerialNumber.into(),
        (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
    );
    Ok((file.metadata()?, id))
}

fn executable(bundle: &Path, relative: &str) -> io::Result<Executable> {
    let path = bundle.join(relative).canonicalize()?;
    if !path.starts_with(bundle) || !path.is_file() {
        return Err(io::Error::other(
            "executable must be a regular file inside the bundle",
        ));
    }
    let (meta, identity) = executable_metadata(&path)?;
    Ok(Executable {
        path,
        len: meta.len(),
        modified: meta.modified()?,
        identity,
    })
}

impl Entry {
    pub(super) fn launch_path(&self) -> io::Result<PathBuf> {
        let d = descriptor(&self.origin)?;
        if Some(&d) != self.descriptor.as_ref() {
            return Err(io::Error::other("descriptor changed since inventory"));
        }
        let current = executable(&self.origin, &d.executable)?;
        if self.executable.as_ref() != Some(&current) {
            return Err(io::Error::other("executable changed since inventory"));
        }
        Ok(current.path)
    }
}
