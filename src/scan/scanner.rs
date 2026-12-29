//! Background scanner: `jwalk` traversal + arena construction + aggregation.

use super::disk_space::DiskSpace;
use super::message::ScanUpdate;
use super::mounts;
use crate::model::{Node, NodeId, Tree, aggregate_sizes, link};
use crossbeam_channel::{Receiver, Sender, unbounded};
use jwalk::{Parallelism, WalkDirGeneric};
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::Metadata;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

/// How often to send a progress update (once per N measured files).
const PROGRESS_EVERY: u64 = 4096;

/// jwalk reads each folder on one worker. From this many entries on, their
/// sizes are read by several threads, or everything would wait for that one.
const BIG_FOLDER: usize = 4096;

/// How many entries of a big folder a thread takes at a time.
const BATCH: usize = 256;

/// What a worker found out about an entry.
#[derive(Debug, Default)]
enum Found {
    /// Nothing: a folder, a symlink, or a file whose `stat` failed.
    #[default]
    Nothing,
    /// The length of a file and its space on disk.
    Sizes(u64, u64),
    /// A folder whose content is not on this disk, see [`is_cloud_only`].
    CloudOnly,
}

/// jwalk walk whose per-entry `client_state` is filled on jwalk's parallel
/// workers so the `stat` calls are not serialized on our scan thread.
/// `ReadDirState` is unused (`()`).
type SizedWalk = WalkDirGeneric<((), Found)>;
type WalkedEntry = jwalk::Result<jwalk::DirEntry<((), Found)>>;

/// Hands out `entries` in batches to threads of its own. jwalk's pool will not
/// do: its idle workers block until the next folder is read, so they could not
/// help, and waiting for them could go on forever.
fn in_parallel(entries: &mut [WalkedEntry], work: impl Fn(&mut [WalkedEntry]) + Sync) {
    let threads = thread::available_parallelism().map_or(4, |n| n.get().min(16));
    let batches = Mutex::new(entries.chunks_mut(BATCH));
    let next = || batches.lock().unwrap().next();
    thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                while let Some(batch) = next() {
                    work(batch);
                }
            });
        }
    });
}

/// Handle to a running scan: the update channel + the cancellation flag.
pub struct ScanHandle {
    pub rx: Receiver<ScanUpdate>,
    /// Whether other volumes are left out.
    pub one_volume: bool,
    cancel: Arc<AtomicBool>,
}

impl ScanHandle {
    /// A handle fed by the test instead of a real scan thread.
    #[cfg(test)]
    pub fn from_receiver(rx: Receiver<ScanUpdate>) -> Self {
        Self {
            rx,
            one_volume: true,
            cancel: Arc::default(),
        }
    }

    /// Request cancellation. The thread will notice the flag and finish with a
    /// `Cancelled` message. The app simply drops the handle instead, which
    /// cancels too and does not wait for the thread to react.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl Drop for ScanHandle {
    /// When the handle goes away (new scan started, window closed) the scan
    /// thread must not keep hammering the disk: signal cancellation and let the
    /// thread wind down on its own. Deliberately **no `join`**: the handle is
    /// dropped on the UI thread, and the walk can sit in a blocking syscall
    /// (e.g. a dead network mount) — joining would freeze the UI with it. The
    /// detached thread only reads the filesystem and its sends fail silently
    /// once the receiver is gone, so letting it finish late (or die with the
    /// process) is safe.
    fn drop(&mut self) {
        self.cancel();
    }
}

/// Starts scanning `root` on a background thread. The thread is detached; it is
/// controlled via the returned [`ScanHandle`] (channel + cancellation).
/// With `one_volume`, other volumes mounted below `root` are left out.
pub fn spawn_scan(root: PathBuf, one_volume: bool) -> ScanHandle {
    let root_is_fs_root = root == Path::new("/");
    spawn(root, one_volume, root_is_fs_root)
}

/// Like [`spawn_scan`], for a folder of an already scanned tree rooted at
/// `tree_root`: leaves out what a scan of the whole tree would.
pub fn spawn_partial_scan(folder: PathBuf, tree_root: &Path, one_volume: bool) -> ScanHandle {
    spawn(folder, one_volume, tree_root == Path::new("/"))
}

