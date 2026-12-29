//! What the app knows and does, without any drawing: the state machine
//! `Idle` → `Scanning` → `Loaded`, polling of the scanner channels, and the
//! changes made to a loaded tree.

use crate::actions::TrashOutcome;
use crate::model::{Marks, Node, NodeId, Tree, is_inside};
use crate::scan::{ScanHandle, ScanUpdate, spawn_partial_scan, spawn_scan};
use crate::ui::category::{self, Category, CategoryFilter};
use crate::ui::outline::Outline;
use crate::util::contains_ignore_case;
use crate::volumes::VolumeMonitor;
use crossbeam_channel::TryRecvError;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

/// How many of the largest files the side panel lists.
const TOP_FILES: usize = 30;
/// Cap on search results kept.
pub const SEARCH_CAP: usize = 300;

const SCAN_DIED: &str = "The scan stopped unexpectedly";

#[derive(Default)]
pub struct Session {
    pub state: AppState,
    /// Sizes are the space on the disk rather than the length of the files.
    /// Change it with [`measure`](Self::measure) only.
    pub on_disk: bool,
    /// The last failure, shown in the status bar until dismissed.
    pub last_error: Option<String>,
    /// Mounted volumes, read in the background.
    pub volumes: VolumeMonitor,
}

#[derive(Default)]
pub enum AppState {
    #[default]
    Idle,
    Scanning(Scanning),
    Loaded(Box<Loaded>),
}

pub struct Scanning {
    pub handle: ScanHandle,
    pub files: u64,
    pub current: PathBuf,
    /// When the scan started, for elapsed time and throughput.
    pub started: Instant,
    /// The tree this scan was started from, brought back if the scan is
    /// cancelled or fails.
    pub previous: Option<Box<Loaded>>,
}

/// A scanned tree with everything that refers to it.
pub struct Loaded {
    pub tree: Tree,
    /// Differs for every tree and changes with it, so that a layout computed
    /// for one state is never used with another.
    pub revision: u64,
    /// The folder shown on the map.
    pub current: NodeId,
    /// When another folder was opened, for the zoom animation.
    pub opened: Instant,
    /// Block selected by click/keyboard, shown in the details panel.
    pub selected: Option<NodeId>,
    /// Number of files and folders.
    pub entries: u64,
    /// Where entries could not be read, see [`ScanUpdate::Done`].
    pub skipped: Vec<NodeId>,
    /// Folders not read because their content is only in the cloud.
    pub cloud: Vec<NodeId>,
    /// Other volumes left out of the scan (their mount points).
    pub excluded: Vec<PathBuf>,
    /// Whether the scan left out other volumes.
    one_volume: bool,
    /// Folders being scanned again, while the map stays in use.
    pub rescans: Vec<Rescan>,
    /// The largest files in the tree (side panel).
    pub top: Vec<NodeId>,
    /// File categories of the whole tree with their sizes (legend).
    pub categories: Vec<(Category, u64)>,
    /// Highlighted category, if any.
    pub filter: Option<ActiveFilter>,
    /// Items marked for a joint move to the trash.
    pub marks: Marks,
    /// The folder tree: what is unfolded in it.
    pub outline: Outline,
    pub search: Search,
}

/// A folder of the loaded tree that is being scanned again.
pub struct Rescan {
    pub id: NodeId,
    handle: ScanHandle,
    pub files: u64,
}

impl Rescan {
    fn new(tree: &Tree, id: NodeId, one_volume: bool) -> Self {
        Self {
            id,
            handle: spawn_partial_scan(tree.path_of(id), &tree.root_path, one_volume),
            files: 0,
        }
    }
}

/// A category picked in the legend, with everything derived from it.
pub struct ActiveFilter {
    pub map: CategoryFilter,
    /// Its largest files, for the side panel.
    pub top: Vec<NodeId>,
}

impl ActiveFilter {
    fn new(tree: &Tree, category: Category) -> Self {
        Self {
            map: CategoryFilter::new(tree, category),
            top: largest_files(tree, TOP_FILES, |n| Category::of(n) == category),
        }
    }
}

