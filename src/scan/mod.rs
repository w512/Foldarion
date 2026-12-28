//! Background filesystem scanning.

mod disk_space;
mod message;
mod mounts;
mod scanner;

pub use message::ScanUpdate;
pub use scanner::{ScanHandle, spawn_partial_scan, spawn_scan};
