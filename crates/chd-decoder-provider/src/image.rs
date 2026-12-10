//! Check allocation-driving fields before chd 0.4 constructs codecs or reads the map.
use super::source::{self, Source};
use chd::{
    map::{CompressionTypeLegacy as Legacy, CompressionTypeV5 as V5, MapEntry},
    Chd,
};
use std::{
    collections::HashSet,
    io::{self, Read, Seek, SeekFrom},
    sync::atomic::{AtomicU64, Ordering},
};

const MIB: u64 = 1024 * 1024;
static RESERVED: AtomicU64 = AtomicU64::new(0);
pub struct Reservation(u64);
impl Reservation {
    fn acquire(charge: u64) -> io::Result<Self> {
        RESERVED
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                n.checked_add(charge).filter(|sum| *sum <= 512 * MIB)
            })
            .map_err(|_| io::Error::other("CHD generation memory budget exhausted"))?;
        Ok(Self(charge))
    }
}
impl Drop for Reservation {
    fn drop(&mut self) {
        RESERVED.fetch_sub(self.0, Ordering::AcqRel);
    }
}
fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "failed to open CHD: invalid header, map or metadata extent",
    )
}
pub fn unsupported(reason: &str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, reason)
}
fn parent() -> io::Error {
    unsupported("parent/delta CHDs are not supported")
}
fn word(b: &[u8], at: usize) -> u32 {
    u32::from_be_bytes(b[at..at + 4].try_into().unwrap())
}
fn long(b: &[u8], at: usize) -> u64 {
    u64::from_be_bytes(b[at..at + 8].try_into().unwrap())
}
fn fetch<const N: usize>(s: &mut Source, at: u64) -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    s.seek(SeekFrom::Start(at))?;
    s.read_exact(&mut bytes).map_err(|_| invalid())?;
    Ok(bytes)
}
fn extent(offset: u64, size: u64, limit: u64) -> io::Result<()> {
    offset
        .checked_add(size)
        .filter(|end| *end <= limit)
        .map(|_| ())
        .ok_or_else(invalid)
}

