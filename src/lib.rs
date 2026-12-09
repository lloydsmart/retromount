use serde::Deserialize;
use std::path::PathBuf;

use crate::core::content::DiscMedia;
use crate::engine::components::ProviderPolicy;

pub mod core;
pub mod engine;
pub mod error;
pub mod input;
pub mod mount;
pub mod native;
pub mod output;
pub mod policy;
pub mod readers;

pub use error::RetromountError;

#[derive(Debug, Deserialize)]
pub struct ViewConfig {
    pub name: String,
    pub source: PathBuf,
    pub mount: PathBuf,
    pub platform: Option<String>,
    pub input_format: Option<String>,
    #[serde(default)]
    pub catalogue_roots: Vec<PathBuf>,
    #[serde(default)]
    pub provider_roots: Vec<PathBuf>,
    #[serde(default)]
    pub explicit_roots_only: bool,
    #[serde(default)]
    pub provider_policy: ProviderPolicy,
    pub runtime_limits: Option<native::Budget>,

    #[serde(default)]
    pub media: Option<DiscMedia>,

    #[serde(default)]
    pub presentation: Option<String>,

    /// Legacy alias for `presentation`.
    #[serde(default)]
    pub presenter: Option<String>,

    #[serde(default)]
    pub encoder: Option<String>,
}
