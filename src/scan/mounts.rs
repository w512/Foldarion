//! Finds other volumes mounted below the scanned folder, so a scan can stay on
//! one disk instead of adding external and network drives to its total.
//!
//! The mount table is read without touching the mounted filesystems, so a dead
//! network mount cannot block it. On Windows volumes mounted into folders are
//! reparse points, which the scan does not follow anyway.

use std::fs;
use std::path::{Path, PathBuf};

/// One line of the OS mount table.
#[derive(Clone, Debug)]
struct Mount {
    path: PathBuf,
    /// Identifies the storage behind the mount. Mounts with equal ids share one
    /// disk space and count as the same volume.
    storage: String,
}

/// Mount points of other volumes below `root`, spelled the way the walk will
/// reach them (starting with `root` as given, even if that is a symlink).
pub fn other_volumes_below(root: &Path) -> Vec<PathBuf> {
    let Ok(canonical) = fs::canonicalize(root) else {
        return Vec::new();
    };
    foreign(&mount_table(), &canonical)
        .into_iter()
        .map(|below| root.join(below))
        .collect()
}

/// Paths, relative to `root`, of the mounts below it that are backed by another
/// storage than `root` itself.
fn foreign(mounts: &[Mount], root: &Path) -> Vec<PathBuf> {
    // The deepest mount containing the root; of several stacked on one path the
    // last one is in effect, and `max_by_key` returns the last maximum.
    let Some(home) = mounts
        .iter()
        .filter(|m| root.starts_with(&m.path))
        .max_by_key(|m| m.path.components().count())
    else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = mounts
        .iter()
        .filter(|m| m.storage != home.storage)
        .filter_map(|m| m.path.strip_prefix(root).ok())
        .filter(|below| !below.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .collect();
    out.sort();
    out.dedup();
    out
}

#[cfg(target_os = "macos")]
fn mount_table() -> Vec<Mount> {
    use std::ffi::{CStr, OsStr, c_int};
    use std::os::unix::ffi::OsStrExt;

    // SAFETY: a null buffer only asks for the number of mounts.
    let count = unsafe { libc::getfsstat(std::ptr::null_mut(), 0, libc::MNT_NOWAIT) };
    // Some spare room, in case something is mounted between the two calls.
    let mut stats: Vec<libc::statfs> = Vec::with_capacity(count.max(0) as usize + 8);
    let bytes = (stats.capacity() * size_of::<libc::statfs>()) as c_int;
    // SAFETY: the buffer is `bytes` long, and the call returns how many entries
    // it initialized (never more than fit), or -1.
    unsafe {
        let filled = libc::getfsstat(stats.as_mut_ptr(), bytes, libc::MNT_NOWAIT);
        stats.set_len(filled.max(0) as usize);
    }

    let mut mounts = Vec::new();
    for stat in &stats {
        // SAFETY: the kernel NUL-terminates both names.
        let (path, source) = unsafe {
            (
                CStr::from_ptr(stat.f_mntonname.as_ptr()),
                CStr::from_ptr(stat.f_mntfromname.as_ptr()),
            )
        };
        let path = PathBuf::from(OsStr::from_bytes(path.to_bytes()));
        let storage = apfs_container(&source.to_string_lossy()).to_owned();
        // The Data volume is also reachable through the root (firmlinks), and so
        // is everything mounted inside it.
        if let Ok(below) = path.strip_prefix("/System/Volumes/Data")
            && !below.as_os_str().is_empty()
        {
            mounts.push(Mount {
                path: Path::new("/").join(below),
                storage: storage.clone(),
            });
        }
        mounts.push(Mount { path, storage });
    }
    mounts
}

/// `/dev/disk3s1s1` → `/dev/disk3`. The volumes of an APFS container (system,
/// data, swap, …) share its free space, so they count as one storage.
#[cfg(any(target_os = "macos", test))]
fn apfs_container(source: &str) -> &str {
    const PREFIX: &str = "/dev/disk";
    let Some(rest) = source.strip_prefix(PREFIX) else {
        return source;
    };
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    &source[..PREFIX.len() + digits]
}

#[cfg(target_os = "linux")]
fn mount_table() -> Vec<Mount> {
    parse_mountinfo(&fs::read("/proc/self/mountinfo").unwrap_or_default())
}

/// Parses `/proc/self/mountinfo`. Field 3 is the device number, which btrfs
/// subvolumes of one filesystem share; field 5 is the mount point.
#[cfg(any(target_os = "linux", all(test, unix)))]
fn parse_mountinfo(table: &[u8]) -> Vec<Mount> {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    table
        .split(|&b| b == b'\n')
        .filter_map(|line| {
            let mut fields = line.split(|&b| b == b' ');
            let storage = String::from_utf8_lossy(fields.nth(2)?).into_owned();
            let path = unescape(fields.nth(1)?);
            Some(Mount {
                path: OsString::from_vec(path).into(),
                storage,
            })
        })
        .collect()
}

/// Decodes the octal escapes of the mount table (`\040` is a space).
#[cfg(any(target_os = "linux", all(test, unix)))]
fn unescape(field: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(field.len());
    let mut rest = field;
    while let Some((&first, tail)) = rest.split_first() {
        if first == b'\\'
            && let Some(code) = tail.get(..3)
            && code.iter().all(|b| (b'0'..=b'7').contains(b))
        {
            let value = code
                .iter()
                .fold(0u32, |acc, b| acc * 8 + u32::from(b - b'0'));
            out.push(value as u8);
            rest = &tail[3..];
        } else {
            out.push(first);
            rest = tail;
        }
    }
    out
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn mount_table() -> Vec<Mount> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mount(path: &str, storage: &str) -> Mount {
        Mount {
            path: path.into(),
            storage: storage.into(),
        }
    }

    fn below(mounts: &[Mount], root: &str) -> Vec<String> {
        foreign(mounts, Path::new(root))
            .into_iter()
            .map(|p| p.to_str().unwrap().to_owned())
            .collect()
    }

    #[test]
    fn finds_only_other_storages_below_the_root() {
        let mounts = [
            mount("/", "disk"),
            mount("/System/VM", "disk"),
            mount("/mnt/usb", "usb"),
            mount("/mnt/usb/inner", "disk"),
            mount("/media", "net"),
        ];
        assert_eq!(below(&mounts, "/"), ["media", "mnt/usb"]);
        assert_eq!(below(&mounts, "/mnt"), ["usb"]);
        assert_eq!(below(&mounts, "/home"), [""; 0]);
        // Scanning the other volume itself: it is the home volume then.
        assert_eq!(below(&mounts, "/mnt/usb"), ["inner"]);
        assert_eq!(below(&mounts, "/media"), [""; 0]);
        assert_eq!(below(&[], "/"), [""; 0]);
    }

    #[test]
    fn volumes_of_one_apfs_container_are_one_storage() {
        assert_eq!(apfs_container("/dev/disk3s1s1"), "/dev/disk3");
        assert_eq!(apfs_container("/dev/disk3s5"), "/dev/disk3");
        assert_eq!(apfs_container("/dev/disk31s5"), "/dev/disk31");
        assert_eq!(apfs_container("//user@nas/share"), "//user@nas/share");
    }

    #[cfg(unix)]
    #[test]
    fn parses_linux_mountinfo() {
        let table = b"22 1 8:2 / / rw,relatime shared:1 - ext4 /dev/sda2 rw\n\
            90 22 8:17 / /media/My\\040Disk rw shared:50 - ext4 /dev/sdb1 rw\n\
            91 22 0:45 / /mnt/nas rw - nfs4 nas:/share rw\n\
            92 22 8:2 /srv /data rw - ext4 /dev/sda2 rw\n";
        let mounts = parse_mountinfo(table);
        assert_eq!(mounts.len(), 4);
        assert_eq!(below(&mounts, "/"), ["media/My Disk", "mnt/nas"]);
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn reads_the_real_mount_table() {
        assert!(mount_table().iter().any(|m| m.path == Path::new("/")));
    }
}
