//! ADR-018 declarative presentation. The plan owns normalized inputs and allocated
//! paths. Only the resolver can construct executable provider authority.
mod compile;
mod schema;
mod selection;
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
            let (report, execution) =
                session.resolve_execution(request, occ.input.bound(), policy(occ));
            reports.push(report);
            executions.push(execution.ok_or_else(|| {
                io::Error::other(format!(
                    "resolve {}: {:?}",
                    occ.primary_path(),
                    reports.last().unwrap().outcome
                ))
            })?);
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
            let node = exec
                .materialize(account, publication, r, definition, set_directory)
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
            exec.check_provider()?;
        }
        Ok(tree)
    }
}
