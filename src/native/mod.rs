//! Host-side discovery and ownership of persistent native providers.
mod admission;
mod bound_view;
pub mod catalogue;
mod chd_disc;
mod cooked_disc;
mod cue_disc;
mod discovery;
pub mod intake;
mod process;
mod remote;
pub(crate) use remote::archive::Archive;
pub(crate) mod render;
pub mod resolution;
mod session;
pub(crate) mod source;

pub use admission::{
    host_usage, Accounting, Budget, Cancellation, Usage, LANE_BYTES, MANAGEMENT_BYTES,
};
pub use discovery::{Discovery, Entry, Inventory, Status};
pub(crate) use remote::RemoteExport;
pub use remote::{BoundOperation, ExportSpec};
pub use session::{Binding, Session};