fn preflight(s: &mut Source) -> io::Result<Reservation> {
    let prefix = fetch::<16>(s, 0)?;
    if &prefix[..8] != b"MComprHD" {
        return Err(invalid());
    }
    let version = word(&prefix, 12);
    let size = match version {
        3 => 120,
        4 => 108,
        5 => 124,
        1 | 2 => return Err(unsupported("CHD does not describe DVD media")),
        _ => return Err(unsupported("unsupported CHD version")),
    };
    if word(&prefix, 8) != size {
        return Err(invalid());
    }
    let mut h = [0; 124];
    h[..16].copy_from_slice(&prefix);
    s.read_exact(&mut h[16..size as usize])
        .map_err(|_| invalid())?;
    let (logical, hunk, map, mut meta, compressed_map) = if version == 5 {
        if h[104..124].iter().any(|v| *v != 0) {
            return Err(parent());
        }
        if word(&h, 60) == 0 {
            return Err(invalid());
        }
        (
            long(&h, 32),
            word(&h, 56),
            long(&h, 40),
            long(&h, 48),
            word(&h, 16) != 0,
        )
    } else {
        if word(&h, 16) & 1 != 0 {
            return Err(parent());
        }
        (
            long(&h, 28),
            word(&h, if version == 3 { 76 } else { 44 }),
            u64::from(size),
            long(&h, 36),
            false,
        )
    };
    if logical == 0 || logical > 128 * 1024 * MIB || !(1..=MIB).contains(&u64::from(hunk)) {
        return Err(invalid());
    }
    let count = logical.div_ceil(hunk.into());
    if count > 4 * MIB || (version < 5 && u64::from(word(&h, 24)) != count) {
        return Err(invalid());
    }
    let packed = if compressed_map {
        let head = fetch::<16>(s, map)?;
        let bytes = u64::from(word(&head, 0));
        if bytes > 64 * MIB {
            return Err(invalid());
        }
        extent(map, 16 + bytes, s.length)?;
        bytes
    } else {
        extent(
            map,
            if version == 5 {
                count * 4
            } else {
                (count + 1) * 16
            },
            s.length,
        )?;
        0
    };
    // Legacy open holds the raw and expanded maps simultaneously. Include
    // compressed-map input, temporary code tables, cache, codec scratch and metadata.
    let map_bytes_per_hunk = match (version, compressed_map) {
        (3 | 4, _) => 64,
        (5, true) => 32,
        _ => 4,
    };
    let charge = count * map_bytes_per_hunk + packed + u64::from(hunk) * 24 + 4 * MIB;
    let reservation = Reservation::acquire(charge)?;
    let mut visited = HashSet::new();
    let mut total = 0;
    while meta != 0 {
        if visited.len() >= 1024 || !visited.insert(meta) {
            return Err(invalid());
        }
        let header = fetch::<16>(s, meta)?;
        let length = u64::from(word(&header, 4) & 0x00ff_ffff);
        total += length;
        if total > MIB {
            return Err(invalid());
        }
        extent(meta, 16 + length, s.length)?;
        meta = long(&header, 8);
    }
    s.rewind()?;
    Ok(reservation)
}
pub struct Image {
    pub chd: Chd<Source>,
    resolved: Vec<u32>,
    _reservation: Reservation,
}
impl Image {
    pub fn open(length: u64) -> io::Result<Self> {
        let mut source = Source::new(length);
        let reservation = preflight(&mut source)?;
        let chd = std::panic::catch_unwind(|| Chd::open(source, None))
            .map_err(|_| invalid())?
            .map_err(super::disc::map_chd_open_error)?;
        if chd.header().has_parent() {
            return Err(parent());
        }
        let count = chd.map().len();
        let hunk = chd.header().hunk_size();
        let mut resolved = Vec::new();
        for (i, entry) in chd.map().iter().enumerate() {
            if i.is_multiple_of(4096) {
                source::check()?;
            }
            let target = match entry {
                MapEntry::V5Uncompressed(e) => {
                    if e.block_offset() != 0 {
                        extent(e.block_offset(), hunk.into(), length)?;
                    }
                    None
                }
                MapEntry::LegacyEntry(e) => match e.hunk_type().map_err(|_| invalid())? {
                    Legacy::SelfHunk => Some(e.block_offset()),
                    Legacy::Mini => None,
                    Legacy::ParentHunk => return Err(parent()),
                    Legacy::Compressed | Legacy::Uncompressed => {
                        check_block(
                            e.block_offset(),
                            e.block_size(),
                            hunk,
                            length,
                            matches!(e.hunk_type(), Ok(Legacy::Uncompressed)),
                        )?;
                        None
                    }
                    _ => return Err(invalid()),
                },
                MapEntry::V5Compressed(e) => match e.hunk_type().map_err(|_| invalid())? {
                    V5::CompressionSelf => Some(e.block_offset()),
                    V5::CompressionParent => return Err(parent()),
                    kind => {
                        check_block(
                            e.block_offset(),
                            e.block_size(),
                            hunk,
                            length,
                            matches!(kind, V5::CompressionNone),
                        )?;
                        None
                    }
                },
            };
            if let Some(target) = target {
                if target >= count as u64 {
                    return Err(invalid());
                }
                if resolved.is_empty() {
                    resolved = (0..count as u32).map(|n| n | TERMINAL).collect();
                }
                resolved[i] = target as u32;
            }
        }
        flatten(&mut resolved)?;
        Ok(Self {
            chd,
            resolved,
            _reservation: reservation,
        })
    }

    pub fn resolve(&self, index: u32) -> u32 {
        self.resolved.get(index as usize).copied().unwrap_or(index)
    }
}
fn check_block(offset: u64, bytes: u32, hunk: u32, length: u64, stored: bool) -> io::Result<()> {
    if bytes == 0 || (stored && bytes != hunk) || bytes > 2 * hunk + 4096 {
        return Err(invalid());
    }
    extent(offset, bytes.into(), length)
}

const TERMINAL: u32 = 1 << 31;
/// Validate and flatten self references before permitting any recursive library read.
fn flatten(entries: &mut [u32]) -> io::Result<()> {
    let mut path = Vec::new();
    for start in 0..entries.len() {
        let mut at = start;
        while entries[at] & TERMINAL == 0 {
            if path.len().is_multiple_of(4096) {
                source::check()?;
            }
            path.push(at as u32);
            at = std::mem::replace(&mut entries[at], u32::MAX) as usize;
        }
        let terminal = entries[at];
        if terminal == u32::MAX {
            return Err(invalid());
        }
        for index in path.drain(..) {
            entries[index as usize] = terminal;
        }
    }
    for n in entries {
        *n &= !TERMINAL;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_image_reservation_is_shared_across_threads_and_returned_on_drop() {
        let image = Reservation::acquire(256 * MIB).unwrap();
        std::thread::spawn(|| {
            let second = Reservation::acquire(256 * MIB).unwrap();
            assert!(Reservation::acquire(1).is_err());
            drop(second);
        })
        .join()
        .unwrap();
        assert!(Reservation::acquire(256 * MIB + 1).is_err());
        drop(image);
        assert!(Reservation::acquire(512 * MIB).is_ok());
        assert_eq!(RESERVED.load(Ordering::Acquire), 0);
    }
}
