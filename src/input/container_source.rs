//! Standard selection rules identify the requested contract even when the
//! installation is missing its definition. Resolution checks the live catalogue.
use super::source::{InputSource, InputSourceKind};
use crate::{
    core::source::SourceObject, engine::components::Composer,
    native::catalogue::ContainerDefinition,
};
use retromount_protocol::native::contracts::{ContainerId, Contract};
use std::{
    io,
    path::{Path, PathBuf},
    sync::LazyLock,
};

pub(crate) static ZIP: LazyLock<ContainerDefinition> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../catalog/containers/zip.json"))
        .expect("standard ZIP contract")
});

#[derive(Debug, Clone)]
pub struct ContainerInputSource {
    path: PathBuf,
    contract: Contract<ContainerId>,
}

impl ContainerInputSource {
    pub(crate) fn new(path: PathBuf, contract: Contract<ContainerId>) -> Self {
        Self { path, contract }
    }

    pub(crate) fn selected(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?;
        [&*ZIP]
            .into_iter()
            .find(|d| {
                d.extension
                    .as_ref()
                    .is_some_and(|e| extension.eq_ignore_ascii_case(e))
            })
            .map(|d| Self::new(path.to_owned(), d.contract.clone()))
    }
    pub fn archive_path(&self) -> &Path {
        &self.path
    }
}

impl InputSource for ContainerInputSource {
    fn container(&self) -> Option<(&Path, &Contract<ContainerId>)> {
        Some((&self.path, &self.contract))
    }
    fn kind(&self) -> InputSourceKind {
        InputSourceKind::Zip
    }
    fn enumerate(&self) -> io::Result<Vec<SourceObject>> {
        let composer = Composer::default();
        let inventory = composer.inventory()?;
        let session = composer.session(&inventory, None)?;
        Ok(
            crate::core::source_resolver::namespace::container::enumerate(
                &self.path,
                self.contract.clone(),
                &session,
                None,
            )?
            .0,
        )
    }
}
