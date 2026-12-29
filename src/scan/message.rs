//! Messages sent from the scan thread to the UI.

use crate::model::{NodeId, Tree};
use std::path::PathBuf;

pub enum ScanUpdate {
    /// Progress: how many files were measured and in which folder. Sent
    /// throttled so as not to flood the channel, and by several threads, so the
    /// numbers may arrive slightly out of order.
    Progress { files: u64, current: PathBuf },
    /// Scan finished; the ready tree with aggregated sizes.
    Done {
        tree: Tree,
        /// One item per entry that could not be read: the node itself, or the
        /// folder it is in. If not empty, the sizes are under-counted.
        skipped: Vec<NodeId>,
        /// Folders whose content is only in the cloud. They were not read.
        cloud: Vec<NodeId>,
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
