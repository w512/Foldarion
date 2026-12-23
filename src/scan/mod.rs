//! Background filesystem scanning.

mod message;
mod mounts;
mod scanner;

pub use message::ScanUpdate;
pub use scanner::{ScanHandle, spawn_scan};
