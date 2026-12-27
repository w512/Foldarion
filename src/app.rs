//! Main application: state machine and scanner-channel polling.

use crate::actions::TrashOutcome;
use crate::model::{Marks, Node, NodeId, Tree, is_inside};
use crate::scan::{ScanHandle, ScanUpdate, spawn_partial_scan, spawn_scan};
use crate::ui::category::{self, Category, CategoryFilter};
use crate::ui::outline::{self, Outline, OutlineView};
use crate::ui::treemap::{ALL_LEVELS, ColorScheme, MapView, SelectAction, ViewOpts};
use crate::ui::{breadcrumbs, icons, style, treemap};
use crate::util::{contains_ignore_case, format_bytes, format_count, truncate_middle};
use crate::volumes::{self, VolumeMonitor};
use crossbeam_channel::TryRecvError;
use eframe::egui::{self, Color32};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Storage keys (see [`FoldarionApp::save`] / [`FoldarionApp::new`]).
const LAST_DIR_KEY: &str = "last_dir";
const THEME_KEY: &str = "theme";
const SCHEME_KEY: &str = "color_scheme";
const UNITS_KEY: &str = "units";
const COLORBLIND_KEY: &str = "colorblind";
const SHOW_TOP_KEY: &str = "show_top";
const SHOW_TREE_KEY: &str = "show_tree";
const SHOW_PERCENT_KEY: &str = "show_percent";
const SHOW_LEGEND_KEY: &str = "show_legend";
const MIN_SIDE_KEY: &str = "min_side";
const LEVELS_KEY: &str = "map_levels";
const ONE_VOLUME_KEY: &str = "one_volume";
/// Allowed values of the "Min block px" slider.
const MIN_SIDE_RANGE: std::ops::RangeInclusive<f32> = 2.0..=24.0;
/// Choices for the number of levels on the map.
const LEVELS: [(u8, &str); 4] = [
    (2, "2 levels"),
    (3, "3 levels"),
    (4, "4 levels"),
    (ALL_LEVELS, "All levels"),
];
/// Smallest width of the folder tree.
const MIN_TREE_WIDTH: f32 = 170.0;
/// How many of the largest files the side panel lists.
const TOP_FILES: usize = 30;
/// Cap on search results kept.
const SEARCH_CAP: usize = 300;
/// Refresh interval for the scanned volume's free/used numbers.
const VOLUME_REFRESH: Duration = Duration::from_secs(5);
/// Refresh interval for the volume list while the "Disk…" menu is open (its
/// body runs every frame).
const VOLUMES_MENU_TTL: Duration = Duration::from_secs(2);

/// Light/dark preference; `System` follows the OS.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum ThemePref {
    #[default]
    System,
    Dark,
    Light,
}

impl ThemePref {
    const ALL: [ThemePref; 3] = [ThemePref::System, ThemePref::Dark, ThemePref::Light];

    fn label(self) -> &'static str {
        match self {
            ThemePref::System => "System",
            ThemePref::Dark => "Dark",
            ThemePref::Light => "Light",
        }
    }

    fn as_key(self) -> &'static str {
        match self {
            ThemePref::System => "system",
            ThemePref::Dark => "dark",
            ThemePref::Light => "light",
        }
    }

    fn from_key(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.as_key() == s)
    }

    fn preference(self) -> egui::ThemePreference {
        match self {
            ThemePref::System => egui::ThemePreference::System,
            ThemePref::Dark => egui::ThemePreference::Dark,
            ThemePref::Light => egui::ThemePreference::Light,
        }
    }
}

pub struct FoldarionApp {
    state: AppState,
    last_error: Option<String>,
    /// Cached treemap layout for the current level (see [`treemap::TreemapCache`]).
    treemap_cache: treemap::TreemapCache,
    /// Last folder scanned, persisted across runs; pre-fills the picker and the
    /// "rescan last" shortcut.
    last_dir: Option<PathBuf>,
    /// Treemap view options (color scheme, draw threshold, labels).
    opts: ViewOpts,
    theme: ThemePref,
    /// Whether the "largest files" side panel is shown.
    show_top: bool,
    /// Whether the folder tree is shown.
    show_tree: bool,
    /// Current search query (matches highlighted on the map + listed in the panel).
    search: String,
    /// Cached search results and the query they were computed for.
    search_for: String,
    search_results: Vec<NodeId>,
    /// Mounted volumes, read in the background (the "Disk…" menu and the
    /// free/used indicator).
    volumes: VolumeMonitor,
    /// Leave other volumes mounted below the scanned folder out of the scan.
    one_volume: bool,
    /// The keyboard/mouse help is open.
    show_help: bool,
    /// Put the cursor into the search field this frame (Cmd/Ctrl+F).
    focus_search: bool,
}

impl Default for FoldarionApp {
    fn default() -> Self {
        Self {
            state: AppState::default(),
            last_error: None,
            treemap_cache: treemap::TreemapCache::default(),
            last_dir: None,
            opts: ViewOpts::default(),
            theme: ThemePref::default(),
            show_top: false,
            show_tree: true,
            search: String::new(),
            search_for: String::new(),
            search_results: Vec::new(),
            volumes: VolumeMonitor::default(),
            one_volume: true,
            show_help: false,
            focus_search: false,
        }
    }
}

// Only one value exists at a time, so the size of the largest variant is harmless.
#[allow(clippy::large_enum_variant)]
#[derive(Default)]
enum AppState {
    #[default]
    Idle,
    Scanning {
        handle: ScanHandle,
        files: u64,
        current: PathBuf,
        /// When the scan started, for elapsed time and throughput.
        started: Instant,
        /// The loaded state this scan was started from, brought back if the
        /// scan is cancelled or fails.
        previous: Option<Box<AppState>>,
    },
    Loaded {
        tree: Tree,
        current: NodeId,
        /// Number of files and folders.
        entries: u64,
        /// Where entries could not be read, see [`ScanUpdate::Done`].
        skipped: Vec<NodeId>,
        /// Other volumes left out of the scan (their mount points).
        excluded: Vec<PathBuf>,
        /// Whether the scan left out other volumes.
        one_volume: bool,
        /// Folders being scanned again, while the map stays in use.
        rescans: Vec<Rescan>,
        /// Block selected by click/keyboard, shown in the details panel.
        selected: Option<NodeId>,
        /// The largest files in the tree (side panel), computed once at load.
        top: Vec<NodeId>,
        /// File categories of the whole tree with their sizes (legend).
        categories: Vec<(Category, u64)>,
        /// Highlighted category, if any.
        filter: Option<ActiveFilter>,
        /// Items marked for a joint move to the trash.
        marks: Marks,
        /// The folder tree: what is unfolded in it.
        outline: Outline,
    },
}

/// A folder of the loaded tree that is being scanned again.
struct Rescan {
    id: NodeId,
    handle: ScanHandle,
    files: u64,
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
struct ActiveFilter {
    map: CategoryFilter,
    /// Its largest files, for the side panel.
    top: Vec<NodeId>,
}

impl ActiveFilter {
    fn new(tree: &Tree, category: Category) -> Self {
        Self {
            map: CategoryFilter::new(tree, category),
            top: largest_files(tree, TOP_FILES, |n| Category::of(n) == category),
        }
    }
}

/// Actions requested by widgets during a frame, applied in
/// [`FoldarionApp::apply_actions`] after every panel has been drawn — so no
/// panel closure ever needs a mutable borrow of the state it renders.
#[derive(Default)]
struct FrameActions {
    /// Start scanning this folder/volume.
    scan: Option<PathBuf>,
    /// Navigate to this directory.
    drill: Option<NodeId>,
    /// Selection change from the treemap.
    select: SelectAction,
    /// Confirm-and-trash this node.
    trash: Option<NodeId>,
    /// Mark or unmark this node for a joint move to the trash.
    mark: Option<NodeId>,
    /// Remove all marks.
    clear_marks: bool,
    /// Confirm-and-trash everything marked.
    trash_marked: bool,
    /// Highlight this category, or stop if it already is.
    toggle_category: Option<Category>,
    /// Jump to this item (side-panel click): enter its folder and select it.
    reveal: Option<NodeId>,
    /// Stop the running scan.
    cancel_scan: bool,
    /// Scan this folder again and keep the rest.
    rescan: Option<NodeId>,
    /// Stop scanning single folders again.
    cancel_rescans: bool,
    /// Hide the error in the status bar.
    dismiss_error: bool,
}

impl FoldarionApp {
    /// Builds the app, restoring persisted preferences (last folder, theme, color
    /// scheme) from storage.
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        // Register the bundled icon font and the light/dark themes.
        style::install(&cc.egui_ctx);

        let mut app = Self::default();
        if let Some(storage) = cc.storage {
            app.restore(storage);
        }
        app
    }

    /// Reads what [`save`](eframe::App::save) wrote; missing or malformed
    /// values keep their defaults.
    fn restore(&mut self, storage: &dyn eframe::Storage) {
        let get = |key: &str| storage.get_string(key);
        let flag = |key: &str, value: &mut bool| {
            if let Some(s) = storage.get_string(key) {
                *value = s == "1";
            }
        };

        self.last_dir = get(LAST_DIR_KEY).map(PathBuf::from);
        if let Some(theme) = get(THEME_KEY).and_then(|s| ThemePref::from_key(&s)) {
            self.theme = theme;
        }
        if let Some(scheme) = get(SCHEME_KEY).and_then(|s| ColorScheme::from_key(&s)) {
            self.opts.scheme = scheme;
        }
        if let Some(units) = get(UNITS_KEY) {
            self.opts.binary = units != "decimal";
        }
        if let Some(px) = get(MIN_SIDE_KEY).and_then(|s| s.parse::<f32>().ok())
            && MIN_SIDE_RANGE.contains(&px)
        {
            self.opts.min_side = px;
        }
        if let Some(levels) = get(LEVELS_KEY).and_then(|s| s.parse::<u8>().ok())
            && LEVELS.iter().any(|&(n, _)| n == levels)
        {
            self.opts.levels = levels;
        }
        flag(COLORBLIND_KEY, &mut self.opts.colorblind);
        flag(SHOW_PERCENT_KEY, &mut self.opts.show_percent);
        flag(SHOW_LEGEND_KEY, &mut self.opts.show_legend);
        flag(SHOW_TOP_KEY, &mut self.show_top);
        flag(SHOW_TREE_KEY, &mut self.show_tree);
        flag(ONE_VOLUME_KEY, &mut self.one_volume);
    }

