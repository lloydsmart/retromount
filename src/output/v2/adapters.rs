//! Typed advertisements for the existing in-process encoders and IPC v1 clients.
//! Only this boundary converts an allocated occurrence to an old encoder request.
use super::{Occurrence, PlanInput};
use crate::{
    core::{content_broker::Publication, vfs::VfsNode},
    output::{
        capabilities::{CapabilityRequirements, ContentType, EncoderCapability, Format},
        encode::{MaterializationContext, OutputEncoder},
        encoder_registry::default_encoder_registry,
        materialize::validate_set,
        plan::*,
        plugin_registry::PluginRegistry,
    },
};
use retromount_protocol::native::{contracts::*, serving::Mode, Operation, Role};
use std::{collections::BTreeSet, io, num::NonZeroU16, sync::Arc};

#[derive(Clone)]
pub(crate) struct Adapter {
    pub provider: String,
    pub enabled: bool,
    pub operation: Operation,
    pub capability: EncoderCapability,
    format: Format,
    encoder: Arc<dyn OutputEncoder>,
}

pub(crate) fn adapters(plugins: Option<&PluginRegistry>) -> io::Result<Vec<Adapter>> {
    let mut encoders = default_encoder_registry()
        .all()
        .into_iter()
        .map(|e| (e, false))
        .collect::<Vec<_>>();
    if let Some(registry) = plugins {
        encoders.extend(
            registry
                .build_encoders()
                .map_err(|e| io::Error::other(format!("{e:?}")))?
                .into_iter()
                .map(|e| (e, true)),
        );
    }
    let mut result = vec![];
    for (encoder, ipc) in encoders {
        let encoder: Arc<dyn OutputEncoder> = Arc::from(encoder);
        let provider = if ipc {
            format!("ipc-v1.{}", encoder.plugin_id())
        } else {
            format!("retromount.migration.{}", encoder.plugin_id())
        };
        for capability in encoder.capabilities() {
            for &format in &capability.formats {
                let (representation, input) = match (capability.content_type, format, ipc) {
                    (ContentType::Bytes, Format::Bin, true) => ("source-bytes", View::Bytes {}),
                    (ContentType::Text, Format::Text, true) => ("source-text", View::Bytes {}),
                    (ContentType::Rom, Format::Bin, true) => ("source-rom", View::Bytes {}),
                    (ContentType::Disc, Format::Bin, true) => ("source-disc", View::Bytes {}),
                    (ContentType::Playlist, Format::M3u, true) => {
                        ("m3u", View::OrderedPrimaries {})
                    }
                    (ContentType::Disc, Format::Iso, false) => (
                        "logical-iso",
                        View::LogicalSectors {
                            sector_size: 2048u32.try_into().unwrap(),
                        },
                    ),
                    (ContentType::Disc, Format::Chd, false) => ("native-chd", View::NativeChd {}),
                    (ContentType::Disc, Format::CueBin, false) => ("cue-bin", View::CdTracks {}),
                    (ContentType::Disc, Format::Chd, true) => ("encoded-chd", View::Bytes {}),
                    _ => continue,
                };
                let optical = matches!(
                    input,
                    View::NativeChd {} | View::CdTracks {} | View::LogicalSectors { .. }
                );
                let set = matches!(input, View::NativeChd {} | View::CdTracks {});
                let mut guarantees = BTreeSet::new();
                if optical
                    || capability
                        .features
                        .contains(&crate::output::capabilities::CapabilityFeature::Lossless)
                {
                    guarantees.insert(Guarantee::Lossless);
                }
                if set {
                    guarantees.insert(Guarantee::PreserveSbi);
                }
                if matches!(input, View::NativeChd {}) {
                    guarantees.insert(Guarantee::PreserveSubchannel);
                }
                let signature = Signature {
                    semantic_major: NonZeroU16::MIN,
                    output: Product::Representation {
                        contract: Contract {
                            id: format!("retromount.{representation}").parse().unwrap(),
                            major: NonZeroU16::MIN,
                        },
                        shape: if set { Shape::AtomicSet } else { Shape::File },
                    },
                    requires: BTreeSet::from([if set {
                        RuntimeOp::CompleteSet
                    } else if matches!(input, View::OrderedPrimaries {}) {
                        RuntimeOp::RenderFile
                    } else {
                        RuntimeOp::BrokeredReads
                    }]),
                    // Set encoders publish admitted handles. The least capable
                    // extent can be a replay-backed SBI beside random-access media.
                    access: if matches!(input, View::LogicalSectors { .. }) {
                        Mode::RandomAccess
                    } else {
                        Mode::Replay
                    },
                    min_length: 0,
                    sbi: if set { Sbi::Optional } else { Sbi::Absent },
                    guarantees,
                    input,
                };
                result.push(Adapter {
                    provider: provider.clone(),
                    enabled: true,
                    operation: Operation {
                        id: if ipc {
                            format!(
                                "{provider}/{}-{representation}",
                                capability.capability_id.replace('.', "-")
                            )
                        } else {
                            format!("{provider}/{representation}")
                        },
                        role: Role::Encoder,
                        signature,
                    },
                    capability: capability.clone(),
                    format,
                    encoder: encoder.clone(),
                });
            }
        }
    }
    Ok(result)
}

