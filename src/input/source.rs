use super::{
    container_source::ContainerInputSource, directory_source::DirectoryInputSource,
    file_source::FileInputSource,
};
use crate::{core::source::SourceObject, native::catalogue::Catalogue, RetromountError};
use serde::Serialize;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum InputSourceKind {
    File,
    Directory,
    Zip,
    Container,
}

impl InputSourceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::File => "File",
            Self::Directory => "Directory",
            Self::Zip => "Zip",
            Self::Container => "Container",
        }
    }
}

pub trait InputSource: Send + Sync {
    fn container(
        &self,
    ) -> Option<(
        &std::path::Path,
        &retromount_protocol::native::Contract<retromount_protocol::native::contracts::ContainerId>,
    )> {
        None
    }
    fn filesystem_path(&self) -> Option<&std::path::Path> {
        None
    }
    fn kind(&self) -> InputSourceKind;
    fn enumerate(&self) -> Result<Vec<SourceObject>, std::io::Error>;
}

pub(crate) fn select_source(
    path: &Path,
    catalogue: &Catalogue,
) -> Result<Box<dyn InputSource>, RetromountError> {
    if path.is_dir() {
        return Ok(Box::new(DirectoryInputSource::new(path)));
    }

    if path.is_file() {
        if let Some(container) = ContainerInputSource::selected(path, catalogue)
            .map_err(|e| RetromountError::LoadError(e.to_string()))?
        {
            return Ok(Box::new(container));
        }

        return Ok(Box::new(FileInputSource::new(path)));
    }

    Err(RetromountError::UnsupportedFormat)
}

pub(crate) fn enumerate_filesystem(
    path: &std::path::Path,
    directory: bool,
) -> std::io::Result<Vec<SourceObject>> {
    let composer = crate::engine::components::Composer::default();
    let inventory = composer.inventory()?;
    let session = composer.session(&inventory, None)?;
    Ok(
        crate::core::source_resolver::namespace::filesystem::enumerate(
            path, directory, &session, None,
        )?
        .0,
    )
}