fn spawn(root: PathBuf, one_volume: bool, root_is_fs_root: bool) -> ScanHandle {
    let (tx, rx) = unbounded::<ScanUpdate>();
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_for_thread = Arc::clone(&cancel);

    thread::Builder::new()
        .name("foldarion-scan".into())
        .spawn(move || {
            let excluded = if one_volume {
                mounts::other_volumes_below(&root)
            } else {
                Vec::new()
            };
            run_scan(
                root,
                excluded,
                root_is_fs_root,
                is_cloud_only,
                &tx,
                &cancel_for_thread,
            );
        })
        .expect("failed to spawn scan thread");

    ScanHandle {
        rx,
        one_volume,
        cancel,
    }
}

/// Child names to drop when reading directory `dir` during a scan rooted at
/// the filesystem root (`/`). Anchored to exact `dir` paths, so user folders
/// that merely share a name (`proc`, `Data`, …) are unaffected; scanning
/// anything but `/` prunes nothing.
///
/// - Linux: virtual filesystems under `/` — they occupy no real disk space,
///   and `/proc/kcore` alone reports terabytes of "size".
/// - macOS: `/dev` (devfs), and the Data volume at `/System/Volumes/Data`,
///   whose content is already walked through the firmlinks at the root
///   (`/Users`, `/Applications`, …) — descending into it would count nearly
///   the whole disk twice.
fn pruned_children(dir: &Path, root_is_fs_root: bool) -> &'static [&'static str] {
    if !root_is_fs_root {
        return &[];
    }
    #[cfg(target_os = "linux")]
    {
        if dir == Path::new("/") {
            return &["proc", "sys", "dev", "run"];
        }
    }
    #[cfg(target_os = "macos")]
    {
        if dir == Path::new("/") {
            return &["dev"];
        }
        if dir == Path::new("/System/Volumes") {
            return &["Data"];
        }
    }
    let _ = dir;
    &[]
}

/// Whether a folder is only a placeholder for one in the cloud (iCloud Drive
/// and other providers on macOS). Listing it would make the system download
/// it: seconds of waiting for each, and less free space afterwards.
#[cfg(target_os = "macos")]
fn is_cloud_only(metadata: &Metadata) -> bool {
    use std::os::macos::fs::MetadataExt;
    // From <sys/stat.h>; the libc crate does not have it.
    const SF_DATALESS: u32 = 0x4000_0000;
    metadata.st_flags() & SF_DATALESS != 0
}

#[cfg(not(target_os = "macos"))]
fn is_cloud_only(_metadata: &Metadata) -> bool {
    false
}

/// Whether `path` is, or lies inside, something [`pruned_children`] drops.
fn is_pruned(path: &Path, root_is_fs_root: bool) -> bool {
    path.ancestors().any(|p| {
        let (Some(dir), Some(name)) = (p.parent(), p.file_name()) else {
            return false;
        };
        pruned_children(dir, root_is_fs_root)
            .iter()
            .any(|pruned| name == *pruned)
    })
}