impl Adapter {
    pub(crate) fn render(
        &self,
        occurrence: &Occurrence,
        definition: &crate::native::catalogue::Representation,
        directory: &str,
        publication: &mut Publication<'_>,
    ) -> io::Result<VfsNode> {
        let r = &occurrence.reservation;
        let authority = occurrence
            .input
            .bound()
            .validate()
            .map_err(io::Error::other)?;
        for (_, input) in &authority.extents {
            publication.check_input(input, Some(input.size))?;
        }
        let mut context = MaterializationContext {
            artifact_names: Default::default(),
        };
        let kind = match &occurrence.input {
            PlanInput::Bytes(input) => {
                PlannedArtifactKind::SourceBacked(SourceArtifact::from_original(
                    occurrence
                        .source
                        .clone()
                        .ok_or_else(|| io::Error::other("missing source provenance"))?,
                    Some(input.size),
                    Some(input.clone()),
                ))
            }
            PlanInput::Disc(content) => PlannedArtifactKind::ContentBacked(content.clone()),
            PlanInput::References(paths) => {
                let entries = paths
                    .iter()
                    .enumerate()
                    .map(|(index, path)| {
                        let id = ArtifactId::new(index.to_string());
                        context.artifact_names.insert(id.clone(), path.clone());
                        ArtifactReference::new(id)
                    })
                    .collect();
                PlannedArtifactKind::Generated(GeneratedArtifact::Playlist(PlaylistArtifact::new(
                    entries,
                )))
            }
        };
        let mut requirements =
            CapabilityRequirements::new(self.capability.content_type).with_format(self.format);
        if let Some(legacy) = &occurrence.legacy {
            requirements.required_features = legacy.required_features.clone();
            requirements.preferred_features = legacy.preferred_features.clone();
            requirements.forbidden_features = legacy.forbidden_features.clone();
        }
        let artifact = ArtifactRequest::new(
            ArtifactId::new(occurrence.id.to_string()),
            kind,
            requirements,
        );
        let cap = &self.capability.capability_id;
        match r.shape {
            Shape::File => self
                .encoder
                .materialize(&r.primary, &artifact, cap, &context)
                .map(|file| VfsNode::File(file.to_vfs_file(&r.primary))),
            Shape::AtomicSet => self
                .encoder
                .materialize_set(&r.stem, &artifact, cap, &context)
                .and_then(|members| {
                    use crate::output::encode::MaterializedArtifact;
                    use retromount_protocol::native::artifact::{Backing, ExtentRole, Member};
                    // Adapt the trusted encoder's complete result to the same structural
                    // validator as native render. Identify a live extent by grant identity.
                    let mut descriptors = vec![];
                    let mut tracks = vec![];
                    for file in &members {
                        let (role, backing) = match &file.artifact {
                            MaterializedArtifact::Inline(bytes) => (
                                "primary",
                                Backing::Inline {
                                    bytes: bytes.clone(),
                                },
                            ),
                            MaterializedArtifact::ReaderBacked { handle, size } => {
                                let binding = handle
                                    .grant()
                                    .ok_or_else(|| io::Error::other("missing member grant"))?;
                                let (index, (role, input)) = authority
                                    .extents
                                    .iter()
                                    .enumerate()
                                    .find(|(_, (_, input))| {
                                        input
                                            .handle
                                            .grant()
                                            .is_some_and(|g| std::ptr::eq(g, binding))
                                    })
                                    .ok_or_else(|| {
                                        io::Error::other("member uses unoffered content")
                                    })?;
                                if *size != input.size {
                                    return Err(io::Error::other(
                                        "incomplete lossless member extent",
                                    ));
                                }
                                let role = match role {
                                    ExtentRole::Content {} => "primary",
                                    ExtentRole::Sbi {} => "sbi",
                                    ExtentRole::Track { .. } => {
                                        tracks.push(file.name.clone());
                                        "track"
                                    }
                                    _ => {
                                        return Err(io::Error::other(
                                            "unsupported adapter member role",
                                        ))
                                    }
                                };
                                (
                                    role,
                                    Backing::Slice {
                                        offer: u8::try_from(index).map_err(io::Error::other)?,
                                        offset: 0,
                                        length: *size,
                                    },
                                )
                            }
                            MaterializedArtifact::SourceBacked { .. } => {
                                return Err(io::Error::other("unbound set member"))
                            }
                        };
                        descriptors.push(Member {
                            key: file.name.clone(),
                            name: file.name.clone(),
                            role: role.into(),
                            references: vec![],
                            backing,
                        });
                    }
                    if let Some(primary) = descriptors.iter_mut().find(|d| d.role == "primary") {
                        primary.references = tracks;
                    }
                    crate::native::render::validate_structure(
                        &authority,
                        &self.operation.signature.guarantees,
                        r,
                        definition,
                        &descriptors,
                    )?;
                    validate_set(directory, &r.primary, members)
                })
                .map(VfsNode::Directory),
        }
        .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", self.operation.id)))
    }
}
