//! Typed intake boundary shared by all presentation and mount preparation APIs.
use crate::{
    core::{content::DecodedContent, source::SourceObject},
    input::{decode::InputDecoder, decoder_registry::DecoderRegistry, identify::InputIdentity},
    native::{intake::Recognition, Binding, Session},
};
use retromount_protocol::native::contracts::{Contract, InputFormatId};
use std::{collections::BTreeSet, io};

pub trait InputIdentifier: Send + Sync {
    fn identify(&self, session: &Session<'_>, object: &SourceObject) -> io::Result<Recognition>;
}

#[derive(Default)]
pub struct NativeIdentifier(pub Option<Contract<InputFormatId>>);
impl InputIdentifier for NativeIdentifier {
    fn identify(&self, session: &Session<'_>, object: &SourceObject) -> io::Result<Recognition> {
        session.identify(object, self.0.as_ref())
    }
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DecoderBinding {
    Native(Box<Binding>),
    Transitional(String),
}

pub struct DecodeOutcome {
    pub admission: &'static str,
    pub binding: Option<DecoderBinding>,
    pub decoded: Vec<DecodedContent>,
}

pub trait IntakeDecoder: Send + Sync {
    fn decode(
        &self,
        session: &Session<'_>,
        object: &SourceObject,
        recognition: &Recognition,
    ) -> io::Result<DecodeOutcome>;
}

pub(crate) struct TypedDecoder {
    pub formats: BTreeSet<Contract<InputFormatId>>,
    pub optical: DecoderRegistry,
}

impl IntakeDecoder for TypedDecoder {
    fn decode(
        &self,
        session: &Session<'_>,
        object: &SourceObject,
        recognition: &Recognition,
    ) -> io::Result<DecodeOutcome> {
        let identified = &recognition.identified;
        if !self.formats.contains(&identified.identity) {
            return Ok(DecodeOutcome {
                admission: "excluded_by_profile",
                binding: None,
                decoded: vec![],
            });
        }
        let identity = InputIdentity::from_contract(&identified.identity);
        let optical = match identity {
            InputIdentity::DiscImage => Some("transitional/cue"),
            InputIdentity::ChdDisc => Some("transitional/chd"),
            InputIdentity::IsoDisc => Some("transitional/iso"),
            _ => None,
        };
        let (binding, decoded) = if let Some(op) = optical {
            if let Some(pin) = session
                .decoder_policies
                .get(&identified.identity)
                .and_then(|p| p.pin.as_ref())
            {
                if pin != op {
                    return Err(io::Error::other(format!(
                        "UnsatisfiedPin {pin} for {:?}",
                        identified.identity
                    )));
                }
            }
            if !self.optical.supports(&identity) {
                return Ok(DecodeOutcome {
                    admission: "requires_media",
                    binding: None,
                    decoded: vec![],
                });
            }
            let decoded = identified
                .decode_with(op, |_| self.optical.decode(object, &identity))
                .map_err(|e| io::Error::new(e.source.kind(), e))?;
            (DecoderBinding::Transitional(op.into()), decoded)
        } else {
            let (binding, decoded) = session.basic_decode(object, recognition)?;
            (DecoderBinding::Native(Box::new(binding)), decoded)
        };
        Ok(DecodeOutcome {
            admission: "admitted",
            binding: Some(binding),
            decoded,
        })
    }
}
