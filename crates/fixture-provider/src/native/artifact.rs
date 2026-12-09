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
