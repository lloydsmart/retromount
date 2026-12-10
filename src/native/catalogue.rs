//! Local contract data. Only explicit provider roots can introduce executables.
use retromount_protocol::native::contracts::*;
use retromount_protocol::native::intake::BasicKind;
use retromount_protocol::native::MAX_CONTROL_BYTES;
use serde::{de::DeserializeOwned, Deserialize, Serialize, Serializer};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use super::discovery::Root;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Representation {
    pub semantic_major: std::num::NonZeroU16,
    pub schema_version: u16,
    pub contract: Contract<RepresentationId>,
    pub shapes: BTreeSet<Shape>,
    pub primary_role: String,
    /// The primary file retains the single canonical content extent.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub primary_is_input: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub member_roles: BTreeMap<String, MemberRole>,
    /// Preferred suffix first. Unlike shape and guarantee sets, order matters.
    pub suffixes: Vec<String>,
    pub inputs: BTreeSet<View>,
    #[serde(default)]
    pub guarantees: BTreeSet<Guarantee>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MemberRole {
    pub min: u8,
    pub max: u8,
    pub referenced_by_primary: bool,
    /// Members with this role partition the sole canonical byte input.
    #[serde(default)]
    pub partitions_input: bool,
    /// The member must retain one whole offered extent of the declared kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub complete_extent: Option<CompleteExtent>,
    /// Largest representable track-relative index or declared pregap, in sectors.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_track_time_sectors: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suffix: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub same_stem: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompleteExtent {
    Track,
    Sbi,
}

impl CompleteExtent {
    pub(super) fn matches(self, role: &retromount_protocol::native::artifact::ExtentRole) -> bool {
        use retromount_protocol::native::artifact::ExtentRole;
        matches!(
            (self, role),
            (Self::Track, ExtentRole::Track { .. }) | (Self::Sbi, ExtentRole::Sbi {})
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Identity<I> {
    pub schema_version: u16,
    pub contract: Contract<I>,
    pub name: String,
}

/// The optical reply protocol an identified input requires. A cooked disc
/// takes its media from the intake context, while structured discs describe it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpticalProduct {
    CookedDisc,
    DecodedCd,
    DecodedChd,
}

impl OpticalProduct {
    pub(super) fn from_view(view: &View) -> Option<Self> {
        match view {
            View::CookedDisc { .. } => Some(Self::CookedDisc),
            View::DecodedCd {} => Some(Self::DecodedCd),
            View::DecodedChd {} => Some(Self::DecodedChd),
            _ => None,
        }
    }
}

/// A null default requests an optical operation for the established identity.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InputDefinition {
    pub schema_version: u16,
    pub contract: Contract<InputFormatId>,
    pub name: String,
    #[serde(default = "default_basic_product")]
    pub default_product: Option<BasicKind>,
    #[serde(default)]
    pub alternate_products: BTreeSet<BasicKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub optical_product: Option<OpticalProduct>,
}

fn default_basic_product() -> Option<BasicKind> {
    Some(BasicKind::Bytes)
}

impl InputDefinition {
    pub(crate) fn allows_product(&self, product: Option<BasicKind>) -> bool {
        product == self.default_product
            || product.is_some_and(|p| self.alternate_products.contains(&p))
    }
}

impl Definition for InputDefinition {
    type Id = InputFormatId;
    fn validate(&self) -> Result<&Contract<InputFormatId>, &'static str> {
        if self.name.trim().is_empty() {
            return Err("input definition requires a name");
        }
        if self.optical_product.is_some()
            && (self.default_product.is_some() || !self.alternate_products.is_empty())
        {
            return Err("optical inputs require a null default and no alternate basic products");
        }
        Ok(&self.contract)
    }
}

/// An installed container may be selected by a case-insensitive filename extension.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ContainerDefinition {
    pub schema_version: u16,
    pub contract: Contract<ContainerId>,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extension: Option<String>,
}

// The legacy ZIP facade and partial-install diagnostic name this standard contract.
pub(crate) static STANDARD_ZIP: std::sync::LazyLock<Contract<ContainerId>> =
    std::sync::LazyLock::new(|| Contract {
        id: "retromount.zip".parse().expect("standard container ID"),
        major: std::num::NonZeroU16::MIN,
    });

