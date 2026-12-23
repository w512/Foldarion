//! Messages sent from the scan thread to the UI.

use crate::model::Tree;
use std::path::PathBuf;

pub enum ScanUpdate {
    /// Progress: how many files were processed and which path is being processed
    /// now. Sent throttled so as not to flood the channel.
    Progress { files: u64, current: PathBuf },
    /// Scan finished; the ready tree with aggregated sizes, plus how many
    /// entries were skipped because of access errors (`0` if the tree is
    /// complete). Surfaced so the user knows the result may under-count.
    Done {
        tree: Tree,
        skipped: u64,
        /// Mount points of other volumes that were left out.
        excluded: Vec<PathBuf>,
    },
    /// Scan cancelled by the user.
    Cancelled,
    /// Scan failed (e.g. the root is inaccessible).
    Failed(String),
}
