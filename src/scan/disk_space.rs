//! How much of the disk a file really takes. Less than its length for sparse,
//! compressed and cloud-only files, more for tiny ones, which fill whole blocks.

use std::fs::Metadata;
use std::path::Path;

/// Measures files of one volume.
pub struct DiskSpace {
    /// Space is given out in units of this size.
    #[cfg(windows)]
    cluster: u64,
}

#[cfg(unix)]
impl DiskSpace {
    pub fn new(_root: &Path) -> Self {
        Self {}
    }

    /// Bytes taken by the file at `path`.
    pub fn of(&self, _path: &Path, metadata: &Metadata) -> u64 {
        use std::os::unix::fs::MetadataExt;
        // Always in units of 512 bytes, whatever the block size of the disk.
        metadata.blocks() * 512
    }
}

#[cfg(windows)]
impl DiskSpace {
    /// `root` is the scanned folder. The scan does not follow mounted folders,
    /// so everything in it is on the same volume.
    pub fn new(root: &Path) -> Self {
        Self {
            cluster: win::cluster_size(root).unwrap_or(4096),
        }
    }

    /// Bytes taken by the file at `path`.
    pub fn of(&self, path: &Path, metadata: &Metadata) -> u64 {
        win::compressed_size(path)
            .unwrap_or(metadata.len())
            .next_multiple_of(self.cluster)
    }
}

#[cfg(windows)]
mod win {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Component, Path};

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCompressedFileSizeW(name: *const u16, high: *mut u32) -> u32;
        fn GetDiskFreeSpaceW(
            root: *const u16,
            sectors_per_cluster: *mut u32,
            bytes_per_sector: *mut u32,
            free_clusters: *mut u32,
            clusters: *mut u32,
        ) -> i32;
        fn SetLastError(code: u32);
        fn GetLastError() -> u32;
    }

    fn wide(text: &OsStr) -> Vec<u16> {
        text.encode_wide().chain([0]).collect()
    }

    /// The length of the file, or what is left of it if it is compressed,
    /// sparse or not downloaded from the cloud.
    pub fn compressed_size(path: &Path) -> Option<u64> {
        let name = wide(path.as_os_str());
        let mut high = 0;
        // SAFETY: `name` ends with NUL, and `high` outlives the call.
        let (low, error) = unsafe {
            SetLastError(0);
            let low = GetCompressedFileSizeW(name.as_ptr(), &mut high);
            (low, GetLastError())
        };
        // The error value is also a valid lower half of a size.
        let failed = low == u32::MAX && error != 0;
        (!failed).then_some((u64::from(high) << 32) | u64::from(low))
    }

    pub fn cluster_size(path: &Path) -> Option<u64> {
        let full = std::path::absolute(path).ok()?;
        let Some(Component::Prefix(prefix)) = full.components().next() else {
            return None;
        };
        let mut root = prefix.as_os_str().to_owned();
        root.push("\\");
        let root = wide(&root);
        let (mut sectors, mut bytes, mut free, mut total) = (0, 0, 0, 0);
        // SAFETY: `root` ends with NUL, and the results outlive the call.
        let ok = unsafe {
            GetDiskFreeSpaceW(
                root.as_ptr(),
                &mut sectors,
                &mut bytes,
                &mut free,
                &mut total,
            )
        };
        let cluster = u64::from(sectors) * u64::from(bytes);
        (ok != 0 && cluster > 0).then_some(cluster)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn a_tiny_file_takes_a_block_and_an_empty_one_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let space = DiskSpace::new(dir.path());
        let measure = |name: &str, len: usize| {
            let path = dir.path().join(name);
            fs::write(&path, vec![1; len]).unwrap();
            // Some filesystems give out space only when they write to the disk.
            fs::File::options()
                .write(true)
                .open(&path)
                .and_then(|file| file.sync_all())
                .unwrap();
            space.of(&path, &fs::metadata(&path).unwrap())
        };
        assert_eq!(measure("empty", 0), 0);
        assert!(measure("big", 100_000) >= 100_000);
        #[cfg(not(target_os = "linux"))] // tmpfs and btrfs have their own ideas
        assert!(measure("tiny", 10) >= 512);
    }
}