impl Definition for ContainerDefinition {
    type Id = ContainerId;
    fn validate(&self) -> Result<&Contract<Self::Id>, &'static str> {
        if self.name.trim().is_empty() {
            return Err("container definition requires a name");
        }
        if self
            .extension
            .as_ref()
            .is_some_and(|e| e.is_empty() || !e.bytes().all(|b| b.is_ascii_alphanumeric()))
        {
            return Err("expected an alphanumeric container extension");
        }
        Ok(&self.contract)
    }
}

use crate::core::content::DiscMedia;
use crate::output::v2::PresentationSpec;

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct IntakeContext {
    pub platform: Option<Contract<PlatformId>>,
    pub input_format: Option<Contract<InputFormatId>>,
    pub media: Option<DiscMedia>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub enum RequiredOpticalView {
    #[serde(rename = "logical_sectors_2048")]
    LogicalSectors2048,
    #[serde(rename = "known_compatible_logical_sectors_2048")]
    KnownCompatibleLogicalSectors2048,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(try_from = "IntakeProfileDefinition")]
pub struct IntakeProfile {
    schema_version: u16,
    pub contract: Contract<IntakeProfileId>,
    pub formats: BTreeSet<Contract<InputFormatId>>,
    pub defaults: IntakeContext,
    pub requires: IntakeContext,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub required_optical_view: Option<RequiredOpticalView>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IntakeProfileDefinition {
    schema_version: u16,
    contract: Contract<IntakeProfileId>,
    formats: BTreeSet<Contract<InputFormatId>>,
    #[serde(default)]
    defaults: IntakeContext,
    #[serde(default)]
    requires: IntakeContext,
    required_optical_view: Option<RequiredOpticalView>,
    require_cue_logical_projection: Option<bool>,
}

impl TryFrom<IntakeProfileDefinition> for IntakeProfile {
    type Error = &'static str;

    fn try_from(raw: IntakeProfileDefinition) -> Result<Self, Self::Error> {
        if raw.required_optical_view.is_some_and(|view| {
            raw.require_cue_logical_projection
                .is_some_and(|legacy| !legacy || view != RequiredOpticalView::LogicalSectors2048)
        }) {
            return Err("required_optical_view conflicts with require_cue_logical_projection");
        }
        Ok(Self {
            schema_version: raw.schema_version,
            contract: raw.contract,
            formats: raw.formats,
            defaults: raw.defaults,
            requires: raw.requires,
            required_optical_view: raw.required_optical_view.or_else(|| {
                raw.require_cue_logical_projection
                    .unwrap_or(false)
                    .then_some(RequiredOpticalView::LogicalSectors2048)
            }),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Alias {
    schema_version: u16,
    pub contract: Contract<String>,
    pub target: Contract<PresentationId>,
}

fn conflicts<T: PartialEq>(default: &Option<T>, requirement: &Option<T>) -> bool {
    default
        .as_ref()
        .zip(requirement.as_ref())
        .is_some_and(|(d, r)| d != r)
}

impl Definition for IntakeProfile {
    type Id = IntakeProfileId;
    fn validate(&self) -> Result<&Contract<Self::Id>, &'static str> {
        if self.formats.is_empty()
            || [&self.defaults.input_format, &self.requires.input_format]
                .into_iter()
                .flatten()
                .any(|f| !self.formats.contains(f))
        {
            return Err(
                "profile needs admitted input formats including its required/default format",
            );
        }
        if conflicts(&self.defaults.platform, &self.requires.platform)
            || conflicts(&self.defaults.media, &self.requires.media)
            || conflicts(&self.defaults.input_format, &self.requires.input_format)
        {
            return Err("intake defaults conflict with requirements");
        }
        Ok(&self.contract)
    }
}
impl Definition for Alias {
    type Id = String;
    fn validate(&self) -> Result<&Contract<Self::Id>, &'static str> {
        if self.contract.major.get() != 1
            || self.contract.id.is_empty()
            || !self
                .contract
                .id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err("expected a short presentation alias at major 1");
        }
        Ok(&self.contract)
    }
}
impl Definition for PresentationSpec {
    type Id = PresentationId;
    fn validate(&self) -> Result<&Contract<Self::Id>, &'static str> {
        self.document
            .as_ref()
            .ok_or("installed presentation needs a document contract")
    }
    fn accepts(path: &Path) -> bool {
        matches!(
            path.extension().and_then(|s| s.to_str()),
            Some("yaml" | "yml" | "json")
        )
    }
    fn parse(bytes: &[u8]) -> io::Result<Self> {
        PresentationSpec::parse(std::str::from_utf8(bytes).map_err(io::Error::other)?)
    }
}

trait Definition: DeserializeOwned + Eq {
    type Id: Clone + Ord;
    fn accepts(path: &Path) -> bool {
        path.extension().is_some_and(|e| e == "json")
    }
    fn parse(bytes: &[u8]) -> io::Result<Self> {
        #[derive(Deserialize)]
        struct Header {
            schema_version: u16,
        }
        let header: Header = serde_json::from_slice(bytes)?;
        if header.schema_version != 1 {
            return Err(io::Error::other(format!(
                "unsupported definition schema {}",
                header.schema_version
            )));
        }
        Ok(serde_json::from_slice(bytes)?)
    }
    fn validate(&self) -> Result<&Contract<Self::Id>, &'static str>;
}

impl Representation {
    pub(super) fn complete_extent_set(&self) -> bool {
        self.primary_is_input && self.shapes.contains(&Shape::AtomicSet)
            || self
                .member_roles
                .values()
                .any(|r| r.complete_extent.is_some())
    }
    // A complete logical-sector primary preserves efficient sector addressing.
    // Original byte files can also be published from replayable sources.
    pub(super) fn minimum_backing_access(&self) -> crate::core::content_broker::Access {
        use crate::core::content_broker::Access;
        if self.primary_is_input && matches!(self.inputs.first(), Some(View::LogicalSectors { .. }))
        {
            Access::RandomAccess
        } else {
            Access::Replay
        }
    }
}

impl Definition for Representation {
    type Id = RepresentationId;
    fn validate(&self) -> Result<&Contract<Self::Id>, &'static str> {
        if self.semantic_major.get() != SEMANTIC_MAJOR {
            return Err("unsupported canonical semantic major");
        }
        if self.shapes.is_empty() || self.inputs.is_empty() {
            return Err("representation needs at least one shape and input view");
        }
        if self
            .inputs
            .iter()
            .any(|v| !v.is_content() && !matches!(v, View::OrderedPrimaries {}))
        {
            return Err("expected a canonical encoder input view");
        }
        if self.primary_is_input {
            let shape = match self.inputs.first() {
                Some(View::Bytes {} | View::LogicalSectors { .. }) => Shape::File,
                Some(View::NativeChd {}) => Shape::AtomicSet,
                _ => return Err("complete primary requires a canonical content extent"),
            };
            if self.inputs.len() != 1 || self.shapes != BTreeSet::from([shape]) {
                return Err("invalid input or shape for a complete primary");
            }
        }
        if self.primary_role.is_empty()
            || !self
                .primary_role
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err("invalid primary role");
        }
        if self.complete_extent_set() {
            let sources: BTreeSet<_> = self
                .member_roles
                .values()
                .filter_map(|r| r.complete_extent)
                .collect();
            if self.shapes != BTreeSet::from([Shape::AtomicSet])
                || (!self.primary_is_input && self.inputs != BTreeSet::from([View::CdTracks {}]))
                || (self.primary_is_input && sources.contains(&CompleteExtent::Track))
                || self.member_roles.len() != sources.len()
                || self.member_roles.values().any(|r| r.partitions_input)
            {
                return Err(
                    "complete extent roles require distinct sources available in the set view",
                );
            }
        }
        if self.member_roles.iter().any(|(role, r)| {
            role == &self.primary_role
                || role.is_empty()
                || !role
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                || (r.partitions_input
                    && (self.inputs != BTreeSet::from([View::Bytes {}])
                        || !r.referenced_by_primary))
                || (r.max_track_time_sectors.is_some()
                    && r.complete_extent != Some(CompleteExtent::Track))
                || (r.same_stem && r.suffix.is_none())
                || r.suffix
                    .as_ref()
                    .is_some_and(|s| s.is_empty() || !s.bytes().all(|b| b.is_ascii_alphanumeric()))
                || r.min > r.max
                || r.max == 0
        }) {
            return Err("invalid secondary member role or cardinality");
        }
        if !self.member_roles.is_empty()
            && (!self.shapes.contains(&Shape::AtomicSet)
                || self
                    .member_roles
                    .values()
                    .map(|r| usize::from(r.min))
                    .sum::<usize>()
                    >= retromount_protocol::native::artifact::MAX_MEMBERS)
        {
            return Err("required secondary roles exceed supported set shape or member bound");
        }
        if self.suffixes.is_empty()
            || self
                .suffixes
                .iter()
                .any(|s| s.is_empty() || !s.bytes().all(|b| b.is_ascii_alphanumeric()))
            || self.suffixes.iter().collect::<BTreeSet<_>>().len() != self.suffixes.len()
        {
            return Err("expected distinct, nonempty alphanumeric naming suffixes");
        }
        Ok(&self.contract)
    }
}

