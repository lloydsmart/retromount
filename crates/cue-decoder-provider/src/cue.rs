use std::io;
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CueFileEntry {
    pub path: PathBuf,
    pub file_type: String,
    pub tracks: Vec<CueTrackEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CueTrackEntry {
    pub number: u8,
    pub mode: String,
    pub indexes: Vec<CueIndexEntry>,
    pub pregap_sectors: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CueIndexEntry {
    pub number: u8,
    pub sector: u64,
}

pub fn parse_cue(cue_text: &str) -> io::Result<Vec<CueFileEntry>> {
    use retromount_protocol::native::optical::{MAX_INDEXES, MAX_TEXT, MAX_TRACKS};
    if cue_text.len() > MAX_TEXT {
        return Err(cue_error(0, "CUE text exceeds metadata limit"));
    }
    let mut track_count = 0;
    let mut files = Vec::new();
    let mut current_file: Option<CueFileEntry> = None;

    for (line_index, line) in cue_text.lines().enumerate() {
        let trimmed = line.trim_start();

        if starts_with_keyword(trimmed, "FILE") {
            if files.len() + usize::from(current_file.is_some()) >= MAX_TRACKS {
                return Err(cue_error(line_index, "too many FILE references"));
            }
            let (path, file_type) = parse_file_line(trimmed)
                .ok_or_else(|| cue_error(line_index, "invalid FILE directive"))?;
            if path.len() > retromount_protocol::native::intake::MAX_NAME {
                return Err(cue_error(line_index, "FILE reference too long"));
            }
            if let Some(file) = current_file.take() {
                files.push(file);
            }

            current_file = Some(CueFileEntry {
                path: PathBuf::from(path),
                file_type,
                tracks: Vec::new(),
            });

            continue;
        }

        if starts_with_keyword(trimmed, "TRACK") {
            track_count += 1;
            if track_count > MAX_TRACKS {
                return Err(cue_error(line_index, "too many tracks"));
            }
            let track = parse_track_line(trimmed)
                .ok_or_else(|| cue_error(line_index, "invalid TRACK directive"))?;
            let file = current_file
                .as_mut()
                .ok_or_else(|| cue_error(line_index, "TRACK appears before FILE"))?;
            file.tracks.push(track);
            continue;
        }

        let directive = trimmed.split_whitespace().next().unwrap_or_default();
        if directive.eq_ignore_ascii_case("POSTGAP") {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                format!("CUE line {}: unsupported POSTGAP directive", line_index + 1),
            ));
        }

        if directive.eq_ignore_ascii_case("INDEX") {
            let index = parse_index_line(trimmed)
                .ok_or_else(|| cue_error(line_index, "invalid INDEX directive"))?;
            let track = current_track_mut(&mut current_file, line_index)?;
            if track.indexes.len() >= MAX_INDEXES {
                return Err(cue_error(line_index, "too many indexes"));
            }
            track.indexes.push(index);
            continue;
        }

        if directive.eq_ignore_ascii_case("PREGAP") {
            let pregap = parse_pregap_line(trimmed)
                .ok_or_else(|| cue_error(line_index, "invalid PREGAP directive"))?;
            let track = current_track_mut(&mut current_file, line_index)?;
            if track.pregap_sectors.is_some() {
                return Err(cue_error(
                    line_index,
                    "duplicate PREGAP directive on this track",
                ));
            }
            track.pregap_sectors = Some(pregap);
        }
    }

    if let Some(file) = current_file {
        files.push(file);
    }

    if files.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "CUE contains no FILE directives",
        ));
    }

    Ok(files)
}

fn parse_file_line(line: &str) -> Option<(String, String)> {
    let rest = line.get(4..)?.trim_start();

    if let Some(quoted) = rest.strip_prefix('"') {
        let end = quoted.find('"')?;
        let path = quoted[..end].to_string();
        let file_type = quoted[end + 1..].split_whitespace().next()?.to_string();
        return Some((path, file_type));
    }

    let mut parts = rest.split_whitespace();
    Some((parts.next()?.to_string(), parts.next()?.to_string()))
}

