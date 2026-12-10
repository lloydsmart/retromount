use retromount_protocol::native::{
    optical::Projection,
    serving::{brokered::Call, invalid, MAX_READ},
};
use std::io;

use retromount_optical_sidecar::raw::user_offset;

pub fn fetch(call: &Call, offset: u64, count: usize) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::with_capacity(count);
    while bytes.len() < count {
        let start = offset.checked_add(bytes.len() as u64).ok_or_else(invalid)?;
        bytes.extend(call.fetch(start, (count - bytes.len()).min(MAX_READ))?);
    }
    Ok(bytes)
}

pub fn read(call: &Call, projection: Projection, offset: u64, count: u32) -> io::Result<Vec<u8>> {
    let bytes = projection.playable.checked_mul(2048).ok_or_else(invalid)?;
    let n = (bytes.saturating_sub(offset)).min(u64::from(count)) as usize;
    if n == 0 || n > MAX_READ {
        return Err(invalid());
    }
    let first = offset / 2048;
    let skip = (offset % 2048) as usize;
    let sectors = (skip + n).div_ceil(2048);
    let start = projection
        .pregap
        .checked_add(first)
        .and_then(|s| s.checked_mul(2352))
        .ok_or_else(invalid)?;
    let data = fetch(call, start, sectors * 2352)?;
    let mut output = Vec::with_capacity(n);
    for (i, sector) in data.as_chunks::<2352>().0.iter().enumerate() {
        let at = user_offset(sector, first + i as u64, projection.mode as u8)?;
        let begin = if i == 0 { skip } else { 0 };
        let take = (2048 - begin).min(n - output.len());
        output.extend_from_slice(&sector[at + begin..at + begin + take]);
    }
    Ok(output)
}