impl<I: Clone + Ord + DeserializeOwned> Definition for Identity<I> {
    type Id = I;
    fn validate(&self) -> Result<&Contract<I>, &'static str> {
        if self.name.trim().is_empty() {
            return Err("identity definition requires a name");
        }
        Ok(&self.contract)
    }
}

#[derive(Debug, Serialize)]
pub struct Variant<D> {
    pub definition: D,
    pub origins: BTreeSet<PathBuf>,
}

#[derive(Debug)]
pub struct Record<D> {
    pub variants: Vec<Variant<D>>,
}

impl<D: Serialize> Serialize for Record<D> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut record = serializer.serialize_struct("Record", 2)?;
        let status = if self.variants.len() == 1 {
            "available"
        } else {
            "conflict"
        };
        record.serialize_field("status", status)?;
        record.serialize_field("variants", &self.variants)?;
        record.end()
    }
}

#[derive(Debug)]
pub struct Definitions<I, D>(BTreeMap<Contract<I>, Record<D>>);

impl<I, D> Default for Definitions<I, D> {
    fn default() -> Self {
        Self(BTreeMap::new())
    }
}

impl<I, D: Serialize> Serialize for Definitions<I, D> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.values())
    }
}

impl<I: Ord, D> Definitions<I, D> {
    pub fn get(&self, key: &Contract<I>) -> Result<&D, DefinitionError> {
        match self.0.get(key).map(|record| record.variants.as_slice()) {
            Some([variant]) => Ok(&variant.definition),
            Some(_) => Err(DefinitionError::Conflict),
            None => Err(DefinitionError::Missing),
        }
    }
    fn check_references(
        &self,
        errors: &mut BTreeMap<PathBuf, String>,
        check: impl Fn(&D) -> io::Result<()>,
    ) {
        for variant in self.0.values().flat_map(|r| &r.variants) {
            if let Err(e) = check(&variant.definition) {
                for path in &variant.origins {
                    errors.insert(path.clone(), e.to_string());
                }
            }
        }
    }
    pub(crate) fn require(&self, key: &Contract<I>, kind: &str) -> io::Result<&D>
    where
        I: std::fmt::Display,
    {
        self.get(key).map_err(|e| {
            let origins = self
                .0
                .get(key)
                .into_iter()
                .flat_map(|r| &r.variants)
                .flat_map(|v| &v.origins)
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>();
            io::Error::other(format!(
                "{e:?} {kind} {}@{}{}",
                key.id,
                key.major,
                if origins.is_empty() {
                    String::new()
                } else {
                    format!(" at {}", origins.join(", "))
                }
            ))
        })
    }
    fn has_conflicts(&self) -> bool {
        self.0.values().any(|r| r.variants.len() > 1)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum DefinitionError {
    Missing,
    Conflict,
}

#[derive(Debug, Default, Serialize)]
pub struct Catalogue {
    pub(super) roots: Vec<Root>,
    pub representations: Definitions<RepresentationId, Representation>,
    pub containers: Definitions<ContainerId, ContainerDefinition>,
    pub inputs: Definitions<InputFormatId, InputDefinition>,
    pub platforms: Definitions<PlatformId, Identity<PlatformId>>,
    pub presentations: Definitions<PresentationId, PresentationSpec>,
    pub profiles: Definitions<IntakeProfileId, IntakeProfile>,
    pub aliases: Definitions<String, Alias>,
    pub diagnostics: BTreeMap<PathBuf, String>,
}

fn read_definition<D: Definition>(path: &Path) -> io::Result<D> {
    if !path.symlink_metadata()?.is_file() || path.canonicalize()? != path {
        return Err(io::Error::other("expected a regular local definition file"));
    }
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_CONTROL_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_CONTROL_BYTES {
        return Err(io::Error::other("definition exceeds size limit"));
    }
    D::parse(&bytes)
}

fn load<D: Definition>(
    dir: PathBuf,
    definitions: &mut Definitions<D::Id, D>,
    errors: &mut BTreeMap<PathBuf, String>,
) -> io::Result<()> {
    match dir.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Ok(m) if !m.is_dir() || dir.canonicalize()? != dir => {
            return Err(io::Error::other("expected local catalogue directory"))
        }
        other => {
            other?;
        }
    }
    let mut files = Vec::new();
    for entry in fs::read_dir(&dir)? {
        let path = entry?.path();
        if D::accepts(&path) {
            files.push(path);
            if files.len() > 1024 {
                return Err(io::Error::other("more than 1024 definitions in directory"));
            }
        }
    }
    files.sort();
    for path in files {
        let result = read_definition::<D>(&path).and_then(|definition| {
            let key = definition.validate().map_err(io::Error::other)?.clone();
            let record = definitions.0.entry(key).or_insert_with(|| Record {
                variants: Vec::new(),
            });
            if let Some(v) = record
                .variants
                .iter_mut()
                .find(|v| v.definition == definition)
            {
                v.origins.insert(path.clone());
            } else {
                record.variants.push(Variant {
                    definition,
                    origins: BTreeSet::from([path.clone()]),
                });
            }
            Ok(())
        });
        if let Err(e) = result {
            errors.insert(path, e.to_string());
        }
    }
    Ok(())
}

impl Catalogue {
    pub(super) fn scan(roots: BTreeMap<PathBuf, bool>) -> Self {
        let mut catalogue = Self::default();
        let mut seen = BTreeSet::new();
        for (path, explicit) in roots {
            let root = Root::search(path, explicit, &mut seen, |base| {
                // Check the root itself even when all optional domains are absent.
                fs::read_dir(base)?;
                for (domain, result) in [
                    (
                        "representations",
                        load(
                            base.join("representations"),
                            &mut catalogue.representations,
                            &mut catalogue.diagnostics,
                        ),
                    ),
                    (
                        "intake-profiles",
                        load(
                            base.join("intake-profiles"),
                            &mut catalogue.profiles,
                            &mut catalogue.diagnostics,
                        ),
                    ),
                    (
                        "presentations",
                        load(
                            base.join("presentations"),
                            &mut catalogue.presentations,
                            &mut catalogue.diagnostics,
                        ),
                    ),
                    (
                        "aliases",
                        load(
                            base.join("aliases"),
                            &mut catalogue.aliases,
                            &mut catalogue.diagnostics,
                        ),
                    ),
                    (
                        "inputs",
                        load(
                            base.join("inputs"),
                            &mut catalogue.inputs,
                            &mut catalogue.diagnostics,
                        ),
                    ),
                    (
                        "containers",
                        load(
                            base.join("containers"),
                            &mut catalogue.containers,
                            &mut catalogue.diagnostics,
                        ),
                    ),
                    (
                        "platforms",
                        load(
                            base.join("platforms"),
                            &mut catalogue.platforms,
                            &mut catalogue.diagnostics,
                        ),
                    ),
                ] {
                    if let Err(e) = result {
                        catalogue
                            .diagnostics
                            .insert(base.join(domain), e.to_string());
                    }
                }
                Ok(())
            });
            catalogue.roots.push(root);
        }
        let mut errors = BTreeMap::new();
        catalogue
            .presentations
            .check_references(&mut errors, |doc| {
                catalogue.profiles.require(&doc.intake, "intake profile")?;
                doc.check_catalogue(&catalogue)
            });
        catalogue.aliases.check_references(&mut errors, |alias| {
            catalogue
                .presentations
                .require(&alias.target, "presentation")
                .map(|_| ())
        });
        catalogue.profiles.check_references(&mut errors, |profile| {
            for format in &profile.formats {
                catalogue.inputs.require(format, "input format")?;
            }
            for platform in [&profile.defaults.platform, &profile.requires.platform]
                .into_iter()
                .flatten()
            {
                catalogue.platforms.require(platform, "platform")?;
            }
            Ok(())
        });
        catalogue.diagnostics.extend(errors);
        catalogue
    }