/// The search query and what it found, largest first.
#[derive(Default)]
pub struct Search {
    query: String,
    pub results: Vec<NodeId>,
    /// The same as a set, for the map.
    pub matches: HashSet<NodeId>,
}

impl Search {
    pub fn is_active(&self) -> bool {
        !self.query.trim().is_empty()
    }

    fn run(&mut self, tree: &Tree) {
        self.results = if self.is_active() {
            search_nodes(tree, &self.query.trim().to_lowercase(), SEARCH_CAP)
        } else {
            Vec::new()
        };
        self.matches = self.results.iter().copied().collect();
    }
}

/// Items to be moved to the trash. Names them by path, not by node id: the
/// tree may change while the user is asked or the files are being moved.
pub struct TrashRequest {
    pub paths: Vec<PathBuf>,
    pub size: u64,
    root_path: PathBuf,
    names: Vec<Vec<Box<str>>>,
}

impl Session {
    pub fn loaded(&self) -> Option<&Loaded> {
        match &self.state {
            AppState::Loaded(loaded) => Some(loaded),
            _ => None,
        }
    }

    pub fn loaded_mut(&mut self) -> Option<&mut Loaded> {
        match &mut self.state {
            AppState::Loaded(loaded) => Some(loaded),
            _ => None,
        }
    }

    /// Chooses what sizes mean, for this tree and the next ones.
    pub fn measure(&mut self, on_disk: bool) {
        self.on_disk = on_disk;
        let loaded = match &mut self.state {
            AppState::Loaded(loaded) => Some(loaded),
            // It may come back.
            AppState::Scanning(scanning) => scanning.previous.as_mut(),
            AppState::Idle => None,
        };
        if let Some(loaded) = loaded
            && loaded.tree.on_disk != on_disk
        {
            loaded.tree.measure(on_disk);
            loaded.refresh_derived();
        }
    }

    pub fn start_scan(&mut self, root: PathBuf, one_volume: bool) {
        self.last_error = None;
        let previous = match std::mem::take(&mut self.state) {
            AppState::Idle => None,
            // Replacing a scan that is still running: keep what it would restore.
            AppState::Scanning(scanning) => scanning.previous,
            AppState::Loaded(loaded) => Some(loaded),
        };
        self.state = AppState::Scanning(Scanning {
            handle: spawn_scan(root.clone(), one_volume),
            files: 0,
            current: root,
            started: Instant::now(),
            previous,
        });
    }

    /// Leaves an unfinished scan (cancelled or failed) for the tree it was
    /// started from. Takes effect at once: dropping the handle tells the thread
    /// to stop, without waiting for it, as it may be stuck on a dead mount.
    pub fn abandon_scan(&mut self) {
        if let AppState::Scanning(scanning) = &mut self.state {
            self.state = match scanning.previous.take() {
                Some(loaded) => AppState::Loaded(loaded),
                None => AppState::Idle,
            };
        }
    }

    /// Whether something runs in the background, so that [`poll`](Self::poll)
    /// has to be called again.
    pub fn is_busy(&self) -> bool {
        let scanning = match &self.state {
            AppState::Idle => false,
            AppState::Scanning(_) => true,
            AppState::Loaded(loaded) => !loaded.rescans.is_empty(),
        };
        scanning || self.volumes.is_reading()
    }

    /// Takes over what the background threads have sent. Never blocks. Returns
    /// whether there is anything new to show.
    pub fn poll(&mut self) -> bool {
        let volumes = self.volumes.poll();
        let scan = self.poll_scan();
        let mut rescans = false;
        if let AppState::Loaded(loaded) = &mut self.state
            && !loaded.rescans.is_empty()
        {
            rescans = true;
            let revision = loaded.revision;
            if let Some(error) = loaded.poll_rescans() {
                self.last_error = Some(error);
            }
            if loaded.revision != revision {
                self.volumes.invalidate();
            }
        }
        volumes || scan || rescans
    }

