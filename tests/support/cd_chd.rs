//! Deterministic PS1 CD CHD with two tracks and optional raw subchannels.
pub fn cd_chd_fixture(with_subchannel: bool) -> Vec<u8> {
    let subtype = if with_subchannel { "RW_RAW" } else { "NONE" };
    let metadata = [
        format!(
            "TRACK:1 TYPE:MODE2_RAW SUBTYPE:{subtype} FRAMES:4 PREGAP:0 PGTYPE:MODE1 PGSUB:NONE POSTGAP:0\0"
        )
        .into_bytes(),
        b"TRACK:2 TYPE:AUDIO SUBTYPE:NONE FRAMES:4 PREGAP:1 PGTYPE:VAUDIO PGSUB:NONE POSTGAP:0\0"
            .to_vec(),
    ];
    two_track_image(&metadata, with_subchannel)
}

pub fn two_track_image(metadata: &[Vec<u8>; 2], with_subchannel: bool) -> Vec<u8> {
    const HEADER_SIZE: usize = 124;
    const FRAME_SIZE: usize = 2448;
    const FRAMES_PER_HUNK: usize = 4;
    const HUNK_SIZE: usize = FRAME_SIZE * FRAMES_PER_HUNK;
    const HUNK_COUNT: usize = 2;
    const MAP_OFFSET: usize = HEADER_SIZE;
    const METADATA_OFFSET: usize = MAP_OFFSET + HUNK_COUNT * 4;
    const DATA_OFFSET: usize = HUNK_SIZE;

    let first_next = METADATA_OFFSET + 16 + metadata[0].len();

    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"MComprHD");
    push_u32(&mut bytes, HEADER_SIZE as u32);
    push_u32(&mut bytes, 5);
    for _ in 0..4 {
        push_u32(&mut bytes, 0);
    }
    push_u64(&mut bytes, (HUNK_SIZE * HUNK_COUNT) as u64);
    push_u64(&mut bytes, MAP_OFFSET as u64);
    push_u64(&mut bytes, METADATA_OFFSET as u64);
    push_u32(&mut bytes, HUNK_SIZE as u32);
    push_u32(&mut bytes, FRAME_SIZE as u32);
    bytes.resize(HEADER_SIZE, 0);

    for hunk in 0..HUNK_COUNT {
        push_u32(&mut bytes, (DATA_OFFSET / HUNK_SIZE + hunk) as u32);
    }
    push_metadata(&mut bytes, *b"CHT2", &metadata[0], first_next as u64);
    push_metadata(&mut bytes, *b"CHT2", &metadata[1], 0);
    bytes.resize(DATA_OFFSET, 0);

    for frame in 0..HUNK_COUNT * FRAMES_PER_HUNK {
        bytes.extend((0..2352).map(|offset| chd_sector_byte(frame, offset)));
        bytes.extend((0..96).map(|offset| {
            if with_subchannel && frame < 4 {
                (offset as u8).wrapping_add(1)
            } else {
                0
            }
        }));
    }
    bytes
}

fn chd_sector_byte(frame: usize, offset: usize) -> u8 {
    ((frame * 13 + offset * 7 + 5) % 251) as u8
}

fn push_metadata(bytes: &mut Vec<u8>, tag: [u8; 4], value: &[u8], next: u64) {
    bytes.extend_from_slice(&tag);
    push_u32(bytes, value.len() as u32);
    push_u64(bytes, next);
    bytes.extend_from_slice(value);
}

fn push_u32(bytes: &mut Vec<u8>, value: u32) {
    bytes.extend_from_slice(&value.to_be_bytes());
}

fn push_u64(bytes: &mut Vec<u8>, value: u64) {
    bytes.extend_from_slice(&value.to_be_bytes());
}