fn parse_track_line(line: &str) -> Option<CueTrackEntry> {
    if !line
        .get(0..5)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("TRACK"))
    {
        return None;
    }

    let mut parts = line.split_whitespace();
    let _track_kw = parts.next()?;
    let number = parts.next()?.parse::<u8>().ok()?;
    let mode = parts.next()?.to_string();

    Some(CueTrackEntry {
        number,
        mode,
        indexes: Vec::new(),
        pregap_sectors: None,
    })
}

fn parse_index_line(line: &str) -> Option<CueIndexEntry> {
    let mut parts = line.split_whitespace();
    let _index_kw = parts.next()?;
    let number = parts.next()?.parse::<u8>().ok()?;
    let sector = parse_msf(parts.next()?)?;
    Some(CueIndexEntry { number, sector })
}

fn parse_pregap_line(line: &str) -> Option<u64> {
    let mut parts = line.split_whitespace();
    let _pregap_kw = parts.next()?;
    parse_msf(parts.next()?)
}

fn parse_msf(value: &str) -> Option<u64> {
    let mut parts = value.split(':');
    let minutes = parts.next()?.parse::<u64>().ok()?;
    let seconds = parts.next()?.parse::<u64>().ok()?;
    let frames = parts.next()?.parse::<u64>().ok()?;

    if parts.next().is_some() || seconds >= 60 || frames >= 75 {
        return None;
    }

    minutes
        .checked_mul(60)?
        .checked_add(seconds)?
        .checked_mul(75)?
        .checked_add(frames)
}

fn starts_with_keyword(line: &str, keyword: &str) -> bool {
    line.get(..keyword.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(keyword))
        && line
            .get(keyword.len()..)
            .is_some_and(|rest| rest.starts_with(char::is_whitespace))
}

fn current_track_mut(
    current_file: &mut Option<CueFileEntry>,
    line_index: usize,
) -> io::Result<&mut CueTrackEntry> {
    current_file
        .as_mut()
        .and_then(|file| file.tracks.last_mut())
        .ok_or_else(|| cue_error(line_index, "track directive appears before TRACK"))
}

