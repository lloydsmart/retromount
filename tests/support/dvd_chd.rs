pub const HEADER_SIZE: usize = 124;
pub const HUNK_SIZE: usize = 4096;
pub const SECTOR_SIZE: usize = 2048;
const HUNK_COUNT: usize = 2;
pub const LOGICAL_SIZE: usize = HUNK_SIZE * HUNK_COUNT;
const MAP_OFFSET: usize = HEADER_SIZE;
const METADATA_OFFSET: usize = MAP_OFFSET + HUNK_COUNT * 4;
const DATA_OFFSET: usize = HUNK_SIZE;

/// Builds the smallest useful uncompressed CHD v5 image for integration tests.
///
/// The layout exercises the real CHD parser, metadata iterator, hunk map, and
/// random-access reader without requiring `chdman` during test execution.
pub fn dvd_chd_fixture() -> Vec<u8> {
    chd_fixture(*b"DVD ", false)
}

pub fn chd_fixture(metadata_tag: [u8; 4], has_parent: bool) -> Vec<u8> {
    let mut bytes = Vec::new();

    bytes.extend_from_slice(b"MComprHD");
    push_u32(&mut bytes, HEADER_SIZE as u32);
    push_u32(&mut bytes, 5);
    for _ in 0..4 {
        push_u32(&mut bytes, 0);
    }
    push_u64(&mut bytes, LOGICAL_SIZE as u64);
    push_u64(&mut bytes, MAP_OFFSET as u64);
    push_u64(&mut bytes, METADATA_OFFSET as u64);
    push_u32(&mut bytes, HUNK_SIZE as u32);
    push_u32(&mut bytes, SECTOR_SIZE as u32);
    bytes.resize(HEADER_SIZE, 0);
    if has_parent {
        bytes[104] = 1;
    }

    for hunk in 0..HUNK_COUNT {
        push_u32(&mut bytes, (DATA_OFFSET / HUNK_SIZE + hunk) as u32);
    }

    bytes.extend_from_slice(&metadata_tag);
    push_u32(&mut bytes, 0);
    push_u64(&mut bytes, 0);
    bytes.resize(DATA_OFFSET, 0);
    bytes.extend((0..LOGICAL_SIZE).map(fixture_byte));

    bytes
}

pub fn fixture_byte(offset: usize) -> u8 {
    ((offset * 17 + 3) % 251) as u8
}

fn push_u32(bytes: &mut Vec<u8>, value: u32) {
    bytes.extend_from_slice(&value.to_be_bytes());
}

fn push_u64(bytes: &mut Vec<u8>, value: u64) {
    bytes.extend_from_slice(&value.to_be_bytes());
}
