//! Disk/volume enumeration via `sysinfo`.
//! Used for the "scan a whole disk" picker and the free/used-space indicator.

use std::path::{Path, PathBuf};

/// A mounted volume with its capacity figures (bytes).
pub struct Volume {
    pub mount_point: PathBuf,
    pub total: u64,
    pub available: u64,
}

impl Volume {
    pub fn used(&self) -> u64 {
        self.total.saturating_sub(self.available)
    }
}

/// Lists mounted volumes, deduplicated by mount point and sorted by it. Each call
/// refreshes from the OS, so call it on demand (opening the picker, finishing a
/// scan) rather than every frame.
pub fn list() -> Vec<Volume> {
    let disks = sysinfo::Disks::new_with_refreshed_list();
    let mut vols: Vec<Volume> = disks
        .list()
        .iter()
        .map(|d| Volume {
            mount_point: d.mount_point().to_path_buf(),
            total: d.total_space(),
            available: d.available_space(),
        })
        .collect();
    vols.sort_by(|a, b| a.mount_point.cmp(&b.mount_point));
    vols.dedup_by(|a, b| a.mount_point == b.mount_point);
    vols
}

/// The volume that contains `path`: the one whose mount point is the longest
/// prefix of `path` (so `/Users/...` resolves to `/`, not a shorter unrelated
/// mount).
pub fn containing(path: &Path) -> Option<Volume> {
    list()
        .into_iter()
        .filter(|v| path.starts_with(&v.mount_point))
        .max_by_key(|v| v.mount_point.as_os_str().len())
}
