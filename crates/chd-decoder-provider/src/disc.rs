use super::image::{unsupported, Image};
use chd::{
    metadata::{KnownMetadata, Metadata, MetadataTag},
    Error as ChdError,
};
use retromount_protocol::native::{
    artifact::SectorFormat,
    optical::{ChdMedia, ChdTrack, Subchannel, MAX_TRACKS},
};
use std::io;
#[derive(Debug, Clone, PartialEq, Eq)]
struct ChdTrackInfo {
    number: u8,
    track_type: String,
    subtype: String,
    frames: u64,
    pregap: u64,
    pregap_in_data: bool,
    postgap: u64,
}

fn parse_cd_track_metadata(metadata: &Metadata) -> io::Result<ChdTrackInfo> {
    let text = std::str::from_utf8(&metadata.value)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "CHD CD metadata is not UTF-8"))?
        .trim_end_matches('\0');
    let mut values = std::collections::HashMap::new();
    for field in text.split_whitespace() {
        let Some((key, value)) = field.split_once(':') else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("malformed CHD CD metadata field '{field}'"),
            ));
        };
        if matches!(
            key,
            "TRACK" | "TYPE" | "SUBTYPE" | "FRAMES" | "PREGAP" | "PGTYPE" | "POSTGAP"
        ) {
            values.insert(key, value);
        }
    }
    let parse_number = |key: &str| -> io::Result<u64> {
        values
            .get(key)
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("CHD CD metadata is missing {key}"),
                )
            })?
            .parse()
            .map_err(|_| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("CHD CD metadata has invalid {key}"),
                )
            })
    };
    let number = u8::try_from(parse_number("TRACK")?).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "CHD CD track number is out of range",
        )
    })?;
    let frames = parse_number("FRAMES")?;
    if !(1..=99).contains(&number) || frames == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "CHD CD track requires a number from 1 to 99 and a nonzero frame count",
        ));
    }
    let pregap = values
        .get("PREGAP")
        .map(|_| parse_number("PREGAP"))
        .transpose()?
        .unwrap_or(0);
    let postgap = values
        .get("POSTGAP")
        .map(|_| parse_number("POSTGAP"))
        .transpose()?
        .unwrap_or(0);
    let pregap_type = values.get("PGTYPE").copied().unwrap_or("NONE");

    Ok(ChdTrackInfo {
        number,
        track_type: values
            .get("TYPE")
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "CHD CD metadata is missing TYPE",
                )
            })?
            .to_string(),
        subtype: values.get("SUBTYPE").copied().unwrap_or("NONE").to_string(),
        frames,
        pregap,
        pregap_in_data: pregap > 0 && pregap_type.starts_with('V'),
        postgap,
    })
}

fn chd_track_format(track_type: &str) -> io::Result<SectorFormat> {
    match track_type {
        "MODE1" => Ok(SectorFormat::Mode1_2048),
        "MODE1_RAW" => Ok(SectorFormat::Mode1_2352),
        "MODE2_RAW" => Ok(SectorFormat::Mode2_2352),
        "AUDIO" => Ok(SectorFormat::Audio2352),
        _ => Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!("unsupported CHD CD track type '{track_type}'"),
        )),
    }
}

fn chd_subchannel_format(subtype: &str) -> io::Result<Option<Subchannel>> {
    match subtype {
        "NONE" => Ok(None),
        "RW" => Ok(Some(Subchannel::Normal)),
        "RW_RAW" => Ok(Some(Subchannel::Raw)),
        _ => Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!("unsupported CHD CD subchannel type '{subtype}'"),
        )),
    }
}

pub fn map_chd_open_error(error: ChdError) -> io::Error {
    let kind = match error {
        ChdError::InvalidFile
        | ChdError::InvalidData
        | ChdError::InvalidMetadata
        | ChdError::InvalidMetadataSize
        | ChdError::ReadError => io::ErrorKind::InvalidData,
        ChdError::RequiresParent
        | ChdError::NotSupported
        | ChdError::UnsupportedFormat
        | ChdError::UnsupportedVersion => io::ErrorKind::Unsupported,
        _ => io::ErrorKind::Other,
    };

    io::Error::new(kind, format!("failed to open CHD: {error}"))
}

