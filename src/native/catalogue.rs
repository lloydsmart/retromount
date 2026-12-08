//! Local contract data. Only explicit provider roots can introduce executables.
use retromount_protocol::native::contracts::*;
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
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Identity<I> {
    pub schema_version: u16,
    pub contract: Contract<I>,
    pub name: String,
}

trait Definition: DeserializeOwned + Eq {
    type Id: Clone + Ord;
    fn validate(&self) -> Result<&Contract<Self::Id>, &'static str>;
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
        if self.primary_role.is_empty()
            || !self
                .primary_role
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err("invalid primary role");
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
    roots: Vec<Root>,
    pub representations: Definitions<RepresentationId, Representation>,
    pub containers: Definitions<ContainerId, Identity<ContainerId>>,
    pub inputs: Definitions<InputFormatId, Identity<InputFormatId>>,
    pub platforms: Definitions<PlatformId, Identity<PlatformId>>,
    pub diagnostics: BTreeMap<PathBuf, String>,
}

fn read_definition<D: Definition>(path: &Path) -> io::Result<D> {
    #[derive(Deserialize)]
    struct Header {
        schema_version: u16,
    }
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
    let header: Header = serde_json::from_slice(&bytes)?;
    if header.schema_version != 1 {
        return Err(io::Error::other(format!(
            "unsupported definition schema {}",
            header.schema_version
        )));
    }
    Ok(serde_json::from_slice(&bytes)?)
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
        if path.extension().is_some_and(|e| e == "json") {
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
                // Check the root itself even when all four optional domains are absent.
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
        catalogue
    }

    pub fn has_errors(&self) -> bool {
        self.roots.iter().any(Root::failed)
            || !self.diagnostics.is_empty()
            || self.representations.has_conflicts()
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