/// Walks `root` and sends the resulting tree. `excluded` folders are not read,
/// nor, if this is (a part of) a scan of `/`, what [`pruned_children`] drops.
/// Folders for which `cloud_only` holds are kept, but not read.
fn run_scan(
    root: PathBuf,
    mut excluded: Vec<PathBuf>,
    root_is_fs_root: bool,
    cloud_only: fn(&Metadata) -> bool,
    tx: &Sender<ScanUpdate>,
    cancel: &AtomicBool,
) {
    // Reserve a chunk up front so the arena does not reallocate from zero on the
    // first thousands of entries; it still grows as needed for larger trees.
    let mut nodes: Vec<Node> = Vec::with_capacity(1 << 16);
    // stack[d] = NodeId of the node at depth d in the current DFS branch.
    let mut stack: Vec<NodeId> = Vec::new();
    // Non-directory entries — what the UI reports as "N files". The workers
    // count and report them: this thread takes the folders in order, so it can
    // be waiting for one while the others go on.
    let measured = AtomicU64::new(0);
    let progress = tx.clone();
    // Entries skipped due to per-item access errors (permissions, busy/system
    // files). Reported to the UI so the user knows the tree is incomplete.
    let mut skipped: Vec<NodeId> = Vec::new();
    // Folders that were not read because their content is only in the cloud.
    let mut cloud: Vec<NodeId> = Vec::new();

    // jwalk yields entries in depth-first order; following symlinks is disabled
    // by default (we do not dereference symlinks). The
    // `process_read_dir` callback runs on jwalk's parallel workers: we stat each
    // regular file there and stash its length in `client_state`, so the (many,
    // slow) `stat` calls are spread across the pool instead of being made one by
    // one on this thread while consuming the iterator.
    // Mounts inside pruned subtrees (`/proc/…`, `/dev`) are never reached, so
    // reporting them as left-out volumes would only be noise.
    excluded.retain(|path| !is_pruned(path, root_is_fs_root));
    // Excluded names by parent folder: one lookup per folder read.
    let mut excluded_in: HashMap<PathBuf, Vec<OsString>> = HashMap::new();
    for path in &excluded {
        if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
            let names = excluded_in.entry(parent.to_path_buf()).or_default();
            names.push(name.to_owned());
        }
    }
    //
    // The walk gets its own thread pool (0 = default size). On the shared global
    // pool, workers of a previous scan stuck in a syscall (dead network mount)
    // would make jwalk give up after a timeout and fail this scan.
    let space = DiskSpace::new(&root);
    let walk = SizedWalk::new(&root)
        .skip_hidden(false)
        .parallelism(Parallelism::RayonNewPool(0))
        .process_read_dir(move |_depth, path, _read_state, children| {
            // Subtrees that must never be counted (virtual filesystems, the
            // firmlinked macOS Data volume) are dropped before traversal.
            let prune = pruned_children(path, root_is_fs_root);
            if !prune.is_empty() {
                children.retain(|c| {
                    !c.as_ref().is_ok_and(|e| {
                        e.file_type().is_dir() && prune.iter().any(|n| e.file_name == *n)
                    })
                });
            }
            if let Some(names) = excluded_in.get(path) {
                children.retain(|c| !c.as_ref().is_ok_and(|e| names.contains(&e.file_name)));
            }
            let measure = |batch: &mut [WalkedEntry]| {
                let mut files = 0;
                for child in batch.iter_mut().flatten() {
                    let ft = child.file_type();
                    if ft.is_dir() {
                        // Only macOS has such folders: no `stat` for nothing.
                        if cfg!(any(target_os = "macos", test))
                            && child.metadata().is_ok_and(|m| cloud_only(&m))
                        {
                            child.client_state = Found::CloudOnly;
                            child.read_children_path = None;
                        }
                        continue;
                    }
                    files += 1;
                    if !ft.is_symlink() {
                        // If the stat fails, it is counted as skipped below.
                        if let Ok(m) = child.metadata() {
                            child.client_state = Found::Sizes(m.len(), space.of(&child.path(), &m));
                        }
                    }
                }
                let before = measured.fetch_add(files, Ordering::Relaxed);
                let files = before + files;
                if before / PROGRESS_EVERY != files / PROGRESS_EVERY {
                    let _ = progress.send(ScanUpdate::Progress {
                        files,
                        current: path.to_path_buf(),
                    });
                }
            };
            if children.len() < BIG_FOLDER {
                measure(children);
            } else {
                in_parallel(children, measure);
            }
        });

    for entry in walk {
        if cancel.load(Ordering::Relaxed) {
            let _ = tx.send(ScanUpdate::Cancelled);
            return;
        }

        // Per-item access errors are ignored — the app does not crash.
        let entry = match entry {
            Ok(e) => e,
            Err(e) => {
                // It has no node of its own: blame the folder it is in.
                let folder = e.depth().checked_sub(1).and_then(|d| stack.get(d));
                skipped.push(folder.copied().unwrap_or(0));
                continue;
            }
        };

        // A directory whose children could not be listed (no read permission)
        // is delivered as a normal entry with the error attached — jwalk does
        // not yield a separate `Err` item for it. Count it: its contents are
        // missing from the totals.
        let mut unread = entry.read_children_error.is_some();

        let depth = entry.depth;
        let file_type = entry.file_type();
        // jwalk walks into a symlinked *root* but still reports it as a symlink;
        // for us it is the scanned folder, so treat it as a directory.
        let is_dir = file_type.is_dir() || (depth == 0 && entry.read_children_path.is_some());
        let is_symlink = file_type.is_symlink();
        // Both sizes were computed on a worker in the callback
        // above. Folders and symlinks are 0 (folders are aggregated; symlinks
        // are not dereferenced).
        let (size, other_size) = if is_dir || is_symlink {
            (0, 0)
        } else if let Found::Sizes(size, on_disk) = entry.client_state {
            (size, on_disk)
        } else {
            // The worker's stat failed (permissions): the entry stays in the
            // tree (its name is known) but its size is missing, so it counts
            // toward `skipped` like other unreadable items.
            unread = true;
            (0, 0)
        };
        // `Owned` from `to_string_lossy` means the name was invalid UTF-8 and
        // characters were replaced: a path rebuilt through this node will not
        // match the real file, so the UI must disable path actions for it.
        let (name, name_lossy): (Box<str>, bool) = match entry.file_name.to_string_lossy() {
            std::borrow::Cow::Borrowed(s) => (s.into(), false),
            std::borrow::Cow::Owned(s) => (s.into_boxed_str(), true),
        };

        let id = nodes.len() as NodeId;
        if unread {
            skipped.push(id);
        }
        let in_cloud = matches!(entry.client_state, Found::CloudOnly);
        if depth == 0 {
            nodes.push(Node {
                name,
                size,
                other_size,
                parent: id, // for the root, parent == its own id
                first_child: None,
                next_sibling: None,
                is_dir,
                name_lossy,
            });
            stack.clear();
            stack.push(id);
        } else {
            // Guard against unexpected traversal order: skip if there is no valid parent.
            if stack.len() < depth {
                skipped.retain(|&s| s != id);
                continue;
            }
            let parent = stack[depth - 1];
            // Aggregation (see `aggregate_sizes`) relies on every parent having a
            // smaller index than its descendants; this holds because jwalk yields
            // in DFS pre-order. Assert it so a future traversal-order change fails
            // loudly in debug builds instead of silently mis-summing.
            debug_assert!(parent < id, "parent {parent} must precede child {id}");
            // Prepend the child to the parent's child list (O(1)).
            let next_sibling = nodes[parent as usize].first_child;
            nodes.push(Node {
                name,
                size,
                other_size,
                parent,
                first_child: None,
                next_sibling,
                is_dir,
                name_lossy,
            });
            nodes[parent as usize].first_child = link(id);
            stack.truncate(depth);
            stack.push(id);
        }

        if in_cloud {
            cloud.push(id);
        }
    }

    // The root entry is always the first one yielded, so an empty arena means
    // the root itself could not be read (an empty *folder* still yields its root
    // node with no children and aggregates to size 0).
    if nodes.is_empty() {
        let missing = root
            .symlink_metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
        if missing {
            let _ = tx.send(ScanUpdate::Missing);
            return;
        }
        let _ = tx.send(ScanUpdate::Failed(
            "Root path is inaccessible or could not be read".into(),
        ));
        return;
    }

    let mut tree = Tree {
        nodes,
        root: 0,
        root_path: root,
        on_disk: false,
    };
    aggregate_sizes(&mut tree);
    let _ = tx.send(ScanUpdate::Done {
        tree,
        skipped,
        cloud,
        excluded,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::Write;
    use std::path::Path;

    fn write_file(path: &Path, bytes: usize) {
        let mut f = fs::File::create(path).unwrap();
        f.write_all(&vec![0u8; bytes]).unwrap();
    }

    fn recv_done(handle: &ScanHandle) -> (Tree, u64) {
        loop {
            match handle.rx.recv().unwrap() {
                ScanUpdate::Done { tree, skipped, .. } => {
                    assert!(skipped.iter().all(|&id| (id as usize) < tree.nodes.len()));
                    return (tree, skipped.len() as u64);
                }
                ScanUpdate::Progress { .. } => {}
                ScanUpdate::Cancelled => panic!("unexpected cancellation"),
                ScanUpdate::Missing => panic!("the folder is missing"),
                ScanUpdate::Failed(e) => panic!("scan failed: {e}"),
            }
        }
    }

    #[test]
    fn scans_and_aggregates_nested_tree() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write_file(&root.join("a.bin"), 100);
        fs::create_dir(root.join("sub")).unwrap();
        write_file(&root.join("sub").join("b.bin"), 200);
        write_file(&root.join("sub").join("c.bin"), 50);
        fs::create_dir(root.join("sub").join("deep")).unwrap();
        write_file(&root.join("sub").join("deep").join("d.bin"), 300);
        fs::create_dir(root.join("other")).unwrap();
        write_file(&root.join("other").join("e.bin"), 25);

        let handle = spawn_scan(root.to_path_buf(), true);
        let (tree, _) = recv_done(&handle);

        // End-to-end aggregation correctness (this also verifies that building
        // parent links from jwalk's DFS order works).
        assert_eq!(tree.node(tree.root()).size, 100 + 200 + 50 + 300 + 25);

        let sub = tree
            .children(tree.root())
            .find(|&id| &*tree.node(id).name == "sub")
            .expect("there should be a 'sub' folder");
        assert_eq!(tree.node(sub).size, 200 + 50 + 300);
        assert!(tree.node(sub).is_dir);

        // The full path is reconstructed correctly.
        let deep = tree
            .children(sub)
            .find(|&id| &*tree.node(id).name == "deep")
            .unwrap();
        assert_eq!(tree.path_of(deep), root.join("sub").join("deep"));
    }

    #[test]
    fn empty_dir_aggregates_to_zero() {
        let dir = tempfile::tempdir().unwrap();
        let handle = spawn_scan(dir.path().to_path_buf(), true);
        let (tree, _) = recv_done(&handle);
        assert_eq!(tree.node(tree.root()).size, 0);
    }

    /// The size-model invariant: symlinks are never
    /// dereferenced — a link to a file or directory contributes 0 bytes and is
    /// not descended into, so linked content is not double-counted.
    #[test]
    #[cfg(unix)]
    fn symlinks_are_not_dereferenced() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write_file(&root.join("real.bin"), 1000);
        fs::create_dir(root.join("sub")).unwrap();
        write_file(&root.join("sub").join("inner.bin"), 500);
        std::os::unix::fs::symlink(root.join("real.bin"), root.join("file_link")).unwrap();
        std::os::unix::fs::symlink(root.join("sub"), root.join("dir_link")).unwrap();

        let handle = spawn_scan(root.to_path_buf(), true);
        let (tree, _) = recv_done(&handle);

        // Only the real file and the real dir contents are counted.
        assert_eq!(tree.node(tree.root()).size, 1500);
        // The links themselves are 0-byte leaves (a dir link has no children).
        let link = tree
            .children(tree.root())
            .find(|&id| &*tree.node(id).name == "dir_link")
            .expect("dir_link should be in the tree");
        assert_eq!(tree.node(link).size, 0);
        assert_eq!(tree.children(link).count(), 0);
    }

    /// A directory that cannot be read at all (000): the walk yields an error
    /// entry, which must land in `skipped` — and never crash the scan.
    #[test]
    #[cfg(unix)]
    fn unreadable_dir_counts_as_skipped() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write_file(&root.join("ok.bin"), 10);
        let sealed = root.join("sealed");
        fs::create_dir(&sealed).unwrap();
        write_file(&sealed.join("secret.bin"), 100);
        fs::set_permissions(&sealed, fs::Permissions::from_mode(0o000)).unwrap();
        // Under root the permission bits do not bite — nothing to test then.
        if fs::read_dir(&sealed).is_ok() {
            fs::set_permissions(&sealed, fs::Permissions::from_mode(0o755)).unwrap();
            return;
        }

        let handle = spawn_scan(root.to_path_buf(), true);
        let (tree, skipped) = recv_done(&handle);
        fs::set_permissions(&sealed, fs::Permissions::from_mode(0o755)).unwrap();

        assert!(skipped >= 1, "the unreadable dir must count as skipped");
        assert_eq!(tree.node(tree.root()).size, 10);
    }

    /// Pruning of system paths (`/proc`, `/dev`, `/System/Volumes/Data`, …) is
    /// anchored to their absolute locations under `/`: folders that merely
    /// share a name, scanned from anywhere else, must be walked normally.
    #[test]
    fn prune_is_anchored_to_absolute_roots() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for name in ["proc", "sys", "dev", "run", "Data"] {
            fs::create_dir(root.join(name)).unwrap();
            write_file(&root.join(name).join("f.bin"), 10);
        }

        let handle = spawn_scan(root.to_path_buf(), true);
        let (tree, _) = recv_done(&handle);
        assert_eq!(tree.node(tree.root()).size, 50);
    }

    /// A directory readable but not searchable (r-- on unix): its entries are
    /// listed by name, but stat'ing them fails — those entries must be counted
    /// in `skipped` instead of silently becoming "0 bytes".
    #[test]
    #[cfg(unix)]
    fn stat_failures_count_as_skipped() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let locked = root.join("locked");
        fs::create_dir(&locked).unwrap();
        write_file(&locked.join("hidden.bin"), 100);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o444)).unwrap();
        // Under root the permission bits do not bite — nothing to test then.
        if fs::metadata(locked.join("hidden.bin")).is_ok() {
            fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
            return;
        }

        let handle = spawn_scan(root.to_path_buf(), true);
        let (tree, skipped) = recv_done(&handle);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();

        assert_eq!(skipped, 1, "the un-stat-able file must count as skipped");
        // The entry itself is still in the tree, with an unknown (0) size.
        assert_eq!(tree.node(tree.root()).size, 0);
    }

    /// Invalid-UTF-8 file names survive the scan (lossily decoded) but are
    /// flagged, so path-based actions can be disabled for them. Linux-only:
    /// APFS on macOS rejects invalid UTF-8 names outright.
    #[test]
    #[cfg(target_os = "linux")]
    fn invalid_utf8_names_are_flagged_lossy() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write_file(&root.join(OsStr::from_bytes(b"bad\xFFname.bin")), 10);
        write_file(&root.join("good.bin"), 5);

        let handle = spawn_scan(root.to_path_buf(), true);
        let (tree, _) = recv_done(&handle);

        let bad = tree
            .children(tree.root())
            .find(|&id| tree.node(id).name.contains('\u{FFFD}'))
            .expect("the invalid-UTF-8 entry should be in the tree");
        assert!(tree.node(bad).name_lossy);
        assert!(!tree.path_is_exact(bad));

        let good = tree
            .children(tree.root())
            .find(|&id| &*tree.node(id).name == "good.bin")
            .unwrap();
        assert!(!tree.node(good).name_lossy);
        assert!(tree.path_is_exact(good));
    }

    /// The scan root may itself be a symlink to a folder (e.g. `/tmp` on macOS):
    /// it is walked, so its node must be a directory, not a huge "file".
    #[test]
    #[cfg(unix)]
    fn symlinked_root_is_a_directory() {
        let target = tempfile::tempdir().unwrap();
        write_file(&target.path().join("a.bin"), 100);
        let other = tempfile::tempdir().unwrap();
        let link = other.path().join("link");
        std::os::unix::fs::symlink(target.path(), &link).unwrap();

        let (tree, _) = recv_done(&spawn_scan(link, true));
        let root = tree.node(tree.root());
        assert!(root.is_dir);
        assert_eq!(root.size, 100);
    }

    /// A busy global rayon pool (e.g. workers of an abandoned scan stuck on a
    /// dead mount) must not make a new scan fail.
    #[test]
    fn scan_does_not_depend_on_the_global_pool() {
        use jwalk::rayon;
        let dir = tempfile::tempdir().unwrap();
        write_file(&dir.path().join("a.bin"), 100);
        // Longer than jwalk's 1 s busy timeout.
        for _ in 0..rayon::current_num_threads() {
            rayon::spawn(|| thread::sleep(std::time::Duration::from_secs(2)));
        }

        let (tree, _) = recv_done(&spawn_scan(dir.path().to_path_buf(), true));
        assert_eq!(tree.node(tree.root()).size, 100);
    }

    #[test]
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn mounts_inside_pruned_subtrees_are_recognized() {
        assert!(is_pruned(Path::new("/dev"), true));
        assert!(is_pruned(Path::new("/dev/shm"), true));
        assert!(!is_pruned(Path::new("/dev"), false));
        assert!(!is_pruned(Path::new("/mnt/dev"), true));
        assert!(!is_pruned(Path::new("/"), true));
    }

    #[test]
    fn excluded_folders_are_left_out_and_reported() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write_file(&root.join("a.bin"), 100);
        for name in ["mnt/usb", "other/usb"] {
            fs::create_dir_all(root.join(name)).unwrap();
            write_file(&root.join(name).join("b.bin"), 1000);
        }

        let (tx, rx) = unbounded();
        let excluded = vec![root.join("mnt/usb")];
        run_scan(
            root.to_path_buf(),
            excluded.clone(),
            false,
            is_cloud_only,
            &tx,
            &AtomicBool::default(),
        );
        let Ok(ScanUpdate::Done {
            tree, excluded: e, ..
        }) = rx.recv()
        else {
            panic!("scan did not finish");
        };
        // Only the exact path is excluded, not other folders of that name.
        assert_eq!(tree.node(tree.root()).size, 1100);
        assert_eq!(e, excluded);
    }

    /// Real placeholders cannot be made by hand, so read-only folders stand in.
    #[test]
    #[cfg(unix)]
    fn cloud_only_folders_are_reported_but_not_read() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write_file(&root.join("a.bin"), 100);
        for name in ["here", "cloud"] {
            fs::create_dir(root.join(name)).unwrap();
            write_file(&root.join(name).join("b.bin"), 1000);
        }
        fs::set_permissions(root.join("cloud"), fs::Permissions::from_mode(0o555)).unwrap();

        let (tx, rx) = unbounded();
        run_scan(
            root.to_path_buf(),
            Vec::new(),
            false,
            |m| m.permissions().mode() & 0o777 == 0o555,
            &tx,
            &AtomicBool::default(),
        );
        fs::set_permissions(root.join("cloud"), fs::Permissions::from_mode(0o755)).unwrap();
        let Ok(ScanUpdate::Done {
            tree,
            skipped,
            cloud,
            ..
        }) = rx.recv()
        else {
            panic!("scan did not finish");
        };
        assert_eq!(tree.node(tree.root()).size, 1100);
        assert!(skipped.is_empty());
        assert_eq!(cloud.len(), 1);
        let folder = tree.node(cloud[0]);
        assert!(folder.is_dir && &*folder.name == "cloud");
        assert_eq!(tree.children(cloud[0]).count(), 0);
    }

    #[test]
    fn big_folders_are_measured_completely() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        // The last batch is not a full one.
        let count = BIG_FOLDER * 2 + 7;
        for i in 0..count {
            write_file(&root.join(format!("f{i}")), i % 10);
        }
        fs::create_dir(root.join("sub")).unwrap();
        write_file(&root.join("sub/b.bin"), 1_000_000);

        let handle = spawn_scan(root.to_path_buf(), true);
        let mut reported = Vec::new();
        let tree = loop {
            match handle.rx.recv().unwrap() {
                ScanUpdate::Progress { files, .. } => reported.push(files),
                ScanUpdate::Done { tree, skipped, .. } => {
                    assert!(skipped.is_empty());
                    break tree;
                }
                _ => panic!("scan did not finish"),
            }
        };
        let sizes: usize = (0..count).map(|i| i % 10).sum();
        assert_eq!(tree.node(tree.root()).size, sizes as u64 + 1_000_000);
        assert_eq!(tree.nodes.len(), count + 3);
        assert_eq!(reported.len(), 2);
    }

    #[test]
    fn cancel_mid_walk_ends_with_cancelled() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        // Enough files for several Progress messages.
        for i in 0..PROGRESS_EVERY * 3 {
            write_file(&root.join(format!("f{i}.bin")), 0);
        }

        // On a zero-capacity channel every send waits for the test to receive,
        // so the scan cannot run ahead and finish before it is cancelled.
        let (tx, rx) = crossbeam_channel::bounded(0);
        let cancel = AtomicBool::new(false);
        let (mut cancelled, mut done) = (false, false);
        thread::scope(|scope| {
            scope.spawn(|| {
                let tx = tx; // dropped at the end, which closes the channel
                run_scan(
                    root.to_path_buf(),
                    Vec::new(),
                    false,
                    is_cloud_only,
                    &tx,
                    &cancel,
                );
            });
            assert!(matches!(rx.recv(), Ok(ScanUpdate::Progress { .. })));
            cancel.store(true, Ordering::Relaxed);
            // Must end with `Cancelled`, never with `Done`.
            // The workers may still report progress after it.
            for message in &rx {
                cancelled |= matches!(message, ScanUpdate::Cancelled);
                done |= matches!(message, ScanUpdate::Done { .. });
            }
        });
        assert!(cancelled && !done);
    }
}
