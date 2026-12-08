//! Independently built synthetic provider. No arguments selects the legacy exchange.
mod native;
use std::io;

use retromount_protocol::{
    validate_materialization_request, MaterializationResponse, PluginManifest, PluginRequest,
    PluginResponse, ProtocolContentType, ProtocolEncoderCapability, ProtocolFormat,
    ProtocolInlineFile, ProtocolPluginError, ENCODER_PLUGIN_PROTOCOL_V1,
};

fn main() -> io::Result<()> {
    match std::env::args().nth(1).as_deref() {
        None => Ok(legacy()?),
        Some("--hold-pipes") => native::hold_pipes(),
        Some(mode @ ("--probe" | "--serve")) => native::run(mode),
        _ => Err(io::Error::other("unknown fixture mode")),
    }
}

fn legacy() -> Result<(), serde_json::Error> {
    let manifest = PluginManifest {
        plugin_id: "fixture.retromount.inline-bytes".into(),
        plugin_version: env!("CARGO_PKG_VERSION").into(),
        protocol_version: ENCODER_PLUGIN_PROTOCOL_V1,
        display_name: Some("Synthetic byte fixture".into()),
        description: None,
        capabilities: vec![ProtocolEncoderCapability::new(
            "fixture.bytes",
            ProtocolContentType::Bytes,
        )
        .supports_format(ProtocolFormat::Bin)
        .with_priority(1000)],
    };

    let response = match serde_json::from_reader(io::stdin().lock())? {
        PluginRequest::GetManifest => PluginResponse::Manifest { manifest },
        PluginRequest::Materialize { request } => {
            match validate_materialization_request(&request, &manifest) {
                Ok(()) => PluginResponse::Materialized {
                    response: MaterializationResponse::Inline(ProtocolInlineFile {
                        bytes: b"B5 fixture".to_vec(),
                    }),
                },
                Err(error) => PluginResponse::Error {
                    error: ProtocolPluginError {
                        code: "invalid_request".into(),
                        message: format!("{error:?}"),
                    },
                },
            }
        }
    };
    serde_json::to_writer(io::stdout().lock(), &response)
}
