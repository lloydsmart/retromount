//! Collect independent observations and adopt only a complete original extent.
use super::{
    admission,
    catalogue::OpticalProduct,
    render::Execution,
    resolution::{BoundInput, Outcome, Rejection, Request as Resolve, Selected, Target},
    Binding, BoundOperation, Session, Status,
};
use crate::{
    core::{
        content::{
            BytesContent, ContentId, DecodedContent, DecodedDiscContent, DecodedRomContent,
            TextContent,
        },
        source::SourceObject,
    },
    input::identity_resolution::{recognize, Evidence, IdentificationError, Identified},
};
use retromount_protocol::native::{
    contracts::*,
    intake::*,
    serving::{invalid, Offer, Reply, Request},
    Operation, Role,
};
use serde::Serialize;
use std::{collections::BTreeSet, io};

#[derive(Clone, Debug, Serialize)]
pub struct Recognition {
    pub identified: Identified,
    pub bindings: Vec<Binding>,
    pub product: Option<BasicKind>,
}

pub(super) fn exchange(operation: &BoundOperation, request: Request) -> io::Result<Reply> {
    let instance = operation.instance.clone();
    admission::run(
        &instance.runtime.clone(),
        &[(instance.generation, instance.limits.in_flight)],
        false,
        move |ctx| {
            let (_, frame) = instance.process.call(ctx, request, |_| Err(invalid()))?;
            Ok(serde_json::from_slice(&frame.body)?)
        },
    )
}

fn prefix(object: &SourceObject) -> io::Result<Vec<u8>> {
    if object.content.size < PREFIX as u64 {
        return Ok(Vec::new());
    }
    let mut reader = object.content.open()?;
    let mut bytes = vec![0; PREFIX];
    let mut offset = 0;
    while offset < bytes.len() {
        let n = reader.read_at(offset as u64, &mut bytes[offset..])?;
        if n == 0 || n > bytes.len() - offset {
            return Err(invalid());
        }
        offset += n;
    }
    Ok(bytes)
}

struct Recognizer<'a> {
    provider: &'a str,
    op: &'a Operation,
    format: &'a Contract<InputFormatId>,
}

impl Recognizer<'_> {
    fn inspect(
        &self,
        session: &Session<'_>,
        name: &str,
        original: &Offer,
        prefix: &[u8],
    ) -> io::Result<(Binding, Option<Evidence>)> {
        let (instance, op) = session.selected(self.provider, &self.op.id, &self.op.signature)?;
        let operation = BoundOperation::new(instance.clone(), op.clone());
        let reply = exchange(
            &operation,
            Request::Identify {
                operation: op.id.clone(),
                name: name.into(),
                original: original.clone(),
                prefix: prefix.into(),
            },
        )?;
        let observation = match reply {
            Reply::Nonmatch => None,
            Reply::Recognized { evidence } => {
                let definition = session
                    .catalogue()
                    .inputs
                    .require(&evidence.identity, "recognized input")?;
                let product = evidence.product.or(definition.default_product);
                if &evidence.identity != self.format
                    || evidence.observation.trim().is_empty()
                    || evidence.observation.len() > MAX_OBSERVATION
                    || !definition.allows_product(product)
                {
                    return Err(io::Error::other(
                        "malformed or unadvertised recognition evidence",
                    ));
                }
                Some(Evidence {
                    identity: evidence.identity,
                    strength: evidence.strength,
                    source: op.id.clone(),
                    product,
                    observation: evidence.observation,
                })
            }
            _ => return Err(invalid()),
        };
        Ok((session.binding(self.provider, instance, op)?, observation))
    }
}