    fn start_scan(&mut self, root: PathBuf) {
        self.last_error = None;
        self.last_dir = Some(root.clone());
        // A new scan invalidates any search over the old tree.
        self.search.clear();
        self.search_for.clear();
        self.search_results.clear();
        // Node ids are only meaningful within one tree, and the root is always
        // id 0: a cache carried over to the new tree would look valid while
        // holding ids from the old one.
        self.treemap_cache = treemap::TreemapCache::default();
        let previous = match std::mem::take(&mut self.state) {
            AppState::Idle => None,
            // Replacing a scan that is still running: keep what it would restore.
            AppState::Scanning { previous, .. } => previous,
            loaded @ AppState::Loaded { .. } => Some(Box::new(loaded)),
        };
        let handle = spawn_scan(root.clone(), self.one_volume);
        self.state = AppState::Scanning {
            handle,
            files: 0,
            current: root,
            started: Instant::now(),
            previous,
        };
    }

    /// Leaves an unfinished scan (cancelled or failed) for the state it was
    /// started from. Takes effect at once: dropping the handle tells the thread
    /// to stop, without waiting for it, as it may be stuck on a dead mount.
    fn abandon_scan(&mut self) {
        let AppState::Scanning { previous, .. } = &mut self.state else {
            return;
        };
        self.state = previous.take().map(|state| *state).unwrap_or_default();
        if let AppState::Loaded { tree, .. } = &self.state {
            self.last_dir = Some(tree.root_path.clone());
        }
    }

    /// Polls the scanner channel: updates progress or switches state.
    fn poll_scan(&mut self, ctx: &egui::Context) {
        let AppState::Scanning {
            handle,
            files,
            current,
            ..
        } = &mut self.state
        else {
            return;
        };

        let mut next: Option<AppState> = None;
        let mut abandoned = false;
        loop {
            let msg = match handle.rx.try_recv() {
                Ok(msg) => msg,
                Err(TryRecvError::Empty) => break,
                // Every normal exit of the scan thread sends a final message
                // first, so a closed channel means the thread panicked.
                Err(TryRecvError::Disconnected) => {
                    self.last_error = Some("The scan stopped unexpectedly".into());
                    abandoned = true;
                    break;
                }
            };
            match msg {
                ScanUpdate::Progress {
                    files: f,
                    current: c,
                } => {
                    *files = f;
                    *current = c;
                }
                ScanUpdate::Done {
                    tree,
                    skipped,
                    excluded,
                } => {
                    let root = tree.root();
                    let top = largest_files(&tree, TOP_FILES, |_| true);
                    let categories = category::totals(&tree);
                    let entries = tree.count();
                    let outline = Outline::new(&tree);
                    next = Some(AppState::Loaded {
                        tree,
                        current: root,
                        entries,
                        skipped,
                        excluded,
                        one_volume: handle.one_volume,
                        rescans: Vec::new(),
                        selected: None,
                        top,
                        categories,
                        filter: None,
                        marks: Marks::default(),
                        outline,
                    });
                    break;
                }
                ScanUpdate::Cancelled => {
                    abandoned = true;
                    break;
                }
                ScanUpdate::Missing => {
                    self.last_error = Some("The folder does not exist any more".into());
                    abandoned = true;
                    break;
                }
                ScanUpdate::Failed(e) => {
                    self.last_error = Some(e);
                    abandoned = true;
                    break;
                }
            }
        }

        if abandoned {
            self.abandon_scan();
            return;
        }
        match next {
            Some(state) => self.state = state,
            // Still scanning: schedule the next poll. `request_repaint_after`
            // (rather than `request_repaint`) caps the loop at ~10 Hz instead of
            // pegging a core at the display's full frame rate — progress is only
            // pushed every few thousand files anyway.
            None => ctx.request_repaint_after(std::time::Duration::from_millis(100)),
        }
    }

    /// Polls the folders being scanned again and puts finished ones in place.
    fn poll_rescans(&mut self, ctx: &egui::Context) {
        loop {
            let AppState::Loaded { rescans, .. } = &mut self.state else {
                return;
            };
            // Finished ones one at a time: a folder may contain another one.
            let finished = rescans.iter_mut().enumerate().find_map(|(i, rescan)| {
                loop {
                    match rescan.handle.rx.try_recv() {
                        Ok(ScanUpdate::Progress { files, .. }) => rescan.files = files,
                        Ok(update) => return Some((i, update)),
                        Err(TryRecvError::Empty) => return None,
                        Err(TryRecvError::Disconnected) => {
                            let error = "The scan stopped unexpectedly".into();
                            return Some((i, ScanUpdate::Failed(error)));
                        }
                    }
                }
            });
            let Some((i, update)) = finished else {
                if !rescans.is_empty() {
                    ctx.request_repaint_after(Duration::from_millis(100));
                }
                return;
            };
            let id = rescans.remove(i).id;
            match update {
                ScanUpdate::Done {
                    tree,
                    skipped,
                    excluded,
                } => self.replace_folder(id, tree, &skipped, excluded),
                ScanUpdate::Missing => self.remove_nodes(&[id]),
                ScanUpdate::Failed(e) => self.last_error = Some(e),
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
        new_excluded: Vec<PathBuf>,
    ) {
        let AppState::Loaded {
            tree,
            current,
            skipped,
            excluded,
            rescans,
            selected,
            marks,
            outline,
            ..
        } = &mut self.state
        else {
            return;
        };
        let path = tree.path_of(id);
        // Rescans of folders in it are covered by this one.
        rescans.retain(|r| !is_inside(tree, r.id, id));
        skipped.retain(|&s| !is_inside(tree, s, id));
        excluded.retain(|e| !e.starts_with(&path));
        excluded.extend(new_excluded);

        let mut in_use: Vec<NodeId> = outline.expanded().collect();
        in_use.extend(marks.ids());
        in_use.extend(*selected);
        in_use.push(*current);
        in_use.retain(|&n| n != id && is_inside(tree, n, id));
        let names: Vec<_> = in_use
            .into_iter()
            .map(|n| (n, tree.names_below(id, n)))
            .collect();

        let base = tree.replace(id, fresh);
        skipped.extend(
            new_skipped
                .iter()
                .map(|&s| if s == 0 { id } else { base + s }),
        );

        let found: HashMap<NodeId, Result<NodeId, NodeId>> = names
            .into_iter()
            .map(|(old, names)| (old, tree.find_below(id, &names)))
            .collect();
        // Ids that are not in the map lie outside the folder and stay.
        let new_id = |old: NodeId| found.get(&old).map_or(Some(old), |new| new.ok());
        outline.remap(new_id);
        marks.remap(new_id);
        *selected = selected.and_then(new_id);
        // If the open folder is gone, show the nearest one that is not.
        if let Some(&(Ok(new) | Err(new))) = found.get(current) {
            *current = new;
        }
        if !tree.node(*current).is_dir {
            *current = tree.node(*current).parent;
        }
        outline.synchronized(*current, *selected);
        self.treemap_cache.level_renamed(*current);
        self.refresh_derived();
    }

    /// Picks up new volume data and, while a tree is shown, keeps its free/used
    /// numbers fresh (they go stale as other processes write to the disk). Runs
    /// on frames only — which is exactly when the numbers are visible.
    fn update_volumes(&mut self, ctx: &egui::Context) {
        self.volumes.poll();
        if matches!(self.state, AppState::Loaded { .. }) {
            self.volumes.refresh(ctx, VOLUME_REFRESH);
        }
    }

    /// Recomputes the cached search results when the query changed.
    fn update_search(&mut self, search: &str) {
        let AppState::Loaded { tree, .. } = &self.state else {
            return;
        };
        if search == self.search_for {
            return;
        }
        let q = search.trim().to_lowercase();
        let res = if q.is_empty() {
            Vec::new()
        } else {
            search_nodes(tree, &q, SEARCH_CAP)
        };
        self.search_for = search.to_string();
        self.search_results = res;
    }

    /// Opens the native folder dialog, starting at the last scanned folder.
    fn pick_folder(&self) -> Option<PathBuf> {
        let mut picker = rfd::FileDialog::new();
        if let Some(dir) = &self.last_dir {
            picker = picker.set_directory(dir);
        }
        picker.pick_folder()
    }

    /// Top toolbar: folder/disk pickers, rescan and the View menu on the left,
    /// search on the right. Result/status info lives in the bottom status bar.
    fn toolbar_ui(
        &mut self,
        ui: &mut egui::Ui,
        act: &mut FrameActions,
        opts: &mut ViewOpts,
        theme: &mut ThemePref,
        show_top: &mut bool,
        search: &mut String,
    ) {
        let binary = opts.binary;
        ui.horizontal(|ui| {
            if ui
                .add(style::primary_button(format!(
                    "{} Choose folder…",
                    icons::FOLDER_OPEN
                )))
                .clicked()
            {
                act.scan = self.pick_folder();
            }
            // Whole-disk picker: lists mounted volumes with free/total space.
            ui.menu_button(format!("{} Disk…", icons::DISK), |ui| {
                self.volumes.refresh(ui.ctx(), VOLUMES_MENU_TTL);
                ui.checkbox(&mut self.one_volume, "Skip other volumes inside")
                    .on_hover_text(
                        "Do not count external and network drives mounted inside \
                         the scanned folder or disk. Applies to the next scan.",
                    );
                ui.separator();
                let Some(vols) = self.volumes.volumes() else {
                    ui.weak("Loading…");
                    return;
                };
                if vols.is_empty() {
                    ui.label("No volumes found");
                }
                for v in vols {
                    let label = format!(
                        "{}  —  {} free / {}",
                        v.mount_point.display(),
                        format_bytes(v.available, binary),
                        format_bytes(v.total, binary),
                    );
                    if ui.button(label).clicked() {
                        act.scan = Some(v.mount_point.clone());
                        ui.close();
                    }
                }
            });
            if let AppState::Loaded { tree, .. } = &self.state
                && ui.button(format!("{} Rescan", icons::REFRESH)).clicked()
            {
                act.scan = Some(tree.root_path.clone());
            }

            // View options: color scheme, theme, labels, draw threshold.
            ui.menu_button(format!("View {}", icons::CARET_DOWN), |ui| {
                ui.weak("Color scheme");
                for s in ColorScheme::ALL {
                    ui.radio_value(&mut opts.scheme, s, s.label());
                }
                ui.separator();
                ui.weak("Theme");
                for t in ThemePref::ALL {
                    ui.radio_value(theme, t, t.label());
                }
                ui.separator();
                ui.weak("Units");
                ui.radio_value(&mut opts.binary, true, "Binary (GiB)");
                ui.radio_value(&mut opts.binary, false, "Decimal (GB)");
                ui.separator();
                ui.weak("Levels on the map");
                for (levels, label) in LEVELS {
                    ui.radio_value(&mut opts.levels, levels, label);
                }
                ui.separator();
                ui.checkbox(&mut opts.show_percent, "Show % in labels");
                ui.checkbox(&mut self.show_tree, "Folder tree");
                ui.checkbox(show_top, "Largest-files panel");
                ui.checkbox(&mut opts.show_legend, "Color legend");
                ui.checkbox(&mut opts.colorblind, "Colorblind-safe palette");
                ui.separator();
                ui.add(egui::Slider::new(&mut opts.min_side, MIN_SIDE_RANGE).text("Min block px"));
            });

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .button("?")
                    .on_hover_text("Keyboard and mouse help")
                    .clicked()
                {
                    self.show_help = true;
                }
                // Search only makes sense once a tree is loaded.
                if matches!(self.state, AppState::Loaded { .. }) {
                    self.search_ui(ui, search);
                }
            });
        });
    }

