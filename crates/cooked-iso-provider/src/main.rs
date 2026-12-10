use retromount_protocol::native::{
    artifact::SectorFormat,
    contracts::{Product, View},
    intake::*,
    serving::{invalid, serve_metadata, Mode, Reply, Request},
    write_frame, Advertisement, Control, Descriptor, Limits, RuntimeOp,
};
use std::{io, path::Path};

fn dispatch(request: Request, ad: &Advertisement) -> io::Result<Reply> {
    let Request::DecodeCookedDisc {
        operation,
        identity,
        media,
        name,
        original,
    } = request
    else {
        return Err(invalid());
    };
    let op = ad
        .provider
        .operations
        .iter()
        .find(|op| op.id == operation)
        .ok_or_else(invalid)?;
    if name.is_empty()
        || name.len() > MAX_NAME
        || op.signature.input != (View::Identified { format: identity })
        || op.signature.output
            != (Product::Semantic {
                view: View::CookedDisc { media },
            })
    {
        return Err(invalid());
    }
    let length = original.length;
    let rejection = if original.mode != Mode::RandomAccess {
        Some(CookedRejection::RequiresRandomAccess)
    } else if length == 0 {
        Some(CookedRejection::Empty)
    } else if !length.is_multiple_of(2048) {
        Some(CookedRejection::PartialSector)
    } else {
        None
    };
    if let Some(reason) = rejection {
        return Ok(Reply::CookedRejected { reason });
    }
    let sector_count = length / 2048;
    let stem = Path::new(&name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(&name);
    let (title, disc_number) = parse_disc_info_from_name(stem);
    Ok(Reply::DecodedCookedDisc {
        disc: CookedDisc {
            media,
            id: name,
            title,
            disc_number,
            sector_size: 2048,
            sector_count,
            backing: OriginalSlice {
                offer: 0,
                offset: 0,
                length,
                mode: original.mode,
            },
            track: (media == DiscMedia::Cd).then_some(CookedTrack {
                number: 1,
                sector_format: SectorFormat::Mode1_2048,
                sector_count,
                index: (1, 0),
            }),
        },
    })
}
fn parse_disc_info_from_name(name: &str) -> (String, u32) {
    let lower = name.to_lowercase();

    let patterns = ["disc", "cd", "disk", "vol"];

    for pattern in patterns {
        if let Some(idx) = lower.rfind(pattern) {
            let after = &lower[idx + pattern.len()..];

            let number: String = after
                .chars()
                .skip_while(|c| !c.is_ascii_digit())
                .take_while(|c| c.is_ascii_digit())
                .collect();

            if let Ok(num) = number.parse::<u32>() {
                // Unicode lowercasing can expand a character before the marker.
                let Some(prefix) = name.get(..idx) else {
                    continue;
                };
                let base = prefix
                    .trim_end_matches(|c: char| {
                        c == '_' || c == '-' || c == ' ' || c == '(' || c == '['
                    })
                    .trim()
                    .to_string();

                return (base, num);
            }
        }
    }

    (name.to_string(), 1)
}
fn advertisement() -> io::Result<Advertisement> {
    Ok(Advertisement {
        provider: Descriptor::parse(include_bytes!("../provider.json"))?.provider,
        runtime_operations: [RuntimeOp::DecodeCookedDisc].into(),
        limits: Limits {
            control_bytes: retromount_protocol::native::MAX_CONTROL_BYTES as u32,
            in_flight: 1,
        },
    })
}

fn main() -> io::Result<()> {
    let advertisement = advertisement()?;
    match std::env::args().nth(1).as_deref() {
        Some("--probe") => write_frame(
            &mut io::stdout().lock(),
            &Control::Advertisement { advertisement },
        ),
        Some("--serve") => serve_metadata(
            &mut io::stdin().lock(),
            &mut io::stdout().lock(),
            advertisement,
            |request, _, limits, ad| {
                dispatch(request, ad).map(|r| (r, limits.control_bytes as usize))
            },
        ),
        _ => Err(io::Error::other("expected --probe or --serve")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use retromount_protocol::native::serving::Offer;

    fn request(length: u64, mode: Mode) -> Request {
        Request::DecodeCookedDisc {
            operation: "retromount.cooked-iso/dvd".into(),
            name: "雪 (Disc 2).iso".into(),
            identity: retromount_protocol::native::Contract {
                id: "retromount.iso".parse().unwrap(),
                major: std::num::NonZeroU16::MIN,
            },
            media: DiscMedia::Dvd,
            original: Offer { length, mode },
        }
    }

    #[test]
    fn geometry_is_checked_without_reading_the_image() {
        let ad = advertisement().unwrap();
        for (length, mode, reason) in [
            (2048, Mode::Replay, CookedRejection::RequiresRandomAccess),
            (0, Mode::RandomAccess, CookedRejection::Empty),
            (u64::MAX, Mode::RandomAccess, CookedRejection::PartialSector),
        ] {
            let Reply::CookedRejected { reason: actual } =
                dispatch(request(length, mode), &ad).unwrap()
            else {
                panic!("expected geometry rejection");
            };
            assert_eq!(actual, reason);
        }
        let length = u64::MAX - 2047;
        let Reply::DecodedCookedDisc { disc } =
            dispatch(request(length, Mode::RandomAccess), &ad).unwrap()
        else {
            panic!("expected largest whole extent");
        };
        assert_eq!(disc.sector_count, length / 2048);
        assert_eq!(disc.title, "雪");
        assert_eq!(disc.disc_number, 2);
        assert!(disc.track.is_none());
    }
}
