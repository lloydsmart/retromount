//! Presentation selection uses the same bounded parser for ordinary files and installed documents.
use crate::{
    native::catalogue::Catalogue,
    output::{presentation_file::parse_presentation_yaml, v2::PresentationSpec},
};
use std::{
    fs::File,
    io::{self, Read},
    path::Path,
};

fn is_document_path(reference: &str) -> bool {
    let path = Path::new(reference);
    path.is_absolute()
        || path.components().count() > 1
        || path.extension().is_some_and(|s| {
            s.eq_ignore_ascii_case("yaml")
                || s.eq_ignore_ascii_case("yml")
                || s.eq_ignore_ascii_case("json")
        })
}

pub fn load_presentation(
    catalogue: &Catalogue,
    reference: &str,
    base: &Path,
) -> io::Result<PresentationSpec> {
    if catalogue.has_document(reference) || !is_document_path(reference) {
        return catalogue.presentation(reference);
    }
    let path = base.join(reference);
    let load = || {
        let mut yaml = String::new();
        if !path.metadata()?.is_file() {
            return Err(io::Error::other("expected a regular presentation file"));
        }
        File::open(&path)?.take(65537).read_to_string(&mut yaml)?;
        if yaml.len() > 65536 {
            return Err(io::Error::other("presentation exceeds 64 KiB"));
        }
        #[derive(serde::Deserialize)]
        struct Header {
            version: u32,
        }
        match serde_yaml::from_str::<Header>(&yaml)
            .map_err(io::Error::other)?
            .version
        {
            1 => {
                let v1 = parse_presentation_yaml(&yaml).map_err(io::Error::other)?;
                PresentationSpec::translate(&v1.name, &v1.spec)
            }
            2 => PresentationSpec::parse(&yaml),
            version => Err(io::Error::other(format!(
                "unsupported schema version {version}"
            ))),
        }
    };
    load().map_err(|e| {
        io::Error::new(
            e.kind(),
            format!("failed to load presentation {}: {e}", path.display()),
        )
    })
}
