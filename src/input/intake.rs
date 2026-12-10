//! Typed intake boundary shared by all presentation and mount preparation APIs.
use crate::native::catalogue::RequiredOpticalView;
use crate::{
    core::{content::DecodedContent, source::SourceObject},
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
    pub required_optical_view: Option<RequiredOpticalView>,
    pub explicit_format: bool,
    pub media: Option<crate::core::content::DiscMedia>,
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
        let definition = session
            .catalogue()
            .inputs
            .require(&identified.identity, "identified input")?;
        if !definition.allows_product(recognition.product) {
            return Err(io::Error::other(format!(
                "unadvertised decoder product for {}@{}",
                identified.identity.id, identified.identity.major
            )));
        }
        let (binding, decoded) = if let Some(product) = recognition.product {
            if definition.default_product.is_none() && self.required_optical_view.is_some() {
                return Err(io::Error::other(format!("basic product {product:?} for {}@{} cannot satisfy the required logical disc view", identified.identity.id, identified.identity.major)));
            }
            session.basic_decode(object, identified, product)?
        } else {
            let Some((binding, disc)) = session.optical_decode(
                object,
                identified,
                definition.optical_product,
                self.media,
            )?
            else {
                if self.explicit_format || self.required_optical_view.is_some() {
                    return Err(io::Error::other(format!(
                        "input context {}@{} requires explicit media",
                        identified.identity.id, identified.identity.major
                    )));
                }
                return Ok(DecodeOutcome {
                    admission: "requires_media",
                    binding: None,
                    decoded: vec![],
                });
            };
            if let Some(required) = self.required_optical_view {
                require_logical_disc(&disc, identified, &binding, required)?;
            }
            (binding, vec![DecodedContent::Disc(disc)])
        };
        Ok(DecodeOutcome {
            admission: "admitted",
            binding: Some(DecoderBinding::Native(Box::new(binding))),
            decoded,
        })
    }
}

pub(super) fn require_logical_disc(
    disc: &crate::core::content::DecodedDiscContent,
    id: &crate::input::identity_resolution::Identified,
    binding: &Binding,
    required: RequiredOpticalView,
) -> io::Result<()> {
    let reason = if let Some(logical) = &disc.logical_disc {
        if required == RequiredOpticalView::LogicalSectors2048
            || logical.sector_compatibility == crate::core::content::SectorCompatibility::ByLayout
        {
            return Ok(());
        }
        "raw sector compatibility is checked on read"
    } else {
        disc.cd_disc
            .as_ref()
            .and_then(|cd| cd.logical_disc().err())
            .unwrap_or("disc has no complete logical-sector view")
    };
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        format!(
        "decoder {} for {}@{}: disc lacks the required lossless 2048-byte ISO projection: {reason}",
        binding.operation.id, id.identity.id, id.identity.major
    ),
    ))
}
