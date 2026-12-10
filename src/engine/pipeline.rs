use std::collections::HashSet;
use std::io;

use crate::core::content::{ContentMeta, DecodedContent, NormalizedContent};
use crate::core::content_broker::Publication;
use crate::core::normalizer::{normalize_decoded_content, NormalizationOptions};
use crate::core::source::SourceObject;
use crate::core::source_resolver::namespace::Preparation;
use crate::core::vfs::VfsDirectory;
use crate::input::identify::{InputIdentifier, InputIdentity};
use crate::input::intake::{DecoderBinding, IntakeDecoder};
use crate::input::source::InputSource;
use crate::output::materialize::{materialize_plan, materialize_plan_with_plugins};
use crate::output::plan::{PlanEntry, PlannedArtifactKind, PresentationPlan};
use crate::output::plugin_registry::PluginRegistry;
use crate::output::v2::PresentationSpec;
use crate::policy::PolicySet;
use serde::Serialize;
use std::borrow::Cow;

pub trait AsPresentation {
    fn presentation(&self) -> io::Result<Cow<'_, PresentationSpec>>;
}
impl AsPresentation for PresentationSpec {
    fn presentation(&self) -> io::Result<Cow<'_, PresentationSpec>> {
        Ok(Cow::Borrowed(self))
    }
}
impl AsPresentation for crate::output::presentation_spec::PresentationSpec {
    fn presentation(&self) -> io::Result<Cow<'_, PresentationSpec>> {
        PresentationSpec::translate("legacy", self).map(Cow::Owned)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct PipelineTrace {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_binding: Option<crate::native::Binding>,
    pub objects: Vec<TracedObject>,
    pub normalized: Vec<NormalizedContent>,
    pub output_vfs: VfsDirectory,
    /// Negotiated bindings by allocated primary path. These snapshots own no process or grant.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub native_bindings: std::collections::BTreeMap<String, crate::native::Binding>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TracedObject {
    pub object: SourceObject,
    pub identity: InputIdentity,
    pub recognition: crate::native::intake::Recognition,
    pub admission: &'static str,
    pub decoder_binding: Option<DecoderBinding>,
    pub supported: bool,
    pub decoded: Vec<DecodedContent>,
}

#[derive(Default)]
pub struct PipelineOptions<'a> {
    pub normalization: NormalizationOptions,
    pub plugin_registry: Option<&'a PluginRegistry>,
}

pub fn run_pipeline_with_presentation(
    source: &dyn InputSource,
    identifier: &dyn InputIdentifier,
    decoder: &dyn IntakeDecoder,
    presentation: &impl AsPresentation,
    policy: &PolicySet,
) -> Result<VfsDirectory, io::Error> {
    Ok(run_pipeline_with_presentation_options(
        source,
        identifier,
        decoder,
        presentation,
        policy,
        &PipelineOptions::default(),
    )?
    .output_vfs)
}

pub fn run_pipeline_with_presentation_trace(
    source: &dyn InputSource,
    identifier: &dyn InputIdentifier,
    decoder: &dyn IntakeDecoder,
    presentation: &impl AsPresentation,
    policy: &PolicySet,
) -> Result<PipelineTrace, io::Error> {
    run_pipeline_with_presentation_options(
        source,
        identifier,
        decoder,
        presentation,
        policy,
        &PipelineOptions::default(),
    )
}

pub fn run_pipeline_with_presentation_options(
    source: &dyn InputSource,
    identifier: &dyn InputIdentifier,
    decoder: &dyn IntakeDecoder,
    presentation: &impl AsPresentation,
    policy: &PolicySet,
    options: &PipelineOptions<'_>,
) -> Result<PipelineTrace, io::Error> {
    let composer = super::components::Composer::default();
    let inventory = composer.inventory()?;
    let session = composer.session(&inventory, options.plugin_registry)?;
    let spec = presentation.presentation()?;
    spec.check_catalogue(session.catalogue())?;
    run_pipeline_v2(
        source,
        identifier,
        decoder,
        &options.normalization,
        policy,
        NativePresentation {
            spec: &spec,
            session: &session,
            policy: &|_| Default::default(),
        },
        &mut vec![],
    )
}