pub fn inspect(length: u64) -> io::Result<(u32, u64, ChdMedia)> {
    inspect_image(&mut Image::open(length)?)
}

pub fn inspect_image(image: &mut Image) -> io::Result<(u32, u64, ChdMedia)> {
    let unit = image.chd.header().unit_bytes();
    let logical = image.chd.header().logical_bytes();
    let metadata =
        Vec::<Metadata>::try_from(image.chd.metadata_refs()).map_err(map_chd_open_error)?;
    let track_metadata = metadata
        .iter()
        .filter(|m| {
            [
                KnownMetadata::CdRomTrack.metatag(),
                KnownMetadata::CdRomTrack2.metatag(),
            ]
            .contains(&m.metatag())
        })
        .map(parse_cd_track_metadata)
        .collect::<io::Result<Vec<_>>>()?;
    if metadata
        .iter()
        .any(|m| m.metatag() == u32::from_be_bytes(*b"DVD "))
    {
        if unit != 2048 || !logical.is_multiple_of(2048) {
            return Err(data("DVD CHD must contain complete 2048-byte sectors"));
        }
        return Ok((unit, logical, ChdMedia::Dvd {}));
    }
    let mut tracks = Vec::new();
    let mut previous = 0;
    let mut frame = 0u64;
    for t in track_metadata {
        if unit != 2448 || tracks.len() >= MAX_TRACKS || t.number <= previous {
            return Err(data("invalid CD CHD track geometry or ordering"));
        }
        if t.postgap != 0 {
            return Err(unsupported(
                "CHD track has a postgap that the canonical CD model cannot preserve",
            ));
        }
        let (file_pregap, declared_pregap) = if t.pregap_in_data {
            (t.pregap, 0)
        } else {
            (0, t.pregap)
        };
        let sectors = t
            .frames
            .checked_sub(declared_pregap)
            .filter(|n| *n > file_pregap)
            .ok_or_else(|| data("CHD track has no playable encoded sectors"))?;
        frame = t
            .frames
            .checked_next_multiple_of(4)
            .and_then(|n| frame.checked_add(n))
            .filter(|n| *n <= logical / 2448)
            .ok_or_else(|| data("CHD CD track metadata exceeds its logical content"))?;
        previous = t.number;
        tracks.push(ChdTrack {
            number: t.number,
            format: chd_track_format(&t.track_type)?,
            sectors,
            file_pregap,
            declared_pregap,
            subchannel: chd_subchannel_format(&t.subtype)?,
        });
    }
    if tracks.is_empty() {
        return Err(unsupported("CHD does not describe DVD media"));
    }
    Ok((unit, logical, ChdMedia::Cd { tracks }))
}
pub fn data(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn maps_invalid_and_unsupported_chd_errors_to_actionable_io_kinds() {
        assert_eq!(
            map_chd_open_error(ChdError::InvalidData).kind(),
            io::ErrorKind::InvalidData
        );
        assert_eq!(
            map_chd_open_error(ChdError::UnsupportedVersion).kind(),
            io::ErrorKind::Unsupported
        );
        assert_eq!(
            map_chd_open_error(ChdError::RequiresParent).kind(),
            io::ErrorKind::Unsupported
        );
    }

    #[test]
    fn parses_modern_cd_track_metadata_and_valid_pregaps() {
        let metadata = Metadata {
            metatag: KnownMetadata::CdRomTrack2.metatag(),
            value: b"TRACK:2 TYPE:AUDIO SUBTYPE:RW_RAW FRAMES:452 PREGAP:150 PGTYPE:VAUDIO PGSUB:NONE POSTGAP:0\0".to_vec(),
            flags: 0,
            index: 1,
            length: 0,
        };

        let track = parse_cd_track_metadata(&metadata).unwrap();

        assert_eq!(track.number, 2);
        assert_eq!(track.track_type, "AUDIO");
        assert_eq!(track.subtype, "RW_RAW");
        assert_eq!(track.frames, 452);
        assert_eq!(track.pregap, 150);
        assert!(track.pregap_in_data);
    }
}
