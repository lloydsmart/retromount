use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};

use retromount::core::content_broker::{Access, ContentBroker, GrantPolicy};
use retromount::core::input_content::InputAccess;
use retromount::core::reader_cursor::ReaderCursor;
use retromount::core::source::SourceRef;
use retromount::core::source_resolver::{filesystem_content, resolve_source_ref};
use retromount::core::vfs::VfsFile;
use retromount::core::vfs_reader::open_vfs_file;
use zip::{write::SimpleFileOptions, CompressionMethod};

#[test]
fn local_file_and_zip_readers_serve_brokered_views_through_existing_interfaces() {
    let dir = tempfile::tempdir().unwrap();
    let bytes = b"0123456789abcdef";
    let file_path = dir.path().join("track");
    std::fs::write(&file_path, bytes).unwrap();
    let archive = dir.path().join("tracks.zip");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&archive).unwrap());
    for (member, compression) in [
        ("stored", CompressionMethod::Stored),
        ("replay", CompressionMethod::Deflated),
    ] {
        zip.start_file(
            member,
            SimpleFileOptions::default().compression_method(compression),
        )
        .unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap();
    let zip_input = |name| {
        resolve_source_ref(&SourceRef::new(format!("zip:{}#{name}", archive.display()))).unwrap()
    };

    let broker = ContentBroker::default();
    let caller = broker.recipient().unwrap();
    for (source, access, legacy) in [
        (
            filesystem_content(&file_path).unwrap(),
            Access::RandomAccess,
            InputAccess::RandomAccess,
        ),
        (
            zip_input("stored"),
            Access::RandomAccess,
            InputAccess::RandomAccess,
        ),
        (zip_input("replay"), Access::Replay, InputAccess::Sequential),
    ] {
        assert_eq!(source.access, legacy);
        let policy = GrantPolicy {
            access,
            open: true,
            derive: true,
            delegate: false,
        };
        let root = broker
            .register_reader(caller.id(), source.handle, source.size, access, policy)
            .unwrap();
        let alias = caller.alias(root, policy).unwrap();
        let slice = caller.slice(alias, 3, 7, policy).unwrap();
        caller.revoke(root).unwrap();
        caller.revoke(alias).unwrap();

        let input = broker.input_content(caller.id(), slice).unwrap();
        assert_eq!(input.size, 7);
        assert_eq!(input.access, legacy);
        if access == Access::Replay {
            assert_eq!(
                input.open_random_access().err().unwrap().kind(),
                ErrorKind::Unsupported
            );
            assert_eq!(
                caller.open(slice, Access::RandomAccess).unwrap_err().kind(),
                ErrorKind::Unsupported
            );
        } else {
            assert!(input.open_random_access().is_ok());
        }

        let file = VfsFile::reader_backed("view", input.size, input.handle.clone());
        let mut first = open_vfs_file(&file).unwrap();
        let mut second = ReaderCursor::new(input.open().unwrap());
        caller.revoke(slice).unwrap();
        assert!(open_vfs_file(&file).is_err());
        let mut buf = [0; 4];
        assert_eq!(first.read_at(5, &mut buf).unwrap(), 2);
        assert_eq!(&buf, b"89\0\0");
        assert_eq!(first.read_at(0, &mut buf).unwrap(), 4);
        assert_eq!(&buf, b"3456");
        assert_eq!(first.read_at(u64::MAX, &mut buf).unwrap(), 0);
        second.seek(SeekFrom::Start(3)).unwrap();
        second.read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"6789");
    }
}