    fn poll_scan(&mut self) -> bool {
        let AppState::Scanning(scanning) = &mut self.state else {
            return false;
        };
        loop {
            let error = match scanning.handle.rx.try_recv() {
                Ok(ScanUpdate::Progress { files, current }) => {
                    scanning.files = scanning.files.max(files);
                    scanning.current = current;
                    continue;
                }
                Ok(ScanUpdate::Done {
                    mut tree,
                    skipped,
                    cloud,
                    excluded,
                }) => {
                    tree.measure(self.on_disk);
                    let one_volume = scanning.handle.one_volume;
                    let mut loaded = Loaded::new(tree, skipped, excluded, one_volume);
                    loaded.cloud = cloud;
                    self.state = AppState::Loaded(Box::new(loaded));
                    self.volumes.invalidate();
                    return true;
                }
                Ok(ScanUpdate::Cancelled) => None,
                Ok(ScanUpdate::Missing) => Some("The folder does not exist any more".to_owned()),
                Ok(ScanUpdate::Failed(e)) => Some(e),
                // Even without news: the clock on the screen goes on.
                Err(TryRecvError::Empty) => return true,
                // Every normal exit of the scan thread sends a final message
                // first, so a closed channel means the thread panicked.
                Err(TryRecvError::Disconnected) => Some(SCAN_DIED.to_owned()),
            };
            self.abandon_scan();
            if error.is_some() {
                self.last_error = error;
            }
            return true;
        }
    }

    /// Takes out of the tree what [`actions::trash`](crate::actions::trash)
    /// removed — a full rescan can take minutes on a whole-disk tree. A failure
    /// lands in `last_error`, never silently ignored.
    pub fn finish_trash(&mut self, request: &TrashRequest, outcome: TrashOutcome) {
        let loaded = match &mut self.state {
            AppState::Loaded(loaded) => Some(loaded),
            // A scan was started meanwhile: the old tree may still come back.
            AppState::Scanning(scanning) => scanning.previous.as_mut(),
            AppState::Idle => None,
        };
        if let Some(loaded) = loaded
            && loaded.tree.root_path == request.root_path
        {
            let tree = &loaded.tree;
            let ids: Vec<NodeId> = outcome
                .removed
                .iter()
                .filter_map(|&i| tree.find_below(tree.root(), &request.names[i]).ok())
                .collect();
            loaded.remove_nodes(&ids);
            self.volumes.invalidate();
        }
        if outcome.error.is_some() {
            self.last_error = outcome.error;
        }
    }
}

impl Loaded {
    pub fn new(tree: Tree, skipped: Vec<NodeId>, excluded: Vec<PathBuf>, one_volume: bool) -> Self {
        let mut loaded = Self {
            revision: 0,
            current: tree.root(),
            opened: Instant::now(),
            selected: None,
            entries: 0,
            skipped,
            cloud: Vec::new(),
            excluded,
            one_volume,
            rescans: Vec::new(),
            top: Vec::new(),
            categories: Vec::new(),
            filter: None,
            marks: Marks::default(),
            outline: Outline::new(&tree),
            search: Search::default(),
            tree,
        };
        loaded.refresh_derived();
        loaded
    }

    /// Shows the content of a folder on the map.
    pub fn open(&mut self, folder: NodeId) {
        if self.current != folder {
            self.current = folder;
            self.opened = Instant::now();
        }
        self.selected = None;
    }

    /// Goes to the parent of the open folder.
    pub fn go_up(&mut self) {
        if self.current != self.tree.root() {
            self.open(self.tree.node(self.current).parent);
        }
    }

    /// Jumps to an item: opens its folder and selects it.
    pub fn reveal(&mut self, id: NodeId) {
        let node = self.tree.node(id);
        self.open(if node.is_dir { id } else { node.parent });
        self.selected = Some(id);
    }

    /// Undoes what is highlighted: first the selection, then the category.
    pub fn clear_highlight(&mut self) {
        if self.selected.take().is_none() {
            self.filter = None;
        }
    }

    /// Highlights this category, or stops if it already is.
    pub fn toggle_category(&mut self, category: Category) {
        self.filter = match &self.filter {
            Some(f) if f.map.category == category => None,
            _ => Some(ActiveFilter::new(&self.tree, category)),
        };
    }

