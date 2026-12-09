use retromount::core::{reader_cursor::ReaderCursor, vfs::VfsFile, vfs_reader::open_vfs_file};
use std::io::{Read, Seek, SeekFrom};

/// Exercise the published file through two independent opens, including short
/// reads returned by decoded backings and the exact end of the logical extent.
pub fn assert_iso(file: &VfsFile, expected: &[u8]) {
    assert_eq!(file.size, expected.len() as u64);
    let mut first = ReaderCursor::new(open_vfs_file(file).unwrap());
    let mut second = ReaderCursor::new(open_vfs_file(file).unwrap());
    let mut entire = Vec::new();
    first.read_to_end(&mut entire).unwrap();
    assert_eq!(entire, expected);
    for (index, offset) in [
        2043,
        7,
        2047,
        expected.len() - 5,
        2043,
        expected.len(),
        expected.len() + 9,
    ]
    .into_iter()
    .enumerate()
    {
        let stream = if index % 2 == 0 {
            &mut first
        } else {
            &mut second
        };
        stream.seek(SeekFrom::Start(offset as u64)).unwrap();
        let mut bytes = Vec::new();
        stream.take(19).read_to_end(&mut bytes).unwrap();
        assert_eq!(
            bytes,
            &expected[offset.min(expected.len())..(offset + 19).min(expected.len())]
        );
    }
}
