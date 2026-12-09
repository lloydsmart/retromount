pub mod namespace;

use crate::core::content_broker::Access;
use crate::core::input_content::{InputAccess, InputContent};
use crate::core::reader::Reader;
use crate::core::reader_handle::ReaderHandle;
use crate::core::source::SourceRef;
use crate::input::{source::InputSource, zip_source::ZipInputSource};
use crate::readers::dir_reader::DirReader;
use crate::readers::stable_file::{CheckedReader, FileIdentity};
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
    let identity = FileIdentity::capture(archive_path)?;
    let result = archive_member(archive_path, entry_name);
    identity.check()?;
    let error = match result {
        Ok(input) if input.size == size && input.access == access => return Ok(input),
        Ok(_) => io::Error::new(
            io::ErrorKind::InvalidData,
            "ZIP member extent or access changed",
        ),
        Err(e) => e,
    };
    // This facade historically reports member lookup errors on open.
    let handle = ReaderHandle::new(format!("zip-entry:{entry_name}"), move || {
        Err(io::Error::new(error.kind(), error.to_string()))
    });
    Ok(InputContent::with_mode(
        size,
        match access {
            InputAccess::RandomAccess => Access::RandomAccess,
            InputAccess::Sequential => Access::Replay,
        },
        handle,
    ))
}

pub(crate) fn archive_member(path: &Path, name: &str) -> io::Result<InputContent> {
    ZipInputSource::new(path)
        .enumerate()?
        .into_iter()
        .find(|m| m.name == name)
        .map(|m| m.content)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("ZIP entry '{name}' not found"),
            )
        })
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
        return archive_member(Path::new(archive_path), entry_name);
    }

    let path = raw
        .strip_prefix("file:")
        .or_else(|| raw.strip_prefix("cue:"))
        .unwrap_or(raw);
    filesystem_content(Path::new(path))
}
