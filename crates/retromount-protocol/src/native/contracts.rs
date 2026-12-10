//! Names and semantic contracts shared by native providers and the host.
use super::serving::Mode;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fmt;
use std::num::{NonZeroU16, NonZeroU32};
use std::str::FromStr;

macro_rules! identifier {
    ($name:ident) => {
        #[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
        #[serde(try_from = "String")]
        pub struct $name(String);

        impl TryFrom<String> for $name {
            type Error = String;
            fn try_from(id: String) -> Result<Self, Self::Error> {
                if super::namespaced(&id) {
                    Ok(Self(id))
                } else {
                    Err(format!("invalid {}: {id:?}", stringify!($name)))
                }
            }
        }
        impl FromStr for $name {
            type Err = String;
            fn from_str(id: &str) -> Result<Self, Self::Err> {
                Self::try_from(id.to_owned())
            }
        }
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}
pub const SEMANTIC_MAJOR: u16 = 1;

identifier!(ContainerId);
identifier!(InputFormatId);
identifier!(RepresentationId);
identifier!(PlatformId);
identifier!(PresentationId);
identifier!(IntakeProfileId);

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Contract<I> {
    pub id: I,
    pub major: NonZeroU16,
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum View {
    // Empty struct variants make serde reject stray fields on parameterless views.
    OrderedPrimaries {},
    Collection {},
    Archive {
        contract: Box<Contract<ContainerId>>,
    },
    SourceObject {},
    Identified {
        format: Contract<InputFormatId>,
    },
    Bytes {},
    Rom {},
    Text {},
    LogicalSectors {
        sector_size: NonZeroU32,
    },
    CookedDisc {
        media: super::intake::DiscMedia,
    },
    NativeChd {},
    CdTracks {},
    DecodedCd {},
    DecodedChd {},
}

impl View {
    /// Views that can bind directly to an encoder after normalization.
    pub fn is_content(&self) -> bool {
        matches!(
            self,
            Self::Bytes {} | Self::LogicalSectors { .. } | Self::NativeChd {} | Self::CdTracks {}
        )
    }

    pub fn is_decoded_content(&self) -> bool {
        self.is_content()
            || matches!(
                self,
                Self::Rom {}
                    | Self::Text {}
                    | Self::CookedDisc { .. }
                    | Self::DecodedCd {}
                    | Self::DecodedChd {}
            )
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    File,
    AtomicSet,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Guarantee {
    Lossless,
    OriginalExtent,
    PreserveSbi,
    PreserveSubchannel,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeOp {
    FilesystemNamespace,
    ContainerNamespace,
    BrokeredReads,
    CompleteSet,
    CheckInput,
    IdentifyPrefix,
    DecodeOriginal,
    DecodeCookedDisc,
    DecodeScopedCd,
    DecodeChd,
    ChdProjection,
    ChdRawLogical,
    ReadValidatedRaw,
    RawProjection,
    RenderFile,
    InlineUtf8,
    TrackSetUtf8,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Product {
    Semantic {
        view: View,
    },
    Representation {
        contract: Contract<RepresentationId>,
        shape: Shape,
    },
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sbi {
    #[default]
    Absent,
    Optional,
    Required,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Signature {
    pub semantic_major: NonZeroU16,
    pub input: View,
    pub output: Product,
    pub access: Mode,
    #[serde(default)]
    pub min_length: u64,
    #[serde(default)]
    pub sbi: Sbi,
    #[serde(default)]
    pub guarantees: BTreeSet<Guarantee>,
    pub requires: BTreeSet<RuntimeOp>,
}

impl Signature {
    pub(super) fn validate(&self, role: super::Role) -> Result<(), &'static str> {
        use super::Role;
        if self.requires.contains(&RuntimeOp::TrackSetUtf8)
            && !(role == Role::Encoder
                && matches!(self.input, View::CdTracks {})
                && matches!(
                    self.output,
                    Product::Representation {
                        shape: Shape::AtomicSet,
                        ..
                    }
                )
                && self.requires.contains(&RuntimeOp::CompleteSet))
        {
            return Err("track_set_utf8 requires a complete CD track set render");
        }
        if self.requires.contains(&RuntimeOp::InlineUtf8)
            && !(role == Role::Encoder
                && matches!(self.input, View::OrderedPrimaries {})
                && matches!(
                    self.output,
                    Product::Representation {
                        shape: Shape::File,
                        ..
                    }
                )
                && self.requires.contains(&RuntimeOp::RenderFile))
        {
            return Err("inline_utf8 requires an ordered-primary file render");
        }
        if self.requires.contains(&RuntimeOp::FilesystemNamespace)
            && (role != Role::Source
                || self.input != (View::Collection {})
                || self.output
                    != (Product::Semantic {
                        view: View::SourceObject {},
                    }))
        {
            return Err("filesystem_namespace requires collection to source_object");
        }
        if self.requires.contains(&RuntimeOp::ContainerNamespace)
            && !(role == Role::Container
                && matches!(self.input, View::Archive { .. })
                && self.output
                    == (Product::Semantic {
                        view: View::Collection {},
                    })
                && self.requires.contains(&RuntimeOp::BrokeredReads)
                && self.access == Mode::RandomAccess)
        {
            return Err("container_namespace requires a brokered random-access archive and collection product");
        }
        if self.requires.contains(&RuntimeOp::IdentifyPrefix)
            && !(role == Role::Identification
                && self.input == (View::SourceObject {})
                && matches!(
                    self.output,
                    Product::Semantic {
                        view: View::Identified { .. }
                    }
                ))
        {
            return Err("identify_prefix requires source_object to identified format");
        }
        let cooked = self.requires.contains(&RuntimeOp::DecodeCookedDisc);
        let cooked_product = matches!(
            self.output,
            Product::Semantic {
                view: View::CookedDisc { .. }
            }
        );
        if cooked != cooked_product
            || cooked && (role != Role::Decoder || self.access != Mode::RandomAccess)
        {
            return Err("decode_cooked_disc requires a random-access cooked disc decoder");
        }
        let scoped = self.requires.contains(&RuntimeOp::DecodeScopedCd);
        if scoped
            != matches!(
                self.output,
                Product::Semantic {
                    view: View::DecodedCd {}
                }
            )
            || scoped != self.requires.contains(&RuntimeOp::RawProjection)
            || scoped
                && (role != Role::Decoder || !self.requires.contains(&RuntimeOp::BrokeredReads))
        {
            return Err("decoded_cd requires scoped decoding and brokered raw projection");
        }
        let basic = self.requires.contains(&RuntimeOp::DecodeOriginal);
        let chd = self.requires.contains(&RuntimeOp::DecodeChd);
        if self.requires.contains(&RuntimeOp::ReadValidatedRaw) && !(scoped || chd) {
            return Err("read_validated_raw requires an optical decoder");
        }
        if self.requires.contains(&RuntimeOp::ChdRawLogical) && !chd {
            return Err("chd_raw_logical requires a CHD decoder");
        }
        if chd
            != matches!(
                self.output,
                Product::Semantic {
                    view: View::DecodedChd {}
                }
            )
            || chd != self.requires.contains(&RuntimeOp::ChdProjection)
            || chd
                && (role != Role::Decoder
                    || self.access != Mode::RandomAccess
                    || !self.requires.contains(&RuntimeOp::BrokeredReads)
                    || !matches!(&self.input, View::Identified {format} if format.id.to_string() == "retromount.chd" && format.major.get()==1))
        {
            return Err(
                "decoded_chd requires identified CHD and brokered random-access projection",
            );
        }
        if (basic || cooked || scoped || chd)
            != self.guarantees.contains(&Guarantee::OriginalExtent)
        {
            return Err("original_extent must accompany an original-extent decoder capability");
        }
        if basic
            && !(role == Role::Decoder
                && matches!(
                    self.output,
                    Product::Semantic {
                        view: View::Bytes {} | View::Rom {} | View::Text {}
                    }
                ))
        {
            return Err("decode_original requires a basic decoder product");
        }
        match (&self.output, role) {
            (Product::Representation { shape, .. }, Role::Encoder) => {
                let required = match shape {
                    Shape::File
                        if self.requires.contains(&RuntimeOp::RenderFile)
                            || matches!(self.input, View::OrderedPrimaries {}) =>
                    {
                        RuntimeOp::RenderFile
                    }
                    Shape::File => RuntimeOp::BrokeredReads,
                    Shape::AtomicSet => RuntimeOp::CompleteSet,
                };
                if !self.requires.contains(&required) {
                    return Err("missing required runtime operation for output shape");
                }
            }
            (Product::Semantic { .. }, Role::Encoder) | (Product::Representation { .. }, _) => {
                return Err("representation output requires the encoder role");
            }
            (Product::Semantic { view }, Role::Decoder)
                if !view.is_decoded_content() || !matches!(self.input, View::Identified { .. }) =>
            {
                return Err("decoder requires an identified input and canonical content output");
            }
            (Product::Semantic { .. }, Role::Source | Role::Decoder)
                if !self.requires.contains(&RuntimeOp::BrokeredReads)
                    && !self.requires.contains(&RuntimeOp::FilesystemNamespace)
                    && !basic
                    && !cooked =>
            {
                return Err("source and decoder operations require brokered_reads");
            }
            _ => {}
        }
        if self.sbi != Sbi::Absent && !matches!(self.input, View::NativeChd {} | View::CdTracks {})
        {
            return Err("SBI requires a native or track input view");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn original_extent_decoders_require_the_matching_capability_and_product() {
        use crate::native::{intake::DiscMedia, Role};
        let basic: Signature = serde_json::from_value(json!({"semantic_major":1,
            "input":{"kind":"identified","format":{"id":"example.input","major":1}},
            "output":{"kind":"semantic","view":{"kind":"bytes"}},"access":"random_access",
            "requires":["decode_original"],"guarantees":["original_extent","lossless"]}))
        .unwrap();
        let mut cooked = basic.clone();
        cooked.output = Product::Semantic {
            view: View::CookedDisc {
                media: DiscMedia::Cd,
            },
        };
        cooked.requires = [RuntimeOp::DecodeCookedDisc].into();
        for (signature, wrong) in [
            (basic, RuntimeOp::DecodeCookedDisc),
            (cooked.clone(), RuntimeOp::DecodeOriginal),
        ] {
            assert!(signature.validate(Role::Decoder).is_ok());
            let mut missing = signature.clone();
            missing.guarantees.remove(&Guarantee::OriginalExtent);
            assert!(missing.validate(Role::Decoder).is_err());
            let mut incompatible = signature;
            incompatible.requires = [wrong].into();
            assert!(incompatible.validate(Role::Decoder).is_err());
            incompatible.requires = [RuntimeOp::BrokeredReads].into();
            assert!(incompatible.validate(Role::Decoder).is_err());
        }
        cooked.access = Mode::Replay;
        assert!(cooked.validate(Role::Decoder).is_err());
    }

    #[test]
    fn contract_domains_and_operation_products_validate_on_the_wire() {
        assert!(serde_json::from_value::<Contract<InputFormatId>>(
            json!({"id":"not-qualified","major":1})
        )
        .is_err());
        assert!(serde_json::from_value::<Contract<RepresentationId>>(
            json!({"id":"local.rep","major":0})
        )
        .is_err());
        for bad in [
            json!({"kind":"provider_magic"}),
            json!({"kind":"logical_sectors","sector_size":0}),
            json!({"kind":"bytes","sector_size":2048}),
        ] {
            assert!(
                serde_json::from_value::<View>(bad.clone()).is_err(),
                "{bad}"
            );
        }
        let mut sig: Signature = serde_json::from_value(json!({"semantic_major":1,"input":{"kind":"bytes"},"output":{"kind":"representation","contract":{"id":"example.bytes","major":2},"shape":"atomic_set"},"access":"replay","requires":["brokered_reads"]})).unwrap();
        assert!(sig.validate(crate::native::Role::Encoder).is_err());
        sig.requires.insert(RuntimeOp::TrackSetUtf8);
        assert!(sig.validate(crate::native::Role::Encoder).is_err());
        sig.input = View::CdTracks {};
        assert!(sig.validate(crate::native::Role::Encoder).is_err());
        sig.requires.insert(RuntimeOp::CompleteSet);
        assert!(sig.validate(crate::native::Role::Encoder).is_ok());
        sig.requires.insert(RuntimeOp::InlineUtf8);
        assert!(sig.validate(crate::native::Role::Encoder).is_err());
        sig.requires.remove(&RuntimeOp::TrackSetUtf8);
        sig.requires.remove(&RuntimeOp::InlineUtf8);
        sig.input = View::Bytes {};
        assert!(sig.validate(crate::native::Role::Encoder).is_ok());
        assert!(sig.validate(crate::native::Role::Decoder).is_err());
        sig.sbi = Sbi::Required;
        assert!(sig.validate(crate::native::Role::Encoder).is_err());
    }
}
