//! Render a complete CUE/BIN set from canonical metadata and indexed offers.
use retromount_protocol::native::{
    artifact::{
        serve_renders, Backing, ExtentRole, Member, Render, SectorFormat, MAX_TRACK_SET_CONTROL,
    },
    contracts::{Product, View},
    serving::{invalid, Mode, Reply},
    write_frame, Advertisement, Control, Descriptor, Limits, Operation, RuntimeOp,
};
use std::{fmt::Write, io};

fn time(sectors: u64) -> io::Result<String> {
    let minutes = sectors / 4500;
    if minutes > 99 {
        return Err(invalid());
    }
    Ok(format!(
        "{minutes:02}:{:02}:{:02}",
        sectors / 75 % 60,
        sectors % 75
    ))
}

fn render(artifact: Render, operations: &[Operation]) -> io::Result<Reply> {
    let r = artifact.reservation;
    let op = operations
        .iter()
        .find(|op| op.id == artifact.operation)
        .ok_or_else(invalid)?;
    if !artifact.track_set_utf8
        || artifact.inline_utf8
        || artifact.view != (View::CdTracks {})
        || artifact.view != op.signature.input
        || op.signature.output
            != (Product::Representation {
                contract: r.contract,
                shape: r.shape,
            })
        || !artifact.references.is_empty()
        || r.stem.is_empty()
        || r.stem.contains(['"', '/', '\\', ':'])
        || r.stem.chars().any(char::is_control)
        || r.primary.strip_suffix(".cue") != Some(r.stem.as_str())
        || r.primary.len() > 255
        || r.stem.len() + " (Track 01).bin".len() > 255
    {
        return Err(invalid());
    }
    let mut cue = String::new();
    let mut members = Vec::new();
    let mut references = Vec::new();
    let mut previous = 0;
    let mut has_sbi = false;
    for (i, extent) in artifact.extents.into_iter().enumerate() {
        let offer = extent.offer;
        if offer.mode < Mode::Replay {
            return Err(invalid());
        }
        let (key, name, role) = match extent.role {
            ExtentRole::Track {
                number,
                sector_format,
                sectors,
                indexes,
                file_pregap,
                declared_pregap,
            } => {
                let (mode, sector_size) = match sector_format {
                    SectorFormat::Mode1_2048 => ("MODE1/2048", 2048),
                    SectorFormat::Mode1_2352 => ("MODE1/2352", 2352),
                    SectorFormat::Mode2_2352 => ("MODE2/2352", 2352),
                    SectorFormat::Audio2352 => ("AUDIO", 2352),
                };
                if number <= previous
                    || number > 99
                    || sectors.checked_mul(sector_size) != Some(offer.length)
                    || indexes.first().is_none_or(|i| i.1 != 0)
                    || indexes
                        .iter()
                        .any(|&(index, sector)| index > 99 || sector >= sectors)
                    || indexes
                        .windows(2)
                        .any(|w| w[0].0 >= w[1].0 || w[0].1 > w[1].1)
                    || !indexes.contains(&(1, file_pregap))
                {
                    return Err(invalid());
                }
                previous = number;
                let name = format!("{} (Track {number:02}).bin", r.stem);
                writeln!(cue, "FILE \"{name}\" BINARY\n  TRACK {number:02} {mode}").unwrap();
                if declared_pregap > 0 {
                    writeln!(cue, "    PREGAP {}", time(declared_pregap)?).unwrap();
                }
                for (index, sector) in indexes {
                    writeln!(cue, "    INDEX {index:02} {}", time(sector)?).unwrap();
                }
                let key = number.to_string();
                references.push(key.clone());
                (key, name, "track")
            }
            ExtentRole::Sbi {} if !has_sbi => {
                has_sbi = true;
                ("sbi".into(), format!("{}.sbi", r.stem), "sbi")
            }
            _ => return Err(invalid()),
        };
        members.push(Member {
            key,
            name,
            role: role.into(),
            references: vec![],
            backing: Backing::Slice {
                offer: u8::try_from(i).map_err(io::Error::other)?,
                offset: 0,
                length: offer.length,
            },
        });
    }
    if references.is_empty() {
        return Err(invalid());
    }
    members.insert(
        0,
        Member {
            key: "primary".into(),
            name: r.primary,
            role: r.primary_role,
            references,
            backing: Backing::InlineUtf8 { text: cue },
        },
    );
    Ok(Reply::Rendered { members })
}