    /// Marks or unmarks an item for a joint move to the trash.
    pub fn toggle_mark(&mut self, id: NodeId) -> Result<(), String> {
        if !self.tree.path_is_exact(id) {
            return Err("This name cannot be decoded, so the item cannot be deleted".into());
        }
        self.marks.toggle(&self.tree, id);
        Ok(())
    }

    pub fn set_search(&mut self, query: &str) {
        if self.search.query != query {
            self.search.query = query.to_owned();
            self.search.run(&self.tree);
        }
    }

    /// Scans a folder again and keeps the rest.
    pub fn rescan(&mut self, id: NodeId) {
        if !self.rescans.iter().any(|r| r.id == id) {
            let rescan = Rescan::new(&self.tree, id, self.one_volume);
            self.rescans.push(rescan);
        }
    }

    pub fn trash_request(&self, ids: &[NodeId]) -> TrashRequest {
        let tree = &self.tree;
        TrashRequest {
            paths: ids.iter().map(|&id| tree.path_of(id)).collect(),
            size: ids.iter().map(|&id| tree.node(id).size).sum(),
            root_path: tree.root_path.clone(),
            names: ids
                .iter()
                .map(|&id| tree.names_below(tree.root(), id))
                .collect(),
        }
    }

    /// Polls the folders being scanned again and puts finished ones in place.
    /// Returns the last error.
    fn poll_rescans(&mut self) -> Option<String> {
        let mut error = None;
        loop {
            // Finished ones one at a time: a folder may contain another one.
            let finished = self.rescans.iter_mut().enumerate().find_map(|(i, rescan)| {
                loop {
                    match rescan.handle.rx.try_recv() {
                        Ok(ScanUpdate::Progress { files, .. }) => {
                            rescan.files = rescan.files.max(files);
                        }
                        Ok(update) => return Some((i, update)),
                        Err(TryRecvError::Empty) => return None,
                        Err(TryRecvError::Disconnected) => {
                            return Some((i, ScanUpdate::Failed(SCAN_DIED.into())));
                        }
                    }
                }
            });
            let Some((i, update)) = finished else {
                return error;
            };
            let id = self.rescans.remove(i).id;
            match update {
                ScanUpdate::Done {
                    tree,
                    skipped,
                    cloud,
                    excluded,
                } => self.replace_folder(id, tree, &skipped, &cloud, excluded),
                ScanUpdate::Missing => self.remove_nodes(&[id]),
                ScanUpdate::Failed(e) => error = Some(e),
                ScanUpdate::Cancelled | ScanUpdate::Progress { .. } => {}
            }
        }
    }

    /// Puts a new scan of folder `id` in place of its old content. What was
    /// open, selected, marked or unfolded in there is found again by name.
    fn replace_folder(
        &mut self,
        id: NodeId,
        fresh: Tree,
        new_skipped: &[NodeId],
        new_cloud: &[NodeId],
        new_excluded: Vec<PathBuf>,
    ) {
        let tree = &mut self.tree;
        let path = tree.path_of(id);
        // Rescans of folders in it are covered by this one.
        self.rescans.retain(|r| !is_inside(tree, r.id, id));
        self.skipped.retain(|&s| !is_inside(tree, s, id));
        self.cloud.retain(|&c| !is_inside(tree, c, id));
        self.excluded.retain(|e| !e.starts_with(&path));
        self.excluded.extend(new_excluded);

        let mut in_use: Vec<NodeId> = self.outline.expanded().collect();
        in_use.extend(self.marks.ids());
        in_use.extend(self.selected);
        in_use.push(self.current);
        in_use.retain(|&n| n != id && is_inside(tree, n, id));
        let names: Vec<_> = in_use
            .into_iter()
            .map(|n| (n, tree.names_below(id, n)))
            .collect();

        let base = tree.replace(id, fresh);
        let placed = |&n: &NodeId| if n == 0 { id } else { base + n };
        self.skipped.extend(new_skipped.iter().map(placed));
        self.cloud.extend(new_cloud.iter().map(placed));

        let found: HashMap<NodeId, Result<NodeId, NodeId>> = names
            .into_iter()
            .map(|(old, names)| (old, tree.find_below(id, &names)))
            .collect();
        // Ids that are not in the map lie outside the folder and stay.
        let new_id = |old: NodeId| found.get(&old).map_or(Some(old), |new| new.ok());
        self.outline.remap(new_id);
        self.marks.remap(new_id);
        self.selected = self.selected.and_then(new_id);
        // If the open folder is gone, show the nearest one that is not.
        if let Some(&(Ok(new) | Err(new))) = found.get(&self.current) {
            self.current = new;
        }
        if !tree.node(self.current).is_dir {
            self.current = tree.node(self.current).parent;
        }
        self.outline.synchronized(self.current, self.selected);
        self.refresh_derived();
    }

