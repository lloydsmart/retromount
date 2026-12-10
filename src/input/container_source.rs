use super::source::{InputSource, InputSourceKind};
use crate::{
    core::source::SourceObject,
    engine::components::Composer,
    native::catalogue::{Catalogue, STANDARD_ZIP},
};
use retromount_protocol::native::contracts::{ContainerId, Contract};
use std::{
    io,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone)]
pub struct ContainerInputSource {
    path: PathBuf,
    contract: Contract<ContainerId>,
}

impl ContainerInputSource {
    pub(crate) fn new(path: PathBuf, contract: Contract<ContainerId>) -> Self {
        Self { path, contract }
    }

    pub(crate) fn selected(path: &Path, catalogue: &Catalogue) -> io::Result<Option<Self>> {
        let Some(extension) = path.extension().and_then(|s| s.to_str()) else {
            return Ok(None);
        };
        Ok(catalogue
            .container_for_extension(extension)?
            .map(|key| Self::new(path.to_owned(), key.clone())))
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
        if self.contract == *STANDARD_ZIP {
            InputSourceKind::Zip
        } else {
            InputSourceKind::Container
        }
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
