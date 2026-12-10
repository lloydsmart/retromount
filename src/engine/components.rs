//! Compose local discovery, intake and provider policy once for a preparation.
use super::{
    bootstrap::load_presentation,
    pipeline::{run_pipeline_v2, NativePresentation, PipelineTrace},
};
use crate::{
    core::{
        content::{DiscMedia, Platform},
        normalizer::NormalizationOptions,
    },
    input::{
        chd_disc_decoder::ChdDiscDecoder,
        cue_disc_decoder::CueDiscDecoder,
        decoder_registry::DecoderRegistry,
        intake::{InputIdentifier, IntakeDecoder, NativeIdentifier, TypedDecoder},
        iso_disc_decoder::IsoDiscDecoder,
        source::InputSource,
    },
    native::{
        catalogue::{Catalogue, IntakeContext},
        resolution::Policy,
        Budget, Discovery, Inventory, Session,
    },
    output::{
        plugin_registry::PluginRegistry,
        v2::{adapters::adapters, PresentationSpec},
    },
    policy::PolicySet,
    RetromountError,
};
use retromount_protocol::native::contracts::*;
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::PathBuf,
};

pub struct PipelineComponents {
    pub identifier: Box<dyn InputIdentifier>,
    pub decoder: Box<dyn IntakeDecoder>,
    pub presentation: PresentationSpec,
    pub normalization: NormalizationOptions,
    pub policy: PolicySet,
}

#[derive(Default, Debug, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProviderPolicy {
    pub enabled: BTreeMap<String, bool>,
    pub preferred: BTreeMap<String, String>,
    pub preferred_decoders: BTreeMap<String, String>,
    pub decoder_pins: BTreeMap<String, String>,
    pub preferred_container: Option<String>,
    pub container_pin: Option<String>,
    pub preferred_source: Option<String>,
    pub source_pin: Option<String>,
    pub pins: BTreeMap<String, String>,
}

impl ProviderPolicy {
    fn by_contract(
        &self,
        catalogue: &Catalogue,
    ) -> io::Result<BTreeMap<Contract<RepresentationId>, Policy>> {
        let mut policies = BTreeMap::new();
        for (entries, pin) in [(&self.preferred, false), (&self.pins, true)] {
            for (reference, target) in entries {
                let key = key(reference)?;
                catalogue
                    .representations
                    .require(&key, "provider policy representation")?;
                let policy: &mut Policy = policies.entry(key).or_default();
                let slot = if pin {
                    &mut policy.pin
                } else {
                    &mut policy.preferred_provider
                };
                if slot.replace(target.clone()).is_some() {
                    return Err(io::Error::other(format!(
                        "duplicate provider policy for {reference}"
                    )));
                }
            }
        }
        Ok(policies)
    }
}

#[derive(Default)]
pub struct Composer {
    /// Directory for relative document paths in the selected configuration.
    pub document_base: PathBuf,
    pub discovery: Discovery,
    pub context: IntakeContext,
    pub providers: ProviderPolicy,
    pub policy: PolicySet,
    pub budget: Budget,
}

pub fn key<I: std::str::FromStr<Err = String>>(value: &str) -> io::Result<Contract<I>> {
    let (name, major) = value.split_once('@').map_or((value, "1"), |(s, n)| (s, n));
    let id = if name.contains('.') {
        name.to_owned()
    } else {
        format!("retromount.{name}")
    };
    Ok(Contract {
        id: id.parse().map_err(io::Error::other)?,
        major: major.parse().map_err(io::Error::other)?,
    })
}
impl Composer {
    pub fn inventory(&self) -> io::Result<Inventory> {
        let mut discovery = self.discovery.clone();
        for (id, enabled) in &self.providers.enabled {
            if !enabled {
                discovery.disabled.insert(id.clone());
            } else {
                discovery.enabled.insert(id.clone());
            }
        }
        let inventory = discovery.scan()?;
        inventory.check_roots()?;
        Ok(inventory)
    }

    pub fn prepare(
        &self,
        source: &dyn InputSource,
        reference: &str,
        plugins: Option<&PluginRegistry>,
    ) -> io::Result<PipelineTrace> {
        let inventory = self.inventory()?;
        let components = self.components(inventory.catalogue(), reference)?;
        let policies = self.providers.by_contract(inventory.catalogue())?;
        let session = self.session(&inventory, plugins)?;
        run_pipeline_v2(
            source,
            components.identifier.as_ref(),
            components.decoder.as_ref(),
            &components.normalization,
            &self.policy,
            NativePresentation {
                spec: &components.presentation,
                session: &session,
                policy: &|occ| policies.get(occ.contract()).cloned().unwrap_or_default(),
            },
            &mut vec![],
        )
    }

