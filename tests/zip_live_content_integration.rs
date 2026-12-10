#[path = "support/logical_iso.rs"]
mod logical_iso;

use std::fs::File;
use std::io::Write;

use retromount::core::content::Platform;
use retromount::core::normalizer::NormalizationOptions;
use retromount::core::vfs_resolver::open_file;
use retromount::engine::components::pipeline_components;
use retromount::engine::pipeline::{run_pipeline_with_presentation_options, PipelineOptions};
use retromount::input::zip_source::ZipInputSource;
use zip::write::SimpleFileOptions;
use zip::CompressionMethod;

const SECTOR_SIZE: usize = 2048;
const LOGICAL_SIZE: usize = SECTOR_SIZE * 3;

#[test]
fn presents_a_stored_zip_iso_through_the_live_opl_path() {
    let temp_dir = tempfile::tempdir().unwrap();
    let zip_path = temp_dir.path().join("library.zip");
    write_iso_zip(&zip_path, CompressionMethod::Stored);

    let trace = run_opl(&zip_path).unwrap();
    let file = trace
        .output_vfs
        .find_file("DVD/Test Game.iso")
        .expect("stored ZIP ISO should be present");
    logical_iso::assert_iso(
        file,
        &(0..LOGICAL_SIZE).map(fixture_byte).collect::<Vec<_>>(),
    );

    let mut reader = open_file(&trace.output_vfs, "DVD/Test Game.iso").unwrap();
    let mut bytes = [0; 31];
    let offset = SECTOR_SIZE - 11;
    assert_eq!(
        reader.read_at(offset as u64, &mut bytes).unwrap(),
        bytes.len()
    );
    assert_eq!(
        bytes,
        std::array::from_fn(|index| fixture_byte(offset + index))
    );
}

#[test]
fn rejects_a_compressed_zip_iso_that_cannot_supply_efficient_random_access() {
    let temp_dir = tempfile::tempdir().unwrap();
    let zip_path = temp_dir.path().join("library.zip");
    write_iso_zip(&zip_path, CompressionMethod::Deflated);

    let error = run_opl(&zip_path).unwrap_err();

    assert_eq!(error.kind(), std::io::ErrorKind::Unsupported);
    assert!(error
        .to_string()
        .contains("does not provide efficient random access"));
}

fn run_opl(
    zip_path: &std::path::Path,
) -> std::io::Result<retromount::engine::pipeline::PipelineTrace> {
    let components = pipeline_components("opl").unwrap();
    let source = ZipInputSource::new(zip_path);

    run_pipeline_with_presentation_options(
        &source,
        components.identifier.as_ref(),
        components.decoder.as_ref(),
        &components.presentation,
        &components.policy,
        &PipelineOptions {
            normalization: NormalizationOptions {
                platform_hint: Some(Platform::Ps2),
            },
            plugin_registry: None,
        },
    )
}

fn write_iso_zip(path: &std::path::Path, compression: CompressionMethod) {
    let file = File::create(path).unwrap();
    let mut zip = zip::ZipWriter::new(file);
    let options = SimpleFileOptions::default().compression_method(compression);
    zip.start_file("ps2/Test Game.iso", options).unwrap();
    zip.write_all(&(0..LOGICAL_SIZE).map(fixture_byte).collect::<Vec<_>>())
        .unwrap();
    zip.finish().unwrap();
}

fn fixture_byte(offset: usize) -> u8 {
    ((offset * 31 + 5) % 251) as u8
}

#[test]
fn published_optical_views_keep_only_their_checked_original_source() {
    use retromount::{
        core::content::DecodedContent, engine::components::Composer,
        input::file_source::FileInputSource,
    };
    let tmp = tempfile::tempdir().unwrap();
    let archive = tmp.path().join("library.zip");
    write_iso_zip(&archive, CompressionMethod::Stored);
    let loose = tmp.path().join("Unaffected.iso");
    std::fs::write(&loose, vec![89; 4096]).unwrap();
    let composer = Composer::default();
    let cd = composer
        .prepare(&ZipInputSource::new(&archive), "duckstation", None)
        .unwrap();
    let dvd = composer
        .prepare(&FileInputSource::new(&loose), "opl", None)
        .unwrap();
    let obj = &cd.objects[0];
    let DecodedContent::Disc(disc) = &obj.decoded[0] else {
        panic!("expected cooked CD")
    };
    let original = disc.original.as_ref().unwrap();
    assert_eq!(original, &obj.object.content);
    assert_eq!(original.handle, disc.logical_disc.as_ref().unwrap().content);
    let track = &disc.cd_disc.as_ref().unwrap().tracks[0];
    assert_eq!(original.handle, track.encoded_content);
    assert_eq!(Some(&original.handle), track.logical_content.as_ref());
    assert_eq!(obj.object.source, disc.source);
    assert_eq!(disc.source, track.source);
    // Only the output VFS owns published grants after preparation. Keeping the
    // complete inspect trace alive cannot revive the provisional handles.
    assert!(original.open().is_err());
    let bin = "PS1/Test Game/Test Game (Disc 1) (Track 01).bin";
    let mut stored = open_file(&cd.output_vfs, bin).unwrap();
    let mut dvd_reader = open_file(&dvd.output_vfs, "DVD/Unaffected.iso").unwrap();
    let mut bytes = [0; 4];
    assert_eq!(stored.read_at(2047, &mut bytes).unwrap(), 4);
    assert_eq!(bytes, std::array::from_fn(|i| fixture_byte(2047 + i)));
    std::fs::OpenOptions::new()
        .write(true)
        .open(&archive)
        .unwrap()
        .set_len(16)
        .unwrap();
    assert!(stored.read_at(0, &mut bytes).is_err());
    assert!(open_file(&cd.output_vfs, bin).is_err());
    assert_eq!(dvd_reader.read_at(2047, &mut bytes).unwrap(), 4);
    assert_eq!(bytes, [89; 4]);
    let replacement = tmp.path().join("replacement");
    std::fs::write(&replacement, vec![11; 2048]).unwrap();
    std::fs::rename(replacement, loose).unwrap();
    assert!(dvd_reader.read_at(0, &mut bytes).is_err());
    assert!(open_file(&dvd.output_vfs, "DVD/Unaffected.iso").is_err());
}