impl Session<'_> {
    fn recognizers(&self, original: &Offer) -> io::Result<Vec<Recognizer<'_>>> {
        let mut required = ["bytes", "file", "text", "iso", "cue", "chd"]
            .into_iter()
            .map(crate::engine::components::key)
            .collect::<io::Result<BTreeSet<_>>>()?;
        let mut eligible = Vec::new();
        let mut rejected = Vec::new();
        let mut probes = 0;
        for entry in self.inventory.entries() {
            let Some(descriptor) = &entry.descriptor else {
                continue;
            };
            for op in descriptor
                .provider
                .operations
                .iter()
                .filter(|op| op.role == Role::Identification)
            {
                let sig = &op.signature;
                let Product::Semantic {
                    view: View::Identified { format },
                } = &sig.output
                else {
                    continue;
                };
                let rejection = if entry.status != Status::Eligible {
                    Some(format!(
                        "{:?}: {}",
                        entry.status,
                        entry.reason.as_deref().unwrap_or("unavailable")
                    ))
                } else if let Some(reason) = entry.operation_errors.get(&op.id) {
                    Some(reason.clone())
                } else if !sig.requires.contains(&RuntimeOp::IdentifyPrefix) {
                    Some("missing identify_prefix".into())
                } else if sig.min_length > original.length || sig.access > original.mode {
                    Some(format!(
                        "requires length >= {} and {:?} access",
                        sig.min_length, sig.access
                    ))
                } else {
                    None
                };
                if let Some(reason) = rejection {
                    rejected.push(format!("{}: {reason}", op.id));
                    continue;
                }
                let provider = &descriptor.provider.id;
                probes += 1;
                if probes > MAX_RECOGNIZERS {
                    return Err(io::Error::other("recognizer count exceeds intake budget"));
                }
                if let Err(e) = self.check_runtime(provider, sig) {
                    if e.kind() != io::ErrorKind::Unsupported {
                        return Err(io::Error::new(
                            e.kind(),
                            format!("recognizer {}: {e}", op.id),
                        ));
                    }
                    rejected.push(format!("{}: {e}", op.id));
                    continue;
                }
                required.remove(format);
                eligible.push(Recognizer {
                    provider,
                    op,
                    format,
                });
            }
        }
        if !required.is_empty() {
            return Err(io::Error::other(format!("incomplete standard recognition; missing eligible identify_prefix for {required:?}; rejected {rejected:?}")));
        }
        Ok(eligible)
    }

    pub(crate) fn identify(
        &self,
        object: &SourceObject,
        context: Option<&Contract<InputFormatId>>,
    ) -> io::Result<Recognition> {
        if object.name.len() > MAX_NAME {
            return Err(io::Error::other("intake display name exceeds byte limit"));
        }
        let facts = BoundInput::Bytes(&object.content)
            .describe()
            .map_err(io::Error::other)?;
        let original = Offer {
            length: facts.length,
            mode: facts.access,
        };
        let eligible = self.recognizers(&original)?;
        let prefix = prefix(object)?;
        let mut evidence = Vec::new();
        let mut bindings = Vec::new();
        for recognizer in eligible {
            let (binding, observation) = recognizer
                .inspect(self, &object.name, &original, &prefix)
                .map_err(|e| {
                    io::Error::new(
                        e.kind(),
                        format!(
                            "recognizer {} failed for {:?}: {e}",
                            recognizer.op.id, object.name
                        ),
                    )
                })?;
            bindings.push(binding);
            evidence.extend(observation);
        }
        let identified = recognize(evidence, context).map_err(|e| match e {
            IdentificationError::ConflictingContext { context, evidence } => {
                io::Error::other(format!(
                    "input context {context:?} conflicts with {evidence:?} for {:?}",
                    object.name
                ))
            }
            other => io::Error::other(format!("recognition of {:?}: {other:?}", object.name)),
        })?;
        // Explicit context can refine generic evidence without discarding the
        // product observed for the winning format (for example File -> ROM).
        let products = || {
            identified
                .evidence
                .iter()
                .filter(|e| e.identity == identified.identity)
                .filter_map(|e| e.product.map(|p| (e.strength, p)))
        };
        let tier = products().map(|(strength, _)| strength).max();
        let strongest: BTreeSet<_> = products()
            .filter(|(strength, _)| Some(*strength) == tier)
            .map(|(_, p)| p)
            .collect();
        let product = match strongest.len() {
            0 => {
                self.catalogue()
                    .inputs
                    .require(&identified.identity, "identified input")?
                    .default_product
            }
            1 => strongest.first().copied(),
            _ => {
                return Err(io::Error::other(format!(
                    "ambiguous semantic product for {:?}: {strongest:?}",
                    identified.identity
                )))
            }
        };
        Ok(Recognition {
            identified,
            bindings,
            product,
        })
    }

    fn resolve_decoder(
        &self,
        object: &SourceObject,
        identified: &Identified,
        target: Target,
    ) -> io::Result<Option<(Binding, Execution)>> {
        let policy = self
            .decoder_policies
            .get(&identified.identity)
            .cloned()
            .unwrap_or_default();
        let (report, selected) = self.resolve_execution(
            Resolve {
                target,
                guarantees: [Guarantee::Lossless, Guarantee::OriginalExtent].into(),
            },
            BoundInput::Identified {
                recognition: identified,
                content: &object.content,
            },
            policy,
            None,
        );
        let (Outcome::Bound(binding), Some(Selected::Native(exec))) = (&report.outcome, selected)
        else {
            if matches!(report.outcome, Outcome::RequiresMedia) {
                return Ok(None);
            }
            let candidates: Vec<_> = report
                .candidates
                .iter()
                .filter(|c| {
                    c.operation.role == Role::Decoder
                        && matches!(&c.operation.signature.input,
                    View::Identified {format} if format.id == identified.identity.id)
                })
                .map(|c| (&c.operation.id, &c.rejection))
                .collect();
            let access = candidates
                .iter()
                .any(|(_, r)| **r == Some(Rejection::Access));
            let detail = if access {
                "; input does not provide efficient random access"
            } else {
                ""
            };
            return Err(io::Error::new(
                if access {
                    io::ErrorKind::Unsupported
                } else {
                    io::ErrorKind::Other
                },
                format!(
                    "decoder for {}@{} ({:?}): {:?}; pin {:?}; candidates {candidates:?}{detail}",
                    identified.identity.id,
                    identified.identity.major,
                    report.request.target,
                    report.outcome,
                    report.policy.pin
                ),
            ));
        };
        Ok(Some((binding.clone(), exec)))
    }

    /// Only a disc reply can pass this boundary. Each protocol validates its
    /// own geometry and grants before the caller enforces the profile's view.
    pub(crate) fn optical_decode(
        &self,
        object: &SourceObject,
        identified: &Identified,
        product: Option<OpticalProduct>,
        media: Option<DiscMedia>,
    ) -> io::Result<Option<(Binding, DecodedDiscContent)>> {
        let target = Target::OpticalDecode {
            identity: identified.identity.clone(),
            product,
            media,
        };
        let Some((binding, exec)) = self.resolve_decoder(object, identified, target)? else {
            return Ok(None);
        };
        let Product::Semantic { view } = &binding.operation.signature.output else {
            return Err(invalid());
        };
        let disc = identified
            .decode_with(&binding.operation.id, |identity| match view {
                View::CookedDisc { media } => exec.cooked_decode(object, identity, *media),
                View::DecodedCd {} => super::cue_disc::decode(&exec.operation, object, identity),
                View::DecodedChd {} => super::chd_disc::decode(&exec.operation, object, identity),
                _ => Err(invalid()),
            })
            .map_err(|e| io::Error::new(e.source.kind(), e))?;
        Ok(Some((binding, disc)))
    }

    pub(crate) fn basic_decode(
        &self,
        object: &SourceObject,
        identified: &Identified,
        product: BasicKind,
    ) -> io::Result<(Binding, Vec<DecodedContent>)> {
        let target = Target::Decode {
            identity: identified.identity.clone(),
            output: product.view(),
        };
        let (binding, exec) = self
            .resolve_decoder(object, identified, target)?
            .ok_or_else(invalid)?;
        let facts = exec.authority.facts.clone();
        let content = identified
            .decode_with(&binding.operation.id, |identity| {
                let request = Request::DecodeOriginal {
                    operation: binding.operation.id.clone(),
                    identity: identity.clone(),
                    product,
                    name: object.name.clone(),
                    original: Offer {
                        length: facts.length,
                        mode: facts.access,
                    },
                };
                let Reply::DecodedOriginal {
                    product: actual,
                    id,
                    backing,
                } = exchange(&exec.operation, request)?
                else {
                    return Err(invalid());
                };
                if actual != product
                    || id.is_empty()
                    || id.len() > MAX_NAME
                    || backing.offer != 0
                    || backing.offset != 0
                    || backing.length != facts.length
                    || backing.mode != facts.access
                {
                    return Err(io::Error::other(
                        "invalid decoded product or original extent",
                    ));
                }
                let id = ContentId::new(id);
                let source = object.source.clone();
                let size = facts.length;
                let original = Some(object.content.clone());
                Ok(match product {
                    BasicKind::Bytes => DecodedContent::Bytes(BytesContent {
                        original,
                        id,
                        source,
                        size,
                    }),
                    BasicKind::Rom => DecodedContent::Rom(DecodedRomContent {
                        original,
                        id,
                        source,
                        size,
                    }),
                    BasicKind::Text => DecodedContent::Text(TextContent {
                        original,
                        id,
                        source,
                        size,
                    }),
                })
            })
            .map_err(|e| io::Error::new(e.source.kind(), e))?;
        Ok((binding, vec![content]))
    }
}
