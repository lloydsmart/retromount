//! Typed operation selection for native presentation and decoder requests.
use super::bound_view::Authority;
pub use super::bound_view::{BoundInput, BoundView};
use super::catalogue::{Catalogue, DefinitionError, OpticalProduct};
use super::{Binding, Session, Status};
use crate::output::{capabilities::CapabilityFeature, presentation_spec::ArtifactSpec};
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
    FilesystemNamespace,
    Container(Contract<ContainerId>),
    Representation {
        contract: Contract<RepresentationId>,
        shape: Shape,
    },
    OpticalDecode {
        identity: Contract<InputFormatId>,
        product: Option<OpticalProduct>,
        media: Option<retromount_protocol::native::intake::DiscMedia>,
    },
    Decode {
        identity: Contract<InputFormatId>,
        output: View,
    },
}

impl Target {
    fn unsupported(&self, catalogue: &Catalogue) -> Option<Outcome> {
        match self {
            Self::Container(id) => {
                if let Err(e) = catalogue.containers.get(id) {
                    return Some(Outcome::Definition(e));
                }
            }
            Self::FilesystemNamespace => (),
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
            Self::OpticalDecode { identity, .. } => {
                return catalogue
                    .inputs
                    .get(identity)
                    .err()
                    .map(Outcome::Definition);
            }
            Self::Decode { identity, output } => {
                if let Err(reason) = catalogue.inputs.get(identity) {
                    return Some(Outcome::Definition(reason));
                }
                if !output.is_decoded_content() {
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
                Self::Container(id),
                Role::Container,
                Product::Semantic {
                    view: View::Collection {},
                },
            ) if matches!(&op.signature.input, View::Archive { contract } if contract.id == id.id) =>
            {
                if !matches!(&op.signature.input, View::Archive { contract } if contract.as_ref() == id)
                {
                    return Err(Rejection::ContractMajor);
                }
                if !op
                    .signature
                    .requires
                    .contains(&RuntimeOp::ContainerNamespace)
                {
                    return Err(Rejection::Runtime("missing container_namespace".into()));
                }
            }
            (
                Self::FilesystemNamespace,
                Role::Source,
                Product::Semantic {
                    view: View::SourceObject {},
                },
            ) if op
                .signature
                .requires
                .contains(&RuntimeOp::FilesystemNamespace) => {}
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
            (target, Role::Decoder, Product::Semantic { view }) => {
                let identity = match target {
                    Self::Decode { identity, output } if output == view => identity,
                    Self::OpticalDecode {
                        identity,
                        product,
                        media,
                    } => {
                        let offered = OpticalProduct::from_view(view).ok_or(Rejection::Nonmatch)?;
                        if product.is_some_and(|p| p != offered)
                            || matches!(view, View::CookedDisc { media: m } if media.is_some_and(|wanted| wanted != *m))
                        {
                            return Err(Rejection::Nonmatch);
                        }
                        identity
                    }
                    _ => return Err(Rejection::Nonmatch),
                };
                match &op.signature.input {
                    View::Identified { format } if format == identity => (),
                    View::Identified { format } if format.id == identity.id => {
                        return Err(Rejection::ContractMajor)
                    }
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
    RequiresMedia,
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
    #[serde(skip)]
    adapter: Option<usize>,
    #[serde(skip)]
    preferred_features: usize,
}

#[derive(Debug, Serialize)]
pub enum Outcome {
    Definition(DefinitionError),
    UnsupportedRequest(String),
    InvalidBinding(String),
    RequiresMedia,
    MissingImplementation,
    NoEligibleImplementation,
    UnsatisfiedPin,
    BrokenProvider { operation: String, reason: String },
    Bound(Binding),
    Migration { operation: String },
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
    if matches!(
        sig.output,
        Product::Semantic {
            view: View::DecodedChd {}
        }
    ) && !sig.requires.contains(&RuntimeOp::ChdRawLogical)
    {
        return Some(Rejection::Runtime(
            "CHD decoder lacks chd_raw_logical".into(),
        ));
    }
    if matches!(
        sig.output,
        Product::Semantic {
            view: View::DecodedChd {} | View::DecodedCd {}
        }
    ) && !sig.requires.contains(&RuntimeOp::ReadValidatedRaw)
    {
        return Some(Rejection::Runtime(
            "optical decoder lacks read_validated_raw".into(),
        ));
    }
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
    if matches!(req.target, Target::OpticalDecode { media: None, .. })
        && matches!(
            sig.output,
            Product::Semantic {
                view: View::CookedDisc { .. }
            }
        )
    {
        return Some(Rejection::RequiresMedia);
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
    let definition = catalogue.representations.get(contract).ok()?;
    let extent_set = definition.complete_extent_set();
    if definition.primary_is_input
        && input
            .extents
            .iter()
            .filter(|(role, _)| matches!(role, ExtentRole::Content {}))
            .count()
            != 1
    {
        return Some(Rejection::View);
    }
    if extent_set {
        for rule in definition.member_roles.values() {
            let source = rule
                .complete_extent
                .expect("validated complete extent role");
            if let Some(max) = rule.max_track_time_sectors {
                if input.extents.iter().any(|(role, _)| {
                    matches!(role,
                    ExtentRole::Track {indexes, declared_pregap, ..}
                    if *declared_pregap > max || indexes.iter().any(|(_, sector)| *sector > max))
                }) {
                    return Some(Rejection::Length);
                }
            }
            let count = input
                .extents
                .iter()
                .filter(|(role, _)| source.matches(role))
                .count();
            if !(usize::from(rule.min)..=usize::from(rule.max)).contains(&count) {
                return Some(Rejection::Length);
            }
        }
        if input.extents.iter().any(|(role, _)| {
            !(definition.primary_is_input && matches!(role, ExtentRole::Content {})
                || definition
                    .member_roles
                    .values()
                    .any(|r| r.complete_extent.is_some_and(|source| source.matches(role))))
        }) {
            return Some(Rejection::Auxiliary);
        }
    }
    let partitions_input = *shape == Shape::AtomicSet
        && definition
            .member_roles
            .values()
            .any(|role| role.partitions_input);
    for (role, binding) in &input.extents {
        let required_live = match role {
            // The reader export request caps the result mode by this offered input.
            ExtentRole::Content {} => {
                reader_export || partitions_input || definition.primary_is_input
            }
            ExtentRole::Sbi {} => sig.guarantees.contains(&Guarantee::PreserveSbi),
            ExtentRole::Subchannel { .. } => {
                sig.guarantees.contains(&Guarantee::PreserveSubchannel)
            }
            ExtentRole::Track { .. } => false,
        };
        if (extent_set || required_live)
            && binding.size != 0
            && binding.mode() < definition.minimum_backing_access()
        {
            return Some(Rejection::Access);
        }
    }
    None
}

pub(crate) enum Selected {
    Native(super::render::Execution),
    Adapter(usize),
}

impl Session<'_> {
    pub fn resolve(&self, request: Request, input: BoundInput<'_>, policy: Policy) -> Resolution {
        self.resolve_execution(request, input, policy, None).0
    }

    pub(crate) fn resolve_execution(
        &self,
        request: Request,
        input: BoundInput<'_>,
        policy: Policy,
        legacy: Option<&ArtifactSpec>,
    ) -> (Resolution, Option<Selected>) {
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
        evidence.outcome = self.select(&mut evidence, validated.as_ref(), &mut operation, legacy);
        let execution =
            operation
                .zip(validated.ok())
                .map(|(operation, authority)| super::render::Execution {
                    operation,
                    authority: std::sync::Arc::new(authority),
                });
        let selected = match &evidence.outcome {
            Outcome::Migration { operation } => self
                .adapters
                .iter()
                .position(|a| a.operation.id == *operation)
                .map(Selected::Adapter),
            _ => execution.map(Selected::Native),
        };
        (evidence, selected)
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
        if let Product::Representation {
            contract,
            shape: Shape::File,
        } = &op.signature.output
        {
            if self
                .catalogue()
                .representations
                .get(contract)
                .is_ok_and(|d| d.primary_is_input)
                && !op.signature.requires.contains(&RuntimeOp::RenderFile)
            {
                return Some(Rejection::Runtime(
                    "original input requires a checked render slice".into(),
                ));
            }
        }
        if let Some(reason) = ineligible(&report.request, &input.facts, &op.signature)
            .or_else(|| publication_access(input, &op.signature, self.catalogue()))
        {
            return Some(reason);
        }
        if !matches!(report.request.target, Target::Decode { .. })
            && report.policy.pin.as_ref().is_some_and(|pin| pin != &op.id)
        {
            return Some(Rejection::Pin);
        }
        None
    }

    fn select(
        &self,
        report: &mut Resolution,
        input: Result<&Authority, &String>,
        live: &mut Option<super::BoundOperation>,
        legacy: Option<&ArtifactSpec>,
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
                    Err(reason)
                        if reason == Rejection::Shape
                            || matches!(req.target, Target::Container(_))
                                && reason != Rejection::Nonmatch =>
                    {
                        matching = true;
                        Some(reason)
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
                    adapter: None,
                    preferred_features: 0,
                    rejection,
                });
            }
        }
        for (index, adapter) in self.adapters.iter().enumerate() {
            let op = &adapter.operation;
            let target = req.target.matches(op);
            if target == Err(Rejection::Nonmatch) {
                continue;
            }
            matching |= target.is_ok() || target == Err(Rejection::Shape);
            let rejection = target
                .err()
                .or_else(|| {
                    (!adapter.enabled)
                        .then(|| Rejection::Unavailable("disabled by local provider policy".into()))
                })
                .or_else(|| {
                    self.catalogue()
                        .check(&op.signature)
                        .err()
                        .map(Rejection::Definition)
                })
                .or_else(|| ineligible(req, &input.facts, &op.signature))
                .or_else(|| publication_access(input, &op.signature, self.catalogue()))
                .or_else(|| {
                    policy
                        .pin
                        .as_ref()
                        .filter(|pin| **pin != op.id)
                        .map(|_| Rejection::Pin)
                });
            report.candidates.push(Candidate {
                provider: adapter.provider.clone(),
                operation: op.clone(),
                origin: "<IPC v1 adapter>".into(),
                adapter: Some(index),
                preferred_features: 0,
                rejection,
            });
        }
        if let Some(spec) = legacy {
            for c in report
                .candidates
                .iter_mut()
                .filter(|c| c.rejection.is_none())
            {
                let features = if let Some(i) = c.adapter {
                    self.adapters[i].capability.features.clone()
                } else {
                    let sig = &c.operation.signature;
                    let mut features = BTreeSet::new();
                    if sig.guarantees.contains(&Guarantee::Lossless) {
                        features.insert(CapabilityFeature::Lossless);
                    }
                    if matches!(
                        sig.output,
                        Product::Representation {
                            shape: Shape::AtomicSet,
                            ..
                        }
                    ) {
                        features.insert(CapabilityFeature::MultiFile);
                    }
                    // Complete media slices retain their actual access. The
                    // aggregate signature also admits an independently replayable SBI.
                    let random_media = matches!(&sig.output, Product::Representation {contract, ..}
                        if self.catalogue().representations.get(contract).is_ok_and(|d| d.complete_extent_set()))
                        && input
                            .extents
                            .iter()
                            .filter(|(r, _)| {
                                matches!(r, ExtentRole::Track { .. } | ExtentRole::Content {})
                            })
                            .all(|(_, i)| {
                                i.mode() == crate::core::content_broker::Access::RandomAccess
                            });
                    if sig.access == retromount_protocol::native::serving::Mode::RandomAccess
                        || random_media
                    {
                        features.insert(CapabilityFeature::RandomAccess);
                    }
                    features
                };
                if !spec.required_features.is_subset(&features)
                    || !spec.forbidden_features.is_disjoint(&features)
                {
                    c.rejection = Some(Rejection::Guarantees);
                }
                c.preferred_features = spec.preferred_features.intersection(&features).count();
            }
        }
        // A legacy feature mismatch can be decided from the advertisement.
        // Start native probes only after all metadata and policy checks pass.
        for candidate in report
            .candidates
            .iter_mut()
            .filter(|c| c.adapter.is_none() && c.rejection.is_none())
        {
            candidate.rejection = self
                .check_runtime(&candidate.provider, &candidate.operation.signature)
                .err()
                .map(|e| {
                    if e.kind() == std::io::ErrorKind::Unsupported {
                        Rejection::Runtime(e.to_string())
                    } else {
                        Rejection::Probe(e.to_string())
                    }
                });
        }
        if let (Target::Decode { .. }, Some(pin)) = (&req.target, &policy.pin) {
            for candidate in &mut report.candidates {
                if candidate.rejection.is_none() && &candidate.operation.id != pin {
                    candidate.rejection = Some(Rejection::Pin);
                }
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
                    Reverse(c.preferred_features),
                    Reverse(
                        c.adapter
                            .map_or(0, |i| self.adapters[i].capability.priority),
                    ),
                    &c.provider,
                    &c.operation.id,
                )
            });
        match best {
            Some(c) if c.adapter.is_some() => Outcome::Migration {
                operation: c.operation.id.clone(),
            },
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
            None if report.candidates.iter().any(|c| {
                c.rejection == Some(Rejection::RequiresMedia)
                    && policy.pin.as_ref().is_none_or(|pin| pin == &c.operation.id)
            }) =>
            {
                Outcome::RequiresMedia
            }
            None if policy.pin.is_some() => Outcome::UnsatisfiedPin,
            // An unpinned cooked input needs context even in a partial installation.
            None if matches!(
                req.target,
                Target::OpticalDecode {
                    product: Some(OpticalProduct::CookedDisc),
                    media: None,
                    ..
                }
            ) =>
            {
                Outcome::RequiresMedia
            }
            None if matching => Outcome::NoEligibleImplementation,
            None => Outcome::MissingImplementation,
        }
    }
}
