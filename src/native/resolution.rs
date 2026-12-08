//! Typed operation selection for native presentation and decoder requests.
use super::bound_view::Authority;
pub use super::bound_view::{BoundInput, BoundView};
use super::catalogue::{Catalogue, DefinitionError};
use super::{Binding, Session, Status};
use crate::core::content_broker::Access;
use retromount_protocol::native::{artifact::ExtentRole, contracts::*, Operation, Role};
use serde::Serialize;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

#[derive(Clone, Debug, Serialize)]
pub struct Request {
    pub target: Target,
    pub guarantees: BTreeSet<Guarantee>,
}

#[derive(Clone, Debug, Serialize)]
pub enum Target {
    Representation {
        contract: Contract<RepresentationId>,
        shape: Shape,
    },
    Decode {
        identity: Contract<InputFormatId>,
        output: View,
    },
}

impl Target {
    fn unsupported(&self, catalogue: &Catalogue) -> Option<Outcome> {
        match self {
            Self::Representation { contract, shape } => {
                let def = match catalogue.representations.get(contract) {
                    Ok(def) => def,
                    Err(reason) => return Some(Outcome::Definition(reason)),
                };
                if !def.shapes.contains(shape) {
                    return Some(Outcome::UnsupportedRequest(format!(
                        "shape {shape:?} is outside this contract"
                    )));
                }
            }
            Self::Decode { identity, output } => {
                if let Err(reason) = catalogue.inputs.get(identity) {
                    return Some(Outcome::Definition(reason));
                }
                if !output.is_content() {
                    return Some(Outcome::UnsupportedRequest(format!(
                        "invalid decoder product {output:?}"
                    )));
                }
            }
        }
        None
    }

    fn matches(&self, op: &Operation) -> Result<(), Rejection> {
        match (self, op.role, &op.signature.output) {
            (
                Self::Representation { contract, shape },
                Role::Encoder,
                Product::Representation {
                    contract: offered,
                    shape: actual,
                },
            ) if contract.id == offered.id => {
                if contract.major != offered.major {
                    return Err(Rejection::ContractMajor);
                }
                if shape != actual {
                    return Err(Rejection::Shape);
                }
            }
            (Self::Decode { identity, output }, Role::Decoder, Product::Semantic { view })
                if view == output =>
            {
                match &op.signature.input {
                    View::Identified { format } if format == identity => (),
                    _ => return Err(Rejection::Nonmatch),
                }
            }
            _ => return Err(Rejection::Nonmatch),
        }
        Ok(())
    }
}

#[derive(Clone, Default, Debug, Serialize)]
pub struct Policy {
    pub preferred_provider: Option<String>,
    /// Pin one qualified operation. Applies to this request.
    pub pin: Option<String>,
    /// Administrator-supplied provider scores. Unlisted providers score zero.
    pub priority: BTreeMap<String, i32>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub enum Rejection {
    Nonmatch,
    ContractMajor,
    Unavailable(String),
    Definition(String),
    View,
    Shape,
    Length,
    Access,
    Auxiliary,
    Guarantees,
    Pin,
    Runtime(String),
    Probe(String),
}

#[derive(Debug, Serialize)]
pub struct Candidate {
    pub provider: String,
    pub operation: Operation,
    pub origin: PathBuf,
    pub rejection: Option<Rejection>,
}

#[derive(Debug, Serialize)]
pub enum Outcome {
    Definition(DefinitionError),
    UnsupportedRequest(String),
    InvalidBinding(String),
    MissingImplementation,
    NoEligibleImplementation,
    UnsatisfiedPin,
    BrokenProvider { operation: String, reason: String },
    Bound(Binding),
}

#[derive(Debug, Serialize)]
pub struct Resolution {
    pub request: Request,
    pub input: Result<BoundView, String>,
    pub policy: Policy,
    pub candidates: Vec<Candidate>,
    pub outcome: Outcome,
}

fn ineligible(req: &Request, input: &BoundView, sig: &Signature) -> Option<Rejection> {
    if sig.input != input.view {
        return Some(Rejection::View);
    }
    if matches!(
        sig.output,
        Product::Representation {
            shape: Shape::File,
            ..
        }
    ) && (input.sbi || matches!(input.view, View::CdTracks {}))
        && !sig.requires.contains(&RuntimeOp::RenderFile)
    {
        return Some(Rejection::Runtime(
            "structured input requires RenderFile".into(),
        ));
    }
    if input.length < sig.min_length {
        return Some(Rejection::Length);
    }
    if sig.access > input.access {
        return Some(Rejection::Access);
    }
    if matches!(
        (sig.sbi, input.sbi),
        (Sbi::Required, false) | (Sbi::Absent, true)
    ) {
        return Some(Rejection::Auxiliary);
    }
    if !req.guarantees.is_subset(&sig.guarantees)
        || input.subchannel
            && sig.guarantees.contains(&Guarantee::Lossless)
            && !sig.guarantees.contains(&Guarantee::PreserveSubchannel)
        || input.sbi
            && sig.guarantees.contains(&Guarantee::Lossless)
            && !sig.guarantees.contains(&Guarantee::PreserveSbi)
    {
        return Some(Rejection::Guarantees);
    }
    None
}

/// Some contracts require live files even before their members are known.
/// A structured renderer can otherwise consume sequential input into inline bytes.
fn publication_access(
    input: &Authority,
    sig: &Signature,
    catalogue: &Catalogue,
) -> Option<Rejection> {
    let Product::Representation { contract, shape } = &sig.output else {
        return None;
    };
    let reader_export = *shape == Shape::File && !sig.requires.contains(&RuntimeOp::RenderFile);
    let partitions_input = *shape == Shape::AtomicSet
        && catalogue
            .representations
            .get(contract)
            .is_ok_and(|def| def.member_roles.values().any(|role| role.partitions_input));
    for (role, binding) in &input.extents {
        let required_live = match role {
            // The reader export request caps the result mode by this offered input.
            ExtentRole::Content {} => reader_export || partitions_input,
            ExtentRole::Sbi {} => sig.guarantees.contains(&Guarantee::PreserveSbi),
            ExtentRole::Subchannel { .. } => {
                sig.guarantees.contains(&Guarantee::PreserveSubchannel)
            }
            ExtentRole::Track { .. } => false,
        };
        if required_live && binding.size != 0 && binding.mode() < Access::Replay {
            return Some(Rejection::Access);
        }
    }
    None
}

impl Session<'_> {
    pub fn resolve(&self, request: Request, input: BoundInput<'_>, policy: Policy) -> Resolution {
        self.resolve_execution(request, input, policy).0
    }

