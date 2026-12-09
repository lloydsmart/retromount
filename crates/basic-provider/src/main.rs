//! A render-only provider. Every offer is an index and a length, never a locator.
use retromount_protocol::native::{
    artifact::{Backing, Extent, ExtentRole, Member, Render, MAX_REFERENCE_BYTES},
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
    if op.signature.requires.contains(&RuntimeOp::InlineUtf8) != artifact.inline_utf8
        || op.signature.input != artifact.view
        || op.signature.output
            != (Product::Representation {
                contract: r.contract,
                shape: r.shape,
            })
    {
        return Err(invalid());
    }
    let backing = match artifact.view {
        View::Bytes {} => {
            let [Extent {
                role: ExtentRole::Content {},
                offer,
            }] = artifact.extents.as_slice()
            else {
                return Err(invalid());
            };
            if !artifact.references.is_empty() || (offer.length > 0 && offer.mode < Mode::Replay) {
                return Err(invalid());
            }
            Backing::Slice {
                offer: 0,
                offset: 0,
                length: offer.length,
            }
        }
        View::OrderedPrimaries {} => {
            if !artifact.extents.is_empty() || artifact.references.is_empty() {
                return Err(invalid());
            }
            let path_bytes: usize = artifact.references.iter().map(String::len).sum();
            if path_bytes > MAX_REFERENCE_BYTES {
                return Err(invalid());
            }
            let mut text = String::with_capacity(path_bytes + artifact.references.len());
            for path in artifact.references {
                text.push_str(&path);
                text.push('\n');
            }
            Backing::InlineUtf8 { text }
        }
        _ => return Err(invalid()),
    };
    Ok(Reply::Rendered {
        members: vec![Member {
            key: "primary".into(),
            name: r.primary,
            role: r.primary_role,
            references: vec![],
            backing,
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
        runtime_operations: [RuntimeOp::RenderFile, RuntimeOp::InlineUtf8].into(),
        limits: Limits {
            control_bytes: retromount_protocol::native::MAX_CONTROL_BYTES as u32,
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
    use retromount_protocol::native::artifact::{MAX_INLINE_TEXT, MAX_REFERENCES};
    use serde_json::json;
    #[test]
    fn ordered_primary_wire_limits_include_every_separator() {
        let operations = Descriptor::parse(include_bytes!("../provider.json"))
            .unwrap()
            .provider
            .operations;
        let paths = vec!["\"".repeat(MAX_REFERENCE_BYTES / MAX_REFERENCES); MAX_REFERENCES];
        let mut request = json!({
            "operation":"retromount.basic/m3u", "inline_utf8":true,
            "reservation":{"contract":{"id":"retromount.m3u","major":1}, "shape":"file",
                           "primary_role":"primary", "primary":"List.m3u","stem":"List"},
            "view":{"kind":"ordered_primaries"}, "extents":[], "references":paths
        });
        let exercise = |request| -> io::Result<Reply> {
            render(serde_json::from_value(request)?, &operations)
        };
        let render: Render = serde_json::from_value(request.clone()).unwrap();
        let frame = serde_json::to_vec(&request).unwrap();
        assert!(frame.len() > retromount_protocol::native::artifact::MAX_RENDER_CONTROL);
        assert!(frame.len() < render.control_ceiling());
        let Reply::Rendered { members } = exercise(request.clone()).unwrap() else {
            panic!()
        };
        let Backing::InlineUtf8 { text } = &members[0].backing else {
            panic!()
        };
        assert_eq!(text.len(), MAX_INLINE_TEXT);
        assert_eq!(*text, format!("{}\n", paths.join("\n")));
        request["inline_utf8"] = json!(false);
        assert!(exercise(request.clone()).is_err());
        request["inline_utf8"] = json!(true);
        request["references"][0] = json!("x".repeat(65));
        assert!(exercise(request.clone()).is_err());
        request["references"]
            .as_array_mut()
            .unwrap()
            .push(json!("another"));
        assert!(exercise(request).is_err());
    }
}