fn main() -> io::Result<()> {
    let provider = Descriptor::parse(include_bytes!("../provider.json"))?.provider;
    let advertisement = Advertisement {
        provider,
        runtime_operations: [RuntimeOp::CompleteSet, RuntimeOp::TrackSetUtf8].into(),
        limits: Limits {
            control_bytes: MAX_TRACK_SET_CONTROL as u32,
            in_flight: 1,
        },
    };
    match std::env::args().nth(1).as_deref() {
        Some("--probe") => write_frame(
            &mut io::stdout().lock(),
            &Control::Advertisement { advertisement },
        ),
        Some("--serve") => serve_renders(
            &mut io::stdin().lock(),
            &mut io::stdout().lock(),
            advertisement,
            render,
        ),
        _ => Err(io::Error::other("expected --probe or --serve")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use retromount_protocol::native::{
        artifact::{Extent, MAX_TRACK_SET_TEXT},
        serving::{Offer, Request},
    };
    use serde_json::json;

    fn request(tracks: u8, dense: bool, stem: String, sbi: bool) -> Render {
        let mut r: Render = serde_json::from_value(json!({
            "operation":"retromount.cue-bin/set","track_set_utf8":true,
            "reservation":{"contract":{"id":"retromount.cue-bin","major":1},"shape":"atomic_set",
                "primary":format!("{stem}.cue"),"stem":stem,"primary_role":"primary"},
            "view":{"kind":"cd_tracks"}, "extents":[], "references":[]
        }))
        .unwrap();
        for number in 1..=tracks {
            let sectors = if dense { 450000 } else { 1 };
            r.extents.push(Extent {
                role: ExtentRole::Track {
                    number,
                    sectors,
                    sector_format: if dense {
                        SectorFormat::Mode2_2352
                    } else {
                        SectorFormat::Audio2352
                    },
                    declared_pregap: sectors - 1,
                    file_pregap: sectors - 1,
                    indexes: if dense {
                        (0..100)
                            .map(|i| (i, if i == 0 { 0 } else { 449999 }))
                            .collect()
                    } else {
                        vec![(1, 0)]
                    },
                },
                offer: Offer {
                    mode: Mode::RandomAccess,
                    length: sectors * 2352,
                },
            });
        }
        if sbi {
            r.extents.push(Extent {
                role: ExtentRole::Sbi {},
                offer: Offer {
                    mode: Mode::Replay,
                    length: 18,
                },
            });
        }
        r
    }

    #[test]
    fn measured_render_frames_and_text_match_the_full_track_domain() {
        let ops = Descriptor::parse(include_bytes!("../provider.json"))
            .unwrap()
            .provider
            .operations;
        for (artifact, sizes) in [
            (
                request(90, false, "Soundtrack".repeat(16) + " (Disc 1)", false),
                (16720, 49691, 21420),
            ),
            (
                request(99, false, "x".repeat(240), true),
                (18535, 69119, 30591),
            ),
            (
                request(99, true, "x".repeat(240), true),
                (137434, 297710, MAX_TRACK_SET_TEXT),
            ),
        ] {
            let wire = serde_json::to_vec(&Request::Render {
                artifact: Box::new(artifact.clone()),
            })
            .unwrap();
            let reply = render(artifact, &ops).unwrap();
            let body = serde_json::to_vec(&reply).unwrap();
            let Reply::Rendered { members } = reply else {
                panic!()
            };
            let Backing::InlineUtf8 { text } = &members[0].backing else {
                panic!()
            };
            assert_eq!((wire.len(), body.len(), text.len()), sizes);
            assert!(wire.len() <= MAX_TRACK_SET_CONTROL && body.len() <= MAX_TRACK_SET_CONTROL);
            let names: Vec<_> = text
                .lines()
                .filter_map(|l| l.strip_prefix("FILE \"")?.strip_suffix("\" BINARY"))
                .collect();
            let refs: Vec<_> = members[0]
                .references
                .iter()
                .map(|k| members.iter().find(|m| &m.key == k).unwrap().name.as_str())
                .collect();
            assert_eq!(names, refs);
        }
    }

    #[test]
    fn rejects_unsupported_geometry_name_time_and_wire_flags() {
        let ops = Descriptor::parse(include_bytes!("../provider.json"))
            .unwrap()
            .provider
            .operations;
        let base = serde_json::to_value(request(1, false, "Game".into(), false)).unwrap();
        for (pointer, value) in [
            ("/track_set_utf8", json!(false)),
            ("/inline_utf8", json!(true)),
            ("/reservation/stem", json!("bad\"stem")),
            ("/reservation/stem", json!("x".repeat(241))),
            ("/extents/0/role/indexes", json!([[0, 0]])),
            ("/extents/0/role/indexes", json!([[1, 0], [2, 1]])),
            ("/extents/0/role/file_pregap", json!(1)),
            ("/extents/0/role/declared_pregap", json!(450000)),
            ("/extents/0/offer/length", json!(1)),
            ("/extents/0/offer/mode", json!("sequential")),
            (
                "/extents/0/role",
                json!({"kind":"subchannel","track":1,"raw":true}),
            ),
        ] {
            let mut bad = base.clone();
            bad.as_object_mut()
                .unwrap()
                .insert("inline_utf8".into(), json!(false));
            *bad.pointer_mut(pointer).unwrap() = value;
            assert!(
                render(serde_json::from_value(bad).unwrap(), &ops).is_err(),
                "{pointer}"
            );
        }
        assert_eq!(time(449999).unwrap(), "99:59:74");
        assert!(time(450000).is_err());
    }
}
