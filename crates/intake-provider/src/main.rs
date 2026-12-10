//! Identification and original-extent decoding have no namespace or reader callbacks.
use retromount_protocol::native::{
    contracts::{Product, View},
    intake::*,
    serving::{invalid, serve_metadata, Reply, Request},
    write_frame, Advertisement, Control, Descriptor, Limits, RuntimeOp,
};
use std::{io, path::Path};

fn observe(
    name: &str,
    prefix: &[u8],
    format: &str,
) -> Option<(Strength, &'static str, Option<BasicKind>)> {
    let ext = Path::new(name)
        .extension()
        .and_then(|x| x.to_str())
        .map(str::to_ascii_lowercase);
    match (format, ext.as_deref()) {
        ("retromount.chd", _) if prefix == b"MComprHD" => {
            Some((Strength::Structural, "CHD header signature", None))
        }
        ("retromount.chd", Some("chd"))
        | ("retromount.iso", Some("iso"))
        | ("retromount.cue", Some("cue"))
        | ("retromount.text", Some("txt" | "md" | "nfo")) => {
            Some((Strength::Hint, "filename extension", None))
        }
        ("retromount.file", Some(ext)) => Some((
            Strength::Generic,
            "file with extension",
            matches!(
                ext,
                "rom" | "bin" | "sfc" | "smc" | "nes" | "gb" | "gba" | "md" | "gen"
            )
            .then_some(BasicKind::Rom),
        )),
        ("retromount.bytes", None) => Some((Strength::Generic, "extensionless bytes", None)),
        _ => None,
    }
}

fn dispatch(request: Request, ad: &Advertisement) -> io::Result<Reply> {
    let find = |id: &str| {
        ad.provider
            .operations
            .iter()
            .find(|op| op.id == id)
            .ok_or_else(invalid)
    };
    match request {
        Request::Identify {
            operation,
            name,
            original,
            prefix,
        } if name.len() <= MAX_NAME
            && prefix.len()
                == if original.length >= PREFIX as u64 {
                    PREFIX
                } else {
                    0
                } =>
        {
            let op = find(&operation)?;
            let Product::Semantic {
                view: View::Identified { format },
            } = &op.signature.output
            else {
                return Err(invalid());
            };
            Ok(match observe(&name, &prefix, &format.id.to_string()) {
                None => Reply::Nonmatch,
                Some((strength, observation, product)) => Reply::Recognized {
                    evidence: Observation {
                        identity: format.clone(),
                        strength,
                        observation: observation.into(),
                        product,
                    },
                },
            })
        }
        Request::DecodeOriginal {
            operation,
            identity,
            product,
            name,
            original,
        } if name.len() <= MAX_NAME => {
            let op = find(&operation)?;
            if op.signature.input != (View::Identified { format: identity })
                || op.signature.output
                    != (Product::Semantic {
                        view: product.view(),
                    })
            {
                return Err(invalid());
            }
            let id = if product == BasicKind::Text {
                path_without_extension(&name)
            } else {
                name
            };
            Ok(Reply::DecodedOriginal {
                product,
                id,
                backing: OriginalSlice {
                    offer: 0,
                    offset: 0,
                    length: original.length,
                    mode: original.mode,
                },
            })
        }
        _ => Err(invalid()),
    }
}
fn path_without_extension(name: &str) -> String {
    let path = Path::new(name);

    let stem = match path.file_stem().and_then(|stem| stem.to_str()) {
        Some(stem) => stem,
        None => return name.to_string(),
    };

    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => {
            let parent = parent
                .components()
                .map(|component| component.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");

            format!("{parent}/{stem}")
        }
        _ => stem.to_string(),
    }
}

fn main() -> io::Result<()> {
    let advertisement = Advertisement {
        provider: Descriptor::parse(include_bytes!("../provider.json"))?.provider,
        runtime_operations: [RuntimeOp::IdentifyPrefix, RuntimeOp::DecodeOriginal].into(),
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

    #[test]
    fn file_identity_retains_legacy_rom_extensions_and_text_precedence() {
        for ext in ["ROM", "BiN", "sfc", "SmC", "nes", "gb", "gba", "MD", "gen"] {
            let name = format!("folder/game.{ext}");
            assert_eq!(
                observe(&name, &[], "retromount.file"),
                Some((
                    Strength::Generic,
                    "file with extension",
                    Some(BasicKind::Rom)
                ))
            );
        }
        for ext in ["mD", "Txt", "NFO"] {
            assert_eq!(
                observe(&format!("folder/note.{ext}"), &[], "retromount.text"),
                Some((Strength::Hint, "filename extension", None))
            );
        }
        assert_eq!(path_without_extension("日本/notes.NfO"), "日本/notes");
        assert!(observe("missing", &[], "retromount.file").is_none());
        assert!(observe("missing", &[], "retromount.bytes").is_some());
    }

    #[test]
    fn only_header_bytes_supply_structural_chd_evidence() {
        for (name, bytes, strength) in [
            ("title.chd", &b"invalid!"[..], Strength::Hint),
            ("title.iso", b"MComprHD", Strength::Structural),
        ] {
            assert_eq!(observe(name, bytes, "retromount.chd").unwrap().0, strength);
        }
        assert!(observe("image", b"MComprXX", "retromount.chd").is_none());
        assert_eq!(
            observe("image.ISO", b"anything", "retromount.iso")
                .unwrap()
                .0,
            Strength::Hint
        );
    }
}
