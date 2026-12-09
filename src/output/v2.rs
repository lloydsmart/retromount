//! ADR-018 declarative presentation. The plan owns normalized inputs and allocated
//! paths. Only the resolver can construct executable provider authority.
pub(crate) mod adapters;
mod compile;
mod schema;
mod selection;
mod translate;
pub use schema::PresentationSpec;

use crate::{
    core::{
        content::NormalizedContent,
        content_broker::{OwnedAccount, Publication},
        input_content::InputContent,
        vfs::{VfsDirectory, VfsNode},
    },
    native::{
        catalogue::Catalogue,
        resolution::{Policy, Request, Resolution, Target},
        Session,
    },
    output::plan::ContentArtifact,
    policy::PolicySet,
};
use retromount_protocol::native::{
    artifact::Reservation,
    contracts::{Guarantee, Shape},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
};

use super::materialize::namespace::portable_component as component;

#[derive(Debug)]
enum PlanInput {
    Bytes(InputContent),
    Disc(ContentArtifact),
    References(Vec<String>),
}

#[derive(Debug)]
pub struct Occurrence {
    id: usize,
    path: Vec<String>,
    legacy: Option<std::sync::Arc<crate::output::presentation_spec::ArtifactSpec>>,
    source: Option<crate::core::source::SourceRef>,
    reservation: Reservation,
    input: PlanInput,
    guarantees: BTreeSet<Guarantee>,
}
impl Occurrence {
    pub fn id(&self) -> usize {
        self.id
    }
    pub fn primary_path(&self) -> String {
        self.path.join("/")
    }
    pub fn contract(
        &self,
    ) -> &retromount_protocol::native::contracts::Contract<
        retromount_protocol::native::contracts::RepresentationId,
    > {
        &self.reservation.contract
    }
    pub fn shape(&self) -> Shape {
        self.reservation.shape
    }
    pub fn references(&self) -> &[String] {
        match &self.input {
            PlanInput::References(paths) => paths,
            _ => &[],
        }
    }
}
#[derive(Debug)]
enum Entry {
    Directory(String, Vec<Entry>),
    Occurrence(usize),
}
#[derive(Debug)]
pub struct PresentationPlan {
    occurrences: Vec<Occurrence>,
    entries: Vec<Entry>,
}
impl PresentationPlan {
    pub fn compile(
        spec: &PresentationSpec,
        content: &[NormalizedContent],
        catalogue: &Catalogue,
        policy: &PolicySet,
    ) -> io::Result<Self> {
        compile::compile(spec, content, catalogue, policy)
    }
    pub fn occurrences(&self) -> &[Occurrence] {
        &self.occurrences
    }

    pub(crate) fn materialize(
        &self,
        session: &Session<'_>,
        policy: &impl Fn(&Occurrence) -> Policy,
        account: &OwnedAccount,
        publication: &mut Publication<'_>,
        reports: &mut Vec<Resolution>,
    ) -> io::Result<VfsDirectory> {
        let mut executions = vec![];
        for occ in &self.occurrences {
            let r = &occ.reservation;
            let request = Request {
                target: Target::Representation {
                    contract: r.contract.clone(),
                    shape: r.shape,
                },
                guarantees: occ.guarantees.clone(),
            };
            let (report, execution) = session.resolve_execution(
                request,
                occ.input.bound(),
                policy(occ),
                occ.legacy.as_deref(),
            );
            if let Some(execution) = execution {
                reports.push(report);
                executions.push(execution);
            } else {
                let candidates = report
                    .candidates
                    .iter()
                    .filter(|c| c.rejection != Some(crate::native::resolution::Rejection::Nonmatch))
                    .map(|c| format!("{} ({:?})", c.operation.id, c.rejection))
                    .collect::<Vec<_>>()
                    .join(", ");
                let error = io::Error::other(format!(
                    "resolve {} as {}@{}: {:?}, policy {:?}, candidates [{}]",
                    occ.primary_path(),
                    r.contract.id,
                    r.contract.major,
                    report.outcome,
                    report.policy,
                    candidates
                ));
                reports.push(report);
                return Err(error);
            }
        }
        let mut nodes = BTreeMap::new();
        for (occ, exec) in self.occurrences.iter().zip(&executions) {
            let r = &occ.reservation;
            let definition = session
                .catalogue()
                .representations
                .get(&r.contract)
                .map_err(|e| io::Error::other(format!("{e:?}")))?;
            let set_directory = match r.shape {
                Shape::AtomicSet => occ.path[occ.path.len() - 2].as_str(),
                Shape::File => "",
            };
            use crate::native::resolution::Selected;
            let node = match exec {
                Selected::Native(exec) => {
                    exec.materialize(account, publication, r, definition, set_directory)
                }
                Selected::Adapter(i) => {
                    session.adapters[*i].render(occ, definition, set_directory, publication)
                }
            }
            .map_err(|err| {
                io::Error::new(
                    err.kind(),
                    format!("materialize {}: {err}", occ.primary_path()),
                )
            })?;
            nodes.insert(occ.id, node);
        }
        fn directory(
            name: &str,
            entries: &[Entry],
            nodes: &mut BTreeMap<usize, VfsNode>,
        ) -> VfsDirectory {
            VfsDirectory::with_children(
                name,
                entries
                    .iter()
                    .map(|entry| match entry {
                        Entry::Directory(name, entries) => {
                            VfsNode::Directory(directory(name, entries, nodes))
                        }
                        Entry::Occurrence(id) => nodes.remove(id).expect("allocated occurrence"),
                    })
                    .collect(),
            )
        }
        let mut tree = directory("", &self.entries, &mut nodes);
        publication.adopt_tree(&mut tree)?;
        for exec in &executions {
            if let crate::native::resolution::Selected::Native(exec) = exec {
                exec.check_provider()?;
            }
        }
        Ok(tree)
    }
}

#[cfg(test)]
mod standard_tests;