/// Invoke the host planner while decoded views still have preparation authority.
/// Only the materialized tree owns live readers after this call returns.
pub fn run_pipeline_with_plan_builder<F>(
    source: &dyn InputSource,
    identifier: &dyn InputIdentifier,
    decoder: &dyn IntakeDecoder,
    policy: &PolicySet,
    options: &PipelineOptions<'_>,
    build_plan: F,
) -> Result<PipelineTrace, io::Error>
where
    F: FnOnce(&[NormalizedContent], &PolicySet) -> PresentationPlan,
{
    let preparation = Preparation::new()?;
    let composer = super::components::Composer::default();
    let inventory = composer.inventory()?;
    let session = composer.session(&inventory, options.plugin_registry)?;
    let (objects, source_binding) = enumerate(source, &session, &preparation)?;
    let (traced_objects, normalized) = intake(
        objects,
        identifier,
        decoder,
        &options.normalization,
        &session,
        &preparation,
    )?;
    let normalized_presentable_content = suppress_consumed_content(&normalized);
    let presentation_plan = build_plan(&normalized_presentable_content, policy);
    let mut publication = preparation.account.publication();
    check_source_inputs(&presentation_plan.entries, &mut publication)?;
    let mut output_vfs = materialize_presentation_plan(&presentation_plan, options)?;
    publication.adopt_tree(&mut output_vfs)?;
    publication.check_providers()?;
    preparation.check_sources()?;
    check_intake_bindings(&session, &traced_objects)?;

    Ok(PipelineTrace {
        source_binding,
        native_bindings: Default::default(),
        objects: traced_objects,
        normalized,
        output_vfs,
    })
}

/// Standalone v1 plans allow locators. Within preparation every source request
/// must already have authority, including a request answered with inline bytes.
fn check_source_inputs(entries: &[PlanEntry], publication: &mut Publication<'_>) -> io::Result<()> {
    for entry in entries {
        let artifact = match entry {
            PlanEntry::Directory(dir) => {
                check_source_inputs(&dir.entries, publication)?;
                continue;
            }
            PlanEntry::File(file) => &file.artifact,
            PlanEntry::ArtifactSet(set) => &set.artifact,
        };
        if let PlannedArtifactKind::SourceBacked(source) = &artifact.kind {
            for input in &source.inputs {
                let original = input.original.as_ref().ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "source request has no admitted content binding",
                    )
                })?;
                publication.check_input(original, input.size)?;
            }
        }
    }
    Ok(())
}

fn materialize_presentation_plan(
    plan: &PresentationPlan,
    options: &PipelineOptions<'_>,
) -> Result<VfsDirectory, io::Error> {
    match options.plugin_registry {
        Some(plugin_registry) => materialize_plan_with_plugins(plan, plugin_registry),
        None => materialize_plan(plan),
    }
}

fn suppress_consumed_content(all_content: &[NormalizedContent]) -> Vec<NormalizedContent> {
    let consumed_sources: HashSet<_> = all_content
        .iter()
        .flat_map(|content| content.consumed_sources().iter().cloned())
        .collect();

    all_content
        .iter()
        .filter(|content| !consumed_sources.contains(content.source()))
        .cloned()
        .collect()
}

fn enumerate(
    source: &dyn InputSource,
    session: &crate::native::Session<'_>,
    preparation: &std::sync::Arc<Preparation>,
) -> io::Result<(Vec<SourceObject>, Option<crate::native::Binding>)> {
    if let Some((path, contract)) = source.container() {
        let (objects, binding) = crate::core::source_resolver::namespace::container::enumerate(
            path,
            contract.clone(),
            session,
            Some(preparation),
        )?;
        Ok((objects, Some(binding)))
    } else if let Some(path) = source.filesystem_path() {
        let (objects, binding) = crate::core::source_resolver::namespace::filesystem::enumerate(
            path,
            source.kind() == crate::input::source::InputSourceKind::Directory,
            session,
            Some(preparation),
        )?;
        Ok((objects, Some(binding)))
    } else {
        Ok((source.enumerate()?, None))
    }
}

