use crate::core::source::SourceObject;
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum InputSourceKind {
    File,
    Directory,
    Zip,
}

impl InputSourceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::File => "File",
            Self::Directory => "Directory",
            Self::Zip => "Zip",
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
