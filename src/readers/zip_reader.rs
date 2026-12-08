use crate::readers::stable_file::FileIdentity;
use std::fs::File;
use std::io::{Error, ErrorKind, Read, Result, Seek, SeekFrom};
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

use crate::core::reader::Reader;
use crate::readers::zip_entry::resolve_entry_index;

pub struct ZipReader {
    backing: ZipBacking,
    identity: Arc<FileIdentity>,
    size: u64,
}

enum ZipBacking {
    Stored {
        file: File,
        extent: Range<u64>,
    },
    Compressed {
        archive: zip::ZipArchive<File>,
        index: usize,
    },
}

impl ZipReader {
    pub fn open(archive_path: &Path, entry_name: &str) -> Result<Self> {
        Self::from_identity(Arc::new(FileIdentity::capture(archive_path)?), entry_name)
    }

    pub(crate) fn is_stored(&self) -> bool {
        matches!(self.backing, ZipBacking::Stored { .. })
    }

    pub(crate) fn from_identity(identity: Arc<FileIdentity>, entry_name: &str) -> Result<Self> {
        let mut archive = zip::ZipArchive::new(identity.open()?)?;
        let index = resolve_entry_index(&archive, entry_name)?;
        let directory_start = archive.central_directory_start();
        let entry = archive.by_index(index)?;
        let size = entry.size();
        let stored_extent = if entry.compression() == zip::CompressionMethod::Stored {
            let start = entry.data_start().ok_or_else(|| {
                Error::new(
                    ErrorKind::InvalidData,
                    format!("ZIP entry '{entry_name}' has no data start offset"),
                )
            })?;
            if entry.compressed_size() != size {
                return Err(Error::new(
                    ErrorKind::InvalidData,
                    "inconsistent stored ZIP member sizes",
                ));
            }
            Some(stored_extent(start, size, directory_start)?)
        } else {
            None
        };

        drop(entry);
        let backing = if let Some(extent) = stored_extent {
            ZipBacking::Stored {
                file: archive.into_inner(),
                extent,
            }
        } else {
            ZipBacking::Compressed { archive, index }
        };
        Ok(Self {
            backing,
            identity,
            size,
        })
    }
}

fn stored_extent(start: u64, size: u64, directory_start: u64) -> Result<Range<u64>> {
    let end = start
        .checked_add(size)
        .ok_or_else(|| Error::new(ErrorKind::InvalidData, "stored ZIP member extent overflows"))?;
    if end > directory_start {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "stored ZIP member extends into the central directory",
        ));
    }
    Ok(start..end)
}

impl Reader for ZipReader {
    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<usize> {
        if offset >= self.size || buf.is_empty() {
            return Ok(0);
        }

        self.check_stable()?;
        let count = match &mut self.backing {
            ZipBacking::Stored { file, extent } => {
                // The validated extent contains offset and cannot overflow.
                let position = extent.start + offset;
                file.seek(SeekFrom::Start(position))?;
                file.take(extent.end - position).read(buf)?
            }
            ZipBacking::Compressed { archive, index } => {
                // Each positional read replays the stream on this pinned archive.
                let mut entry = archive.by_index(*index)?;
                if std::io::copy(&mut entry.by_ref().take(offset), &mut std::io::sink())? != offset
                {
                    return Err(Error::new(
                        ErrorKind::UnexpectedEof,
                        "compressed ZIP member ended during replay",
                    ));
                }
                entry.read(buf)?
            }
        };
        if count == 0 {
            return Err(Error::new(
                ErrorKind::UnexpectedEof,
                "ZIP member ended before its declared size",
            ));
        }
        Ok(count)
    }

    fn check_stable(&mut self) -> Result<()> {
        self.identity.check()
    }