    /// The search field, laid out from right to left.
    fn search_ui(&mut self, ui: &mut egui::Ui, search: &mut String) {
        if !search.is_empty()
            && ui
                .button(icons::CLEAR)
                .on_hover_text("Clear search")
                .clicked()
        {
            search.clear();
        }
        // Explicit id: the clear button comes and goes before the field, and a
        // positional id would lose focus with it.
        let field = ui.add(
            egui::TextEdit::singleline(search)
                .id_salt("search")
                .hint_text("Search by name")
                .margin(egui::Margin::symmetric(8, 5))
                .desired_width((ui.available_width() - 32.0).clamp(60.0, 200.0)),
        );
        if std::mem::take(&mut self.focus_search) {
            field.request_focus();
        }
        // Enter ends the edit and drops focus within this same frame, so the
        // treemap's focus guard would not stop it from also drilling into the
        // selection: swallow the key here.
        if field.lost_focus() {
            ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
        }
        ui.weak(icons::SEARCH);
    }

    /// Bottom status bar: the current folder's totals on the left, disk usage on
    /// the right; errors (failed scan, failed trash, …) show in every state.
    fn status_ui(&self, ui: &mut egui::Ui, act: &mut FrameActions, binary: bool) {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            // An error needs the room more than the disk usage does.
            if self.last_error.is_none()
                && let AppState::Loaded { tree, .. } = &self.state
                && let Some(v) =
                    volumes::containing(self.volumes.volumes().unwrap_or_default(), &tree.root_path)
            {
                let details = format!(
                    "Volume {}: {} used of {}",
                    v.mount_point.display(),
                    format_bytes(v.used(), binary),
                    format_bytes(v.total, binary),
                );
                ui.weak(format!(
                    "{} free of {}",
                    format_bytes(v.available, binary),
                    format_bytes(v.total, binary),
                ))
                .on_hover_text(&details);
                let used = v.used() as f32 / v.total.max(1) as f32;
                style::meter(ui, used, 72.0).on_hover_text(&details);
                ui.weak(icons::VOLUME);
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                self.status_left_ui(ui, act, binary);
            });
        });
    }

    fn status_left_ui(&self, ui: &mut egui::Ui, act: &mut FrameActions, binary: bool) {
        match &self.state {
            AppState::Idle if self.last_error.is_none() => {
                ui.weak("Ready");
            }
            AppState::Idle => {}
            AppState::Scanning { .. } => {
                ui.weak("Scanning — press Esc to cancel");
            }
            // Instead of the totals: they are about to change, and a small
            // window has no room for both.
            AppState::Loaded { tree, rescans, .. } if !rescans.is_empty() => {
                let files: u64 = rescans.iter().map(|r| r.files).sum();
                let what = match rescans.as_slice() {
                    [one] => format!("\"{}\"", truncate_middle(&tree.node(one.id).name, 24)),
                    many => format!("{} folders", many.len()),
                };
                ui.add(egui::Spinner::new().size(14.0));
                ui.label(format!("Rescanning {what}: {} files", format_count(files)));
                if ui
                    .small_button(icons::CLEAR)
                    .on_hover_text("Stop and keep the old numbers")
                    .clicked()
                {
                    act.cancel_rescans = true;
                }
            }
            AppState::Loaded {
                tree,
                entries,
                skipped,
                excluded,
                ..
            } => {
                // The whole scan; the current folder is in the details panel.
                ui.label(format!(
                    "Total: {} in {} entries",
                    format_bytes(tree.node(tree.root()).size, binary),
                    format_count(*entries)
                ));
                if !excluded.is_empty() {
                    let n = excluded.len();
                    let plural = if n == 1 { "" } else { "s" };
                    ui.weak(format!("{n} other volume{plural} not counted"))
                        .on_hover_ui(|ui| {
                            for path in excluded.iter().take(12) {
                                ui.label(truncate_middle(&path.display().to_string(), 70));
                            }
                            if n > 12 {
                                ui.weak(format!("and {} more", n - 12));
                            }
                            ui.weak("Change this in the Disk… menu.");
                        });
                }
                if !skipped.is_empty() {
                    let n = format_count(skipped.len() as u64);
                    ui.colored_label(
                        ui.visuals().warn_fg_color,
                        format!("{} {n} skipped", icons::WARNING),
                    )
                    .on_hover_text(
                        "Some entries could not be read (no access); their \
                         sizes are missing, so totals may be under-counted.",
                    );
                }
            }
        }
        if let Some(err) = &self.last_error {
            if ui
                .small_button(icons::CLEAR)
                .on_hover_text("Dismiss this error")
                .clicked()
            {
                act.dismiss_error = true;
            }
            let text = egui::RichText::new(err).color(ui.visuals().error_fg_color);
            ui.add(egui::Label::new(text).truncate()).on_hover_text(err);
        }
    }

    /// Details panel, always present in `Loaded` (shows the current folder when
    /// nothing is selected) so selecting/deselecting a block does not resize
    /// the map.
    fn details_ui(&self, ui: &mut egui::Ui, binary: bool) {
        if let AppState::Loaded {
            tree,
            current,
            selected,
            ..
        } = &self.state
        {
            let sel = selected.unwrap_or(*current);
            let is_selection = selected.is_some();
            let frame = style::bar_frame(ui);
            egui::Panel::bottom("details")
                .frame(frame)
                .show_inside(ui, |ui| {
                    details_panel(ui, tree, sel, is_selection, binary);
                });
        }
    }

    /// Left side panel: the folder tree.
    fn outline_ui(
        &mut self,
        ui: &mut egui::Ui,
        act: &mut FrameActions,
        opts: ViewOpts,
        keyboard: bool,
    ) {
        let AppState::Loaded {
            tree,
            current,
            selected,
            filter,
            marks,
            outline,
            ..
        } = &mut self.state
        else {
            return;
        };
        if !self.show_tree {
            return;
        }
        let frame = style::bar_frame(ui);
        // Leave most of a small window to the map.
        let max = (ui.available_width() * 0.4).max(MIN_TREE_WIDTH);
        let panel = egui::Panel::left("tree")
            .frame(frame)
            .default_size(270.0)
            .resizable(true)
            .size_range(MIN_TREE_WIDTH..=max)
            .show_inside(ui, |ui| {
                ui.label(egui::RichText::new("Folders").size(15.0).strong());
                ui.add_space(2.0);
                let view = OutlineView {
                    current: *current,
                    selected: *selected,
                    opts,
                    marks,
                    filter: filter.as_ref().map(|f| &f.map),
                    keyboard,
                };
                let action = outline::show(ui, tree, &view, outline);
                match action.open {
                    Some(id) if tree.node(id).is_dir => act.drill = Some(id),
                    file => act.reveal = file,
                }
                act.mark = action.mark;
                act.trash = action.trash;
                act.rescan = action.rescan;
            });
        // The arrow keys go where the last click was.
        ui.input(|i| {
            if i.pointer.any_pressed()
                && let Some(pos) = i.pointer.interact_pos()
            {
                outline.active = panel.response.rect.contains(pos);
            }
        });
    }

    /// Right side panel: largest files, or search results when searching.
    fn side_panel_ui(
        &self,
        ui: &mut egui::Ui,
        act: &mut FrameActions,
        binary: bool,
        show_top: bool,
        search: &str,
    ) {
        let searching = !search.trim().is_empty();
        let AppState::Loaded {
            tree,
            top,
            selected,
            filter,
            marks,
            ..
        } = &self.state
        else {
            return;
        };
        if !show_top && !searching && filter.is_none() {
            return;
        }
        let frame = style::bar_frame(ui);
        egui::Panel::right("side")
            .frame(frame)
            .default_size(250.0)
            .resizable(true)
            .size_range(160.0..=460.0)
            .show_inside(ui, |ui| {
                let (title, ids): (String, &[NodeId]) = if searching {
                    // The list is capped, so a full one may be missing matches.
                    let n = self.search_results.len();
                    let more = if n >= SEARCH_CAP { "+" } else { "" };
                    (format!("Found: {n}{more}"), &self.search_results)
                } else if let Some(filter) = filter {
                    let size = filter.map.bytes_in(tree.root());
                    let label = filter.map.category.label();
                    let title = format!("{label}: {}", format_bytes(size, binary));
                    (title, &filter.top)
                } else {
                    ("Largest files".to_string(), top.as_slice())
                };
                let title = egui::RichText::new(title).size(15.0).strong();
                ui.horizontal(|ui| {
                    ui.label(title);
                    if !searching
                        && let Some(filter) = filter
                        && ui
                            .small_button(icons::CLEAR)
                            .on_hover_text("Show all file types")
                            .clicked()
                    {
                        act.toggle_category = Some(filter.map.category);
                    }
                });
                ui.add_space(2.0);
                if ids.is_empty() {
                    ui.weak(if searching { "No matches" } else { "No files" });
                }
                // Bars are relative to the biggest (first) entry.
                let max = ids.first().map_or(1, |&id| tree.node(id).size.max(1));
                egui::ScrollArea::vertical()
                    .auto_shrink(false)
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        for &id in ids {
                            let share = tree.node(id).size as f32 / max as f32;
                            let state = RowState {
                                selected: *selected == Some(id),
                                marked: marks.covers(tree, id),
                            };
                            if item_row(ui, tree, id, share, state, binary)
                                .on_hover_text(tree.path_of(id).display().to_string())
                                .clicked()
                            {
                                if ui.input(|i| i.modifiers.command) {
                                    act.mark = Some(id);
                                } else {
                                    act.reveal = Some(id);
                                }
                            }
                        }
                    });
            });
    }

    /// Bar with the marked items, shown while there are any.
    fn marks_ui(&self, ui: &mut egui::Ui, act: &mut FrameActions, binary: bool) {
        let AppState::Loaded { tree, marks, .. } = &self.state else {
            return;
        };
        if marks.is_empty() {
            return;
        }
        let frame = style::bar_frame(ui);
        egui::Panel::bottom("marks")
            .frame(frame)
            .show_inside(ui, |ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let trash = style::danger_button(format!("{} Move to trash…", icons::TRASH));
                    act.trash_marked = ui.add(trash).clicked();
                    act.clear_marks = ui.button("Unmark all").clicked();
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        let n = marks.ids().len();
                        let total = format_bytes(marks.total_size(tree), binary);
                        ui.label(egui::RichText::new(format!("Marked: {n}, {total}")).strong())
                            .on_hover_ui(|ui| {
                                for &id in marks.ids().iter().take(15) {
                                    let path = tree.path_of(id).display().to_string();
                                    let size = format_bytes(tree.node(id).size, binary);
                                    ui.label(format!("{size}  {}", truncate_middle(&path, 70)));
                                }
                                if n > 15 {
                                    ui.weak(format!("and {} more", n - 15));
                                }
                            });
                    });
                });
            });
    }

    /// Central panel: the treemap in `Loaded`, a progress screen in
    /// `Scanning`, an empty-state hint in `Idle`.
    fn central_ui(
        &mut self,
        ui: &mut egui::Ui,
        act: &mut FrameActions,
        opts: ViewOpts,
        search: &str,
        keyboard: bool,
    ) {
        // Blocks matching the active search get an outline; the set mirrors the
        // (capped) results list so the map and the side panel agree.
        let matches: HashSet<NodeId> = if search.trim().is_empty() {
            HashSet::new()
        } else {
            self.search_results.iter().copied().collect()
        };
        if matches!(self.state, AppState::Idle) {
            egui::CentralPanel::default().show_inside(ui, |ui| self.welcome_ui(ui, act));
            return;
        }
        let treemap_cache = &mut self.treemap_cache;
        egui::CentralPanel::default().show_inside(ui, |ui| match &self.state {
            AppState::Loaded {
                tree,
                current,
                selected,
                categories,
                filter,
                marks,
                outline,
                ..
            } => {
                let filter = filter.as_ref().map(|f| &f.map);
                let active = filter.map(|f| f.category);
                if let Some(clicked) = treemap::legend_ui(ui, opts, categories, active) {
                    act.toggle_category = Some(clicked);
                }
                let view = MapView {
                    current: *current,
                    selected: *selected,
                    opts,
                    matches: &matches,
                    marks,
                    filter,
                    keyboard: keyboard && !(self.show_tree && outline.active),
                };
                let action = treemap::show(ui, tree, &view, treemap_cache);
                act.drill = act.drill.or(action.drill_into);
                act.select = action.select;
                act.trash = act.trash.or(action.trash);
                act.rescan = act.rescan.or(action.rescan);
                act.mark = act.mark.or(action.mark);
            }
            AppState::Scanning {
                files,
                current,
                started,
                ..
            } => {
                ui.vertical_centered(|ui| {
                    ui.add_space(ui.available_height() * 0.32);
                    ui.add(egui::Spinner::new().size(36.0).color(style::ACCENT));
                    ui.add_space(12.0);
                    ui.label(
                        egui::RichText::new(format!("{} files", format_count(*files)))
                            .size(26.0)
                            .strong(),
                    );
                    ui.label(scanning_stats(*files, *started));
                    ui.add_space(4.0);
                    ui.weak(truncate_middle(&current.display().to_string(), 70));
                    ui.add_space(14.0);
                    if ui.button(format!("{} Cancel", icons::CANCEL)).clicked() {
                        act.cancel_scan = true;
                    }
                });
            }
            AppState::Idle => {}
        });
    }

    /// Start screen: what to do first, plus the gestures that are otherwise
    /// hard to discover.
    fn welcome_ui(&self, ui: &mut egui::Ui, act: &mut FrameActions) {
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() * 0.2);
            ui.label(
                egui::RichText::new(icons::EMPTY)
                    .size(64.0)
                    .color(style::ACCENT),
            );
            ui.label(
                egui::RichText::new("See what takes up your disk")
                    .size(24.0)
                    .strong(),
            );
            ui.weak("Choose a folder or a disk, or drop a folder into this window.");
            ui.add_space(14.0);
            let choose = format!("{} Choose folder…", icons::FOLDER_OPEN);
            if ui.add(style::primary_button(choose)).clicked() {
                act.scan = self.pick_folder();
            }
            if let Some(dir) = &self.last_dir {
                let path = dir.display().to_string();
                let label = format!(
                    "{} Scan again: {}",
                    icons::REFRESH,
                    truncate_middle(&path, 44)
                );
                if ui.button(label).on_hover_text(path).clicked() {
                    act.scan = Some(dir.clone());
                }
            }
            ui.add_space(28.0);
            ui.weak("On the map: double-click opens a folder, Backspace goes back up,");
            ui.weak("right-click shows actions. Press ? for all keys.");
        });
    }

    /// Applies the actions collected during the frame. Scanning wins over
    /// drilling; drilling wins over a same-frame selection (a double-click
    /// also fires a single click) and resets the selection.
    fn apply_actions(&mut self, act: FrameActions, window: &eframe::Frame) {
        if act.dismiss_error {
            self.last_error = None;
        }
        if act.cancel_scan {
            self.abandon_scan();
        }
        if let Some(dir) = act.scan {
            self.start_scan(dir);
        } else if let Some(id) = act.drill {
            if let AppState::Loaded {
                current, selected, ..
            } = &mut self.state
            {
                *current = id;
                *selected = None;
            }
        } else if let AppState::Loaded { selected, .. } = &mut self.state {
            match act.select {
                SelectAction::Set(id) => *selected = Some(id),
                SelectAction::Clear => *selected = None,
                SelectAction::Keep => {}
            }
        }

        // Reveal (from the side panel): jump to the item's folder and select it.
        if let Some(id) = act.reveal
            && let AppState::Loaded {
                tree,
                current,
                selected,
                ..
            } = &mut self.state
        {
            let (is_dir, parent) = {
                let n = tree.node(id);
                (n.is_dir, n.parent)
            };
            *current = if is_dir { id } else { parent };
            *selected = Some(id);
        }

        if let AppState::Loaded {
            tree,
            marks,
            filter,
            rescans,
            one_volume,
            ..
        } = &mut self.state
        {
            if act.cancel_rescans {
                rescans.clear();
            }
            if let Some(id) = act.rescan
                && !rescans.iter().any(|r| r.id == id)
            {
                rescans.push(Rescan::new(tree, id, *one_volume));
            }
            if let Some(category) = act.toggle_category {
                *filter = match filter {
                    Some(f) if f.map.category == category => None,
                    _ => Some(ActiveFilter::new(tree, category)),
                };
            }
            if act.clear_marks {
                marks.clear();
            }
            if let Some(id) = act.mark {
                if tree.path_is_exact(id) {
                    marks.toggle(tree, id);
                } else {
                    self.last_error =
                        Some("This name cannot be decoded, so the item cannot be deleted".into());
                }
            }
            if act.trash_marked {
                let ids = marks.ids().to_vec();
                self.trash(&ids, window);
            } else if let Some(id) = act.trash {
                self.trash(&[id], window);
            }
        }
    }

    /// Asks to confirm, moves the nodes to the trash and patches the tree in
    /// place — a full rescan can take minutes on a whole-disk tree (the Rescan
    /// button stays as the from-scratch fallback). A failure lands in
    /// `last_error` (status bar) — never silently ignored.
    fn trash(&mut self, ids: &[NodeId], window: &eframe::Frame) {
        let AppState::Loaded { tree, .. } = &self.state else {
            return;
        };
        let paths: Vec<PathBuf> = ids.iter().map(|&id| tree.path_of(id)).collect();
        let size = ids.iter().map(|&id| tree.node(id).size).sum();
        let total = format_bytes(size, self.opts.binary);
        if let TrashOutcome::Done { removed, error } =
            crate::actions::confirm_and_trash(&paths, &total, window)
        {
            let removed: Vec<NodeId> = removed.into_iter().map(|i| ids[i]).collect();
            self.remove_nodes(&removed);
            if error.is_some() {
                self.last_error = error;
            }
        }
    }

    /// Takes `ids`, which no longer exist on disk, out of the tree.
    fn remove_nodes(&mut self, ids: &[NodeId]) {
        let AppState::Loaded {
            tree,
            current,
            skipped,
            rescans,
            one_volume,
            selected,
            marks,
            ..
        } = &mut self.state
        else {
            return;
        };
        if ids.is_empty() {
            return;
        }
        for &id in ids {
            // The open folder itself may have been marked from above.
            if is_inside(tree, *current, id) {
                *current = tree.node(id).parent;
            }
            marks.forget(tree, id);
            skipped.retain(|&s| !is_inside(tree, s, id));
            rescans.retain(|r| !is_inside(tree, r.id, id));
            tree.detach(id);
        }
        // A running rescan around them may have counted them already.
        for rescan in rescans {
            if ids.iter().any(|&id| is_inside(tree, id, rescan.id)) {
                *rescan = Rescan::new(tree, rescan.id, *one_volume);
            }
        }
        *selected = None;
        self.refresh_derived();
    }

    /// Recomputes everything derived from the tree after it changed in place,
    /// and drops caches that refer to the old one.
    fn refresh_derived(&mut self) {
        let AppState::Loaded {
            tree,
            entries,
            top,
            categories,
            filter,
            outline,
            ..
        } = &mut self.state
        else {
            return;
        };
        *entries = tree.count();
        *top = largest_files(tree, TOP_FILES, |_| true);
        *categories = category::totals(tree);
        *filter = filter
            .as_ref()
            .map(|f| ActiveFilter::new(tree, f.map.category));
        outline.invalidate();
        // Re-read the free/used numbers without waiting for the usual interval.
        self.volumes.invalidate();
        self.treemap_cache.invalidate();
        self.search_for.clear();
        // Not recomputed before the next frame, and ids may be gone.
        self.search_results.clear();
    }
}

