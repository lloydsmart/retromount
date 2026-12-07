use std::io;

use crate::core::reader::Reader;
use crate::core::source_resolver::open_source_ref;
use crate::core::vfs::{FileBacking, VfsFile};
use crate::readers::inline_reader::InlineReader;
use crate::readers::range_reader::RangeReader;

/// Open the published extent. Each nonempty, in-range read returns at least one
/// byte (possibly a short read) or an error if the backing cannot make progress.
pub fn open_vfs_file(file: &VfsFile) -> Result<Box<dyn Reader>, io::Error> {
    let backing: Box<dyn Reader> = match &file.backing {
        FileBacking::Inline(contents) => Box::new(InlineReader::new(contents.clone())),
        FileBacking::Source(source) => open_source_ref(source)?,
        FileBacking::Reader(handle) => handle.open()?,
    };
    Ok(Box::new(RangeReader::new(backing, 0, file.size)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::reader_handle::ReaderHandle;
    use crate::core::source::SourceRef;
    use crate::core::vfs::VfsFile;
    use std::fs;
    use std::io::Write;

    #[test]
    fn resolver_enforces_published_extent_for_every_backing() {
        use crate::core::vfs::{VfsDirectory, VfsNode};
        use crate::core::vfs_resolver::open_file;

        let contents = b"abcdef";
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("source");
        fs::write(&path, contents).unwrap();

        let mut inline = VfsFile::inline("inline", contents.to_vec());
        inline.size = 3;
        let source = VfsFile::source_backed("source", 3, SourceRef::new(path.to_str().unwrap()));
        let handle = ReaderHandle::new("test:extent", || {
            Ok(Box::new(InlineReader::new(b"abcdef".to_vec())))
        });
        let live = VfsFile::reader_backed("live", 3, handle);
        let root = VfsDirectory::with_children(
            "",
            vec![
                VfsNode::File(inline),
                VfsNode::File(source),
                VfsNode::File(live),
            ],
        );

        for file in root.files() {
            let mut reader = open_file(&root, &file.name).unwrap();
            let mut buf = [0xff; 4];
            assert_eq!(reader.read_at(2, &mut buf).unwrap(), 1, "{}", file.name);
            assert_eq!(buf, [b'c', 0xff, 0xff, 0xff]);
            assert_eq!(reader.len(), file.size);
            assert_eq!(reader.read_at(0, &mut []).unwrap(), 0);
            for offset in [3, 4, u64::MAX] {
                assert_eq!(reader.read_at(offset, &mut buf).unwrap(), 0);
            }
        }
    }

    #[test]
    fn detects_short_source_at_open_and_premature_eof_after_open() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("source");
        fs::write(&path, b"abcdef").unwrap();
        let file = VfsFile::source_backed("source", 6, SourceRef::new(path.to_str().unwrap()));
        let mut reader = open_vfs_file(&file).unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(path)
            .unwrap()
            .set_len(2)
            .unwrap();

        let mut buf = [0; 6];
        assert_eq!(reader.read_at(0, &mut buf).unwrap(), 2);
        assert_eq!(&buf[..2], b"ab");
        assert_eq!(
            reader.read_at(2, &mut buf).unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );
        assert_eq!(
            open_vfs_file(&file).err().unwrap().kind(),
            io::ErrorKind::UnexpectedEof
        );
    }

    #[test]
    fn opens_inline_backed_vfs_file() {
        let file = VfsFile::inline("game.m3u", b"disc1.cue\ndisc2.cue\n".to_vec());

        let mut reader = open_vfs_file(&file).unwrap();
        let mut buf = vec![0; file.size as usize];
        let bytes = reader.read_at(0, &mut buf).unwrap();

        assert_eq!(bytes, file.size as usize);
        assert_eq!(&buf, b"disc1.cue\ndisc2.cue\n");
    }

    #[test]
    fn opens_live_reader_backed_vfs_file_at_arbitrary_offsets() {
        let handle = ReaderHandle::new("test:logical-disc", || {
            Ok(Box::new(InlineReader::new(b"logical disc bytes".to_vec())))
        });
        let file = VfsFile::reader_backed("game.iso", 18, handle);

        let mut reader = open_vfs_file(&file).unwrap();
        let mut buf = vec![0; 4];
        let bytes = reader.read_at(8, &mut buf).unwrap();

        assert_eq!(bytes, 4);
        assert_eq!(&buf, b"disc");
    }

    #[test]
    fn opens_filesystem_backed_vfs_file() {
        let temp_dir = tempfile::tempdir().unwrap();
        let path = temp_dir.path().join("readme.txt");
        fs::write(&path, b"hello world").unwrap();

        let file = VfsFile::source_backed(
            "readme.txt",
            11,
            SourceRef::new(path.to_string_lossy().into_owned()),
        );

        let mut reader = open_vfs_file(&file).unwrap();
        let mut buf = vec![0; 11];
        let bytes = reader.read_at(0, &mut buf).unwrap();

        assert_eq!(bytes, 11);
        assert_eq!(&buf, b"hello world");
    }

    #[test]
    fn opens_zip_backed_vfs_file() {
        use std::fs::File;

        let temp_dir = tempfile::tempdir().unwrap();
        let zip_path = temp_dir.path().join("library.zip");

        {
            let file = File::create(&zip_path).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            let options: zip::write::SimpleFileOptions = zip::write::SimpleFileOptions::default();

            zip.start_file("docs/readme.txt", options).unwrap();
            zip.write_all(b"zip hello").unwrap();
            zip.finish().unwrap();
        }

        let file = VfsFile::source_backed(
            "docs/readme.txt",
            9,
            SourceRef::new(format!(
                "zip:{}#docs/readme.txt",
                zip_path.to_string_lossy()
            )),
        );

        let mut reader = open_vfs_file(&file).unwrap();
        let mut buf = vec![0; 9];
        let bytes = reader.read_at(0, &mut buf).unwrap();

        assert_eq!(bytes, 9);
        assert_eq!(&buf, b"zip hello");
    }

    #[test]
    fn reads_inline_backed_vfs_file_from_offset() {
        let file = VfsFile::inline("game.m3u", b"disc1.cue\ndisc2.cue\n".to_vec());

        let mut reader = open_vfs_file(&file).unwrap();
        let mut buf = vec![0; 8];
        let bytes = reader.read_at(5, &mut buf).unwrap();

        assert_eq!(bytes, 8);
        assert_eq!(&buf, b".cue\ndis");
    }

    #[test]
    fn reads_zip_backed_vfs_file_from_offset() {
        use std::fs::File;

        let temp_dir = tempfile::tempdir().unwrap();
        let zip_path = temp_dir.path().join("library.zip");

        {
            let file = File::create(&zip_path).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            let options: zip::write::SimpleFileOptions = zip::write::SimpleFileOptions::default();

            zip.start_file("docs/readme.txt", options).unwrap();
            zip.write_all(b"zip hello").unwrap();
            zip.finish().unwrap();
        }

        let file = VfsFile::source_backed(
            "docs/readme.txt",
            9,
            SourceRef::new(format!(
                "zip:{}#docs/readme.txt",
                zip_path.to_string_lossy()
            )),
        );

        let mut reader = open_vfs_file(&file).unwrap();
        let mut buf = vec![0; 4];
        let bytes = reader.read_at(4, &mut buf).unwrap();

        assert_eq!(bytes, 4);
        assert_eq!(&buf, b"hell");
    }
}
