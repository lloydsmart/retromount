//! Operational frames after Ready. A binary reply is itself a complete,
//! correlated frame. A receiver checks its header against the live request
//! before reserving storage for its body.
pub mod brokered;
use super::{read_frame, write_frame, Advertisement, Control, PROTOCOL};
use std::io::{self, BufRead, Write};

use serde::{Deserialize, Serialize};

pub const HEADER: usize = 25;
pub const MAX_READ: usize = 64 * 1024;
pub const MAX_DEPENDENCIES: usize = 4;
pub const MAX_DEPTH: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Sequential,
    Replay,
    RandomAccess,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Offer {
    pub length: u64,
    pub mode: Mode,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Optical {
        action: super::optical::Action,
    },
    OpenChdProjection {
        operation: String,
        projection: super::optical::ChdProjection,
        source: Offer,
    },
    OpenProjection {
        operation: String,
        projection: super::optical::Projection,
        source: Offer,
    },
    Identify {
        operation: String,
        name: String,
        original: Offer,
        #[serde(deserialize_with = "super::artifact::bounded::<_, _, {super::intake::PREFIX}>")]
        prefix: Vec<u8>,
    },
    DecodeOriginal {
        operation: String,
        identity: super::Contract<super::contracts::InputFormatId>,
        product: super::intake::BasicKind,
        name: String,
        original: Offer,
    },
    DecodeCookedDisc {
        operation: String,
        identity: super::Contract<super::contracts::InputFormatId>,
        media: super::intake::DiscMedia,
        name: String,
        original: Offer,
    },
    BindArchive {
        operation: String,
        archive: Offer,
    },
    ArchivePage {
        namespace: u64,
        query: super::container::Query,
        offset: u32,
    },
    OpenMember {
        namespace: u64,
        member: u32,
        mode: Mode,
    },
    Namespace {
        operation: String,
        namespace: u64,
        query: super::source::Query,
    },
    Render {
        artifact: Box<super::artifact::Render>,
    },
    Export {
        operation: String,
        maximum: u64,
        mode: Mode,
        offers: Vec<Offer>,
    },
    Open {
        export: u64,
        mode: Mode,
    },
    Read {
        lease: u64,
        offset: u64,
        count: u32,
    },
    ReleaseLease {
        lease: u64,
    },
    ReleaseExport {
        export: u64,
    },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case", deny_unknown_fields)]
pub enum Reply {
    RawSectorError {
        sector: u64,
        reason: String,
    },
    Optical {
        outcome: super::optical::Result,
    },
    ChdProjectionOpened {
        projection: super::optical::ChdProjection,
        dependency: u8,
        length: u64,
    },
    ProjectionOpened {
        projection: super::optical::Projection,
        dependency: u8,
        length: u64,
    },
    Nonmatch,
    Recognized {
        evidence: super::intake::Observation,
    },
    DecodedOriginal {
        product: super::intake::BasicKind,
        id: String,
        backing: super::intake::OriginalSlice,
    },
    DecodedCookedDisc {
        disc: super::intake::CookedDisc,
    },
    CookedRejected {
        reason: super::intake::CookedRejection,
    },
    ArchiveBound {
        namespace: u64,
        total: u32,
        dependency: u8,
    },
    ArchivePage {
        page: super::container::Page,
    },
    MemberOpened {
        namespace: u64,
        member: u32,
        length: u64,
        mode: Mode,
    },
    SourcePage {
        page: super::source::Page,
    },
    SourceError {
        kind: super::source::SourceErrorKind,
        message: String,
    },
    Rendered {
        #[serde(
            deserialize_with = "super::artifact::bounded::<_, _, {super::artifact::MAX_MEMBERS}>"
        )]
        members: Vec<super::artifact::Member>,
    },
    Exported {
        length: u64,
        mode: Mode,
        dependencies: Vec<u8>,
    },
    Opened,
    Released,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Upstream {
    pub dependency: u8,
    pub offset: u64,
    pub count: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Kind {
    Request = 1,
    Reply,
    Failed,
    Bytes,
    Upstream,
    UpstreamBytes,
    UpstreamFailed,
    Cancel,
}
use Kind::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub kind: Kind,
    pub generation: u64,
    pub request: u64,
    pub child: u32,
    pub length: u32,
}

pub fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid operational frame")
}

impl Header {
    pub fn encode(self) -> [u8; HEADER] {
        let mut buf = [0; HEADER];
        buf[0] = self.kind as u8;
        buf[1..9].copy_from_slice(&self.generation.to_be_bytes());
        buf[9..17].copy_from_slice(&self.request.to_be_bytes());
        buf[17..21].copy_from_slice(&self.child.to_be_bytes());
        buf[21..].copy_from_slice(&self.length.to_be_bytes());
        buf
    }