impl eframe::App for FoldarionApp {
    /// Persists preferences. The window geometry is persisted by eframe itself
    /// (the `persistence` feature + `persist_window`).
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        if let Some(dir) = &self.last_dir {
            storage.set_string(LAST_DIR_KEY, dir.display().to_string());
        }
        storage.set_string(THEME_KEY, self.theme.as_key().to_string());
        storage.set_string(SCHEME_KEY, self.opts.scheme.as_key().to_string());
        storage.set_string(
            UNITS_KEY,
            if self.opts.binary {
                "binary"
            } else {
                "decimal"
            }
            .to_string(),
        );
        storage.set_string(LEVELS_KEY, self.opts.levels.to_string());
        storage.set_string(MIN_SIDE_KEY, self.opts.min_side.to_string());
        for (key, on) in [
            (COLORBLIND_KEY, self.opts.colorblind),
            (SHOW_PERCENT_KEY, self.opts.show_percent),
            (SHOW_LEGEND_KEY, self.opts.show_legend),
            (SHOW_TOP_KEY, self.show_top),
            (SHOW_TREE_KEY, self.show_tree),
            (ONE_VOLUME_KEY, self.one_volume),
        ] {
            storage.set_string(key, if on { "1" } else { "0" }.to_string());
        }
    }

    /// Called before each `ui` (including when the window is hidden but a repaint
    /// was requested) — poll the scanner channel here, without drawing.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_scan(ctx);
        self.poll_rescans(ctx);
        self.update_volumes(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        // Actions collected while drawing, applied at the end of the frame.
        let mut act = FrameActions::default();

        // View controls are edited on locals (`ViewOpts` is `Copy`) so the
        // panel closures never borrow `self` twice; written back at the end.
        let mut opts = self.opts;
        let mut theme = self.theme;
        let mut show_top = self.show_top;
        let mut search = std::mem::take(&mut self.search);

        // Global keyboard shortcuts, ignored while a text field (search) is
        // focused so typing does not navigate. Arrows/Enter are handled inside
        // the treemap (also guarded there).
        let help_open = self.show_help;
        let typing = help_open || ui.ctx().egui_wants_keyboard_input();
        let (mut go_up, mut esc, mut switch) = (false, false, false);
        ui.input(|i| {
            go_up = !typing && i.key_pressed(egui::Key::Backspace);
            esc = !typing && i.key_pressed(egui::Key::Escape);
            switch = !typing && i.modifiers.is_none() && i.key_pressed(egui::Key::T);
        });
        let (help_key, find_key) = ui.input_mut(|i| {
            // As text, so it works wherever "?" is on the keyboard layout.
            let question = i.events.iter().any(|e| *e == egui::Event::Text("?".into()));
            let help = i.key_pressed(egui::Key::F1) || (question && (help_open || !typing));
            (help, i.consume_key(egui::Modifiers::COMMAND, egui::Key::F))
        });
        if help_key {
            self.show_help = !help_open;
        }
        self.focus_search = find_key && !help_open;

        // Drag-and-drop a folder onto the window to scan it.
        let dropped_dir = ui.ctx().input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .find(|p| p.is_dir())
        });
        if let Some(dir) = dropped_dir {
            act.scan = Some(dir);
        }

        let bar = style::bar_frame(ui);
        egui::Panel::top("toolbar")
            .frame(bar)
            .show_inside(ui, |ui| {
                self.toolbar_ui(
                    ui,
                    &mut act,
                    &mut opts,
                    &mut theme,
                    &mut show_top,
                    &mut search,
                );
            });

        // Apply theme (may have changed in the View menu this frame).
        ui.ctx().set_theme(theme.preference());

        self.update_search(&search);

        if let AppState::Loaded { tree, current, .. } = &self.state {
            egui::Panel::top("breadcrumbs")
                .frame(bar)
                .show_inside(ui, |ui| {
                    if let Some(target) = breadcrumbs::show(ui, tree, *current) {
                        act.drill = Some(target);
                    }
                });
        }

        // Status bar first among the bottom panels so it pins to the bottom edge.
        egui::Panel::bottom("status")
            .frame(bar)
            .show_inside(ui, |ui| self.status_ui(ui, &mut act, opts.binary));
        self.details_ui(ui, opts.binary);
        self.marks_ui(ui, &mut act, opts.binary);
        if switch && let AppState::Loaded { outline, .. } = &mut self.state {
            // Going to the tree also brings it up.
            outline.active = !(outline.active && self.show_tree);
            self.show_tree |= outline.active;
        }
        self.outline_ui(ui, &mut act, opts, !help_open);
        self.side_panel_ui(ui, &mut act, opts.binary, show_top, &search);
        self.central_ui(ui, &mut act, opts, &search, !help_open);
        drop_overlay(ui);
        if self.show_help {
            self.show_help = !help_ui(ui.ctx());
        }

        // Esc: cancel a running scan, or undo what is highlighted when loaded.
        if esc {
            match &mut self.state {
                AppState::Scanning { .. } => act.cancel_scan = true,
                // First the selection, then the highlighted category.
                AppState::Loaded {
                    selected, filter, ..
                } => {
                    if selected.take().is_none() {
                        *filter = None;
                    }
                }
                AppState::Idle => {}
            }
        }
        // Backspace: go up one level.
        if go_up
            && let AppState::Loaded { tree, current, .. } = &self.state
            && *current != tree.root()
        {
            act.drill = Some(tree.node(*current).parent);
        }

        // Write view controls back (they may have changed in the toolbar). Must
        // precede `apply_actions`, which may reset some of them (a new scan
        // clears the search).
        self.opts = opts;
        self.theme = theme;
        self.show_top = show_top;
        self.search = search;

        self.apply_actions(act, frame);
    }
}

