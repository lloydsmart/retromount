//! Native descriptor schema 1 and protocol 2 negotiation.
use std::io::{self, Read, Write};

use serde::{de::DeserializeOwned, Deserialize, Serialize};

pub const SCHEMA: u16 = 1;
pub const PROTOCOL: u16 = 2;
pub const MAX_CONTROL_BYTES: usize = 65536;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub os: String,
    pub arch: String,
    pub abi: String,
}

impl Target {
    pub fn current() -> Self {
        Self {
            os: std::env::consts::OS.into(),
            arch: std::env::consts::ARCH.into(),
            abi: env!("RETROMOUNT_TARGET_ABI").into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VersionRange {
    pub min: u16,
    pub max: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Source,
    Container,
    Identification,
    Decoder,
    Encoder,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Contract {
    pub id: String,
    pub major: u16,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Signature {
    pub contract: Contract,
    pub input: Contract,
    pub output: Contract,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Operation {
    pub id: String,
    pub role: Role,
    pub signature: Signature,
    #[serde(default)]
    pub definitions: Vec<Contract>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Provider {
    pub id: String,
    pub implementation_version: String,
    pub protocol: VersionRange,
    pub operations: Vec<Operation>,
}

fn token(s: &str) -> bool {
    s.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

fn namespaced(s: &str) -> bool {
    s.len() <= 255 && s.contains('.') && s.split('.').all(token)
}

impl Provider {
    /// Validate and canonicalize the unordered parts before comparing advertisements.
    pub fn normalize(&mut self) -> Result<(), String> {
        if !namespaced(&self.id) {
            return Err("invalid namespaced provider id".into());
        }
        semver::Version::parse(&self.implementation_version)
            .map_err(|e| format!("invalid implementation version: {e}"))?;
        if self.protocol.min == 0 || self.protocol.min > self.protocol.max {
            return Err("invalid protocol range".into());
        }
        if self.operations.is_empty() {
            return Err("no declared operations".into());
        }
        self.operations.sort_by(|a, b| a.id.cmp(&b.id));
        if self.operations.windows(2).any(|w| w[0].id == w[1].id) {
            return Err("duplicate operation id".into());
        }
        for op in &mut self.operations {
            if !op
                .id
                .split_once('/')
                .is_some_and(|(provider, local)| provider == self.id && token(local))
            {
                return Err(format!("invalid qualified operation {}", op.id));
            }
            for c in [
                &op.signature.contract,
                &op.signature.input,
                &op.signature.output,
            ]
            .into_iter()
            .chain(&op.definitions)
            {
                if !namespaced(&c.id) || c.major == 0 {
                    return Err(format!("invalid contract reference in {}", op.id));
                }
            }
            op.definitions.sort();
            if op.definitions.windows(2).any(|w| w[0] == w[1]) {
                return Err(format!("duplicate definition in {}", op.id));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Descriptor {
    pub schema_version: u16,
    pub executable: String,
    pub test_only: bool,
    pub target: Target,
    pub provider: Provider,
}

impl Descriptor {
    pub fn parse(bytes: &[u8]) -> io::Result<Self> {
        #[derive(Deserialize)]
        struct Header {
            schema_version: u16,
        }
        if bytes.len() > MAX_CONTROL_BYTES {
            return Err(io::Error::other("descriptor exceeds size limit"));
        }
        let Header { schema_version } = serde_json::from_slice(bytes)?;
        if schema_version != SCHEMA {
            return Err(io::Error::other(format!(
                "unsupported descriptor schema {schema_version}"
            )));
        }
        let mut descriptor: Self = serde_json::from_slice(bytes)?;
        descriptor.validate().map_err(io::Error::other)?;
        Ok(descriptor)
    }

    fn validate(&mut self) -> Result<(), String> {
        if ![&self.target.os, &self.target.arch, &self.target.abi]
            .iter()
            .all(|s| token(s))
        {
            return Err("invalid target declaration".into());
        }
        // Portable bundle paths use slash-separated components, including on Windows.
        if !self.executable.split('/').all(|c| {
            !c.is_empty()
                && c != "."
                && c != ".."
                && c.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        }) {
            return Err("invalid bundle-relative executable".into());
        }
        self.provider.normalize()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    pub control_bytes: u32,
    pub in_flight: u16,
}

impl Limits {
    pub const HOST: Self = Self {
        control_bytes: MAX_CONTROL_BYTES as u32,
        in_flight: 16,
    };
    pub fn negotiate(self, peer: Self) -> Result<Self, String> {
        let limits = Self {
            control_bytes: self.control_bytes.min(peer.control_bytes),
            in_flight: self.in_flight.min(peer.in_flight),
        };
        if limits.control_bytes == 0 || limits.in_flight == 0 {
            return Err("empty negotiated limits".into());
        }
        Ok(limits)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Advertisement {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub brokered_reads: bool,
    pub provider: Provider,
    pub limits: Limits,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Control {
    Advertisement {
        advertisement: Advertisement,
    },
    Hello {
        generation: u64,
        protocol: u16,
        limits: Limits,
    },
    Ready {
        generation: u64,
        protocol: u16,
        limits: Limits,
        advertisement: Advertisement,
    },
}

/// Bootstrap frames are a four-byte big-endian length and exactly that many UTF-8 JSON bytes.
pub fn write_frame(writer: &mut impl Write, value: &impl Serialize) -> io::Result<()> {
    // Limit serialization itself as well as the wire length. A full bootstrap
    // buffer is small and the exchange is performed at most once per startup.
    let mut buffer = vec![0; MAX_CONTROL_BYTES];
    let mut payload = io::Cursor::new(&mut buffer[..]);
    serde_json::to_writer(&mut payload, value)?;
    let len = payload.position() as u32;
    writer.write_all(&len.to_be_bytes())?;
    writer.write_all(&buffer[..len as usize])?;
    writer.flush()
}

pub fn read_frame<T: DeserializeOwned>(reader: &mut impl Read) -> io::Result<T> {
    let mut length = [0; 4];
    reader.read_exact(&mut length)?;
    let n = u32::from_be_bytes(length) as usize;
    if !(1..=MAX_CONTROL_BYTES).contains(&n) {
        return Err(io::Error::other("invalid control frame length"));
    }
    let mut bytes = vec![0; n];
    reader.read_exact(&mut bytes)?;
    Ok(serde_json::from_slice(&bytes)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    #[test]
    fn bootstrap_frame_has_a_network_order_length_and_a_single_payload() {
        let mut frames = vec![];
        write_frame(&mut frames, &json!({"x":5})).unwrap();
        assert_eq!(frames, b"\0\0\0\x07{\"x\":5}");
        write_frame(&mut frames, &json!(true)).unwrap();
        let mut reader = frames.as_slice();
        assert_eq!(read_frame::<Value>(&mut reader).unwrap(), json!({"x":5}));
        assert!(read_frame::<bool>(&mut reader).unwrap());
        for bad in [b"\0\0\0\0".as_slice(), b"\0\x01\0\x01", b"\0\0\0\x03{}"] {
            assert!(read_frame::<Value>(&mut &bad[..]).is_err());
        }
    }
}

pub mod serving;
