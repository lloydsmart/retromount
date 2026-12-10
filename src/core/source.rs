use crate::core::source_resolver::namespace::SourceNamespace;
use retromount_protocol::native::contracts::{ContainerId, Contract};
use serde::Serialize;
use std::ffi::OsStr;
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use crate::core::input_content::InputContent;

/// Native identity. The historical string representation is display provenance.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SourceRef(SourceIdentity);

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum SourceIdentity {
    Locator(Arc<OsStr>),
    Container(Arc<ContainerMember>),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
pub struct ContainerMember {
    pub contract: Contract<ContainerId>,
    #[serde(serialize_with = "serialize_native_path")]
    pub archive_path: PathBuf,
    pub entry_name: String,
}

impl Serialize for SourceRef {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.display_text())
    }
}

impl SourceRef {
    pub fn new(value: impl AsRef<str>) -> Self {
        Self(SourceIdentity::Locator(OsStr::new(value.as_ref()).into()))
    }

    pub(crate) fn filesystem(path: &std::path::Path) -> Self {
        Self(SourceIdentity::Locator(path.as_os_str().into()))
    }

    pub(crate) fn container(member: Arc<ContainerMember>) -> Self {
        Self(SourceIdentity::Container(member))
    }

    /// The logical member path is independent of its archive's display spelling.
    pub(crate) fn container_member_path(&self) -> Option<&str> {
        match &self.0 {
            SourceIdentity::Container(member) => Some(&member.entry_name),
            SourceIdentity::Locator(_) => None,
        }
    }

    pub fn display_text(&self) -> std::borrow::Cow<'_, str> {
        match &self.0 {
            SourceIdentity::Locator(path) => path.to_string_lossy(),
            SourceIdentity::Container(m) => format!(
                "{}@{}:{}#{}",
                m.contract.id,
                m.contract.major,
                m.archive_path.display(),
                m.entry_name
            )
            .into(),
        }
    }

    pub(crate) fn legacy_locator(&self) -> std::io::Result<&str> {
        let SourceIdentity::Locator(path) = &self.0 else {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "container member requires its admitted content binding",
            ));
        };
        path.to_str().ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "non-Unicode source cannot be a v1 string locator",
            )
        })
    }

    pub fn file_name(&self) -> String {
        if let Some(path) = self.container_member_path() {
            return path
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or_default()
                .to_owned();
        }
        let normalized = self.display_text().replace('\\', "/");

        let path = normalized
            .strip_prefix("zip:")
            .and_then(|source| source.split_once('#'))
            .map_or(normalized.as_str(), |(_, member)| member);
        path.rsplit('/').next().unwrap_or(path).to_string()
    }
}

impl fmt::Display for SourceRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.display_text())
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct SourceObject {
    pub source: SourceRef,
    pub name: String,
    pub origin: SourceOrigin,
    pub content: InputContent,
    #[serde(skip)]
    pub namespace: SourceNamespace,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
pub enum SourceOrigin {
    Filesystem(#[serde(serialize_with = "serialize_native_path")] PathBuf),
    ContainerEntry(Arc<ContainerMember>),
    ZipEntry {
        archive_path: PathBuf,
        entry_name: String,
    },
}

fn serialize_native_path<S: serde::Serializer>(
    path: &std::path::Path,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    if let Some(text) = path.to_str() {
        return serializer.serialize_str(text);
    }
    use serde::ser::SerializeMap;
    let mut map = serializer.serialize_map(Some(1))?;
    map.serialize_entry(
        if cfg!(windows) {
            "utf16le_hex"
        } else {
            "unix_hex"
        },
        &retromount_protocol::native::source::NativePath::encode(path),
    )?;
    map.end()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn container_identity_compares_the_contract_archive_and_member_separately() {
        let member = ContainerMember {
            contract: crate::engine::components::key("example.archive").unwrap(),
            archive_path: "a#b".into(),
            entry_name: "c".into(),
        };
        let source = SourceRef::container(Arc::new(member.clone()));
        assert_eq!(source, SourceRef::container(Arc::new(member.clone())));
        let other = SourceRef::container(Arc::new(ContainerMember {
            archive_path: "a".into(),
            entry_name: "b#c".into(),
            ..member.clone()
        }));
        assert_eq!(source.display_text(), other.display_text());
        assert_ne!(source, other);
        assert_ne!(
            source,
            SourceRef::container(Arc::new(ContainerMember {
                contract: crate::engine::components::key("example.archive@2").unwrap(),
                ..member
            }))
        );
    }

    #[test]
    fn creates_source_ref() {
        let source = SourceRef::new("zip:/roms/snes.zip#game.sfc");
        assert_eq!(source.to_string(), "zip:/roms/snes.zip#game.sfc");
    }

    #[test]
    fn derives_file_name_from_filesystem_source() {
        let source = SourceRef::new("file:/roms/Super Mario World.sfc");
        assert_eq!(source.file_name(), "Super Mario World.sfc");
    }

    #[test]
    fn derives_file_name_from_zip_member_source() {
        let source = SourceRef::new("zip:/roms/megadrive.zip#Sonic the Hedgehog.bin");
        assert_eq!(source.file_name(), "Sonic the Hedgehog.bin");
    }
}
