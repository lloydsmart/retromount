use std::collections::{hash_map::Entry, HashMap, HashSet};
use std::io;

use crate::output::encode::MaterializationContext;
use crate::output::plan::{ArtifactId, GeneratedArtifact, PlanEntry, PlannedArtifactKind};

pub(crate) fn valid_component(name: &str) -> bool {
    !matches!(name, "" | "." | "..") && !name.contains(['/', '\\', '\0'])
}

/// Each path ends in a file, including the reserved primary of a set.
#[derive(Default)]
pub(super) struct Namespace {
    paths: HashMap<ArtifactId, Vec<String>>,
}

impl Namespace {
    pub(super) fn validate(entries: &[PlanEntry]) -> io::Result<Self> {
        let mut namespace = Self::default();
        let mut references = Vec::new();
        namespace.index(entries, &[], &mut references)?;
        for (referrer, target) in references {
            if !namespace.paths.contains_key(target) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "artifact '{}' at {:?} references unknown artifact '{}'",
                        referrer.0,
                        namespace.paths[referrer].join("/"),
                        target.0
                    ),
                ));
            }
        }
        Ok(namespace)
    }

    fn index<'a>(
        &mut self,
        entries: &'a [PlanEntry],
        parent: &[String],
        references: &mut Vec<(&'a ArtifactId, &'a ArtifactId)>,
    ) -> io::Result<()> {
        let mut siblings = HashSet::new();
        for entry in entries {
            let name = match entry {
                PlanEntry::Directory(dir) => &dir.name,
                PlanEntry::File(file) => &file.name,
                PlanEntry::ArtifactSet(set) => &set.directory_name,
            };
            if !valid_component(name) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("invalid entry name {name:?} in /{}", parent.join("/")),
                ));
            }
            if !siblings.insert(name) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("duplicate sibling {name:?} in /{}", parent.join("/")),
                ));
            }
            let mut path = parent.to_vec();
            path.push(name.clone());
            let artifact = match entry {
                PlanEntry::Directory(dir) => {
                    self.index(&dir.entries, &path, references)?;
                    continue;
                }
                PlanEntry::File(file) => &file.artifact,
                PlanEntry::ArtifactSet(set) => {
                    let primary = set.primary_file_name();
                    if !valid_component(&primary) {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            format!(
                                "invalid reserved primary {primary:?} for set /{}",
                                path.join("/")
                            ),
                        ));
                    }
                    path.push(primary);
                    &set.artifact
                }
            };
            match self.paths.entry(artifact.id.clone()) {
                Entry::Vacant(entry) => {
                    entry.insert(path);
                }
                Entry::Occupied(entry) => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!(
                            "duplicate artifact ID '{}' at {:?} and {:?}",
                            artifact.id.0,
                            entry.get().join("/"),
                            path.join("/")
                        ),
                    ));
                }
            }
            if let PlannedArtifactKind::Generated(GeneratedArtifact::Playlist(list)) =
                &artifact.kind
            {
                references.extend(
                    list.entries
                        .iter()
                        .map(|entry| (&artifact.id, &entry.artifact_id)),
                );
            }
        }
        Ok(())
    }

    pub(super) fn context(&self, referrer: &ArtifactId) -> MaterializationContext {
        let path = &self.paths[referrer];
        let parent = &path[..path.len() - 1];
        let artifact_names = self
            .paths
            .iter()
            .map(|(id, target)| (id.clone(), relative_primary(parent, target)))
            .collect();
        MaterializationContext { artifact_names }
    }
}

/// Both paths are made exclusively of allocated single components.
pub(crate) fn relative_primary(parent: &[String], target: &[String]) -> String {
    let common = parent
        .iter()
        .zip(target)
        .take_while(|(a, b)| a == b)
        .count();
    format!(
        "{}{}",
        "../".repeat(parent.len() - common),
        target[common..].join("/")
    )
}

pub(crate) fn portable_component(name: &str) -> bool {
    valid_component(name)
        && name.len() <= 255
        && !name.contains(':')
        && !name.chars().any(char::is_control)
}
