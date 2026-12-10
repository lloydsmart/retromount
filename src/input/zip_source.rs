//! Historical selected-ZIP facade. Enumeration always uses native resolution.
use super::{
    container_source::ContainerInputSource,
    source::{InputSource, InputSourceKind},
};
use crate::{core::source::SourceObject, native::catalogue::STANDARD_ZIP};
use retromount_protocol::native::contracts::{ContainerId, Contract};
use std::{
    io,
    path::{Path, PathBuf},
};
#[derive(Debug, Clone)]
pub struct ZipInputSource(ContainerInputSource);
impl ZipInputSource {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self(ContainerInputSource::new(path.into(), STANDARD_ZIP.clone()))
    }
    pub fn archive_path(&self) -> &Path {
        self.0.archive_path()
    }
}
impl InputSource for ZipInputSource {
    fn container(&self) -> Option<(&Path, &Contract<ContainerId>)> {
        self.0.container()
    }
    fn kind(&self) -> InputSourceKind {
        self.0.kind()
    }
    fn enumerate(&self) -> io::Result<Vec<SourceObject>> {
        self.0.enumerate()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::input_content::InputAccess;
    use crate::core::source::{SourceOrigin, SourceRef};
    use std::fs::File;
    use std::io::Write;

    fn create_test_zip(path: &Path) {
        let file = File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);

        let options: zip::write::SimpleFileOptions = zip::write::SimpleFileOptions::default();

        zip.start_file("roms/sonic.bin", options).unwrap();
        zip.write_all(b"romdata").unwrap();

        zip.start_file("docs/readme.txt", options).unwrap();
        zip.write_all(b"hello").unwrap();

        zip.add_directory("empty_dir/", options).unwrap();

        zip.finish().unwrap();
    }

    #[test]
    fn reports_zip_kind() {
        let temp_dir = tempfile::tempdir().unwrap();
        let zip_path = temp_dir.path().join("test.zip");
        create_test_zip(&zip_path);

        let source = ZipInputSource::new(&zip_path);
        assert_eq!(source.kind(), InputSourceKind::Zip);
    }

    #[test]
    fn enumerates_regular_files_in_zip_archive() {
        let temp_dir = tempfile::tempdir().unwrap();
        let zip_path = temp_dir.path().join("test.zip");
        create_test_zip(&zip_path);

        let source = ZipInputSource::new(&zip_path);
        let objects = source.enumerate().unwrap();

        let names: Vec<&str> = objects.iter().map(|o| o.name.as_str()).collect();
        assert_eq!(names, vec!["docs/readme.txt", "roms/sonic.bin"]);

        assert!(objects[0].source.display_text().starts_with("zip:"));
        assert!(objects[1].source.display_text().starts_with("zip:"));
        assert!(objects
            .iter()
            .all(|object| object.content.access == InputAccess::Sequential));
    }

    #[test]
    fn preserves_unicode_entry_names_and_source_identities() -> io::Result<()> {
        let temp_dir = tempfile::tempdir()?;
        let zip_path = temp_dir.path().join("unicode.zip");
        let entry_name = "日本語/ゲーム.bin";
        let mut zip = zip::ZipWriter::new(File::create(&zip_path)?);
        zip.start_file(entry_name, zip::write::SimpleFileOptions::default())?;
        zip.write_all(b"romdata")?;
        zip.finish()?;

        let objects = ZipInputSource::new(&zip_path).enumerate()?;

        assert_eq!(objects.len(), 1);
        let object = &objects[0];
        assert_eq!(object.name, entry_name);
        assert_eq!(
            object.source,
            SourceRef::new(format!("zip:{}#{entry_name}", zip_path.to_string_lossy()))
        );
        assert_eq!(
            object.origin,
            SourceOrigin::ZipEntry {
                archive_path: zip_path,
                entry_name: entry_name.to_owned(),
            }
        );
        let mut reader = object.content.open()?;
        let mut bytes = [0; 7];
        assert_eq!(reader.read_at(0, &mut bytes)?, bytes.len());
        assert_eq!(&bytes, b"romdata");
        Ok(())
    }
}
