use std::io;
use std::path::{Path, PathBuf};

use crate::core::source::SourceObject;
use crate::input::source::{InputSource, InputSourceKind};

#[derive(Debug, Clone)]
pub struct DirectoryInputSource {
    root: PathBuf,
}

impl DirectoryInputSource {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
}

impl InputSource for DirectoryInputSource {
    fn kind(&self) -> InputSourceKind {
        InputSourceKind::Directory
    }

    fn filesystem_path(&self) -> Option<&Path> {
        Some(&self.root)
    }

    fn enumerate(&self) -> io::Result<Vec<SourceObject>> {
        super::source::enumerate_filesystem(&self.root, true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn reports_directory_kind() {
        let temp_dir = tempfile::tempdir().unwrap();
        let source = DirectoryInputSource::new(temp_dir.path());

        assert_eq!(source.kind(), InputSourceKind::Directory);
    }

    #[test]
    fn enumerates_regular_files_in_directory_recursively() {
        let temp_dir = tempfile::tempdir().unwrap();
        fs::write(temp_dir.path().join("b.txt"), b"hello").unwrap();
        fs::create_dir(temp_dir.path().join("subdir")).unwrap();
        fs::write(temp_dir.path().join("subdir").join("a.bin"), b"abc").unwrap();

        let source = DirectoryInputSource::new(temp_dir.path());
        let objects = source.enumerate().unwrap();

        let names: Vec<&str> = objects.iter().map(|o| o.name.as_str()).collect();
        assert_eq!(names, vec!["b.txt", "subdir/a.bin"]);
    }

    #[test]
    fn ignores_directories_and_sorts_nested_results() {
        let temp_dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(temp_dir.path().join("roms/snes")).unwrap();
        fs::create_dir_all(temp_dir.path().join("roms/megadrive")).unwrap();

        fs::write(temp_dir.path().join("roms/snes/zelda.sfc"), b"1").unwrap();
        fs::write(temp_dir.path().join("roms/megadrive/sonic.bin"), b"2").unwrap();

        let source = DirectoryInputSource::new(temp_dir.path());
        let objects = source.enumerate().unwrap();

        let names: Vec<&str> = objects.iter().map(|o| o.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["roms/megadrive/sonic.bin", "roms/snes/zelda.sfc"]
        );
    }
}
