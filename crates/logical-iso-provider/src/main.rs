//! A render-only provider. Every offer is an index and a length, never a locator.
use retromount_protocol::native::{
    artifact::{Backing, Extent, ExtentRole, Member, Render},
    contracts::{Product, View},
    read_frame,
    serving::{invalid, Frame, Header, Kind, Mode, Reply, Request, HEADER},
    write_frame, Advertisement, Control, Descriptor, Limits, Operation, RuntimeOp, PROTOCOL,
};
use std::io::{self, BufRead, Write};

fn render(artifact: Render, operations: &[Operation]) -> io::Result<Reply> {
    let op = operations
        .iter()
        .find(|op| op.id == artifact.operation)
        .ok_or_else(invalid)?;
    let r = artifact.reservation;
    if artifact.inline_utf8
        || op.signature.input != artifact.view
        || op.signature.output
            != (Product::Representation {
                contract: r.contract,
                shape: r.shape,
            })
    {
        return Err(invalid());
    }
    let View::LogicalSectors { sector_size } = artifact.view else {
        return Err(invalid());
    };
    let [Extent {
        role: ExtentRole::Content {},
        offer,
    }] = artifact.extents.as_slice()
    else {
        return Err(invalid());
    };
    if !artifact.references.is_empty()
        || offer.mode != Mode::RandomAccess
        || offer.length == 0
        || !offer.length.is_multiple_of(u64::from(sector_size.get()))
    {
        return Err(invalid());
    }
    Ok(Reply::Rendered {
        members: vec![Member {
            key: "primary".into(),
            name: r.primary,
            role: r.primary_role,
            references: vec![],
            backing: Backing::Slice {
                offer: 0,
                offset: 0,
                length: offer.length,
            },
        }],
    })
}

fn serve(
    input: &mut impl BufRead,
    output: &mut impl Write,
    advertisement: Advertisement,
) -> io::Result<()> {
    let Control::Hello {
        generation,
        protocol: PROTOCOL,
        limits,
    } = read_frame(input)?
    else {
        return Err(invalid());
    };
    if generation == 0 {
        return Err(invalid());
    }
    let limits = limits
        .negotiate(advertisement.limits)
        .map_err(io::Error::other)?;
    let operations = advertisement.provider.operations.clone();
    write_frame(
        output,
        &Control::Ready {
            generation,
            protocol: PROTOCOL,
            limits,
            advertisement,
        },
    )?;
    let mut previous = 0;
    let mut header = [0; HEADER];
    while !input.fill_buf()?.is_empty() {
        input.read_exact(&mut header)?;
        let h = Header::decode(&header, generation, limits.control_bytes, true)?;
        if h.kind == Kind::Cancel && h.request <= previous {
            continue; // Stateless render has already settled.
        }
        if h.kind != Kind::Request || h.request <= previous {
            return Err(invalid());
        }
        previous = h.request;
        let mut body = vec![0; h.length as usize];
        input.read_exact(&mut body)?;
        let response = match serde_json::from_slice(&body)? {
            Request::Render { artifact } => render(*artifact, &operations),
            _ => Err(invalid()),
        };
        let (kind, payload) = match response {
            Ok(reply) => {
                let bytes = serde_json::to_vec(&reply)?;
                if bytes.len() <= limits.control_bytes as usize {
                    (Kind::Reply, bytes)
                } else {
                    (Kind::Failed, vec![])
                }
            }
            Err(_) => (Kind::Failed, vec![]),
        };
        Frame::new(kind, generation, h.request, 0, payload).write(output)?;
    }
    Ok(())
}

fn main() -> io::Result<()> {
    let provider = Descriptor::parse(include_bytes!("../provider.json"))?.provider;
    let advertisement = Advertisement {
        provider,
        runtime_operations: [RuntimeOp::RenderFile].into(),
        limits: Limits {
            control_bytes: retromount_protocol::native::artifact::MAX_RENDER_CONTROL as u32,
            in_flight: 1,
        },
    };
    match std::env::args().nth(1).as_deref() {
        Some("--probe") => write_frame(
            &mut io::stdout().lock(),
            &Control::Advertisement { advertisement },
        ),
        Some("--serve") => serve(
            &mut io::stdin().lock(),
            &mut io::stdout().lock(),
            advertisement,
        ),
        _ => Err(io::Error::other("expected --probe or --serve")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn renderer_accepts_only_one_complete_random_access_logical_offer() {
        let ops = Descriptor::parse(include_bytes!("../provider.json"))
            .unwrap()
            .provider
            .operations;
        let request = json!({
            "operation":"retromount.logical-iso/iso",
            "reservation":{"contract":{"id":"retromount.logical-iso","major":1},"shape":"file",
                           "primary_role":"image","primary":"Allocated.iso","stem":"Allocated"},
            "references":[], "view":{"kind":"logical_sectors","sector_size":2048},
            "extents":[{"role":{"kind":"content"},"offer":{"length":4096,"mode":"random_access"}}]
        });
        let exercise = |value| render(serde_json::from_value(value).unwrap(), &ops);
        let Reply::Rendered { members } = exercise(request.clone()).unwrap() else {
            panic!()
        };
        let [member] = members.as_slice() else {
            panic!()
        };
        assert_eq!((&*member.name, &*member.role), ("Allocated.iso", "image"));
        assert!(matches!(
            member.backing,
            Backing::Slice {
                offer: 0,
                offset: 0,
                length: 4096
            }
        ));
        for (pointer, value) in [
            ("/extents", json!([])),
            (
                "/extents",
                json!([request["extents"][0], request["extents"][0]]),
            ),
            ("/extents/0/role", json!({"kind":"sbi"})),
            ("/extents/0/offer/length", json!(0)),
            ("/extents/0/offer/length", json!(4097)),
            ("/extents/0/offer/mode", json!("replay")),
            ("/extents/0/offer/mode", json!("sequential")),
            ("/references", json!(["unexpected.iso"])),
            ("/view/sector_size", json!(1024)),
            ("/view", json!({"kind":"bytes"})),
            ("/view", json!({"kind":"native_chd"})),
            ("/view", json!({"kind":"cd_tracks"})),
        ] {
            let mut bad = request.clone();
            *bad.pointer_mut(pointer).unwrap() = value;
            assert!(exercise(bad).is_err(), "{pointer}");
        }
    }
}