    pub(crate) fn resolve_execution(
        &self,
        request: Request,
        input: BoundInput<'_>,
        policy: Policy,
    ) -> (Resolution, Option<super::render::Execution>) {
        let validated = input.validate();
        let mut evidence = Resolution {
            request,
            input: validated
                .as_ref()
                .map(|a| a.facts.clone())
                .map_err(Clone::clone),
            policy,
            candidates: vec![],
            outcome: Outcome::MissingImplementation,
        };
        let mut operation = None;
        evidence.outcome = self.select(&mut evidence, validated.as_ref(), &mut operation);
        let execution =
            operation
                .zip(validated.ok())
                .map(|(operation, authority)| super::render::Execution {
                    operation,
                    authority: std::sync::Arc::new(authority),
                });
        (evidence, execution)
    }

    fn reject_candidate(
        &self,
        entry: &super::Entry,
        op: &Operation,
        report: &Resolution,
        input: &Authority,
    ) -> Option<Rejection> {
        if entry.status != Status::Eligible {
            return Some(Rejection::Unavailable(
                entry.reason.clone().unwrap_or_default(),
            ));
        }
        if let Some(reason) = entry.operation_errors.get(&op.id) {
            return Some(Rejection::Definition(reason.clone()));
        }
        if let Some(reason) = ineligible(&report.request, &input.facts, &op.signature)
            .or_else(|| publication_access(input, &op.signature, self.catalogue()))
        {
            return Some(reason);
        }
        if report.policy.pin.as_ref().is_some_and(|pin| pin != &op.id) {
            return Some(Rejection::Pin);
        }
        let id = &entry.descriptor.as_ref()?.provider.id;
        self.check_runtime(id, &op.signature).err().map(|e| {
            if e.kind() == std::io::ErrorKind::Unsupported {
                Rejection::Runtime(e.to_string())
            } else {
                Rejection::Probe(e.to_string())
            }
        })
    }

    fn select(
        &self,
        report: &mut Resolution,
        input: Result<&Authority, &String>,
        live: &mut Option<super::BoundOperation>,
    ) -> Outcome {
        let req = &report.request;
        let policy = &report.policy;
        if let Some(outcome) = req.target.unsupported(self.inventory.catalogue()) {
            return outcome;
        }
        let input = match input {
            Ok(input) => input,
            Err(e) => return Outcome::InvalidBinding(e.clone()),
        };
        let mut matching = false;
        for entry in self.inventory.entries() {
            let Some(descriptor) = &entry.descriptor else {
                continue;
            };
            let id = &descriptor.provider.id;
            for op in &descriptor.provider.operations {
                let rejection = match req.target.matches(op) {
                    Err(Rejection::Shape) => {
                        matching = true;
                        Some(Rejection::Shape)
                    }
                    Err(reason) => Some(reason),
                    Ok(()) => {
                        matching = true;
                        self.reject_candidate(entry, op, report, input)
                    }
                };
                report.candidates.push(Candidate {
                    provider: id.clone(),
                    operation: op.clone(),
                    origin: entry.origin.clone(),
                    rejection,
                });
            }
        }
        report.candidates.sort_by(|a, b| {
            (&a.provider, &a.operation.id, &a.origin).cmp(&(
                &b.provider,
                &b.operation.id,
                &b.origin,
            ))
        });
        let best = report
            .candidates
            .iter()
            .filter(|c| c.rejection.is_none())
            .min_by_key(|c| {
                (
                    Reverse(policy.preferred_provider.as_ref() == Some(&c.provider)),
                    Reverse(
                        policy
                            .priority
                            .get(&c.provider)
                            .copied()
                            .unwrap_or_default(),
                    ),
                    &c.provider,
                    &c.operation.id,
                )
            });
        match best {
            Some(c) => match self
                .selected(&c.provider, &c.operation.id, &c.operation.signature)
                .and_then(|(instance, op)| {
                    let binding = self.binding(&c.provider, instance, op)?;
                    *live = Some(super::BoundOperation::new(instance.clone(), op.clone()));
                    Ok(binding)
                }) {
                Ok(binding) => Outcome::Bound(binding),
                Err(e) => Outcome::BrokenProvider {
                    operation: c.operation.id.clone(),
                    reason: e.to_string(),
                },
            },
            None if policy.pin.is_some() => Outcome::UnsatisfiedPin,
            None if matching => Outcome::NoEligibleImplementation,
            None => Outcome::MissingImplementation,
        }
    }
}
