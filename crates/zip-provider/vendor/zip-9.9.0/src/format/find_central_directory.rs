//! Find central directory function

use crate::format::blocks::{
    CentralDirectoryEndInfo, DataAndPosition, Zip32CentralDirectoryEnd, Zip64CDEBlock,
    Zip64CDELocatorBlock, Zip64CentralDirectoryEnd, Zip64CentralDirectoryEndLocator,
    ZipCentralEntryBlock,
};
use crate::format::magic::Magic;
use crate::read::ArchiveOffset;
use crate::read::magic_finder::{Backwards, MagicFinder};
use crate::result::{ZipError, ZipResult, invalid};

use core::mem;
use std::io::{Read, Seek, SeekFrom};

// One upstream finder window, shared across both formats for the whole open.
const RECOVERY_BYTES: u64 = 1024;
const MAGIC_LENGTH: usize = mem::size_of::<Magic>();

/// Probe whether the magic occurs at `pos` by seeking and reading exactly `MAGIC_LENGTH` bytes.
/// Does not perform full-file scanning.
fn probe_magic_at<R: Read + Seek + ?Sized>(
    reader: &mut R,
    pos: u64,
    magic: &[u8; MAGIC_LENGTH],
    recovery: &mut RecoveryBudget,
) -> ZipResult<bool> {
    recovery.charge(MAGIC_LENGTH as u64)?;
    reader.seek(SeekFrom::Start(pos))?;
    let mut buf = [0u8; MAGIC_LENGTH];
    match reader.read_exact(&mut buf) {
        Ok(()) => Ok(buf == *magic),
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => Ok(false),
        Err(e) => Err(e.into()),
    }
}

/// Shared by both recovery paths across every EOCD candidate in one archive.
pub(crate) struct RecoveryBudget(u64);

impl RecoveryBudget {
    pub(crate) fn new() -> Self {
        Self(RECOVERY_BYTES)
    }

    fn charge(&mut self, bytes: u64) -> ZipResult<()> {
        self.0 = self
            .0
            .checked_sub(bytes)
            .ok_or(ZipError::UnsupportedArchive(
                "metadata layout requires unsupported recovery scanning; repack the ZIP archive",
            ))?;
        Ok(())
    }

    /// Read the complete candidate interval or reject before fetching any of it.
    /// Search and validate the buffered candidates without further scanning I/O.
    fn interval(
        &mut self,
        reader: &mut (impl Read + Seek + ?Sized),
        start: u64,
        end: u64,
    ) -> ZipResult<Vec<u8>> {
        let len = end - start;
        self.charge(len)?;
        reader.seek(SeekFrom::Start(start))?;
        let mut bytes = vec![0; len as usize];
        reader.read_exact(&mut bytes)?;
        Ok(bytes)
    }
}

