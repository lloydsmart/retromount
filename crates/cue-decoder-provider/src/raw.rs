use retromount_protocol::native::{
    optical::{Projection, RawMode},
    serving::{brokered::Call, invalid, MAX_READ},
};
use std::io;

const SYNC: [u8; 12] = [0, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 0];

fn user_offset(sector: &[u8; 2352], number: u64, mode: RawMode) -> io::Result<Option<usize>> {
    let reason = if sector[..12] != SYNC {
        "invalid sync pattern"
    } else {
        match (sector[15], mode) {
            (2, _) if sector[16..20] != sector[20..24] => "MODE2 subheader copies do not match",
            (1, RawMode::Mode1) => return Ok(Some(16)),
            (2, RawMode::Mode2) => return Ok((sector[18] & 0x20 == 0).then_some(24)),
            (1, _) => "expected MODE2 sector",
            (2, _) => "expected MODE1 sector",
            _ => "unknown sector mode",
        }
    };
    Err(io::Error::new(
        io::ErrorKind::InvalidData,
        format!("raw CD sector {number}: {reason}"),
    ))
}

pub fn fetch(call: &Call, offset: u64, count: usize) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::with_capacity(count);
    while bytes.len() < count {
        let start = offset.checked_add(bytes.len() as u64).ok_or_else(invalid)?;
        bytes.extend(call.fetch(start, (count - bytes.len()).min(MAX_READ))?);
    }
    Ok(bytes)
}

pub fn validate(call: &Call, mode: RawMode, first: u64, sectors: u32) -> io::Result<bool> {
    let mut done = 0;
    let mut logical = true;
    while done < sectors {
        let n = (sectors - done).min((MAX_READ / 2352) as u32);
        let data = fetch(call, u64::from(done) * 2352, n as usize * 2352)?;
        for (i, s) in data.as_chunks::<2352>().0.iter().enumerate() {
            logical &= user_offset(s, first + u64::from(done) + i as u64, mode)?.is_some();
        }
        done += n;
    }
    Ok(logical)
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
        let at = user_offset(sector, first + i as u64, projection.mode)?.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "MODE2 Form 2 sector is not ISO-compatible",
            )
        })?;
        let begin = if i == 0 { skip } else { 0 };
        let take = (2048 - begin).min(n - output.len());
        output.extend_from_slice(&sector[at + begin..at + begin + take]);
    }
    Ok(output)
}
