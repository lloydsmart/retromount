//! Protocol 2 structured rendering. Offers are operation-local, read-only extents.
//! No provider resource is created by a rendered result.
use super::{
    contracts::{Contract, RepresentationId, Shape, View},
    serving::Offer,
};
use super::{
    read_frame,
    serving::{invalid, Frame, Header, Kind, Reply, Request, HEADER},
    write_frame, Advertisement, Control, Operation, RuntimeOp, PROTOCOL,
};
use serde::{Deserialize, Serialize};
use std::io::{self, BufRead, Write};

// This ceiling also bounds JSON parser scratch space within a D2 visit.
pub const MAX_RENDER_CONTROL: usize = 32 * 1024;
/// Negotiated only for a CD track set with a UTF-8 primary. Includes the
/// member table, ordered references and JSON escaping in addition to text.
pub const MAX_TRACK_SET_CONTROL: usize = 320 * 1024;
/// 99 tracks with 255-byte BIN names, longest mode, PREGAP and 100 INDEX lines.
pub const MAX_TRACK_SET_TEXT: usize = 99 * (270 + 22 + 20 + 100 * 22);
pub const MAX_MEMBERS: usize = 201;
pub const MAX_OFFERS: usize = 199; // 99 tracks, 99 subchannels, one SBI.
pub const MAX_REFERENCES: usize = 256;
pub const MAX_REFERENCE_BYTES: usize = 16 * 1024;
// One LF per ordered primary in addition to the admitted path bytes.
pub const MAX_INLINE_TEXT: usize = MAX_REFERENCE_BYTES + MAX_REFERENCES;
pub const MAX_INLINE: usize = 16 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reservation {
    pub contract: Contract<RepresentationId>,
    pub shape: Shape,
    pub stem: String,
    pub primary: String,
    pub primary_role: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ExtentRole {
    Content {},
    Sbi {},
    Track {
        number: u8,
        sector_format: SectorFormat,
        sectors: u64,
        #[serde(deserialize_with = "bounded::<_, _, 100>")]
        indexes: Vec<(u8, u64)>,
        file_pregap: u64,
        declared_pregap: u64,
    },
    Subchannel {
        track: u8,
        raw: bool,
    },
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SectorFormat {
    Mode1_2048,
    Mode1_2352,
    Mode2_2352,
    Audio2352,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Extent {
    pub role: ExtentRole,
    pub offer: Offer,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Render {
    pub operation: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub inline_utf8: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub track_set_utf8: bool,
    pub reservation: Reservation,
    pub view: View,
    #[serde(deserialize_with = "bounded::<_, _, MAX_OFFERS>")]
    pub extents: Vec<Extent>,
    #[serde(deserialize_with = "bounded::<_, _, MAX_REFERENCES>")]
    pub references: Vec<String>,
}

impl Render {
    pub fn control_ceiling(&self) -> usize {
        if self.track_set_utf8 {
            MAX_TRACK_SET_CONTROL
        } else if self.inline_utf8 {
            super::MAX_CONTROL_BYTES
        } else {
            MAX_RENDER_CONTROL
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Member {
    pub key: String,
    pub name: String,
    pub role: String,
    #[serde(deserialize_with = "bounded::<_, _, MAX_REFERENCES>")]
    pub references: Vec<String>,
    pub backing: Backing,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Backing {
    /// UTF-8 file contents in a negotiated file or track-set primary.
    InlineUtf8 {
        text: String,
    },
    Inline {
        #[serde(deserialize_with = "bounded::<_, _, MAX_INLINE>")]
        bytes: Vec<u8>,
    },
    Slice {
        offer: u8,
        offset: u64,
        length: u64,
    },
}

/// Enforce element limits while decoding, in addition to the negotiated byte
/// limit checked before the dispatcher accepts a frame body.
pub(super) fn bounded<'de, D, T, const N: usize>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    use serde::de::{Error, SeqAccess, Visitor};
    struct List<T, const N: usize>(std::marker::PhantomData<T>);
    impl<'de, T: Deserialize<'de>, const N: usize> Visitor<'de> for List<T, N> {
        type Value = Vec<T>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "at most {N} elements")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let mut out = Vec::new();
            while let Some(value) = seq.next_element()? {
                if out.len() == N {
                    return Err(A::Error::invalid_length(N + 1, &self));
                }
                out.push(value);
            }
            Ok(out)
        }
    }
    deserializer.deserialize_seq(List::<T, N>(std::marker::PhantomData))
}

/// Serve stateless structured renders after a generation-bound handshake.
pub fn serve_renders(
    input: &mut impl BufRead,
    output: &mut impl Write,
    advertisement: Advertisement,
    render: impl Fn(Render, &[Operation]) -> io::Result<Reply>,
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
    let features = advertisement.runtime_operations.clone();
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
            Request::Render { artifact }
                if body.len() <= artifact.control_ceiling()
                    && operations.iter().any(|op| {
                        op.id == artifact.operation
                            && op.signature.requires.is_subset(&features)
                            && op.signature.requires.contains(&RuntimeOp::TrackSetUtf8)
                                == artifact.track_set_utf8
                            && op.signature.requires.contains(&RuntimeOp::InlineUtf8)
                                == artifact.inline_utf8
                    })
                    && (!artifact.track_set_utf8
                        || limits.control_bytes as usize >= MAX_TRACK_SET_CONTROL) =>
            {
                let ceiling = artifact
                    .control_ceiling()
                    .min(limits.control_bytes as usize);
                render(*artifact, &operations).map(|reply| (reply, ceiling))
            }
            _ => Err(invalid()),
        };
        let (kind, payload) = match response {
            Ok((reply, ceiling)) => {
                let mut bytes = vec![0; ceiling];
                let mut writer = io::Cursor::new(bytes.as_mut_slice());
                if serde_json::to_writer(&mut writer, &reply).is_ok() {
                    let used = writer.position() as usize;
                    bytes.truncate(used);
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn bounded_render_arrays_reject_oversized_or_foreign_backings() {
        let inline = |n| json!({"kind":"inline","bytes":vec![0;n]});
        assert!(serde_json::from_value::<Backing>(inline(MAX_INLINE)).is_ok());
        for bad in [
            inline(MAX_INLINE + 1),
            json!({"kind":"source","path":"/etc/data"}),
            json!({"kind":"slice","offer":0,"offset":0,"length":1,"locator":"decoy"}),
        ] {
            assert!(serde_json::from_value::<Backing>(bad).is_err());
        }
        let m =
            json!({"key":"one","name":"one","role":"primary","backing":inline(0),"references":[]});
        for (n, ok) in [(MAX_MEMBERS, true), (MAX_MEMBERS + 1, false)] {
            assert_eq!(
                serde_json::from_value::<super::super::serving::Reply>(
                    json!({"result":"rendered","members":vec![m.clone();n]})
                )
                .is_ok(),
                ok
            );
        }
    }
}
