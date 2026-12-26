//! Messages sent from the scan thread to the UI.

use crate::model::{NodeId, Tree};
use std::path::PathBuf;

pub enum ScanUpdate {
    /// Progress: how many files were processed and which path is being processed
    /// now. Sent throttled so as not to flood the channel.
    Progress { files: u64, current: PathBuf },
    /// Scan finished; the ready tree with aggregated sizes.
    Done {
        tree: Tree,
        /// One item per entry that could not be read: the node itself, or the
        /// folder it is in. If not empty, the sizes are under-counted.
        skipped: Vec<NodeId>,
        /// Mount points of other volumes that were left out.
        excluded: Vec<PathBuf>,
    },
    /// Scan cancelled by the user.
    Cancelled,
    /// The scanned path does not exist (any more).
    Missing,
    /// Scan failed (e.g. the root is inaccessible).
    Failed(String),
}