/// The `n` largest files (not directories) that satisfy `keep`, biggest first. Uses a
/// bounded min-heap so it stays O(nodes · log n) with O(n) extra memory.
fn largest_files(tree: &Tree, n: usize, keep: impl Fn(&Node) -> bool) -> Vec<NodeId> {
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;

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

/// Scan throughput and elapsed time.
fn scanning_stats(files: u64, started: Instant) -> String {
    let elapsed = started.elapsed().as_secs_f64();
    let rate = if elapsed > 0.0 {
        files as f64 / elapsed
    } else {
        0.0
    };
    format!("{} files/s · {elapsed:.0} s", format_count(rate as u64))
}

/// The keyboard and mouse help. Returns whether it was closed.
fn help_ui(ctx: &egui::Context) -> bool {
    let command = if cfg!(target_os = "macos") {
        "Cmd"
    } else {
        "Ctrl"
    };
    let modal = egui::Modal::new(egui::Id::new("help")).show(ctx, |ui| {
        ui.label(
            egui::RichText::new("Keyboard and mouse")
                .size(18.0)
                .strong(),
        );
        ui.add_space(6.0);
        egui::Grid::new("help_grid")
            .num_columns(2)
            .spacing([24.0, 8.0])
            .show(ui, |ui| {
                for (keys, action) in [
                    ("Click", "Select a block"),
                    ("Double-click, Enter", "Open a folder"),
                    ("Backspace", "Go up one level"),
                    ("Arrow keys", "Move the selection"),
                    ("T", "Use the arrow keys in the folder tree or on the map"),
                    ("Right-click", "Reveal, copy path, rescan, move to trash"),
                    (&format!("{command}+click, Space"), "Mark for deletion"),
                    ("Click in the legend", "Highlight a file type"),
                    (&format!("{command}+F"), "Search by name"),
                    ("Esc", "Cancel the scan, clear the selection"),
                    ("?, F1", "Show or hide this help"),
                ] {
                    ui.strong(keys);
                    ui.label(action);
                    ui.end_row();
                }
            });
        ui.add_space(8.0);
        ui.vertical_centered(|ui| ui.button("Close").clicked())
            .inner
    });
    modal.inner || modal.should_close()
}

/// Highlights the window while something is dragged over it.
fn drop_overlay(ui: &egui::Ui) {
    if ui.ctx().input(|i| i.raw.hovered_files.is_empty()) {
        return;
    }
    let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::new("drop_overlay"));
    let painter = ui.ctx().layer_painter(layer);
    let rect = ui.ctx().content_rect();
    painter.rect_filled(rect, 0.0, Color32::from_black_alpha(225));
    painter.rect_stroke(
        rect.shrink(12.0),
        10.0,
        egui::Stroke::new(3.0_f32, style::ACCENT),
        egui::StrokeKind::Inside,
    );
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        "Drop a folder to scan it",
        egui::FontId::proportional(24.0),
        Color32::WHITE,
    );
}