fn cue_error(line_index: usize, message: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("CUE line {}: {message}", line_index + 1),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_file_and_track_entries() {
        let cue = r#"
FILE "track01.bin" BINARY
  TRACK 01 MODE1/2352
    INDEX 01 00:00:00
FILE "track02.bin" BINARY
  TRACK 02 AUDIO
    INDEX 01 00:00:00
"#;

        let parsed = parse_cue(cue).unwrap();

        assert_eq!(parsed.len(), 2);

        assert_eq!(parsed[0].path, PathBuf::from("track01.bin"));
        assert_eq!(parsed[0].file_type, "BINARY");
        assert_eq!(parsed[0].tracks.len(), 1);
        assert_eq!(parsed[0].tracks[0].number, 1);
        assert_eq!(parsed[0].tracks[0].mode, "MODE1/2352");
        assert_eq!(
            parsed[0].tracks[0].indexes,
            [CueIndexEntry {
                number: 1,
                sector: 0
            }]
        );

        assert_eq!(parsed[1].path, PathBuf::from("track02.bin"));
        assert_eq!(parsed[1].tracks.len(), 1);
        assert_eq!(parsed[1].tracks[0].number, 2);
        assert_eq!(parsed[1].tracks[0].mode, "AUDIO");
    }

    #[test]
    fn parses_indexes_and_pregaps_as_sectors() {
        let cue = r#"
FILE "game.bin" BINARY
  TRACK 01 MODE1/2352
    pReGaP 00:00:00
    INDEX 00 00:00:00
    iNdEx 01 00:02:00
    REM INDEX PREGAP POSTGAP
    TITLE "PREGAP INDEX POSTGAP"
    INDEX 02 00:02:01
  TRACK 02 AUDIO
    PREGAP 00:01:00
    INDEX 01 10:00:00
"#;

        let parsed = parse_cue(cue).unwrap();

        assert_eq!(parsed[0].tracks[0].pregap_sectors, Some(0));
        assert_eq!(
            parsed[0].tracks[0].indexes,
            [
                CueIndexEntry {
                    number: 0,
                    sector: 0
                },
                CueIndexEntry {
                    number: 1,
                    sector: 150
                },
                CueIndexEntry {
                    number: 2,
                    sector: 151
                },
            ]
        );
        assert_eq!(parsed[0].tracks[1].pregap_sectors, Some(75));
        assert_eq!(parsed[0].tracks[1].indexes[0].sector, 45_000);
    }

    #[test]
    fn rejects_duplicate_pregaps_including_zero() {
        for (first, second) in [(1, 2), (1, 1), (0, 1), (1, 0), (0, 0)] {
            let sheet = format!("FILE a.bin BINARY\nTRACK 01 AUDIO\nPREGAP 00:00:{first:02}\npReGaP 00:00:{second:02}\nINDEX 01 00:00:00");
            let error = parse_cue(&sheet).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidData);
            assert!(error.to_string().contains("CUE line 4: duplicate PREGAP"));
        }
    }

    #[test]
    fn rejects_bare_timing_directives() {
        for (line, keyword) in [("pReGaP", "PREGAP"), ("InDeX", "INDEX")] {
            let sheet =
                format!("FILE a.bin BINARY\nTRACK 01 AUDIO\nINDEX 01 00:00:00\n  {line}\r\n");
            let error = parse_cue(&sheet).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidData);
            assert_eq!(
                error.to_string(),
                format!("CUE line 4: invalid {keyword} directive")
            );
        }
    }

    #[test]
    fn rejects_postgap_regardless_of_duration_or_syntax() {
        let sheet = "FILE \"postgap.bin\" BINARY\n  TRACK 01 AUDIO\n    INDEX 01 00:00:00\n";
        for directive in [
            "POSTGAP 00:00:01",
            "postgap\t00:00:00",
            "PostGap invalid",
            "POSTGAP",
        ] {
            let error = parse_cue(&format!("{sheet}    {directive}\r\n")).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::Unsupported);
            assert!(error
                .to_string()
                .contains("CUE line 4: unsupported POSTGAP"));
        }
        assert!(parse_cue(&format!("{sheet}REM POSTGAP 00:00:01")).is_ok());
    }

    #[test]
    fn rejects_malformed_layout_directives() {
        let error = parse_cue("TRACK 01 AUDIO").unwrap_err();
        assert!(error.to_string().contains("before FILE"));

        let error = parse_cue("FILE \"game.bin\" BINARY\n INDEX 01 00:00:00").unwrap_err();
        assert!(error.to_string().contains("before TRACK"));

        let error =
            parse_cue("FILE \"game.bin\" BINARY\n TRACK 01 AUDIO\n INDEX 01 00:99:00").unwrap_err();
        assert!(error.to_string().contains("invalid INDEX"));
    }
}

#[cfg(test)]
mod limits {
    use super::*;
    use retromount_protocol::native::optical::{MAX_INDEXES, MAX_TEXT};

    #[test]
    fn ninety_dense_tracks_exceed_one_control_frame() {
        let mut cue = String::new();
        for track in 1..=90 {
            cue.push_str(&format!(
                "FILE \"{track}.bin\" BINARY\nTRACK {track} AUDIO\n"
            ));
            for index in 0..MAX_INDEXES {
                cue.push_str(&format!("INDEX {index:02} 00:00:00\n"));
            }
        }
        assert!(cue.len() > retromount_protocol::native::MAX_CONTROL_BYTES);
        let files = parse_cue(&cue).unwrap();
        assert_eq!(files.len(), 90);
        assert!(files.iter().all(|file| file.tracks[0].indexes.len() == 100));
        cue.push_str("INDEX 99 00:00:01\n");
        assert!(parse_cue(&cue)
            .unwrap_err()
            .to_string()
            .contains("too many indexes"));
        assert!(parse_cue(&" ".repeat(MAX_TEXT + 1))
            .unwrap_err()
            .to_string()
            .contains("metadata limit"));
    }
}
