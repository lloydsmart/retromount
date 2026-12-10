//! Playable 2352-byte sector validation shared by the optical decoders.
use std::io;

const SYNC: [u8; 12] = [0, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 0];

#[derive(Debug)]
pub struct SectorError {
    pub sector: u64,
    pub reason: &'static str,
}
impl std::fmt::Display for SectorError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "raw CD sector {}: {}", self.sector, self.reason)
    }
}
impl std::error::Error for SectorError {}

pub fn user_offset(sector: &[u8; 2352], number: u64, mode: u8) -> io::Result<usize> {
    let reason = if sector[..12] != SYNC {
        "invalid sync pattern"
    } else {
        match (sector[15], mode) {
            (2, _) if sector[16..20] != sector[20..24] => "MODE2 subheader copies do not match",
            (1, 1) => return Ok(16),
            (2, 2) if sector[18] & 0x20 == 0 => return Ok(24),
            (2, 2) => "MODE2 Form 2 sector is not ISO-compatible",
            (1, _) => "expected MODE2 sector",
            (2, _) => "expected MODE1 sector",
            _ => "unknown sector mode",
        }
    };
    Err(io::Error::new(
        io::ErrorKind::InvalidData,
        SectorError {
            sector: number,
            reason,
        },
    ))
}
