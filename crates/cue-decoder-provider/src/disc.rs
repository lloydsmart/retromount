use super::cue::{CueFileEntry, CueTrackEntry};
use retromount_protocol::native::{
    artifact::SectorFormat as Format, optical::Track, serving::invalid,
};
use std::io;
pub fn data(reason: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason.into())
}
fn unsupported(reason: String) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, reason)
}
fn format(track: &CueTrackEntry) -> io::Result<(Format, u64)> {
    match track.mode.to_ascii_uppercase().as_str() {
        "MODE1/2048" => Ok((Format::Mode1_2048, 2048)),
        "MODE1/2352" => Ok((Format::Mode1_2352, 2352)),
        "MODE2/2352" => Ok((Format::Mode2_2352, 2352)),
        "AUDIO" => Ok((Format::Audio2352, 2352)),
        _ => Err(unsupported(format!(
            "unsupported CUE track mode '{}'",
            track.mode
        ))),
    }
}
pub fn check(files: &[CueFileEntry]) -> io::Result<()> {
    let mut previous = 0;
    for f in files {
        if !f.file_type.eq_ignore_ascii_case("binary") {
            return Err(unsupported(format!(
                "CUE file '{}' uses unsupported FILE type '{}'; expected BINARY",
                f.path.display(),
                f.file_type
            )));
        }
        let first = f.tracks.first().ok_or_else(|| {
            data(format!(
                "CUE file '{}' contains no tracks",
                f.path.display()
            ))
        })?;
        let size = format(first)?.1;
        for track in &f.tracks {
            if format(track)?.1 != size {
                return Err(unsupported(format!(
                    "CUE file '{}' mixes encoded sector sizes in one source file",
                    f.path.display()
                )));
            }
            if track.number <= previous || track.number > 99 {
                return Err(data(
                    "CUE track numbers must be strictly increasing within 01–99",
                ));
            }
            previous = track.number;
        }
    }
    Ok(())
}
fn index(track: &CueTrackEntry, number: u8) -> Option<u64> {
    track
        .indexes
        .iter()
        .find(|i| i.number == number)
        .map(|i| i.sector)
}
fn start(track: &CueTrackEntry) -> io::Result<u64> {
    index(track, 0)
        .or_else(|| index(track, 1))
        .ok_or_else(|| data(format!("CUE track {:02} has no INDEX 01", track.number)))
}
pub fn track(files: &[CueFileEntry], file: u8, ordinal: u8, length: u64) -> io::Result<Track> {
    let f = files.get(file as usize).ok_or_else(invalid)?;
    let t = f.tracks.get(ordinal as usize).ok_or_else(invalid)?;
    let (format, size) = format(t)?;
    if !length.is_multiple_of(size) {
        return Err(data(format!(
            "CUE source '{}' size is not a multiple of its {size}-byte sectors",
            f.path.display()
        )));
    }
    let first = start(t)?;
    let end = f
        .tracks
        .get(ordinal as usize + 1)
        .map(start)
        .transpose()?
        .unwrap_or(length / size);
    let one =
        index(t, 1).ok_or_else(|| data(format!("CUE track {:02} has no INDEX 01", t.number)))?;
    if first > one || one >= end || end > length / size {
        return Err(data(format!(
            "CUE track {:02} has an invalid source range",
            t.number
        )));
    }
    let indexes = t
        .indexes
        .iter()
        .map(|i| {
            Ok((
                i.number,
                i.sector
                    .checked_sub(first)
                    .ok_or_else(|| data("index precedes its preserved extent"))?,
            ))
        })
        .collect::<io::Result<_>>()?;
    Ok(Track {
        file,
        ordinal,
        number: t.number,
        format,
        offset: first * size,
        sectors: end - first,
        file_pregap: one - first,
        declared_pregap: t.pregap_sectors.unwrap_or(0),
        indexes,
    })
}