/// How a side-panel row relates to the map.
#[derive(Clone, Copy)]
struct RowState {
    selected: bool,
    marked: bool,
}

/// A clickable side-panel row: name on the left, size on the right, over a bar
/// showing `share` of the biggest entry.
fn item_row(
    ui: &mut egui::Ui,
    tree: &Tree,
    id: NodeId,
    share: f32,
    state: RowState,
    binary: bool,
) -> egui::Response {
    use egui::text::{LayoutJob, TextWrapping};

    let node = tree.node(id);
    let size = egui::vec2(ui.available_width(), 26.0);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let bytes = format_bytes(node.size, binary);
    response.widget_info(|| {
        let text = format!("{} {bytes}", node.name);
        egui::WidgetInfo::selected(egui::WidgetType::Button, true, state.selected, text)
    });
    if !ui.is_rect_visible(rect) {
        return response;
    }

    let visuals = ui.visuals();
    let painter = ui.painter();
    let mut bar = rect;
    bar.set_width(rect.width() * share.clamp(0.0, 1.0));
    painter.rect_filled(bar, 4.0, style::ACCENT.gamma_multiply(0.22));
    if response.hovered() || response.has_focus() {
        painter.rect_filled(rect, 4.0, visuals.text_color().gamma_multiply(0.09));
    }
    if state.selected || state.marked {
        let color = if state.marked {
            style::DANGER
        } else {
            style::ACCENT
        };
        let stroke = egui::Stroke::new(1.5_f32, color);
        painter.rect_stroke(rect, 4.0, stroke, egui::StrokeKind::Inside);
    }

    let area = rect.shrink2(egui::vec2(8.0, 0.0));
    let line = |text: String, color: Color32, width: f32| {
        let mut job = LayoutJob::simple_singleline(text, egui::FontId::proportional(13.0), color);
        job.wrap = TextWrapping::truncate_at_width(width);
        painter.layout_job(job)
    };
    let bytes = line(bytes, visuals.weak_text_color(), f32::INFINITY);
    let name = if node.name.is_empty() {
        "/"
    } else {
        &*node.name
    };
    let name_width = (area.width() - bytes.size().x - 10.0).max(0.0);
    let name = line(name.to_owned(), visuals.text_color(), name_width);
    let y = |galley: &egui::Galley| rect.center().y - galley.size().y / 2.0;
    let name_pos = egui::pos2(area.min.x, y(&name));
    let bytes_pos = egui::pos2(area.max.x - bytes.size().x, y(&bytes));
    painter.galley(name_pos, name, Color32::PLACEHOLDER);
    painter.galley(bytes_pos, bytes, Color32::PLACEHOLDER);
    response
}

/// Bottom panel with details of `sel`. When nothing is selected the app passes
/// the current folder (`is_selection == false`), so the panel is always present
/// and the map does not resize on select/deselect.
fn details_panel(ui: &mut egui::Ui, tree: &Tree, sel: NodeId, is_selection: bool, binary: bool) {
    let node = tree.node(sel);
    let right = egui::Layout::right_to_left(egui::Align::Center);
    let left = egui::Layout::left_to_right(egui::Align::Center);
    let row = egui::vec2(ui.available_width(), 20.0);

    // Name on the left, size on the right; the name gives way when space is short.
    ui.allocate_ui_with_layout(row, right, |ui| {
        ui.label(
            egui::RichText::new(format_bytes(node.size, binary))
                .size(15.0)
                .strong(),
        );
        if node.is_dir {
            let items = tree.children(sel).count() as u64;
            let noun = if items == 1 { "item" } else { "items" };
            ui.weak(format!("{} {noun}", format_count(items)));
        }
        ui.with_layout(left, |ui| {
            let icon = if node.is_dir {
                icons::FOLDER
            } else {
                icons::FILE
            };
            let name = if node.name.is_empty() {
                "/"
            } else {
                &*node.name
            };
            let text = egui::RichText::new(format!("{icon} {name}")).size(15.0);
            ui.add(egui::Label::new(text.strong()).truncate());
        });
    });

    // Path on the left; shares on the right (one if the parent is the root).
    let root = tree.root();
    let mut shares: Vec<(&str, NodeId)> = Vec::new();
    if sel != root {
        shares.push(("of total", root));
        if node.parent != root {
            shares.push(("of parent", node.parent));
        }
    }
    ui.allocate_ui_with_layout(row, right, |ui| {
        for (label, whole) in shares {
            let share = node.size as f64 / tree.node(whole).size.max(1) as f64;
            ui.weak(label);
            ui.label(format!("{:.1}%", share * 100.0));
            style::meter(ui, share as f32, 48.0);
        }
        if !is_selection {
            ui.weak("Click a block for details");
        }
        ui.with_layout(left, |ui| {
            let path = tree.path_of(sel).display().to_string();
            ui.add(egui::Label::new(egui::RichText::new(&path).weak()).truncate())
                .on_hover_text(path);
        });
    });
}

#[cfg(test)]
mod tests {
    //! Whole-app regression tests: frames are run headlessly through egui.

    use super::*;
    use eframe::App;
    use egui::{Event, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2};
    use std::path::Path;

    struct Harness {
        ctx: egui::Context,
        app: FoldarionApp,
        /// What the last frame drew.
        shapes: Vec<egui::epaint::ClippedShape>,
    }

    impl Harness {
        /// An app that has scanned `root` and drawn a few frames of it.
        fn loaded(root: &Path) -> Self {
            let ctx = egui::Context::default();
            icons::install(&ctx);
            let mut h = Self {
                ctx,
                app: FoldarionApp::default(),
                shapes: Vec::new(),
            };
            h.scan(root);
            h
        }

        fn scan(&mut self, root: &Path) {
            self.app.start_scan(root.to_path_buf());
            let deadline = Instant::now() + Duration::from_secs(20);
            while matches!(self.app.state, AppState::Scanning { .. }) {
                assert!(Instant::now() < deadline, "scan did not finish");
                std::thread::sleep(Duration::from_millis(5));
                self.app.poll_scan(&self.ctx);
            }
            assert!(self.app.last_error.is_none(), "{:?}", self.app.last_error);
            for _ in 0..3 {
                self.frame(vec![]);
            }
        }

        fn frame(&mut self, events: Vec<Event>) {
            self.frame_with(RawInput {
                events,
                ..Default::default()
            });
        }

