// Explicit test client for the historical, prebuilt v1 plan API. Production
// presentations (including translated v1 documents) use native discovery.
use retromount::output::plugin_client::EncoderPluginClient;
use retromount::output::plugin_registry::PluginRegistry;
use retromount_protocol::*;
use std::sync::Arc;

struct ReferenceClient;

pub fn registry() -> PluginRegistry {
    let mut registry = PluginRegistry::new();
    registry.register(Arc::new(ReferenceClient)).unwrap();
    registry
}

impl EncoderPluginClient for ReferenceClient {
    fn manifest(&self) -> Result<PluginManifest, ProtocolError> {
        use ProtocolContentType::*;
        Ok(PluginManifest {
            plugin_id: "test.reference".into(),
            plugin_version: "0.1.0".into(),
            display_name: None,
            description: None,
            protocol_version: ENCODER_PLUGIN_PROTOCOL_V1,
            capabilities: [
                ("bytes", Bytes, ProtocolFormat::Bin),
                ("rom", Rom, ProtocolFormat::Bin),
                ("disc", Disc, ProtocolFormat::Bin),
                ("text", Text, ProtocolFormat::Text),
                ("playlist", Playlist, ProtocolFormat::M3u),
            ]
            .map(|(id, kind, format)| {
                ProtocolEncoderCapability::new(id, kind).supports_format(format)
            })
            .into(),
        })
    }

    fn materialize(
        &self,
        request: &MaterializationRequest,
    ) -> Result<MaterializationResponse, ProtocolError> {
        match &request.artifact_kind {
            ProtocolArtifactKind::SourceBacked(source) => {
                let [input] = source.inputs.as_slice() else {
                    return Err(ProtocolError::UnsupportedArtifactKind {
                        message: "requires one source".into(),
                    });
                };
                Ok(MaterializationResponse::SourceBacked(
                    ProtocolMaterializedSourceFile {
                        source: input.source.clone(),
                        size: input.size,
                    },
                ))
            }
            ProtocolArtifactKind::Generated(_) if request.artifact_id == "test.unbound-result" => {
                Ok(MaterializationResponse::SourceBacked(
                    ProtocolMaterializedSourceFile {
                        source: "unoffered".into(),
                        size: 1,
                    },
                ))
            }
            ProtocolArtifactKind::Generated(ProtocolGeneratedArtifact::Playlist(playlist)) => {
                let mut bytes = Vec::new();
                for entry in &playlist.entries {
                    let name = request
                        .context
                        .artifact_names
                        .iter()
                        .find(|n| n.artifact_id == entry.artifact_id)
                        .unwrap();
                    bytes.extend_from_slice(name.logical_name.as_bytes());
                    bytes.push(b'\n');
                }
                Ok(MaterializationResponse::Inline(ProtocolInlineFile {
                    bytes,
                }))
            }
        }
    }
}