    fn len(&self) -> u64 {
        self.size
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::reader::Reader;
    use std::io::Write;
    use tempfile::NamedTempFile;
    use zip::write::SimpleFileOptions;

    #[test]
    fn test_zip_reader_reads_entry_contents() {
        let mut tmp = NamedTempFile::new().expect("failed to create temp zip");

        {
            let mut zip = zip::ZipWriter::new(&mut tmp);
            let options = SimpleFileOptions::default();

            zip.start_file("test.rom", options)
                .expect("failed to start zip entry");
            zip.write_all(b"retromount-zip")
                .expect("failed to write zip entry");
            zip.finish().expect("failed to finish zip");
        }

        let mut reader =
            ZipReader::open(tmp.path(), "test.rom").expect("failed to open zip reader");

        assert_eq!(reader.len(), 14);

        let mut buf = vec![0u8; 14];
        let bytes = reader
            .read_at(0, &mut buf)
            .expect("failed to read zip entry");

        assert_eq!(bytes, 14);
        assert_eq!(&buf, b"retromount-zip");
    }

    #[test]
    fn test_zip_reader_reads_stored_entry_from_offset() {
        let mut tmp = NamedTempFile::new().expect("failed to create temp zip");

        {
            let mut zip = zip::ZipWriter::new(&mut tmp);
            let options =
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);

            zip.start_file("stored.rom", options)
                .expect("failed to start zip entry");
            zip.write_all(b"abcdefghijklmnopqrstuvwxyz")
                .expect("failed to write zip entry");
            zip.finish().expect("failed to finish zip");
        }

        let mut reader =
            ZipReader::open(tmp.path(), "stored.rom").expect("failed to open zip reader");

        let mut buf = vec![0u8; 5];
        let bytes = reader
            .read_at(5, &mut buf)
            .expect("failed to read stored zip entry from offset");

        assert_eq!(bytes, 5);
        assert_eq!(&buf, b"fghij");
    }

    #[test]
    fn stored_read_stops_at_member_end() {
        let mut tmp = NamedTempFile::new().unwrap();
        let mut zip = zip::ZipWriter::new(&mut tmp);
        let stored =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        zip.start_file("first", stored).unwrap();
        zip.write_all(b"first").unwrap();
        zip.start_file("second", stored).unwrap();
        zip.write_all(b"SECOND").unwrap();
        zip.finish().unwrap();

        let mut first = ZipReader::open(tmp.path(), "first").unwrap();
        let mut buf = [0xaa; 64];
        assert_eq!(first.read_at(3, &mut buf).unwrap(), 2);
        assert_eq!(&buf[..2], b"st");
        assert_eq!(&buf[2..], &[0xaa; 62]);
        assert_eq!(first.read_at(first.len(), &mut buf).unwrap(), 0);
        assert_eq!(first.read_at(u64::MAX, &mut buf).unwrap(), 0);
        assert_eq!(first.read_at(1, &mut []).unwrap(), 0);

        let mut second = ZipReader::open(tmp.path(), "second").unwrap();
        assert_eq!(second.read_at(0, &mut buf).unwrap(), 6);
        assert_eq!(&buf[..6], b"SECOND");
    }

    #[test]
    fn invalid_stored_extents_are_rejected() {
        for (start, size, directory_start) in [(u64::MAX, 1, u64::MAX), (8, 3, 10)] {
            assert_eq!(
                stored_extent(start, size, directory_start)
                    .unwrap_err()
                    .kind(),
                ErrorKind::InvalidData
            );
        }
    }

    #[test]
    fn truncated_stored_member_fails_before_serving_bytes() {
        let mut tmp = NamedTempFile::new().unwrap();
        let mut zip = zip::ZipWriter::new(&mut tmp);
        let stored =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        zip.start_file("member", stored).unwrap();
        zip.write_all(b"abcd").unwrap();
        zip.finish().unwrap();

        let mut reader = ZipReader::open(tmp.path(), "member").unwrap();
        let ZipBacking::Stored { extent, .. } = &reader.backing else {
            panic!()
        };
        let start = extent.start;
        tmp.as_file().set_len(start + 2).unwrap();
        let mut buf = [0; 4];
        assert!(reader.read_at(0, &mut buf).is_err());
        assert_eq!(
            reader.read_at(2, &mut buf).unwrap_err().kind(),
            ErrorKind::InvalidData
        );
    }

    #[test]
    fn test_zip_reader_reads_compressed_entry_from_offset() {
        let mut tmp = NamedTempFile::new().expect("failed to create temp zip");

        {
            let mut zip = zip::ZipWriter::new(&mut tmp);
            let options =
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);

            zip.start_file("compressed.rom", options)
                .expect("failed to start zip entry");
            zip.write_all(b"abcdefghijklmnopqrstuvwxyz")
                .expect("failed to write zip entry");
            zip.finish().expect("failed to finish zip");
        }

        let mut reader =
            ZipReader::open(tmp.path(), "compressed.rom").expect("failed to open zip reader");

        let mut buf = vec![0u8; 5];
        let bytes = reader
            .read_at(5, &mut buf)
            .expect("failed to read compressed zip entry from offset");

        assert_eq!(bytes, 5);
        assert_eq!(&buf, b"fghij");
    }
}
