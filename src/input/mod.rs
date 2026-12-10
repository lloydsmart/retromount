mod container_source;
pub(crate) mod disc_name;
pub mod intake;
#[cfg(test)]
mod reference_decoder;
pub(crate) use container_source::ContainerInputSource;
pub mod chd_disc_decoder;
pub mod cue_disc_decoder;
pub mod decode;
pub mod decoder_registry;
pub mod directory_source;
pub mod file_source;
pub mod identify;
pub mod identity_resolution;
pub mod iso_disc_decoder;
#[cfg(test)]
mod sbi_sidecar;
pub mod source;
pub mod zip_source;
