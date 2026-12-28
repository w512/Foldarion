//! Disk/volume enumeration via `sysinfo`.
//! Used for the "scan a whole disk" picker and the free/used-space indicator.

use crossbeam_channel::{Receiver, TryRecvError, bounded};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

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

/// Lists mounted volumes, deduplicated by mount point and sorted by it. Queries
/// the OS and can block for a long time on an unreachable network mount, so the
/// UI thread must go through [`VolumeMonitor`] instead.
fn list() -> Vec<Volume> {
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
    vols.retain(|v| !is_system_part(&v.mount_point));
    vols.sort_by(|a, b| a.mount_point.cmp(&b.mount_point));
    vols.dedup_by(|a, b| a.mount_point == b.mount_point);
    vols
}

/// macOS splits its disk into several volumes that share one space. The user
/// knows them as `/`, through which their content is reached as well.
fn is_system_part(mount_point: &Path) -> bool {
    cfg!(target_os = "macos") && mount_point.starts_with("/System/Volumes")
}

/// The volume among `volumes` that contains `path`: the one whose mount point is
/// the longest prefix of `path` (so `/Users/...` resolves to `/`, not a shorter
/// unrelated mount).
pub fn containing<'a>(volumes: &'a [Volume], path: &Path) -> Option<&'a Volume> {
    volumes
        .iter()
        .filter(|v| path.starts_with(&v.mount_point))
        .max_by_key(|v| v.mount_point.as_os_str().len())
}

/// Keeps a recent volume list for the UI, enumerating on background threads so
/// that a hung mount can never freeze the window. At most one enumeration runs
/// at a time: if it hangs, the last known list simply stays in use.
#[derive(Default)]
pub struct VolumeMonitor {
    /// Last known list; `None` until the first enumeration finishes.
    volumes: Option<Vec<Volume>>,
    /// When the last enumeration *finished*; `None` forces a refresh.
    updated: Option<Instant>,
    in_flight: Option<Receiver<Vec<Volume>>>,
}

impl VolumeMonitor {
    /// The last known volumes, or `None` if none were obtained yet.
    pub fn volumes(&self) -> Option<&[Volume]> {
        self.volumes.as_deref()
    }

    /// Makes the next [`refresh`](Self::refresh) enumerate regardless of age.
    pub fn invalidate(&mut self) {
        self.updated = None;
    }

    /// Picks up a finished enumeration, if any, and returns whether there was
    /// one. Never blocks.
    pub fn poll(&mut self) -> bool {
        let Some(rx) = &self.in_flight else {
            return false;
        };
        match rx.try_recv() {
            Ok(volumes) => self.volumes = Some(volumes),
            Err(TryRecvError::Empty) => return false,
            // The thread died; keep the old list and retry after the usual delay.
            Err(TryRecvError::Disconnected) => {}
        }
        self.in_flight = None;
        self.updated = Some(Instant::now());
        true
    }

    /// Whether an enumeration is running, so [`poll`](Self::poll) has to be
    /// called again.
    pub fn is_reading(&self) -> bool {
        self.in_flight.is_some()
    }

    /// Starts an enumeration if the list is older than `max_age` and none is
    /// running. Never blocks.
    pub fn refresh(&mut self, max_age: Duration) {
        self.refresh_with(max_age, list);
    }

    fn refresh_with(
        &mut self,
        max_age: Duration,
        list: impl FnOnce() -> Vec<Volume> + Send + 'static,
    ) {
        self.poll();
        if self.in_flight.is_some() || self.updated.is_some_and(|at| at.elapsed() < max_age) {
            return;
        }
        let (tx, rx) = bounded(1);
        // If spawning fails, `tx` is dropped and `poll` sees a disconnect.
        let _ = thread::Builder::new()
            .name("foldarion-volumes".into())
            .spawn(move || {
                let _ = tx.send(list());
            });
        self.in_flight = Some(rx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn volume(mount_point: &str) -> Volume {
        Volume {
            mount_point: mount_point.into(),
            total: 100,
            available: 40,
        }
    }

    fn poll_until_idle(monitor: &mut VolumeMonitor) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while monitor.in_flight.is_some() {
            assert!(Instant::now() < deadline, "enumeration did not finish");
            thread::sleep(Duration::from_millis(2));
            monitor.poll();
        }
    }

    #[test]
    fn containing_picks_the_longest_mount_prefix() {
        let vols = [volume("/"), volume("/mnt/data"), volume("/mnt")];
        let mount = |p: &str| containing(&vols, Path::new(p)).map(|v| v.mount_point.clone());
        assert_eq!(mount("/mnt/data/x"), Some("/mnt/data".into()));
        assert_eq!(mount("/mnt/database"), Some("/mnt".into()));
        assert_eq!(mount("/home"), Some("/".into()));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_system_disk_is_listed_once() {
        let volumes = list();
        let listed = |path: &str| volumes.iter().any(|v| v.mount_point == Path::new(path));
        assert!(listed("/"));
        assert!(!listed("/System/Volumes/Data"));
        assert!(!is_system_part(Path::new("/Volumes/USB")));
    }

    #[test]
    fn hung_enumeration_neither_blocks_nor_piles_up() {
        let mut monitor = VolumeMonitor::default();
        let (release, gate) = bounded::<()>(0);
        // Would deadlock right here if the enumeration ran on this thread.
        monitor.refresh_with(Duration::ZERO, move || {
            let _ = gate.recv();
            vec![volume("/")]
        });
        monitor.refresh_with(Duration::ZERO, || panic!("second enumeration"));
        assert!(monitor.volumes().is_none());

        release.send(()).unwrap();
        poll_until_idle(&mut monitor);
        assert_eq!(monitor.volumes().map(<[_]>::len), Some(1));
    }

    #[test]
    fn refreshes_only_when_stale_or_invalidated() {
        let mut monitor = VolumeMonitor::default();
        let hour = Duration::from_secs(3600);
        monitor.refresh_with(hour, || vec![volume("/")]);
        poll_until_idle(&mut monitor);

        monitor.refresh_with(hour, Vec::new);
        assert!(monitor.in_flight.is_none(), "a fresh list was re-read");

        monitor.invalidate();
        assert!(monitor.volumes().is_some(), "the old list stays available");
        monitor.refresh_with(hour, Vec::new);
        assert!(monitor.in_flight.is_some());
    }
}
