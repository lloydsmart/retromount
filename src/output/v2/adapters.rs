//! Typed advertisements for explicitly supplied IPC v1 clients.
//! Only this boundary converts an allocated occurrence to an old encoder request.
use super::{Occurrence, PlanInput};
use crate::{
    core::{content_broker::Publication, vfs::VfsNode},
    output::{
        capabilities::{CapabilityRequirements, ContentType, EncoderCapability, Format},
        encode::{MaterializationContext, OutputEncoder},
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
    let Some(registry) = plugins else {
        return Ok(Vec::new());
    };
    let encoders = registry
        .build_encoders()
        .map_err(|e| io::Error::other(format!("{e:?}")))?;
    let mut result = vec![];
    for encoder in encoders {
        let encoder: Arc<dyn OutputEncoder> = Arc::from(encoder);
        let provider = format!("ipc-v1.{}", encoder.plugin_id());
        for capability in encoder.capabilities() {
            for &format in &capability.formats {
                let (representation, input) = match (capability.content_type, format) {
                    (ContentType::Bytes, Format::Bin) => ("source-bytes", View::Bytes {}),
                    (ContentType::Text, Format::Text) => ("source-text", View::Bytes {}),
                    (ContentType::Rom, Format::Bin) => ("source-rom", View::Bytes {}),
                    (ContentType::Disc, Format::Bin) => ("source-disc", View::Bytes {}),
                    (ContentType::Playlist, Format::M3u) => ("m3u", View::OrderedPrimaries {}),
                    (ContentType::Disc, Format::Chd) => ("encoded-chd", View::Bytes {}),
                    _ => continue,
                };
                let mut guarantees = BTreeSet::new();
                if capability
                    .features
                    .contains(&crate::output::capabilities::CapabilityFeature::Lossless)
                {
                    guarantees.insert(Guarantee::Lossless);
                }
                let signature = Signature {
                    semantic_major: NonZeroU16::MIN,
                    output: Product::Representation {
                        contract: Contract {
                            id: format!("retromount.{representation}").parse().unwrap(),
                            major: NonZeroU16::MIN,
                        },
                        shape: Shape::File,
                    },
                    requires: BTreeSet::from([if matches!(input, View::OrderedPrimaries {}) {
                        RuntimeOp::RenderFile
                    } else {
                        RuntimeOp::BrokeredReads
                    }]),
                    access: Mode::Replay,
                    min_length: 0,
                    sbi: Sbi::Absent,
                    guarantees,
                    input,
                };
                result.push(Adapter {
                    provider: provider.clone(),
                    enabled: true,
                    operation: Operation {
                        id: format!(
                            "{provider}/{}-{representation}",
                            capability.capability_id.replace('.', "-")
                        ),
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
            PlanInput::Disc(_) => {
                return Err(io::Error::other(
                    "IPC v1 requires bytes or playlist references",
                ))
            }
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
        self.encoder
            .materialize(&r.primary, &artifact, cap, &context)
            .map(|file| VfsNode::File(file.to_vfs_file(&r.primary)))
            .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", self.operation.id)))
    }
}
