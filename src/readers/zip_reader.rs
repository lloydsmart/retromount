//! Compatibility facade for standalone callers of the native container operation.
use crate::core::reader::Reader;
use std::{io::Result, path::Path};

pub struct ZipReader(Box<dyn Reader>);
impl ZipReader {
    pub fn open(path: &Path, name: &str) -> Result<Self> {
        Ok(Self(
            crate::core::source_resolver::archive_member(path, name)?.open()?,
        ))
    }
}
impl Reader for ZipReader {
    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<usize> {
        self.0.read_at(offset, buf)
    }
    fn check_stable(&mut self) -> Result<()> {
        self.0.check_stable()
    }
    fn len(&self) -> u64 {
        self.0.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::reader::Reader;
    use std::io::{ErrorKind, Write};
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
    fn truncated_stored_member_fails_before_serving_bytes() {
        let mut tmp = NamedTempFile::new().unwrap();
        let mut zip = zip::ZipWriter::new(&mut tmp);
        let stored =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        zip.start_file("member", stored).unwrap();
        zip.write_all(b"abcd").unwrap();
        zip.finish().unwrap();

        let mut reader = ZipReader::open(tmp.path(), "member").unwrap();
        tmp.as_file().set_len(2).unwrap();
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
