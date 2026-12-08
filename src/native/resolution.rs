//! E1 selection for typed native operations. v1 presentations still use
//! output::resolution until the v2 compiler supplies typed requests.
pub use super::bound_view::{BoundInput, BoundView};
use super::catalogue::{Catalogue, DefinitionError};
use super::{Binding, Session, Status};
use retromount_protocol::native::{contracts::*, Operation, Role};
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

impl Session<'_> {
    pub fn resolve(&self, request: Request, input: BoundInput<'_>, policy: Policy) -> Resolution {
        let mut evidence = Resolution {
            request,
            input: input.describe(),
            policy,
            candidates: vec![],
            outcome: Outcome::MissingImplementation,
        };
        evidence.outcome = self.select(&mut evidence);
        evidence
    }

    fn reject_candidate(
        &self,
        entry: &super::Entry,
        op: &Operation,
        report: &Resolution,
        input: &BoundView,
    ) -> Option<Rejection> {
        if entry.status != Status::Eligible {
            return Some(Rejection::Unavailable(
                entry.reason.clone().unwrap_or_default(),
            ));
        }
        if let Some(reason) = entry.operation_errors.get(&op.id) {
            return Some(Rejection::Definition(reason.clone()));
        }
        if let Some(reason) = ineligible(&report.request, input, &op.signature) {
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

    fn select(&self, report: &mut Resolution) -> Outcome {
        let req = &report.request;
        let policy = &report.policy;
        if let Some(outcome) = req.target.unsupported(self.inventory.catalogue()) {
            return outcome;
        }
        let input = match &report.input {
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
            Some(c) => match self.bind(&c.provider, &c.operation.id, &c.operation.signature) {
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