    /// Takes `ids`, which no longer exist on disk, out of the tree.
    pub fn remove_nodes(&mut self, ids: &[NodeId]) {
        if ids.is_empty() {
            return;
        }
        let tree = &mut self.tree;
        for &id in ids {
            // The open folder itself may have been marked from above.
            if is_inside(tree, self.current, id) {
                self.current = tree.node(id).parent;
            }
            self.marks.forget(tree, id);
            self.skipped.retain(|&s| !is_inside(tree, s, id));
            self.cloud.retain(|&c| !is_inside(tree, c, id));
            self.rescans.retain(|r| !is_inside(tree, r.id, id));
            tree.detach(id);
        }
        // A running rescan around them may have counted them already.
        for rescan in &mut self.rescans {
            if ids.iter().any(|&id| is_inside(tree, id, rescan.id)) {
                *rescan = Rescan::new(tree, rescan.id, self.one_volume);
            }
        }
        self.selected = None;
        self.refresh_derived();
    }

    /// Recomputes everything derived from the tree after it changed in place.
    fn refresh_derived(&mut self) {
        static REVISION: AtomicU64 = AtomicU64::new(1);
        self.revision = REVISION.fetch_add(1, Ordering::Relaxed);
        let tree = &self.tree;
        self.entries = tree.count();
        self.top = largest_files(tree, TOP_FILES, |_| true);
        self.categories = category::totals(tree);
        self.filter = self
            .filter
            .as_ref()
            .map(|f| ActiveFilter::new(tree, f.map.category));
        self.outline.invalidate();
        self.search.run(tree);
    }
}

/// The `n` largest files (not directories) that satisfy `keep`, biggest first. Uses a
/// bounded min-heap so it stays O(nodes · log n) with O(n) extra memory.
fn largest_files(tree: &Tree, n: usize, keep: impl Fn(&Node) -> bool) -> Vec<NodeId> {
    let mut heap: BinaryHeap<Reverse<(u64, NodeId)>> = BinaryHeap::with_capacity(n + 1);
    for (i, node) in tree.nodes.iter().enumerate() {
        if node.is_dir || node.size == 0 || !keep(node) {
            continue;
        }
        let entry = Reverse((node.size, i as NodeId));
        if heap.len() < n {
            heap.push(entry);
        } else if let Some(min) = heap.peek()
            && node.size > (min.0).0
        {
            heap.pop();
            heap.push(entry);
        }
    }
    let mut v: Vec<(u64, NodeId)> = heap.into_iter().map(|Reverse(x)| x).collect();
    v.sort_unstable_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    v.into_iter().map(|(_, id)| id).collect()
}

/// Nodes whose name contains `query_lower` (already lowercased), largest first,
/// capped at `cap`. The match is allocation-free for ASCII queries — this runs
/// over every node in the tree on each query change.
fn search_nodes(tree: &Tree, query_lower: &str, cap: usize) -> Vec<NodeId> {
    let mut out: Vec<NodeId> = tree
        .nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| contains_ignore_case(&n.name, query_lower))
        .map(|(i, _)| i as NodeId)
        .collect();
    out.sort_unstable_by(|&a, &b| tree.node(b).size.cmp(&tree.node(a).size).then(a.cmp(&b)));
    out.truncate(cap);
    out
}