    pub fn decode(
        buf: &[u8; HEADER],
        generation: u64,
        control: u32,
        from_host: bool,
    ) -> io::Result<Self> {
        let kind = match buf[0] {
            1 => Kind::Request,
            2 => Kind::Reply,
            3 => Failed,
            4 => Bytes,
            5 => Kind::Upstream,
            6 => UpstreamBytes,
            7 => UpstreamFailed,
            8 => Cancel,
            _ => return Err(invalid()),
        };
        let h = Self {
            kind,
            generation: u64::from_be_bytes(buf[1..9].try_into().unwrap()),
            request: u64::from_be_bytes(buf[9..17].try_into().unwrap()),
            child: u32::from_be_bytes(buf[17..21].try_into().unwrap()),
            length: u32::from_be_bytes(buf[21..].try_into().unwrap()),
        };
        let host = matches!(
            kind,
            Kind::Request | Cancel | UpstreamBytes | UpstreamFailed
        );
        let callback = matches!(kind, Kind::Upstream | UpstreamBytes | UpstreamFailed);
        let valid_length = match kind {
            Kind::Request | Kind::Reply => {
                (1..=control.min(super::artifact::MAX_TRACK_SET_CONTROL as u32)).contains(&h.length)
            }
            Kind::Upstream => {
                (1..=control.min(super::MAX_CONTROL_BYTES as u32)).contains(&h.length)
            }
            Bytes | UpstreamBytes => h.length as usize <= MAX_READ,
            Failed | UpstreamFailed | Cancel => h.length == 0,
        };
        if h.generation != generation
            || generation == 0
            || h.request == 0
            || from_host != host
            || callback != (h.child != 0)
            || !valid_length
        {
            return Err(invalid());
        }
        Ok(h)
    }
}

pub struct Frame {
    pub header: Header,
    pub body: Vec<u8>,
}

impl Frame {
    pub fn new(kind: Kind, generation: u64, request: u64, child: u32, body: Vec<u8>) -> Self {
        Self {
            header: Header {
                kind,
                generation,
                request,
                child,
                length: body.len().try_into().expect("bounded frame"),
            },
            body,
        }
    }

    pub fn write(&self, w: &mut impl Write) -> io::Result<()> {
        w.write_all(&self.header.encode())?;
        w.write_all(&self.body)?;
        w.flush()
    }
}

/// Serve synchronous metadata exchanges on the negotiated application lane.
pub fn serve_metadata(
    input: &mut impl BufRead,
    output: &mut impl Write,
    advertisement: Advertisement,
    mut dispatch: impl FnMut(
        Request,
        Header,
        super::Limits,
        &super::Advertisement,
    ) -> io::Result<(Reply, usize)>,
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
    write_frame(
        output,
        &Control::Ready {
            generation,
            protocol: PROTOCOL,
            limits,
            advertisement: advertisement.clone(),
        },
    )?;
    let mut previous = 0;
    let mut header = [0; HEADER];
    while !input.fill_buf()?.is_empty() {
        input.read_exact(&mut header)?;
        let h = Header::decode(&header, generation, limits.control_bytes, true)?;
        if h.kind == Kind::Cancel && h.request <= previous {
            continue; // Original synchronous request has already settled.
        }
        if h.kind != Kind::Request || h.request <= previous {
            return Err(invalid());
        }
        previous = h.request;
        let mut body = vec![0; h.length as usize];
        input.read_exact(&mut body)?;
        let response = dispatch(serde_json::from_slice(&body)?, h, limits, &advertisement);
        let (kind, payload) = match response {
            Ok((reply, ceiling)) => {
                let mut bytes = vec![0; ceiling.min(limits.control_bytes as usize)];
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
    #[test]
    fn literal_binary_frame() {
        let bytes = b"\x04\0\0\0\0\0\0\0\x2a\0\0\0\0\0\0\0\x07\0\0\0\0\0\0\0\x03\x00\xff\x80";
        let h = Header::decode(bytes[..HEADER].try_into().unwrap(), 42, 1024, false).unwrap();
        assert_eq!(h.request, 7);
        assert_eq!(h.kind, Kind::Bytes);
        assert_eq!(h.length, 3);
        let mut out = Vec::new();
        Frame::new(Kind::Bytes, 42, 7, 0, vec![0, 255, 128])
            .write(&mut out)
            .unwrap();
        assert_eq!(out, bytes);
        for (index, value) in [(0, 1), (0, 99), (8, 41), (16, 0), (20, 1), (21, 1)] {
            let mut bad = h.encode();
            bad[index] = value;
            assert!(Header::decode(&bad, 42, 1024, false).is_err());
        }
    }
}
