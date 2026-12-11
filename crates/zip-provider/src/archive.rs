//! Stream the central directory once. Retain codec metadata only for replayable
//! entries. A replay borrows immutable metadata and its own broker cursor.
use crate::Cursor;
use retromount_protocol::native::{
    container::{lookup_key, Backing, Member, Page, Query},
    serving::{invalid, Mode},
    source::{MAX_NAME_BYTES, MAX_OBJECTS, MAX_PAGE},
};
use std::{
    collections::BTreeMap,
    io::{self, Read, Seek},
};
use zip::{
    read::OwnedZipFileEntry, unstable::read::ZipIterable, CompressionMethod, HasZipMetadata,
};

pub struct Entry {
    pub member: Member,
    codec: Option<OwnedZipFileEntry>,
}
pub struct Index {
    pub entries: Vec<Entry>,
    pub archive_len: u64,
    directories: BTreeMap<String, Vec<u32>>,
}

fn stored_extent(start: u64, size: u64, limit: u64) -> io::Result<std::ops::Range<u64>> {
    let end = start
        .checked_add(size)
        .filter(|&e| e <= limit)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid stored ZIP member extent",
            )
        })?;
    Ok(start..end)
}

fn parent(key: &str) -> &str {
    key.rsplit_once('/').map_or("", |(dir, _)| dir)
}

