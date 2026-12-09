//! The synthetic encoder owns sibling naming and playlist syntax.
use retromount_protocol::native::{
    artifact::*,
    contracts::{Product, Shape, View},
    serving::{invalid, Reply},
    Operation,
};
use std::io;

pub(super) fn render(render: &Render, ops: &[Operation], case: &str) -> io::Result<Reply> {
    let r = &render.reservation;
    let op = ops
        .iter()
        .find(|op| op.id == render.operation)
        .ok_or_else(invalid)?;
    if op.signature.input != render.view
        || op.signature.output
            != (Product::Representation {
                contract: r.contract.clone(),
                shape: r.shape,
            })
        || render.references.len() > MAX_REFERENCES
        || render.extents.len() > MAX_OFFERS
    {
        return Err(invalid());
    }
    let mut primary = Member {
        key: "primary".into(),
        name: r.primary.clone(),
        role: r.primary_role.clone(),
        references: vec![],
        backing: Backing::Inline { bytes: vec![] },
    };
    let mut members = vec![];
    match (&render.view, r.shape) {
        (View::NativeChd {}, Shape::AtomicSet) => {
            let slice = |offer, offset, length| Backing::Slice {
                offer,
                offset,
                length,
            };
            let chd = render.extents[0].offer.length;
            primary.backing = match case {
                "inline-primary" => Backing::Inline { bytes: vec![42] },
                "partial-primary" => slice(0, 0, chd - 1),
                "offset-primary" => slice(0, 1, chd - 1),
                "foreign-primary" => slice(99, 0, chd),
                "sbi-primary" => slice(1, 0, render.extents[1].offer.length),
                _ => slice(0, 0, chd),
            };
            if case == "primary-reference" {
                primary.references.push("sidecar".into());
            }
            if case == "wrong-primary" {
                primary.name = "other.chd".into();
            }
            if render.extents.len() == 2 || case == "unexpected-sbi" {
                let mut sidecar = Member {
                    key: "sidecar".into(),
                    name: format!("{}.sbi", r.stem),
                    role: "sbi".into(),
                    references: vec![],
                    backing: match case {
                        "unexpected-sbi" | "content-as-sbi" => slice(0, 0, chd),
                        "partial-sbi" => slice(1, 0, 1),
                        "inline-sbi" => Backing::Inline { bytes: vec![42] },
                        _ => slice(1, 0, render.extents[1].offer.length),
                    },
                };
                match case {
                    "undeclared-role" => sidecar.role = "cover".into(),
                    "wrong-sbi-name" => sidecar.name = "other.sbi".into(),
                    "invalid-name" => sidecar.name = "../other.sbi".into(),
                    "duplicate-name" => sidecar.name = primary.name.clone(),
                    "duplicate-key" => sidecar.key = primary.key.clone(),
                    "multiple-primaries" => {
                        sidecar.role = primary.role.clone();
                        sidecar.name = primary.name.clone();
                    }
                    "secondary-reference" => sidecar.references.push(primary.key.clone()),
                    _ => {}
                }
                if matches!(case, "duplicate-sbi" | "extra-member") {
                    members.push(Member {
                        key: "extra".into(),
                        name: sidecar.name.clone(),
                        role: if case == "duplicate-sbi" {
                            "sbi"
                        } else {
                            "cover"
                        }
                        .into(),
                        references: vec![],
                        backing: slice(1, 0, render.extents[1].offer.length),
                    });
                }
                if case != "missing-sbi" {
                    members.push(sidecar);
                }
            }
            if case == "missing-primary" {
                return Ok(Reply::Rendered { members });
            }
        }
        (View::CdTracks {}, Shape::AtomicSet) => {
            let mut cue = String::new();
            for (i, e) in render.extents.iter().enumerate() {
                let (role, name) = match e.role {
                    // The independent fixture implements the two one-index AUDIO
                    // tracks used by the conformance test.
                    ExtentRole::Track {
                        number,
                        sector_format: SectorFormat::Audio2352,
                        ref indexes,
                        declared_pregap: 0,
                        file_pregap: 0,
                        ..
                    } if indexes == &[(1, 0)] => {
                        let name = format!("piece-{number}.bin");
                        use std::fmt::Write;
                        writeln!(cue,"FILE \"{name}\" BINARY\n  TRACK {number:02} AUDIO\n    INDEX 01 00:00:00").unwrap();
                        ("track", name)
                    }
                    ExtentRole::Sbi {} => ("sbi", format!("{}.sbi", r.stem)),
                    _ => return Err(invalid()),
                };
                let key = format!("piece-{i}");
                if role == "track" {
                    primary.references.push(key.clone());
                }
                members.push(Member {
                    key,
                    name,
                    role: role.into(),
                    references: vec![],
                    backing: Backing::Slice {
                        offer: i as u8,
                        offset: 0,
                        length: e.offer.length,
                    },
                });
            }
            primary.backing = Backing::Inline {
                bytes: cue.into_bytes(),
            };
            match case {
                "empty-primary" => primary.backing = Backing::Inline { bytes: vec![] },
                "oversized-track-text" => {
                    primary.backing = Backing::InlineUtf8 {
                        text: "x".repeat(MAX_TRACK_SET_TEXT + 1),
                    }
                }
                "missing-track" => {
                    members.remove(1);
                    primary.references.remove(1);
                }
                "duplicate-track" => {
                    members[1].backing = Backing::Slice {
                        offer: 0,
                        offset: 0,
                        length: render.extents[0].offer.length,
                    }
                }
                "partial-track" => {
                    members[0].backing = Backing::Slice {
                        offer: 0,
                        offset: 1,
                        length: 1,
                    }
                }
                "oversized-track" => {
                    members[0].backing = Backing::Slice {
                        offer: 0,
                        offset: 0,
                        length: u64::MAX,
                    }
                }
                "foreign-track" => {
                    members[0].backing = Backing::Slice {
                        offer: 99,
                        offset: 0,
                        length: 1,
                    }
                }
                "sbi-as-track" => {
                    members[0].backing = Backing::Slice {
                        offer: 2,
                        offset: 0,
                        length: render.extents[2].offer.length,
                    }
                }
                "reversed-tracks" => primary.references.reverse(),
                "missing-sbi" => {
                    members.pop();
                }
                "partial-sbi" => {
                    members[2].backing = Backing::Slice {
                        offer: 2,
                        offset: 0,
                        length: 1,
                    }
                }
                "track-as-sbi" => {
                    members[2].backing = Backing::Slice {
                        offer: 0,
                        offset: 0,
                        length: render.extents[0].offer.length,
                    }
                }
                "unexpected-sbi" => members.push(Member {
                    key: "extra".into(),
                    name: format!("{}.sbi", r.stem),
                    role: "sbi".into(),
                    references: vec![],
                    backing: Backing::Slice {
                        offer: 0,
                        offset: 0,
                        length: render.extents[0].offer.length,
                    },
                }),
                "wrong-sbi-name" => members[2].name = "other.sbi".into(),
                "wrong-track-suffix" => members[0].name = "piece.wav".into(),
                "duplicate-name" => members[1].name = members[0].name.clone(),
                "invalid-name" => members[0].name = "../piece.bin".into(),
                "wrong-primary" => primary.name = "substitute".into(),
                "missing-primary" => return Ok(Reply::Rendered { members }),
                "multiple-primaries" => {
                    members[0].role = primary.role.clone();
                    members[0].name = primary.name.clone();
                }
                "slice-primary" => {
                    primary.backing = Backing::Slice {
                        offer: 0,
                        offset: 0,
                        length: 1,
                    }
                }
                "unsolicited-text" => {
                    primary.backing = Backing::InlineUtf8 {
                        text: "unsolicited".into(),
                    }
                }
                _ => {}
            }
        }
        (View::Bytes {}, Shape::AtomicSet) => {
            let [extent] = render.extents.as_slice() else {
                return Err(invalid());
            };
            let length = extent.offer.length;
            let half = length / 2;
            let mut playlist = String::new();
            for (key, offset, length) in [("a", 0, half), ("b", half, length - half)] {
                let name = format!("{}-{key}.bin", r.stem);
                playlist.push_str(&name);
                playlist.push('\n');
                primary.references.push(key.into());
                members.push(Member {
                    key: key.into(),
                    name,
                    role: "slice".into(),
                    references: vec![],
                    backing: Backing::Slice {
                        offer: 0,
                        offset,
                        length,
                    },
                });
            }
            primary.backing = Backing::Inline {
                bytes: playlist.into_bytes(),
            };
            match case {
                "invalid-name" => members[0].name = "../escape.bin".into(),
                "duplicate-name" => members[0].name = members[1].name.clone(),
                "duplicate-key" => members[0].key = members[1].key.clone(),
                "wrong-primary" => primary.name = "substitute".into(),
                "missing-primary" => return Ok(Reply::Rendered { members }),
                "multiple-primaries" => {
                    members[0].role = r.primary_role.clone();
                    members[0].name = r.primary.clone();
                }
                "wrong-reference" => primary.references[0] = "unoffered".into(),
                "missing-slice" => {
                    members.pop();
                    primary.references.pop();
                }
                "foreign-slice" => {
                    members[0].backing = Backing::Slice {
                        offer: 1,
                        offset: 0,
                        length: 1,
                    }
                }
                "oversized-slice" => {
                    members[0].backing = Backing::Slice {
                        offer: 0,
                        offset: u64::MAX,
                        length: 1,
                    }
                }
                "reversed-slices" => primary.references.reverse(),
                _ => {}
            }
        }
        (View::Bytes {} | View::LogicalSectors { .. }, Shape::File) => {
            let [extent] = render.extents.as_slice() else {
                return Err(invalid());
            };
            primary.backing = match case {
                "full-file" => Backing::Slice {
                    offer: 0,
                    offset: 0,
                    length: extent.offer.length,
                },
                "offset-file" => Backing::Slice {
                    offer: 0,
                    offset: 1,
                    length: extent.offer.length.saturating_sub(1),
                },
                "partial-file" => Backing::Slice {
                    offer: 0,
                    offset: 0,
                    length: extent.offer.length.saturating_sub(1),
                },
                "foreign-file" => Backing::Slice {
                    offer: 1,
                    offset: 0,
                    length: extent.offer.length,
                },
                "unsolicited-text" => Backing::InlineUtf8 {
                    text: "unnegotiated".into(),
                },
                _ => Backing::Inline {
                    bytes: extent.offer.length.to_string().into_bytes(),
                },
            };
        }
        (View::OrderedPrimaries {}, Shape::File) => {
            primary.backing = Backing::Inline {
                bytes: format!("{}\n", render.references.join("\n")).into_bytes(),
            };
        }
        _ => return Err(invalid()),
    }
    members.push(primary);
    Ok(Reply::Rendered { members })
}
