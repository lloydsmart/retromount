//! Metadata recorded at admission and checked against both the pathname and
//! each newly opened descriptor. An open reader uses that descriptor for I/O.
use std::fs::{self, File, Metadata};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use crate::core::reader::Reader;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileIdentity {
    path: PathBuf,
    metadata: FileStamp,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FileStamp {
    size: u64,
    modified: SystemTime,
    #[cfg(unix)]
    unix: (u64, u64, i64, i64),
}

impl FileStamp {
    fn from_metadata(metadata: Metadata) -> io::Result<Self> {
        if !metadata.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected a regular file",
            ));
        }
        Ok(Self {
            size: metadata.len(),
            modified: metadata.modified()?,
            #[cfg(unix)]
            unix: {
                use std::os::unix::fs::MetadataExt;
                (
                    metadata.dev(),
                    metadata.ino(),
                    metadata.ctime(),
                    metadata.ctime_nsec(),
                )
            },
        })
    }
}

impl FileIdentity {
    pub(crate) fn capture(path: &Path) -> io::Result<Self> {
        Ok(Self {
            path: path.to_owned(),
            metadata: FileStamp::from_metadata(fs::metadata(path)?)?,
        })
    }

    pub(crate) fn verified_path(mut self, path: &Path) -> io::Result<Self> {
        self.path = path.to_owned();
        self.check()?;
        Ok(self)
    }

    pub(crate) fn check(&self) -> io::Result<()> {
        self.compare(fs::metadata(&self.path)?)
    }

    fn compare(&self, metadata: Metadata) -> io::Result<()> {
        if self.metadata == FileStamp::from_metadata(metadata)? {
            Ok(())
        } else {
            Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("backing changed: {}", self.path.display()),
            ))
        }
    }

    pub(crate) fn open(&self) -> io::Result<File> {
        let file = File::open(&self.path)?;
        self.compare(file.metadata()?)?;
        Ok(file)
    }

    pub(crate) fn size(&self) -> u64 {
        self.metadata.size
    }
}

pub(crate) struct CheckedReader {
    pub identity: Arc<FileIdentity>,
    pub reader: Box<dyn Reader>,
}

impl Reader for CheckedReader {
    fn check_stable(&mut self) -> io::Result<()> {
        self.identity.check()?;
        self.reader.check_stable()
    }

    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        self.check_stable()?;
        let n = self.reader.read_at(offset, buf)?;
        log::trace!(target: "retromount::source_reads", "offset={offset} bytes={n} path={}", self.identity.path.display());
        Ok(n)
    }

    fn len(&self) -> u64 {
        self.reader.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::source_resolver::filesystem_content;

    #[test]
    fn stability_check_forwards_after_checking_own_identity() {
        let outer = tempfile::NamedTempFile::new().unwrap();
        let inner = tempfile::NamedTempFile::new().unwrap();
        let mut reader = CheckedReader {
            identity: Arc::new(FileIdentity::capture(outer.path()).unwrap()),
            reader: filesystem_content(inner.path()).unwrap().open().unwrap(),
        };
        reader.check_stable().unwrap();
        inner.as_file().set_len(1).unwrap();
        assert_eq!(
            reader.check_stable().unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }
}
