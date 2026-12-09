pub mod namespace;

use crate::core::content_broker::Access;
use crate::core::input_content::{InputAccess, InputContent};
use crate::core::reader::Reader;
use crate::core::reader_handle::ReaderHandle;
use crate::core::source::SourceRef;
use crate::readers::dir_reader::DirReader;
use crate::readers::stable_file::{CheckedReader, FileIdentity};
use crate::readers::zip_entry::resolve_entry_index;
use crate::readers::zip_reader::ZipReader;
use std::io;
use std::path::Path;
use std::sync::Arc;

pub fn filesystem_content(path: &Path) -> io::Result<InputContent> {
    scoped_filesystem_content(path, path)
}

pub(crate) fn scoped_filesystem_content(path: &Path, canonical: &Path) -> io::Result<InputContent> {
    let identity = Arc::new(FileIdentity::capture(canonical)?.verified_path(path)?);
    Ok(InputContent::new(
        identity.size(),
        InputAccess::RandomAccess,
        ReaderHandle::new(format!("file:{}", path.display()), move || {
            Ok(Box::new(CheckedReader {
                reader: Box::new(DirReader::from_file(identity.open()?)?),
                identity: identity.clone(),
            }))
        }),
    ))
}

pub fn zip_entry_content(
    archive_path: &Path,
    entry_name: &str,
    size: u64,
    access: InputAccess,
) -> io::Result<InputContent> {
    Ok(zip_content(
        Arc::new(FileIdentity::capture(archive_path)?),
        entry_name,
        size,
        access,
    ))
}

fn zip_content(
    identity: Arc<FileIdentity>,
    entry_name: &str,
    size: u64,
    access: InputAccess,
) -> InputContent {
    let entry = entry_name.to_owned();
    let handle = ReaderHandle::new(format!("zip-entry:{entry}"), move || {
        let reader = ZipReader::from_identity(identity.clone(), &entry)?;
        if reader.len() != size || reader.is_stored() != (access == InputAccess::RandomAccess) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "ZIP member extent or access changed",
            ));
        }
        Ok(Box::new(reader))
    });
    let mode = match access {
        InputAccess::RandomAccess => Access::RandomAccess,
        InputAccess::Sequential => Access::Replay,
    };
    InputContent::with_mode(size, mode, handle)
}

/// Transitional locator for protocol v1 and standalone path-backed plans.
pub fn open_source_ref(source: &SourceRef) -> io::Result<Box<dyn Reader>> {
    let source = source.legacy_locator()?;

    if let Some(remainder) = source.strip_prefix("zip:") {
        let (archive_path, entry_name) = remainder.split_once('#').ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("invalid ZIP source ref: {source}"),
            )
        })?;

        return Ok(Box::new(ZipReader::open(
            Path::new(archive_path),
            entry_name,
        )?));
    }

    let path = if let Some(path) = source.strip_prefix("file:") {
        path
    } else if let Some(path) = source.strip_prefix("cue:") {
        path
    } else {
        source
    };

    Ok(Box::new(DirReader::open(Path::new(path))?))
}

pub fn resolve_source_ref(source: &SourceRef) -> io::Result<InputContent> {
    let raw = source.legacy_locator()?;

    if let Some(remainder) = raw.strip_prefix("zip:") {
        let (archive_path, entry_name) = remainder.split_once('#').ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("invalid ZIP source ref: {raw}"),
            )
        })?;
        let identity = Arc::new(FileIdentity::capture(Path::new(archive_path))?);
        let file = identity.open()?;
        let mut archive = zip::ZipArchive::new(file)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        let index = resolve_entry_index(&archive, entry_name)?;
        let entry = archive.by_index(index)?;
        let access = if entry.compression() == zip::CompressionMethod::Stored {
            InputAccess::RandomAccess
        } else {
            InputAccess::Sequential
        };

        return Ok(zip_content(identity, entry_name, entry.size(), access));
    }

    let path = raw
        .strip_prefix("file:")
        .or_else(|| raw.strip_prefix("cue:"))
        .unwrap_or(raw);
    filesystem_content(Path::new(path))
}
