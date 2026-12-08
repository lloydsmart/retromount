use std::io;
use std::path::Path;

use crate::core::cd::CdSbi;
use crate::core::source::{SourceObject, SourceRef};

const SBI_HEADER: &[u8; 4] = b"SBI\0";
const SBI_RECORD_SIZE: u64 = 14;

pub fn discover_sbi_sidecar(object: &SourceObject) -> io::Result<Option<CdSbi>> {
    let member = object.namespace.member(&object.origin)?;
    let Some(stem) = member.file_stem().and_then(|name| name.to_str()) else {
        return Ok(None);
    };
    let candidates: Vec<_> = object
        .namespace
        .siblings(&object.origin)?
        .into_iter()
        .filter(|name| matches_sbi_stem(name, stem))
        .collect();
    let candidate = match candidates.as_slice() {
        [] => return Ok(None),
        [name] => name,
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("disc '{}' has multiple matching SBI sidecars", object.name),
            ));
        }
    };
    let SourceObject {
        source, content, ..
    } = object.namespace.sibling(&object.origin, candidate)?;
    validate_sbi(&source, &content)?;

    Ok(Some(CdSbi {
        source,
        size: content.size,
        content: content.handle,
    }))
}

fn matches_sbi_stem(path: &Path, expected_stem: &str) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("sbi"))
        && path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .is_some_and(|stem| stem.eq_ignore_ascii_case(expected_stem))
}

fn validate_sbi(
    source: &SourceRef,
    content: &crate::core::input_content::InputContent,
) -> io::Result<()> {
    if content.size < SBI_HEADER.len() as u64
        || !(content.size - SBI_HEADER.len() as u64).is_multiple_of(SBI_RECORD_SIZE)
    {
        return Err(invalid_sbi(
            source,
            "size does not contain complete 14-byte records",
        ));
    }

    let mut reader = content.handle.open()?;
    let mut header = [0; SBI_HEADER.len()];
    read_exact_at(reader.as_mut(), 0, &mut header)
        .map_err(|_| invalid_sbi(source, "ended before its declared size"))?;
    if &header != SBI_HEADER {
        return Err(invalid_sbi(source, "has an invalid header"));
    }
    let mut offset = SBI_HEADER.len() as u64;
    let mut record = [0; SBI_RECORD_SIZE as usize];
    while offset < content.size {
        read_exact_at(reader.as_mut(), offset, &mut record)
            .map_err(|_| invalid_sbi(source, "ended before its declared size"))?;
        if !record[..3].iter().copied().all(valid_packed_bcd) {
            return Err(invalid_sbi(source, "contains an invalid BCD position"));
        }
        if record[3] != 1 {
            return Err(invalid_sbi(source, "contains a non-Q subchannel record"));
        }
        offset += SBI_RECORD_SIZE;
    }
    Ok(())
}

fn read_exact_at(
    reader: &mut dyn crate::core::reader::Reader,
    offset: u64,
    buffer: &mut [u8],
) -> io::Result<()> {
    let mut read = 0;
    while read < buffer.len() {
        let count = reader.read_at(offset + read as u64, &mut buffer[read..])?;
        if count == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "reader ended before requested bytes",
            ));
        }
        read += count;
    }
    Ok(())
}

fn valid_packed_bcd(value: u8) -> bool {
    value >> 4 <= 9 && value & 0x0f <= 9
}

fn invalid_sbi(source: &SourceRef, message: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("SBI sidecar '{source}' {message}"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    #[cfg(unix)]
    #[test]
    fn selected_cue_matches_the_literal_backslash_sbi_sibling() -> io::Result<()> {
        use crate::input::{file_source::FileInputSource, source::InputSource};
        use std::fs;

        let directory = tempfile::tempdir()?;
        let root = directory.path();
        let cue = root.join(r"set\Game.cue");
        fs::write(&cue, b"FILE \"track.bin\" BINARY\n")?;
        let exact = root.join(r"set\Game.sbi");
        let expected = *b"SBI\0\0\x02\0\x01abcdefghij";
        fs::write(&exact, expected)?;
        fs::create_dir(root.join("set"))?;
        let mut nested = expected;
        nested[8] = b'X';
        fs::write(root.join("set/Game.sbi"), nested)?;

        let disc = FileInputSource::new(cue).enumerate()?.remove(0);
        let sidecar = discover_sbi_sidecar(&disc)?.unwrap();
        let mut bytes = [0; 18];
        read_exact_at(sidecar.content.open()?.as_mut(), 0, &mut bytes)?;
        assert_eq!(bytes, expected);
        assert_eq!(sidecar.source, SourceRef::new(exact.to_string_lossy()));
        Ok(())
    }

    #[test]
    fn zip_candidates_preserve_unicode_names_and_match_only_sibling_sidecars() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        let archive_path = directory.path().join("sidecars.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&archive_path)?);
        let options = SimpleFileOptions::default();
        for name in [
            "日本語/Game.cue",
            "日本語/game.SBI",
            "other/Game.sbi",
            "日本語/Other.sbi",
        ] {
            zip.start_file(name, options)?;
            zip.write_all(SBI_HEADER)?;
        }
        zip.add_directory("日本語/Game.sbi/", options)?;
        zip.finish()?;

        use crate::input::{source::InputSource, zip_source::ZipInputSource};
        let disc = ZipInputSource::new(&archive_path)
            .enumerate()?
            .into_iter()
            .find(|o| o.name == "日本語/Game.cue")
            .unwrap();
        let sidecar = discover_sbi_sidecar(&disc)?.unwrap();
        assert_eq!(
            sidecar.source,
            SourceRef::new(format!("zip:{}#日本語/game.SBI", archive_path.display()))
        );
        Ok(())
    }
}
