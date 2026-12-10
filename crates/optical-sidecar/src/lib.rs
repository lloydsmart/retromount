//! Provider-side SBI matching, SBI record checks and raw CD sector interpretation.
pub mod raw;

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

#[derive(Default)]
pub struct Siblings {
    next: u32,
    selected: Option<u32>,
    complete: bool,
}
impl Siblings {
    pub fn page(
        &mut self,
        leaf: &Path,
        offset: u32,
        names: impl IntoIterator<Item = io::Result<std::path::PathBuf>>,
        last: bool,
    ) -> io::Result<(u32, Option<u32>)> {
        if self.complete || self.next != offset {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "out-of-order sibling page",
            ));
        }
        for name in names {
            if matches(leaf, &name?) && self.selected.replace(self.next).is_some() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "disc has multiple matching SBI sidecars",
                ));
            }
            self.next = self.next.checked_add(1).ok_or(io::ErrorKind::InvalidData)?;
        }
        self.complete = last;
        Ok((self.next, if last { self.selected } else { None }))
    }
    pub fn selected(&self, index: u32) -> bool {
        self.complete && self.selected == Some(index)
    }
}
