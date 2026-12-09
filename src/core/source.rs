use crate::core::source_resolver::namespace::SourceNamespace;
use serde::Serialize;
use std::ffi::OsStr;
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use crate::core::input_content::InputContent;

/// Native identity. The historical string representation is display provenance.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SourceRef(Arc<OsStr>);

impl Serialize for SourceRef {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.display_text())
    }
}

impl SourceRef {
    pub fn new(value: impl AsRef<str>) -> Self {
        Self(OsStr::new(value.as_ref()).into())
    }

    pub(crate) fn filesystem(path: &std::path::Path) -> Self {
        Self(path.as_os_str().into())
    }

    pub fn display_text(&self) -> std::borrow::Cow<'_, str> {
        self.0.to_string_lossy()
    }

    pub(crate) fn legacy_locator(&self) -> std::io::Result<&str> {
        self.0.to_str().ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "non-Unicode source cannot be a v1 string locator",
            )
        })
    }

    pub fn file_name(&self) -> String {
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