    pub(crate) fn session<'a>(
        &self,
        inventory: &'a Inventory,
        plugins: Option<&PluginRegistry>,
    ) -> io::Result<Session<'a>> {
        let mut session = Session::with_budget(inventory, self.budget);
        session.source_policy.preferred_provider = self.providers.preferred_source.clone();
        session.container_policy.pin = self.providers.container_pin.clone();
        session.container_policy.preferred_provider = self.providers.preferred_container.clone();
        session.source_policy.pin = self.providers.source_pin.clone();
        for (policies, strict) in [
            (&self.providers.preferred_decoders, false),
            (&self.providers.decoder_pins, true),
        ] {
            for (format, value) in policies {
                let format = key(format)?;
                inventory
                    .catalogue()
                    .inputs
                    .require(&format, "decoder policy input")?;
                let policy = session.decoder_policies.entry(format).or_default();
                let slot = if strict {
                    &mut policy.pin
                } else {
                    &mut policy.preferred_provider
                };
                if slot.replace(value.clone()).is_some() {
                    return Err(io::Error::other("duplicate decoder policy"));
                }
            }
        }
        session.adapters = adapters(plugins)?;
        for adapter in &mut session.adapters {
            adapter.enabled = self.providers.enabled.get(&adapter.provider) != Some(&false)
                && !self.discovery.disabled.contains(&adapter.provider);
            if adapter.enabled
                && inventory.entries().iter().any(|e| {
                    e.status == crate::native::Status::Eligible
                        && e.descriptor
                            .as_ref()
                            .is_some_and(|d| d.provider.id == adapter.provider)
                })
            {
                return Err(io::Error::other(format!(
                    "duplicate active provider {} in installed bundles and IPC v1 adapters",
                    adapter.provider
                )));
            }
        }
        let mut ids = BTreeSet::new();
        if session
            .adapters
            .iter()
            .any(|a| !ids.insert(&a.operation.id))
        {
            return Err(io::Error::other("duplicate IPC v1 operation identity"));
        }
        Ok(session)
    }

    fn components(&self, catalogue: &Catalogue, reference: &str) -> io::Result<PipelineComponents> {
        let presentation = load_presentation(catalogue, reference, &self.document_base)?;
        presentation.check_catalogue(catalogue)?;
        let profile_key = &presentation.intake;
        let profile = catalogue.profiles.get(profile_key).map_err(|e| {
            io::Error::other(format!(
                "{e:?} intake profile {}@{}; install the required catalogue",
                profile_key.id, profile_key.major
            ))
        })?;
        let d = &profile.defaults;
        let r = &profile.requires;
        let platform = context_value("platform", &self.context.platform, &d.platform, &r.platform)?;
        let media = context_value("media", &self.context.media, &d.media, &r.media)?;
        let input = context_value(
            "input format",
            &self.context.input_format,
            &d.input_format,
            &r.input_format,
        )?;
        let platform_hint = platform
            .map(|p| {
                catalogue
                    .platforms
                    .get(&p)
                    .map_err(|e| io::Error::other(format!("{e:?} platform {p:?}")))?;
                Ok::<_, io::Error>(
                    [
                        Platform::Ps1,
                        Platform::Ps2,
                        Platform::Snes,
                        Platform::Nes,
                        Platform::Megadrive,
                        Platform::Unknown,
                    ]
                    .into_iter()
                    .find(|v| v.catalogue_key() == p)
                    .unwrap_or(Platform::Catalogue(p)),
                )
            })
            .transpose()?;
        for format in &profile.formats {
            catalogue.inputs.require(format, "intake profile format")?;
        }
        if let Some(format) = &input {
            if !profile.formats.contains(format) {
                return Err(io::Error::other(format!(
                    "input context {format:?} outside intake profile {}",
                    profile.contract.id
                )));
            }
            if format == &key("iso")? && media.is_none() {
                return Err(io::Error::other(
                    "cooked ISO input context requires explicit media",
                ));
            }
        }
        let mut decoder = DecoderRegistry::new();
        decoder.register(ChdDiscDecoder::new());
        decoder.register(CueDiscDecoder::with_logical_projection(
            profile.require_cue_logical_projection,
        ));
        if let Some(media) = media {
            decoder.register(IsoDiscDecoder::new(media));
        }
        Ok(PipelineComponents {
            identifier: Box::new(NativeIdentifier(input)),
            decoder: Box::new(TypedDecoder {
                formats: profile.formats.clone(),
                optical: decoder,
            }),
            presentation,
            normalization: NormalizationOptions { platform_hint },
            policy: Default::default(),
        })
    }
}

fn context_value<T: Clone + PartialEq + std::fmt::Debug>(
    field: &str,
    explicit: &Option<T>,
    default: &Option<T>,
    required: &Option<T>,
) -> io::Result<Option<T>> {
    let value = explicit.as_ref().or(default.as_ref()).or(required.as_ref());
    if required.is_some() && required.as_ref() != value {
        return Err(io::Error::other(format!(
            "{field} context {value:?} conflicts with intake requirement {required:?}"
        )));
    }
    Ok(value.cloned())
}
pub fn default_pipeline_components() -> Result<PipelineComponents, RetromountError> {
    pipeline_components("grouped")
}
pub fn pipeline_components(reference: &str) -> Result<PipelineComponents, RetromountError> {
    pipeline_components_with_media(reference, None)
}
pub fn pipeline_components_with_media(
    reference: &str,
    media: Option<DiscMedia>,
) -> Result<PipelineComponents, RetromountError> {
    let composer = Composer {
        context: IntakeContext {
            media,
            ..Default::default()
        },
        ..Default::default()
    };
    Ok(composer.components(composer.inventory()?.catalogue(), reference)?)
}
pub use pipeline_components as pipeline_components_for_presentation;