    pub(crate) fn container_for_extension(
        &self,
        extension: &str,
    ) -> io::Result<Option<&Contract<ContainerId>>> {
        let mut matches = Vec::new();
        for (key, record) in &self.containers.0 {
            if record.variants.iter().any(|v| {
                v.definition
                    .extension
                    .as_deref()
                    .is_some_and(|e| e.eq_ignore_ascii_case(extension))
            }) {
                self.containers.require(key, "container")?;
                matches.push(key);
            }
        }
        match matches.as_slice() {
            [one] => Ok(Some(one)),
            [] => {
                if extension.eq_ignore_ascii_case("zip") {
                    if let Err(reason) = self.containers.get(&STANDARD_ZIP) {
                        return Err(io::Error::other(format!("required container {}@{}: Definition({reason:?}); install the standard container definition", STANDARD_ZIP.id, STANDARD_ZIP.major)));
                    }
                }
                Ok(None)
            }
            many => Err(io::Error::other(format!(
                "ambiguous container extension .{extension}: {}",
                many.iter()
                    .map(|k| format!("{}@{}", k.id, k.major))
                    .collect::<Vec<_>>()
                    .join(", ")
            ))),
        }
    }

    pub(crate) fn has_document(&self, reference: &str) -> bool {
        reference.parse::<PresentationId>().is_ok_and(|id| {
            self.presentations.0.contains_key(&Contract {
                id,
                major: std::num::NonZeroU16::MIN,
            })
        })
    }

