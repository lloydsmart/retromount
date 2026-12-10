use std::io::{self, Write};
use std::path::Path;

use crate::core::vfs::{VfsDirectory, VfsNode};
use crate::engine::components::Composer;
use crate::error::RetromountError;
use crate::input::source::{select_source, InputSource};
use crate::output::plugin_registry::PluginRegistry;

pub fn run_phase3_preview(path: &Path) -> Result<(), RetromountError> {
    run_phase3_preview_with_plugins(path, None)
}

pub fn run_phase3_preview_with_plugins(
    path: &Path,
    plugin_registry: Option<&PluginRegistry>,
) -> Result<(), RetromountError> {
    preview(path, "grouped", &Composer::default(), plugin_registry)
}
pub fn preview(
    path: &Path,
    reference: &str,
    composer: &Composer,
    plugins: Option<&PluginRegistry>,
) -> Result<(), RetromountError> {
    let (_, trace) = composer.prepare_path(path, reference, plugins)?;
    let root = trace.output_vfs;
    let stdout = io::stdout();
    let mut handle = stdout.lock();
    write_vfs_tree(&mut handle, &root)?;

    Ok(())
}

pub fn build_input_source(path: &Path) -> Result<Box<dyn InputSource>, RetromountError> {
    let inventory = Composer::default()
        .inventory()
        .map_err(|e| RetromountError::LoadError(e.to_string()))?;
    select_source(path, inventory.catalogue())
}

pub fn write_vfs_tree<W: Write>(writer: &mut W, root: &VfsDirectory) -> io::Result<()> {
    writeln!(writer, "/")?;

    for child in root.children() {
        write_vfs_node(writer, child, 1)?;
    }

    Ok(())
}

fn write_vfs_node<W: Write>(writer: &mut W, node: &VfsNode, depth: usize) -> io::Result<()> {
    let indent = "  ".repeat(depth);

    match node {
        VfsNode::File(file) => {
            writeln!(writer, "{indent}{}", file.name)?;
        }
        VfsNode::Directory(dir) => {
            writeln!(writer, "{indent}{}/", dir.name)?;

            for child in dir.children() {
                write_vfs_node(writer, child, depth + 1)?;
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::vfs::{VfsDirectory, VfsFile, VfsNode};

    #[test]
    fn writes_simple_vfs_tree() {
        let root = VfsDirectory::with_children(
            "",
            vec![
                VfsNode::File(VfsFile::new("mario.sfc")),
                VfsNode::File(VfsFile::new("readme.txt")),
                VfsNode::File(VfsFile::new("blob.dat.bin")),
            ],
        );

        let mut output = Vec::new();
        write_vfs_tree(&mut output, &root).unwrap();

        let rendered = String::from_utf8(output).unwrap();
        assert_eq!(rendered, "/\n  blob.dat.bin\n  mario.sfc\n  readme.txt\n");
    }

    #[test]
    fn writes_nested_vfs_tree() {
        let root = VfsDirectory::with_children(
            "",
            vec![VfsNode::Directory(VfsDirectory::with_children(
                "snes",
                vec![VfsNode::File(VfsFile::new("zelda.sfc"))],
            ))],
        );

        let mut output = Vec::new();
        write_vfs_tree(&mut output, &root).unwrap();

        let rendered = String::from_utf8(output).unwrap();
        assert_eq!(rendered, "/\n  snes/\n    zelda.sfc\n");
    }
}
