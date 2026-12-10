//! Sidecar matching against exact native leaf names and bounded record validation.
use std::{io, path::Path};

pub fn matches(leaf: &Path, candidate: &Path) -> bool {
    leaf.file_stem()
        .and_then(|s| s.to_str())
        .is_some_and(|stem| {
            candidate
                .file_stem()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.eq_ignore_ascii_case(stem))
                && candidate
                    .extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| s.eq_ignore_ascii_case("sbi"))
        })
}
pub fn validate(length: u64, offset: u64, bytes: &[u8]) -> io::Result<()> {
    let error =
        |reason: &str| io::Error::new(io::ErrorKind::InvalidData, format!("SBI sidecar {reason}"));
    if length < 4 || !(length - 4).is_multiple_of(14) {
        return Err(error("size does not contain complete 14-byte records"));
    }
    for (i, &v) in bytes.iter().enumerate() {
        let at = offset + i as u64;
        if at < 4 {
            if v != b"SBI\0"[at as usize] {
                return Err(error("has an invalid header"));
            }
        } else {
            match (at - 4) % 14 {
                0..=2 if v >> 4 > 9 || v & 15 > 9 => {
                    return Err(error("contains an invalid BCD position"))
                }
                3 if v != 1 => return Err(error("contains a non-Q subchannel record")),
                _ => {}
            }
        }
    }
    Ok(())
}