    pub fn presentation(&self, reference: &str) -> io::Result<PresentationSpec> {
        let key = if let Ok(id) = reference
            .split('@')
            .next()
            .unwrap_or(reference)
            .parse::<PresentationId>()
        {
            let major = reference
                .split_once('@')
                .map_or(Ok(std::num::NonZeroU16::MIN), |(_, n)| n.parse())
                .map_err(io::Error::other)?;
            Contract { id, major }
        } else {
            let key = Contract {
                id: reference.to_string(),
                major: std::num::NonZeroU16::MIN,
            };
            let record = self.aliases.0.get(&key).ok_or_else(|| io::Error::other(format!(
                "missing presentation alias {reference:?} in catalogue roots {:?}; install the standard catalogue or supply --catalogue-root",self.roots)))?;
            match record.variants.as_slice() {
                [one] => one.definition.target.clone(),
                many => {
                    return Err(io::Error::other(format!(
                        "ambiguous presentation alias {reference}: {}",
                        many.iter()
                            .map(|v| format!(
                                "{}@{}",
                                v.definition.target.id, v.definition.target.major
                            ))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )))
                }
            }
        };
        self.presentations
            .require(&key, "presentation")
            .cloned()
            .map_err(|reason| {
                io::Error::other(format!(
                    "{reason}; catalogue diagnostics: {:?}",
                    self.diagnostics
                ))
            })
    }