fn check_intake_bindings(
    session: &crate::native::Session<'_>,
    objects: &[TracedObject],
) -> io::Result<()> {
    let mut checked = HashSet::new();
    for object in objects {
        let decoder = match &object.decoder_binding {
            Some(DecoderBinding::Native(binding)) => Some(binding.as_ref()),
            _ => None,
        };
        for binding in object.recognition.bindings.iter().chain(decoder) {
            if checked.insert(binding.generation) {
                let identity = &object.recognition.identified.identity;
                session.check_binding(binding).map_err(|e| {
                    io::Error::new(
                        e.kind(),
                        format!("intake for {}@{}: {e}", identity.id, identity.major),
                    )
                })?;
            }
        }
    }
    Ok(())
}

fn intake(
    mut objects: Vec<SourceObject>,
    identifier: &dyn InputIdentifier,
    decoder: &dyn IntakeDecoder,
    normalization: &NormalizationOptions,
    session: &crate::native::Session<'_>,
    preparation: &std::sync::Arc<Preparation>,
) -> io::Result<(Vec<TracedObject>, Vec<NormalizedContent>)> {
    for object in &mut objects {
        preparation.admit(object)?;
    }
    let mut traced_objects = Vec::new();
    let mut all_decoded_content = Vec::new();

    for object in objects {
        let recognition = identifier.identify(session, &object)?;
        let identity = InputIdentity::from_contract(&recognition.identified.identity);
        let outcome = decoder.decode(session, &object, &recognition)?;
        let supported = outcome.binding.is_some();
        let decoded = outcome.decoded;
        all_decoded_content.extend(decoded.iter().cloned());

        traced_objects.push(TracedObject {
            object,
            identity,
            recognition,
            decoder_binding: outcome.binding,
            admission: outcome.admission,
            supported,
            decoded,
        });
    }

    let normalized = normalize_decoded_content(all_decoded_content, normalization);
    Ok((traced_objects, normalized))
}

/// Caller supplies discovery and local preferences independently of the portable document.
/// Resolution evidence remains available to the caller on preparation failure.
pub struct NativePresentation<'a, 'inventory> {
    pub spec: &'a crate::output::v2::PresentationSpec,
    pub session: &'a crate::native::Session<'inventory>,
    pub policy: &'a dyn Fn(&crate::output::v2::Occurrence) -> crate::native::resolution::Policy,
}

pub fn run_pipeline_v2(
    source: &dyn InputSource,
    identifier: &dyn InputIdentifier,
    decoder: &dyn IntakeDecoder,
    normalization: &NormalizationOptions,
    policy: &PolicySet,
    presentation: NativePresentation<'_, '_>,
    reports: &mut Vec<crate::native::resolution::Resolution>,
) -> io::Result<PipelineTrace> {
    let preparation = Preparation::new()?;
    let (objects, source_binding) = enumerate(source, presentation.session, &preparation)?;
    let (objects, normalized) = intake(
        objects,
        identifier,
        decoder,
        normalization,
        presentation.session,
        &preparation,
    )?;
    let plan = crate::output::v2::PresentationPlan::compile(
        presentation.spec,
        &suppress_consumed_content(&normalized),
        presentation.session.catalogue(),
        policy,
    )?;
    let mut publication = preparation.account.publication();
    let first_report = reports.len();
    let output_vfs = plan.materialize(
        presentation.session,
        &presentation.policy,
        &preparation.account,
        &mut publication,
        reports,
    )?;
    publication.check_providers()?;
    preparation.check_sources()?;
    check_intake_bindings(presentation.session, &objects)?;
    crate::native::Cancellation::check_current()?;
    Ok(PipelineTrace {
        source_binding,
        objects,
        normalized,
        native_bindings: plan
            .occurrences()
            .iter()
            .zip(&reports[first_report..])
            .filter_map(|(occ, report)| match &report.outcome {
                crate::native::resolution::Outcome::Bound(binding) => {
                    Some((occ.primary_path(), binding.clone()))
                }
                _ => None,
            })
            .collect(),
        output_vfs,
    })
}