        fn frame_with(&mut self, input: RawInput) {
            let mut frame = eframe::Frame::_new_kittest();
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 700.0))),
                ..input
            };
            let output = self.ctx.run_ui(input, |ui| self.app.ui(ui, &mut frame));
            self.shapes = output.shapes;
        }

        fn act(&mut self, act: FrameActions) {
            self.app.apply_actions(act, &eframe::Frame::_new_kittest());
        }

        fn key(&mut self, key: Key) {
            self.frame(vec![Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }]);
        }

        fn click(&mut self, pos: Pos2) {
            for pressed in [true, false] {
                self.frame(vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ]);
            }
        }

        fn loaded_state(&mut self) -> (&Tree, NodeId, &mut Option<NodeId>) {
            match &mut self.app.state {
                AppState::Loaded {
                    tree,
                    current,
                    selected,
                    ..
                } => (tree, *current, selected),
                _ => panic!("no tree loaded"),
            }
        }
    }

    /// A folder with a big subfolder and a number of small files.
    fn sample_dir() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        std::fs::write(dir.path().join("sub/x"), vec![0; 90_000]).unwrap();
        for i in 0..20 {
            std::fs::write(dir.path().join(format!("f{i}")), vec![0; 1000]).unwrap();
        }
        dir
    }

    #[test]
    fn rescan_with_a_smaller_tree_drops_the_cached_layout() {
        let big = sample_dir();
        let mut h = Harness::loaded(big.path());
        let small = tempfile::tempdir().unwrap();
        std::fs::write(small.path().join("only"), b"abc").unwrap();
        // Used to panic: cached cells held ids of the previous, larger tree.
        h.scan(small.path());
        assert_eq!(h.loaded_state().0.nodes.len(), 2);
    }

    #[test]
    fn dead_scan_thread_is_reported_instead_of_scanning_forever() {
        let (tx, rx) = crossbeam_channel::unbounded();
        let mut app = FoldarionApp {
            state: AppState::Scanning {
                handle: ScanHandle::from_receiver(rx),
                files: 0,
                current: PathBuf::new(),
                started: Instant::now(),
                previous: None,
            },
            ..Default::default()
        };
        let ctx = egui::Context::default();
        app.poll_scan(&ctx);
        assert!(matches!(app.state, AppState::Scanning { .. }));

        drop(tx); // what a panicking scan thread does
        app.poll_scan(&ctx);
        assert!(matches!(app.state, AppState::Idle));
        assert!(app.last_error.is_some());
    }

    #[test]
    fn cancelling_or_failing_a_scan_brings_the_previous_map_back() {
        let dir = sample_dir();
        let mut h = Harness::loaded(dir.path());
        let (tree, root, _) = h.loaded_state();
        let entries = tree.nodes.len();
        let sub = tree.children(root).find(|&c| tree.node(c).is_dir).unwrap();
        h.act(FrameActions {
            drill: Some(sub),
            ..Default::default()
        });

        // Cancelled with Esc, also after one scan replaced another.
        h.app.start_scan(dir.path().join("sub"));
        h.app.start_scan(dir.path().join("sub"));
        h.key(Key::Escape);
        let (tree, current, _) = h.loaded_state();
        assert_eq!((tree.nodes.len(), current), (entries, sub));
        assert_eq!(h.app.last_dir.as_deref(), Some(dir.path()));

        // Failed: the map is back and the error is shown.
        h.app.start_scan(dir.path().join("missing"));
        let deadline = Instant::now() + Duration::from_secs(20);
        while matches!(h.app.state, AppState::Scanning { .. }) {
            assert!(Instant::now() < deadline, "scan did not finish");
            std::thread::sleep(Duration::from_millis(5));
            h.app.poll_scan(&h.ctx);
        }
        assert_eq!(h.loaded_state().0.nodes.len(), entries);
        assert!(h.app.last_error.is_some());

        h.act(FrameActions {
            dismiss_error: true,
            ..Default::default()
        });
        assert!(h.app.last_error.is_none());
        h.frame(vec![]);
    }

    #[test]
    fn view_settings_survive_a_restart() {
        #[derive(Default)]
        struct Memory(std::collections::HashMap<String, String>);
        impl eframe::Storage for Memory {
            fn get_string(&self, key: &str) -> Option<String> {
                self.0.get(key).cloned()
            }
            fn set_string(&mut self, key: &str, value: String) {
                self.0.insert(key.to_owned(), value);
            }
            fn flush(&mut self) {}
        }

        // Every value differs from its default.
        let mut app = FoldarionApp {
            show_top: true,
            one_volume: false,
            show_tree: false,
            ..Default::default()
        };
        app.opts.min_side = 11.5;
        app.opts.levels = ALL_LEVELS;
        app.opts.show_percent = false;
        app.opts.show_legend = false;
        app.opts.colorblind = true;
        app.opts.binary = false;
        let mut storage = Memory::default();
        app.save(&mut storage);

        let mut restored = FoldarionApp::default();
        restored.restore(&storage);
        assert!(restored.show_top && restored.opts.colorblind);
        assert!(!restored.one_volume && !restored.show_tree);
        assert!(!restored.opts.show_percent && !restored.opts.show_legend);
        assert!(!restored.opts.binary);
        assert_eq!(restored.opts.min_side, 11.5);
        assert_eq!(restored.opts.levels, ALL_LEVELS);

        // Nonsense and empty storage leave the defaults alone.
        let mut fresh = FoldarionApp::default();
        fresh.restore(&Memory::default());
        assert!(fresh.opts.show_percent && fresh.opts.show_legend);
        storage.0.insert(MIN_SIDE_KEY.into(), "NaN".into());
        fresh.restore(&storage);
        assert_eq!(fresh.opts.min_side, ViewOpts::default().min_side);
    }

    #[test]
    fn arrow_at_the_edge_keeps_the_selection() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("big"), vec![0; 3000]).unwrap();
        std::fs::write(dir.path().join("small"), vec![0; 1000]).unwrap();
        let mut h = Harness::loaded(dir.path());
        // The map is wider than tall, so "big" is on the left.
        for (key, expected) in [
            (Key::ArrowRight, "big"), // nothing selected yet: start at the biggest
            (Key::ArrowRight, "small"),
            (Key::ArrowRight, "small"),
            (Key::ArrowLeft, "big"),
            (Key::ArrowLeft, "big"),
        ] {
            h.key(key);
            let (tree, _, selected) = h.loaded_state();
            assert_eq!(&*tree.node(selected.unwrap()).name, expected);
        }
    }

    /// Finds a node by name anywhere in the loaded tree.
    fn find(h: &mut Harness, name: &str) -> NodeId {
        let tree = h.loaded_state().0;
        tree.nodes.iter().position(|n| &*n.name == name).unwrap() as NodeId
    }

    #[test]
    fn marked_items_are_removed_together() {
        let dir = sample_dir();
        let mut h = Harness::loaded(dir.path());
        let (sub, f0) = (find(&mut h, "sub"), find(&mut h, "f0"));
        // Space marks the selected block.
        *h.loaded_state().2 = Some(f0);
        h.key(Key::Space);
        h.act(FrameActions {
            mark: Some(sub),
            ..Default::default()
        });
        // Look into the marked folder, then remove everything marked.
        h.act(FrameActions {
            drill: Some(sub),
            ..Default::default()
        });
        h.frame(vec![]);
        let AppState::Loaded { marks, .. } = &h.app.state else {
            panic!("no tree loaded");
        };
        assert_eq!(marks.ids(), [f0, sub]);
        h.app.remove_nodes(&[f0, sub]);

        let AppState::Loaded {
            tree,
            current,
            marks,
            top,
            ..
        } = &h.app.state
        else {
            panic!("no tree loaded");
        };
        assert_eq!(*current, tree.root(), "the open folder is gone");
        assert_eq!(tree.node(tree.root()).size, 19 * 1000);
        assert!(marks.is_empty());
        assert_eq!(top.len(), 19);
        h.frame(vec![]);
    }

    #[test]
    fn command_click_marks_instead_of_selecting() {
        let dir = sample_dir();
        let mut h = Harness::loaded(dir.path());
        let pos = Pos2::new(400.0, 400.0);
        for pressed in [true, false] {
            h.frame_with(RawInput {
                modifiers: Modifiers::COMMAND,
                events: vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::COMMAND,
                    },
                ],
                ..Default::default()
            });
        }
        assert!(h.loaded_state().2.is_none());
        let AppState::Loaded { marks, .. } = &h.app.state else {
            panic!("no tree loaded");
        };
        assert_eq!(marks.ids().len(), 1);
    }

    /// Asks for a rescan of `id` and waits until it is in place.
    fn rescan(h: &mut Harness, id: NodeId) {
        h.act(FrameActions {
            rescan: Some(id),
            ..Default::default()
        });
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            h.app.poll_rescans(&h.ctx);
            h.frame(vec![]);
            match &h.app.state {
                AppState::Loaded { rescans, .. } if rescans.is_empty() => return,
                _ => assert!(Instant::now() < deadline, "rescan did not finish"),
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn rescanning_a_folder_keeps_the_view() {
        let dir = sample_dir();
        let sub_path = dir.path().join("sub");
        std::fs::create_dir(sub_path.join("deep")).unwrap();
        std::fs::write(sub_path.join("deep/y"), vec![0; 500]).unwrap();
        std::fs::write(sub_path.join("gone"), vec![0; 500]).unwrap();
        let mut h = Harness::loaded(dir.path());
        let [sub, deep, y, gone, f0] = ["sub", "deep", "y", "gone", "f0"].map(|n| find(&mut h, n));
        for mark in [gone, y, f0] {
            h.act(FrameActions {
                mark: Some(mark),
                ..Default::default()
            });
        }
        h.act(FrameActions {
            drill: Some(deep),
            ..Default::default()
        });
        *h.loaded_state().2 = Some(y);
        h.frame(vec![]);

        std::fs::remove_file(sub_path.join("gone")).unwrap();
        std::fs::write(sub_path.join("new"), vec![0; 7000]).unwrap();
        rescan(&mut h, sub);

        let [deep, y] = ["deep", "y"].map(|n| find(&mut h, n));
        let (tree, current, selected) = h.loaded_state();
        assert_eq!(tree.node(sub).size, 90_000 + 500 + 7000);
        assert_eq!(tree.node(0).size, 90_000 + 500 + 7000 + 20 * 1000);
        assert_eq!((current, *selected), (deep, Some(y)));
        let AppState::Loaded {
            tree,
            marks,
            entries,
            outline,
            ..
        } = &h.app.state
        else {
            panic!("no tree loaded");
        };
        let mut marked = marks.ids().to_vec();
        marked.sort_unstable();
        assert_eq!(marked, [f0, y], "the vanished file is no longer marked");
        // The root, 20 files, "sub", its two files, and "deep" with "y".
        assert_eq!(*entries, 26);
        assert!(outline.expanded().any(|id| id == deep));
        assert!(outline.expanded().all(|id| tree.path_is_exact(id)));

        // The open folder disappears: its parent is shown.
        std::fs::remove_dir_all(sub_path.join("deep")).unwrap();
        rescan(&mut h, sub);
        assert_eq!(h.loaded_state().1, sub);
        // The rescanned folder itself disappears.
        std::fs::remove_dir_all(&sub_path).unwrap();
        rescan(&mut h, sub);
        let (tree, current, _) = h.loaded_state();
        assert_eq!((current, tree.node(0).size), (0, 20 * 1000));
    }

    #[test]
    fn deleting_during_a_rescan_does_not_bring_the_file_back() {
        let dir = sample_dir();
        let mut h = Harness::loaded(dir.path());
        let (sub, x) = (find(&mut h, "sub"), find(&mut h, "x"));
        // This scan has seen "x" already.
        h.act(FrameActions {
            rescan: Some(sub),
            ..Default::default()
        });
        std::thread::sleep(Duration::from_millis(200));
        std::fs::remove_file(dir.path().join("sub/x")).unwrap();
        h.app.remove_nodes(&[x]);
        rescan(&mut h, sub);
        assert_eq!(h.loaded_state().0.node(sub).size, 0);
    }

    #[test]
    fn arrow_keys_work_in_the_folder_tree() {
        let dir = sample_dir();
        let mut h = Harness::loaded(dir.path());
        let (sub, x) = (find(&mut h, "sub"), find(&mut h, "x"));
        let at = |h: &mut Harness| {
            let (_, current, selected) = h.loaded_state();
            (current, *selected)
        };
        h.key(Key::T);
        // Down to "sub", unfold it, step in, back out, fold it, up to the root.
        h.key(Key::ArrowDown);
        assert_eq!(at(&mut h), (sub, None));
        h.key(Key::ArrowRight);
        assert_eq!(at(&mut h), (sub, None));
        h.key(Key::ArrowRight);
        assert_eq!(at(&mut h), (sub, Some(x)));
        h.key(Key::ArrowLeft);
        assert_eq!(at(&mut h), (sub, None));
        h.key(Key::ArrowLeft);
        h.key(Key::ArrowDown);
        let next = at(&mut h);
        assert!(next.0 == 0 && next.1 != Some(x), "\"sub\" is folded");
        h.key(Key::ArrowUp);
        h.key(Key::ArrowUp);
        h.key(Key::ArrowUp);
        assert_eq!(at(&mut h), (0, None));

        // A click on the map takes the keys back.
        h.click(Pos2::new(700.0, 400.0));
        h.key(Key::ArrowRight);
        assert!(at(&mut h).1.is_some());
    }

    /// Debug builds of egui frame widgets in red when another one takes their
    /// place, which is what rows of a list do all the time.
    #[test]
    fn unfolding_a_folder_shows_no_debug_frames() {
        let dir = sample_dir();
        let mut h = Harness::loaded(dir.path());
        style::install(&h.ctx);
        let sub = find(&mut h, "sub");
        h.key(Key::T);
        h.key(Key::ArrowDown);
        assert_eq!(h.loaded_state().1, sub);
        for key in [Key::ArrowRight, Key::ArrowLeft] {
            h.key(key);
            let framed = h.shapes.iter().any(|s| match &s.shape {
                egui::Shape::Rect(rect) => rect.stroke.color == Color32::RED,
                _ => false,
            });
            assert!(!framed, "debug frames are drawn");
        }
    }

    #[test]
    fn folder_tree_opens_folders_and_follows_the_map() {
        let dir = sample_dir();
        let mut h = Harness::loaded(dir.path());
        let sub = find(&mut h, "sub");
        // Find the first rows: the root, then "sub" as the largest entry.
        let first_row = (100..300)
            .step_by(4)
            .map(|y| Pos2::new(120.0, y as f32))
            .find(|&pos| {
                // Pause, or the clicks count as double clicks.
                (0..30).for_each(|_| h.frame(vec![]));
                h.click(pos);
                h.loaded_state().1 == sub
            });
        let pos = first_row.expect("the tree lists the folder");
        h.frame(vec![]);

        // Selecting inside the folder unfolds it; its file is the next row.
        let x = find(&mut h, "x");
        *h.loaded_state().2 = Some(x);
        h.frame(vec![]);
        *h.loaded_state().2 = None;
        h.click(pos + Vec2::new(0.0, 22.0));
        let (_, current, selected) = h.loaded_state();
        assert_eq!((current, *selected), (sub, Some(x)));

        // Removing the folder removes its rows.
        h.app.remove_nodes(&[sub]);
        h.frame(vec![]);
        h.click(pos);
        assert_ne!(*h.loaded_state().2, Some(x));
    }

    #[test]
    fn category_filter_toggles_and_follows_removals() {
        let dir = tempfile::tempdir().unwrap();
        for (name, size) in [("a.mp4", 500), ("b.mkv", 300), ("c.zip", 900)] {
            std::fs::write(dir.path().join(name), vec![0; size]).unwrap();
        }
        let mut h = Harness::loaded(dir.path());
        let toggle = || FrameActions {
            toggle_category: Some(Category::Video),
            ..Default::default()
        };
        let state = |h: &Harness| match &h.app.state {
            AppState::Loaded { filter, .. } => {
                filter.as_ref().map(|f| (f.map.bytes_in(0), f.top.len()))
            }
            _ => panic!("no tree loaded"),
        };
        h.act(toggle());
        h.frame(vec![]);
        assert_eq!(state(&h), Some((800, 2)));

        let a = find(&mut h, "a.mp4");
        h.app.remove_nodes(&[a]);
        assert_eq!(state(&h), Some((300, 1)));

        h.act(toggle());
        assert_eq!(state(&h), None);
        h.act(toggle());
        h.key(Key::Escape);
        assert_eq!(state(&h), None);
    }

    #[test]
    fn help_opens_with_question_mark_and_blocks_map_keys() {
        let dir = sample_dir();
        let mut h = Harness::loaded(dir.path());
        h.frame(vec![Event::Text("?".into())]);
        assert!(h.app.show_help);
        h.frame(vec![]);
        h.key(Key::ArrowRight);
        assert!(h.loaded_state().2.is_none(), "the map is behind the help");
        h.key(Key::Escape);
        h.frame(vec![]);
        assert!(!h.app.show_help);
        h.key(Key::ArrowRight);
        assert!(h.loaded_state().2.is_some());
    }

    #[test]
    fn command_f_focuses_the_search() {
        let dir = sample_dir();
        let mut h = Harness::loaded(dir.path());
        h.frame_with(RawInput {
            modifiers: Modifiers::COMMAND,
            events: vec![Event::Key {
                key: Key::F,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::COMMAND,
            }],
            ..Default::default()
        });
        // While typing, "?" is text and does not open the help.
        h.frame(vec![Event::Text("a?".into())]);
        h.frame(vec![Event::Text("?".into())]);
        assert_eq!(h.app.search, "a??");
        assert!(!h.app.show_help);
    }

    #[test]
    fn enter_in_search_does_not_drill_into_the_selection() {
        let dir = sample_dir();
        let mut h = Harness::loaded(dir.path());
        let (tree, root, selected) = h.loaded_state();
        let sub = tree.children(root).find(|&c| tree.node(c).is_dir).unwrap();
        *selected = Some(sub);
        // Tab through the toolbar until typing lands in the search field.
        for _ in 0..30 {
            h.key(Key::Tab);
            h.frame(vec![Event::Text("q".into())]);
            if !h.app.search.is_empty() {
                break;
            }
        }
        assert_eq!(h.app.search, "q", "could not focus the search field");

        h.key(Key::Enter);
        assert_eq!(h.loaded_state().1, root);
        // With the field no longer focused, Enter drills as usual.
        h.key(Key::Enter);
        assert_eq!(h.loaded_state().1, sub);
    }

    #[test]
    fn new_scan_clears_the_search() {
        let dir = sample_dir();
        let mut h = Harness::loaded(dir.path());
        h.app.search = "f1".into();
        h.frame(vec![]);
        assert!(!h.app.search_results.is_empty());

        h.frame_with(RawInput {
            dropped_files: vec![egui::DroppedFile {
                path: Some(dir.path().to_path_buf()),
                ..Default::default()
            }],
            ..Default::default()
        });
        assert!(matches!(h.app.state, AppState::Scanning { .. }));
        assert_eq!(h.app.search, "");
    }

    #[test]
    fn blocks_below_the_draw_threshold_are_not_clickable() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("big"), vec![0; 1_000_000]).unwrap();
        std::fs::write(dir.path().join("tiny"), vec![0; 5_000]).unwrap();
        let mut h = Harness::loaded(dir.path());

        // "tiny" is a strip a few pixels wide along the right edge of the map.
        let mut select_tiny = |min_side: f32| {
            h.app.opts.min_side = min_side;
            (960..1000).any(|x| {
                h.click(Pos2::new(x as f32, 400.0));
                let (tree, _, selected) = h.loaded_state();
                selected.is_some_and(|id| &*tree.node(id).name == "tiny")
            })
        };
        assert!(select_tiny(2.0), "the visible block should be clickable");
        assert!(!select_tiny(24.0), "the hidden block should not be");
    }
}