    pub fn has_errors(&self) -> bool {
        self.roots.iter().any(Root::failed)
            || !self.diagnostics.is_empty()
            || self.representations.has_conflicts()
            || self.presentations.has_conflicts()
            || self.profiles.has_conflicts()
            || self.aliases.has_conflicts()
            || self.inputs.has_conflicts()
            || self.platforms.has_conflicts()
            || self.containers.has_conflicts()
    }

    pub(super) fn check(&self, sig: &Signature) -> Result<(), String> {
        if sig.semantic_major.get() != SEMANTIC_MAJOR {
            return Err(format!(
                "unsupported canonical semantic major {}",
                sig.semantic_major
            ));
        }
        let check_view = |view: &View| {
            if let View::Archive { contract } = view {
                self.containers
                    .get(contract)
                    .map_err(|e| format!("{e:?} container {contract:?}"))?;
            }
            if let View::Identified { format } = view {
                self.inputs
                    .get(format)
                    .map_err(|e| format!("{e:?} input definition {format:?}"))?;
            }
            Ok(())
        };
        check_view(&sig.input)?;
        match &sig.output {
            Product::Semantic { view } => check_view(view),
            Product::Representation { contract, shape } => {
                let def = self
                    .representations
                    .get(contract)
                    .map_err(|e| format!("{e:?} representation definition {contract:?}"))?;
                if !def.shapes.contains(shape)
                    || !def.inputs.contains(&sig.input)
                    || !def.guarantees.is_subset(&sig.guarantees)
                {
                    return Err(format!(
                        "signature violates representation definition {contract:?}"
                    ));
                }
                Ok(())
            }
        }
    }
}