impl Index {
    pub fn parse(directory: Cursor, mut body: Cursor, archive_len: u64) -> io::Result<Self> {
        let mut archive = ZipIterable::try_new(directory, Default::default())?;
        if archive.len() > MAX_OBJECTS {
            return Err(io::Error::other("too many ZIP entries"));
        }
        let directory_size = archive.central_directory_size().min(MAX_NAME_BYTES as u64);
        let files = archive.files()?;
        let directory_start = files.reader_mut().stream_position()?;
        files.reader_mut().read_ahead =
            directory_start..directory_start.saturating_add(directory_size);
        let mut entries = BTreeMap::new();
        let mut extents = Vec::new();
        let mut metadata = 0usize;
        while let Some(item) = files.next() {
            let item: OwnedZipFileEntry = item?.into();
            let central = files
                .reader_mut()
                .stream_position()?
                .checked_sub(directory_start)
                .ok_or_else(invalid)?;
            if central > MAX_NAME_BYTES as u64 {
                return Err(io::Error::other(
                    "ZIP central directory exceeds metadata budget",
                ));
            }
            let file = item.as_ref().with_reader(&mut body, Default::default())?;
            let length = file.size();
            let header = file.header_start();
            let start = file.data_start().ok_or_else(invalid)?;
            let end = stored_extent(start, file.compressed_size(), directory_start)?.end;
            if start < header {
                return Err(invalid());
            }
            extents.push((header, end));
            if file.is_dir() {
                continue;
            }
            let decoded = file.name()?.into_owned();
            let key = lookup_key("", &decoded)?;
            metadata += decoded.len() + key.len();
            if metadata > MAX_NAME_BYTES {
                return Err(io::Error::other("ZIP names exceed metadata budget"));
            }
            let stored = file.compression() == CompressionMethod::Stored;
            if stored && file.compressed_size() != length {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "inconsistent stored ZIP member sizes",
                ));
            }
            drop(file);
            let member = Member {
                id: 0,
                decoded,
                key: key.clone(),
                length,
                dependency: 0,
                mode: if stored {
                    Mode::RandomAccess
                } else {
                    Mode::Replay
                },
                backing: if stored {
                    Backing::Slice { offset: start }
                } else {
                    Backing::Reader {}
                },
            };
            if entries
                .insert(
                    key.clone(),
                    Entry {
                        member,
                        codec: (!stored).then_some(item),
                    },
                )
                .is_some()
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "ambiguous decoded ZIP entry name '{key}'; rename the conflicting members"
                    ),
                ));
            }
        }
        extents.sort_unstable();
        if extents.windows(2).any(|pair| pair[0].1 > pair[1].0) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "overlapping ZIP members",
            ));
        }
        let mut directories: BTreeMap<String, Vec<u32>> = BTreeMap::new();
        let entries = entries
            .into_values()
            .enumerate()
            .map(|(i, mut e)| {
                e.member.id = i as u32;
                directories
                    .entry(parent(&e.member.key).to_owned())
                    .or_default()
                    .push(i as u32);
                e
            })
            .collect();
        Ok(Self {
            entries,
            archive_len,
            directories,
        })
    }

    pub fn page(
        &self,
        namespace: u64,
        query: Query,
        offset: u32,
        ceiling: usize,
    ) -> io::Result<Page> {
        let rows = &self.entries;
        let from_member = |id: u32| rows.get(id as usize).map(|e| &e.member).ok_or_else(invalid);
        let members: Box<dyn ExactSizeIterator<Item = &Entry> + '_> = match query {
            Query::All => Box::new(rows.iter()),
            Query::Resolve { from, reference } => {
                let key = lookup_key(parent(&from_member(from)?.key), &reference)?;
                let i = rows
                    .binary_search_by(|e| e.member.key.cmp(&key))
                    .map_err(|_| {
                        io::Error::new(
                            io::ErrorKind::NotFound,
                            format!("missing ZIP member '{key}'"),
                        )
                    })?;
                Box::new(std::iter::once(&rows[i]))
            }
            Query::Siblings { from } => {
                let dir = parent(&from_member(from)?.key);
                Box::new(self.directories[dir].iter().map(|&i| &rows[i as usize]))
            }
        };
        let total = members.len() as u32;
        if offset > total {
            return Err(invalid());
        }
        let mut page = Page {
            namespace,
            offset,
            total,
            next: None,
            entries: vec![],
        };
        let mut used = 160usize;
        for e in members.skip(offset as usize) {
            let size = serde_json::to_vec(&e.member)?.len() + 1;
            if page.entries.len() == MAX_PAGE || used + size > ceiling {
                if page.entries.is_empty() {
                    return Err(io::Error::other("ZIP member exceeds negotiated page"));
                }
                page.next = Some(offset + page.entries.len() as u32);
                break;
            } else {
                used += size;
                page.entries.push(e.member.clone());
            }
        }
        Ok(page)
    }
    pub fn read(
        &self,
        id: u32,
        offset: u64,
        count: u32,
        mut archive: Cursor,
        check: impl Fn() -> io::Result<()>,
    ) -> io::Result<Vec<u8>> {
        let entry = self.entries.get(id as usize).ok_or_else(invalid)?;
        let count = u64::from(count).min(entry.member.length.saturating_sub(offset)) as usize;
        let codec = entry.codec.as_ref().ok_or_else(invalid)?;
        // data_start was populated while validating this entry during bind.
        let start = codec.get_metadata().data_start(&mut archive)?;
        archive.read_ahead = stored_extent(start, codec.compressed_size(), self.archive_len)?;
        let mut file = codec
            .as_ref()
            .with_reader(&mut archive, Default::default())?;
        if count == 0 {
            return Ok(Vec::new());
        }
        let mut remaining = offset;
        let mut scratch = [0; 8192];
        while remaining != 0 {
            check()?;
            let limit = remaining.min(scratch.len() as u64) as usize;
            let n = file.read(&mut scratch[..limit])?;
            if n == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            remaining -= n as u64;
        }
        let mut bytes = vec![0; count];
        let read = file.read(&mut bytes)?;
        if count != 0 && read == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        bytes.truncate(read);
        Ok(bytes)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use io::ErrorKind;
    #[test]
    fn invalid_stored_extents_are_rejected() {
        for (start, size, directory_start) in [(u64::MAX, 1, u64::MAX), (8, 3, 10)] {
            assert_eq!(
                stored_extent(start, size, directory_start)
                    .unwrap_err()
                    .kind(),
                ErrorKind::InvalidData
            );
        }
    }
}