/// Finds the EOCD and possibly the EOCD64 block and determines the archive offset.
///
/// In the best case scenario (no prepended junk), this function will not backtrack
/// in the reader.
pub(crate) fn find_central_directory_end<R: Read + Seek + ?Sized>(
    reader: &mut R,
    archive_offset: ArchiveOffset,
    file_len: u64,
    eocd_finder: &mut MagicFinder<Backwards<'static>>,
    recovery: &mut RecoveryBudget,
) -> ZipResult<CentralDirectoryEndInfo> {
    const EOCD_FIXED_SIZE: u64 = 22;
    const CDFH_SIG_BYTES: [u8; mem::size_of::<Magic>()] =
        Magic::CENTRAL_DIRECTORY_HEADER_SIGNATURE.to_le_bytes();

    // Keep the last errors for cases of improper EOCD instances.
    let mut parsing_error = None;

    while let Some(eocd_offset) = eocd_finder.next(reader)? {
        // Attempt to parse the EOCD block
        let eocd = match Zip32CentralDirectoryEnd::parse(reader) {
            Ok(eocd) => eocd,
            Err(e) => {
                if parsing_error.is_none() {
                    parsing_error = Some(e);
                }
                continue;
            }
        };

        // ! Relaxed (inequality) due to garbage-after-comment Python files
        // Consistency check: the EOCD comment must terminate before the end of file
        if eocd.zip_file_comment.len() as u64 + eocd_offset + EOCD_FIXED_SIZE > file_len {
            parsing_error = Some(invalid!("Invalid EOCD comment length"));
            continue;
        }

        let zip64_metadata = if eocd.may_be_zip64() {
            fn try_read_eocd64_locator(
                reader: &mut (impl Read + Seek + ?Sized),
                eocd_offset: u64,
            ) -> ZipResult<(u64, Zip64CentralDirectoryEndLocator)> {
                if eocd_offset
                    < (mem::size_of::<Magic>() + mem::size_of::<Zip64CDELocatorBlock>()) as u64
                {
                    return Err(invalid!("EOCD64 Locator does not fit in file"));
                }

                let locator64_offset = eocd_offset
                    - (mem::size_of::<Magic>() + mem::size_of::<Zip64CDELocatorBlock>()) as u64;

                reader.seek(SeekFrom::Start(locator64_offset))?;
                let locator64 = Zip64CentralDirectoryEndLocator::parse(reader);
                Ok((locator64_offset, locator64?))
            }

            recovery.charge((MAGIC_LENGTH + mem::size_of::<Zip64CDELocatorBlock>()) as u64)?;
            try_read_eocd64_locator(reader, eocd_offset).ok()
        } else {
            None
        };

        let Some((locator64_offset, locator64)) = zip64_metadata else {
            // Consistency check: multi-disk archives are not supported
            if eocd.disk_number != 0
                || eocd.disk_with_central_directory != 0
                || eocd.number_of_files_on_this_disk != eocd.number_of_files
            {
                parsing_error = Some(invalid!("Multi-disk ZIP files are not supported"));
                continue;
            }

            // Branch out for zip32
            let cd_offset_from_eocd = u64::from(eocd.central_directory_offset);

            // If the archive is empty, there is nothing more to be checked, the archive is correct.
            if eocd.number_of_files == 0 {
                // Consistency check: an empty CD ends where the EOCD starts, so its offset cannot
                // be past the EOCD. Otherwise `ZipWriter::new_append` writes the next entry at
                // that offset, growing the output to the declared size.
                if cd_offset_from_eocd > eocd_offset {
                    parsing_error = Some(invalid!("Invalid CDFH offset in EOCD"));
                    continue;
                }
                return Ok(CentralDirectoryEndInfo {
                    eocd: (eocd, eocd_offset).into(),
                    eocd64: None,
                    archive_offset: eocd_offset.saturating_sub(cd_offset_from_eocd),
                });
            }

            // Consistency check: the CD relative offset cannot be after the EOCD
            if cd_offset_from_eocd >= eocd_offset {
                parsing_error = Some(invalid!("Invalid CDFH offset in EOCD"));
                continue;
            }

            // Prefer the known offset or an abutting directory before recovery.
            let cd_result = match archive_offset {
                ArchiveOffset::Known(n) => {
                    let guess = cd_offset_from_eocd.saturating_add(n).min(eocd_offset);
                    if eocd_offset - guess >= MAGIC_LENGTH as u64
                        && probe_magic_at(reader, guess, &CDFH_SIG_BYTES, recovery)?
                    {
                        Some(guess)
                    } else {
                        None
                    }
                }
                _ => {
                    // Prefer the CD start implied by the CD size, as other readers do.
                    let abutting = eocd_offset
                        .checked_sub(u64::from(eocd.central_directory_size))
                        .filter(|&start| start >= cd_offset_from_eocd);
                    match abutting {
                        Some(start)
                            if probe_magic_at(reader, start, &CDFH_SIG_BYTES, recovery)? =>
                        {
                            Some(start)
                        }
                        _ if eocd_offset - cd_offset_from_eocd < MAGIC_LENGTH as u64 => None,
                        _ => {
                            // A match at the lower bound is already the first possible match.
                            if probe_magic_at(
                                reader,
                                cd_offset_from_eocd,
                                &CDFH_SIG_BYTES,
                                recovery,
                            )? {
                                Some(cd_offset_from_eocd)
                            } else {
                                let bytes =
                                    recovery.interval(reader, cd_offset_from_eocd, eocd_offset)?;
                                bytes
                                    .windows(MAGIC_LENGTH)
                                    .position(|w| w == CDFH_SIG_BYTES)
                                    .map(|i| cd_offset_from_eocd + i as u64)
                            }
                        }
                    }
                }
            };

            // Consistency check: find the first CDFH
            if let Some(cd_offset) = cd_result {
                // The first CDFH will define the archive offset
                let archive_offset = cd_offset - cd_offset_from_eocd;

                return Ok(CentralDirectoryEndInfo {
                    eocd: (eocd, eocd_offset).into(),
                    eocd64: None,
                    archive_offset,
                });
            }

            parsing_error = Some(invalid!("No CDFH found"));
            continue;
        };

        // Consistency check: the EOCD64 offset must be before EOCD64 Locator offset */
        if locator64.end_of_central_directory_offset >= locator64_offset {
            parsing_error = Some(invalid!("Invalid EOCD64 Locator CD offset"));
            continue;
        }

        if locator64.number_of_disks > 1 {
            parsing_error = Some(invalid!("Multi-disk ZIP files are not supported"));
            continue;
        }

        // This was hidden inside a function to collect errors in a single place.
        // Once try blocks are stabilized, this can go away.
        fn try_read_eocd64<R: Read + ?Sized>(
            reader: &mut R,
            disk_with_central_directory: u32,
            expected_length: u64,
        ) -> ZipResult<Zip64CentralDirectoryEnd> {
            let z64 = Zip64CentralDirectoryEnd::parse_header(reader, expected_length)?;

            // Consistency check: EOCD64 locator should agree with the EOCD64
            if z64.disk_with_central_directory != disk_with_central_directory {
                return Err(invalid!("Invalid EOCD64: inconsistency with Locator data"));
            }

            // Consistency check: multi-disk archives are not supported
            if z64.disk_number != 0 || z64.number_of_files_on_this_disk != z64.number_of_files {
                return Err(invalid!("Multi-disk ZIP files are not supported"));
            }

            // Consistency check: the EOCD64 must have the expected length
            if z64.record_size + Zip64CentralDirectoryEnd::RECORD_OVERHEAD != expected_length {
                return Err(invalid!("Invalid EOCD64: inconsistent length"));
            }

            Ok(z64)
        }

        // The locator supplies the first possible record offset.
        let search_start = locator64.end_of_central_directory_offset;
        let search_end = locator64_offset;

        // Try optimistic guess first for known archive offset or un-prefixed archives
        let guess = match archive_offset {
            ArchiveOffset::Known(n) => search_start.saturating_add(n).min(search_end),
            ArchiveOffset::Detect => search_start,
        };
        let fixed_length = (MAGIC_LENGTH + mem::size_of::<Zip64CDEBlock>()) as u64;
        let guess_result = if search_end - guess >= MAGIC_LENGTH as u64
            && probe_magic_at(
                reader,
                guess,
                &Magic::ZIP64_CENTRAL_DIRECTORY_END_SIGNATURE.to_le_bytes(),
                recovery,
            )? {
            Some(guess)
        } else {
            None
        };

        // Collect candidate EOCD64 positions
        let mut local_error = None;

        // Helper closure to try a single EOCD64 candidate
        fn try_candidate<R: Read + ?Sized>(
            reader: &mut R,
            eocd_offset: u64,
            eocd64_offset: u64,
            disk_with_central_directory: u32,
            locator64_offset: u64,
        ) -> ZipResult<Option<(DataAndPosition<Zip64CentralDirectoryEnd>, u64)>> {
            let Some(archive_offset) = eocd64_offset.checked_sub(eocd_offset) else {
                return Ok(None);
            };

            let mut eocd64 = try_read_eocd64(
                reader,
                disk_with_central_directory,
                locator64_offset.saturating_sub(eocd64_offset),
            )?;

            if eocd64_offset
                < eocd64
                    .number_of_files
                    .saturating_mul(
                        (mem::size_of::<Magic>() + mem::size_of::<ZipCentralEntryBlock>()) as u64,
                    )
                    .saturating_add(eocd64.central_directory_offset)
            {
                return Ok(None);
            }

            // Only an accepted record pays for reading its extensible data sector. The reader
            // is still positioned right after the fixed part of the record.
            eocd64.read_extensible_data_sector(reader)?;

            Ok(Some(((eocd64, eocd64_offset).into(), archive_offset)))
        }

        // Try the optimistic guess first
        if let Some(guess_pos) = guess_result {
            recovery.charge(fixed_length)?;
            reader.seek(SeekFrom::Start(guess_pos))?;
            match try_candidate(
                reader,
                locator64.end_of_central_directory_offset,
                guess_pos,
                locator64.disk_with_central_directory,
                locator64_offset,
            ) {
                Ok(Some((eocd64, archive_offset))) => {
                    return Ok(CentralDirectoryEndInfo {
                        eocd: (eocd, eocd_offset).into(),
                        eocd64: Some(eocd64),
                        archive_offset,
                    });
                }
                Ok(None) => {}
                Err(e) => {
                    local_error = Some(e);
                }
            }
            // Known offset didn't produce valid EOCD64, don't scan further
            if matches!(archive_offset, ArchiveOffset::Known(_)) {
                parsing_error = local_error.or(Some(invalid!("Could not find EOCD64")));
                continue;
            }
        }

        // Automatic detection permits displaced records.
        if !matches!(archive_offset, ArchiveOffset::Known(_)) {
            // Retromount: after the locator's declared offset, prefer a validated
            // fixed record ending at the locator. With a prefix, scanning from
            // the relative offset can otherwise read the entire member area.
            if let Some(adjacent) = locator64_offset.checked_sub(fixed_length)
                && adjacent > search_start
            {
                recovery.charge(fixed_length)?;
                reader.seek(SeekFrom::Start(adjacent))?;
                match try_candidate(
                    reader,
                    search_start,
                    adjacent,
                    locator64.disk_with_central_directory,
                    locator64_offset,
                ) {
                    Ok(Some((eocd64, archive_offset))) => {
                        return Ok(CentralDirectoryEndInfo {
                            eocd: (eocd, eocd_offset).into(),
                            eocd64: Some(eocd64),
                            archive_offset,
                        });
                    }
                    Err(e @ ZipError::Io(_)) => return Err(e),
                    Ok(None) | Err(_) => {}
                }
            }

            // A candidate whose record doesn't end exactly at the locator fails the length check
            // in `try_read_eocd64`, so only look at the ones that do.
            let bytes = recovery.interval(reader, search_start, search_end)?;
            let magic = Magic::ZIP64_CENTRAL_DIRECTORY_END_SIGNATURE.to_le_bytes();
            for (offset, window) in bytes.windows(MAGIC_LENGTH).enumerate() {
                if window != magic {
                    continue;
                }
                let candidate = &bytes[offset..];
                if candidate.len() < fixed_length as usize {
                    continue;
                }
                let size = u64::from_le_bytes(candidate[4..12].try_into().unwrap());
                if size.checked_add(Zip64CentralDirectoryEnd::RECORD_OVERHEAD)
                    != Some(candidate.len() as u64)
                {
                    continue;
                }
                let eocd64_offset = search_start + offset as u64;
                match try_candidate(
                    &mut &candidate[..],
                    locator64.end_of_central_directory_offset,
                    eocd64_offset,
                    locator64.disk_with_central_directory,
                    locator64_offset,
                ) {
                    Ok(Some((eocd64, archive_offset))) => {
                        return Ok(CentralDirectoryEndInfo {
                            eocd: (eocd, eocd_offset).into(),
                            eocd64: Some(eocd64),
                            archive_offset,
                        });
                    }
                    Ok(None) => {
                        if local_error.is_none() {
                            local_error =
                                Some(invalid!("Invalid EOCD64: inconsistent number of files"));
                        }
                    }
                    Err(e) => {
                        local_error = Some(e);
                    }
                }
            }
            local_error.get_or_insert(invalid!("Invalid EOCD64: inconsistent length"));
        }

        parsing_error = local_error.or(Some(invalid!("Could not find EOCD64")));
    }

    Err(parsing_error.unwrap_or(invalid!("Could not find EOCD")))
}
