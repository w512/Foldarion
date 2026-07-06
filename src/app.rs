//! Main application: state machine and scanner-channel polling.

use crate::actions::TrashOutcome;
use crate::model::{NodeId, Tree};
use crate::scan::{ScanHandle, ScanUpdate, spawn_scan};
use crate::ui::treemap::{ColorScheme, SelectAction, ViewOpts};
use crate::ui::{breadcrumbs, icons, treemap};
use crate::util::{contains_ignore_case, format_bytes, truncate_end, truncate_middle};
use crate::volumes::{self, Volume};
use eframe::egui::{self, Color32};
use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Storage keys (see [`FoldarionApp::save`] / [`FoldarionApp::new`]).
const LAST_DIR_KEY: &str = "last_dir";
const THEME_KEY: &str = "theme";
const SCHEME_KEY: &str = "color_scheme";
const UNITS_KEY: &str = "units";
const COLORBLIND_KEY: &str = "colorblind";
/// How many of the largest files the side panel lists.
const TOP_FILES: usize = 30;
/// Cap on search results kept.
const SEARCH_CAP: usize = 300;
/// Refresh interval for the scanned volume's free/used numbers.
const VOLUME_REFRESH: Duration = Duration::from_secs(5);
/// How long the "Disk…" menu volume list stays cached (the menu body runs
/// every frame while the menu is open).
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

#[derive(Default)]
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
    /// Current search query (matches highlighted on the map + listed in the panel).
    search: String,
    /// Cached search results and the query they were computed for.
    search_for: String,
    search_results: Vec<NodeId>,
    /// Cached volume list for the "Disk…" menu (see [`Self::volumes_cached`]).
    volumes_cache: Option<(Instant, Vec<Volume>)>,
}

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
    },
    Loaded {
        tree: Tree,
        current: NodeId,
        /// Entries skipped during the scan due to access errors (`0` if none).
        skipped: u64,
        /// Block selected by click/keyboard, shown in the details panel.
        selected: Option<NodeId>,
        /// Volume the scanned root lives on (for the free/used indicator).
        volume: Option<Volume>,
        /// When `volume` was last refreshed; it is re-read periodically so the
        /// free-space numbers do not go stale during a long session.
        volume_checked: Instant,
        /// The largest files in the tree (side panel), computed once at load.
        top: Vec<NodeId>,
    },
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
    /// Jump to this item (side-panel click): enter its folder and select it.
    reveal: Option<NodeId>,
}

impl FoldarionApp {
    /// Builds the app, restoring persisted preferences (last folder, theme, color
    /// scheme) from storage.
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        // Register the bundled Tabler icon font (used throughout the UI).
        crate::ui::icons::install(&cc.egui_ctx);

        let storage = cc.storage;
        let get = |key: &str| storage.and_then(|s| s.get_string(key));

        let last_dir = get(LAST_DIR_KEY).map(PathBuf::from);
        let theme = get(THEME_KEY)
            .and_then(|s| ThemePref::from_key(&s))
            .unwrap_or_default();
        let mut opts = ViewOpts::default();
        if let Some(scheme) = get(SCHEME_KEY).and_then(|s| ColorScheme::from_key(&s)) {
            opts.scheme = scheme;
        }
        if let Some(units) = get(UNITS_KEY) {
            opts.binary = units != "decimal";
        }
        if let Some(cb) = get(COLORBLIND_KEY) {
            opts.colorblind = cb == "1";
        }
        Self {
            last_dir,
            theme,
            opts,
            ..Default::default()
        }
    }

    fn start_scan(&mut self, root: PathBuf) {
        self.last_error = None;
        self.last_dir = Some(root.clone());
        // A new scan invalidates any search over the old tree.
        self.search.clear();
        self.search_for.clear();
        self.search_results.clear();
        let handle = spawn_scan(root.clone());
        self.state = AppState::Scanning {
            handle,
            files: 0,
            current: root,
            started: Instant::now(),
        };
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
        while let Ok(msg) = handle.rx.try_recv() {
            match msg {
                ScanUpdate::Progress {
                    files: f,
                    current: c,
                } => {
                    *files = f;
                    *current = c;
                }
                ScanUpdate::Done { tree, skipped } => {
                    let root = tree.root();
                    let volume = volumes::containing(&tree.root_path);
                    let top = largest_files(&tree, TOP_FILES);
                    next = Some(AppState::Loaded {
                        tree,
                        current: root,
                        skipped,
                        selected: None,
                        volume,
                        volume_checked: Instant::now(),
                        top,
                    });
                    break;
                }
                ScanUpdate::Cancelled => {
                    next = Some(AppState::Idle);
                    break;
                }
                ScanUpdate::Failed(e) => {
                    self.last_error = Some(e);
                    next = Some(AppState::Idle);
                    break;
                }
            }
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

    /// Refreshes the free/used numbers of the scanned volume every few seconds
    /// (they go stale as other processes write to the disk). Runs on frames
    /// only — which is exactly when the numbers are visible.
    fn refresh_volume(&mut self) {
        if let AppState::Loaded {
            tree,
            volume,
            volume_checked,
            ..
        } = &mut self.state
            && volume_checked.elapsed() >= VOLUME_REFRESH
        {
            *volume_checked = Instant::now();
            *volume = volumes::containing(&tree.root_path);
        }
    }

    /// Mounted volumes for the "Disk…" menu, re-enumerated at most every
    /// [`VOLUMES_MENU_TTL`] — the menu closure runs every frame while the menu
    /// is open, and enumerating volumes is not free.
    fn volumes_cached(&mut self) -> &[Volume] {
        if self
            .volumes_cache
            .as_ref()
            .is_none_or(|(at, _)| at.elapsed() > VOLUMES_MENU_TTL)
        {
            self.volumes_cache = Some((Instant::now(), volumes::list()));
        }
        &self.volumes_cache.as_ref().expect("filled above").1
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

    /// Top toolbar: actions only (folder/disk pickers, the state-contextual
    /// button, the View menu, search), wrapped so the row never overflows on a
    /// narrow window. Result/status info lives in the bottom status bar.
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
        ui.horizontal_wrapped(|ui| {
            if ui
                .button(format!("{} Choose folder…", icons::FOLDER_OPEN))
                .clicked()
            {
                let mut picker = rfd::FileDialog::new();
                if let Some(dir) = &self.last_dir {
                    picker = picker.set_directory(dir);
                }
                if let Some(dir) = picker.pick_folder() {
                    act.scan = Some(dir);
                }
            }
            // Whole-disk picker: lists mounted volumes with free/total space.
            ui.menu_button(format!("{} Disk…", icons::DISK), |ui| {
                let vols = self.volumes_cached();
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

            // Primary action contextual to the current state.
            match &self.state {
                AppState::Idle => {
                    if let Some(dir) = self.last_dir.clone() {
                        let name = truncate_middle(&dir.display().to_string(), 32);
                        if ui
                            .button(format!("{} Rescan {name}", icons::REFRESH))
                            .on_hover_text(dir.display().to_string())
                            .clicked()
                        {
                            act.scan = Some(dir);
                        }
                    }
                }
                AppState::Scanning { handle, .. } => {
                    if ui.button(format!("{} Cancel", icons::CANCEL)).clicked() {
                        handle.cancel();
                    }
                }
                AppState::Loaded { tree, .. } => {
                    if ui.button(format!("{} Rescan", icons::REFRESH)).clicked() {
                        act.scan = Some(tree.root_path.clone());
                    }
                }
            }

            ui.separator();
            // View options: color scheme, theme, labels, draw threshold.
            ui.menu_button(format!("View {}", icons::CARET_DOWN), |ui| {
                ui.label("Color scheme");
                for s in ColorScheme::ALL {
                    ui.radio_value(&mut opts.scheme, s, s.label());
                }
                ui.separator();
                ui.label("Theme");
                for t in ThemePref::ALL {
                    ui.radio_value(theme, t, t.label());
                }
                ui.separator();
                ui.label("Units");
                ui.radio_value(&mut opts.binary, true, "Binary (GiB)");
                ui.radio_value(&mut opts.binary, false, "Decimal (GB)");
                ui.separator();
                ui.checkbox(&mut opts.show_percent, "Show % in labels");
                ui.checkbox(show_top, "Largest-files panel");
                ui.checkbox(&mut opts.show_legend, "Color legend");
                ui.checkbox(&mut opts.colorblind, "Colorblind-safe palette");
                ui.separator();
                ui.add(egui::Slider::new(&mut opts.min_side, 2.0..=24.0).text("Min block px"));
            });
            // Show the active color scheme so it is visible without opening the menu.
            ui.weak(opts.scheme.label());

            // Search only makes sense once a tree is loaded.
            if matches!(self.state, AppState::Loaded { .. }) {
                ui.separator();
                ui.label(icons::SEARCH);
                ui.add(
                    egui::TextEdit::singleline(search)
                        .hint_text("search name…")
                        .desired_width(150.0),
                );
                if !search.is_empty()
                    && ui
                        .button(icons::CLEAR)
                        .on_hover_text("Clear search")
                        .clicked()
                {
                    search.clear();
                }
            }
        });
    }

    /// Bottom status bar: scan/result info, wrapped so it never clips; errors
    /// (failed scan, failed trash, …) are appended in every state.
    fn status_ui(&self, ui: &mut egui::Ui, binary: bool) {
        ui.horizontal_wrapped(|ui| {
            match &self.state {
                AppState::Idle => {
                    ui.label("Select a folder to scan");
                }
                AppState::Scanning {
                    files,
                    current,
                    started,
                    ..
                } => {
                    ui.label(scanning_stats(*files, *started));
                    ui.separator();
                    ui.weak(truncate_middle(&current.display().to_string(), 50));
                }
                AppState::Loaded {
                    tree,
                    current,
                    skipped,
                    volume,
                    ..
                } => {
                    // Items in the *current* folder (direct entries), not the
                    // whole tree — the whole-tree count is on hover.
                    let here = tree.children(*current).count();
                    ui.label(format!("{here} items here"))
                        .on_hover_text(format!("{} entries in the whole tree", tree.len()));
                    ui.separator();
                    ui.label(format!(
                        "Size: {}",
                        format_bytes(tree.node(*current).size, binary)
                    ));
                    if let Some(v) = volume {
                        ui.separator();
                        ui.weak(format!(
                            "{} {} free / {}",
                            icons::VOLUME,
                            format_bytes(v.available, binary),
                            format_bytes(v.total, binary),
                        ))
                        .on_hover_text(format!(
                            "Volume {}: {} used of {}",
                            v.mount_point.display(),
                            format_bytes(v.used(), binary),
                            format_bytes(v.total, binary),
                        ));
                    }
                    if *skipped > 0 {
                        ui.separator();
                        ui.colored_label(
                            Color32::from_rgb(210, 160, 60),
                            format!("{} {skipped} skipped", icons::WARNING),
                        )
                        .on_hover_text(
                            "Some entries could not be read (no access); their \
                             sizes are missing, so totals may be under-counted.",
                        );
                    }
                }
            }
            if let Some(err) = &self.last_error {
                ui.separator();
                ui.colored_label(Color32::from_rgb(220, 80, 80), err);
            }
        });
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
            egui::Panel::bottom("details").show_inside(ui, |ui| {
                details_panel(ui, tree, *current, sel, is_selection, binary);
            });
        }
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
        if !show_top && !searching {
            return;
        }
        let AppState::Loaded { tree, top, .. } = &self.state else {
            return;
        };
        egui::Panel::right("side")
            .default_size(240.0)
            .resizable(true)
            .size_range(160.0..=460.0)
            .show_inside(ui, |ui| {
                let (title, ids): (String, &[NodeId]) = if searching {
                    (
                        format!("Search — {} results", self.search_results.len()),
                        &self.search_results,
                    )
                } else {
                    ("Largest files".to_string(), top.as_slice())
                };
                ui.heading(title);
                ui.separator();
                egui::ScrollArea::vertical().show(ui, |ui| {
                    // The name budget adapts to the (resizable) panel width:
                    // ≈6.5 px per char at the default font, minus room for the
                    // size column.
                    let cols = (ui.available_width() / 6.5) as usize;
                    for &id in ids {
                        let node = tree.node(id);
                        let size = format_bytes(node.size, binary);
                        let budget = cols.saturating_sub(size.chars().count() + 5).max(8);
                        let label = format!("{}  —  {}", truncate_end(&node.name, budget), size);
                        if ui
                            .add(egui::Label::new(label).sense(egui::Sense::click()))
                            .on_hover_text(tree.path_of(id).display().to_string())
                            .clicked()
                        {
                            act.reveal = Some(id);
                        }
                    }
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
    ) {
        // Blocks matching the active search get an outline; the set mirrors the
        // (capped) results list so the map and the side panel agree.
        let matches: HashSet<NodeId> = if search.trim().is_empty() {
            HashSet::new()
        } else {
            self.search_results.iter().copied().collect()
        };
        let treemap_cache = &mut self.treemap_cache;
        egui::CentralPanel::default().show_inside(ui, |ui| match &self.state {
            AppState::Loaded {
                tree,
                current,
                selected,
                ..
            } => {
                treemap::legend_ui(ui, tree, *current, opts, treemap_cache);
                let action =
                    treemap::show(ui, tree, *current, *selected, opts, &matches, treemap_cache);
                act.drill = act.drill.or(action.drill_into);
                act.select = action.select;
                act.trash = action.trash;
            }
            AppState::Scanning {
                files,
                current,
                started,
                ..
            } => {
                ui.vertical_centered(|ui| {
                    ui.add_space(ui.available_height() * 0.4);
                    ui.add(egui::Spinner::new().size(28.0));
                    ui.add_space(8.0);
                    ui.heading("Scanning…");
                    ui.label(scanning_stats(*files, *started));
                    // Total is unknown up front, so the bar is indeterminate
                    // (animated) rather than showing a fake percentage.
                    ui.add(
                        egui::ProgressBar::new(0.0)
                            .animate(true)
                            .desired_width(320.0),
                    );
                    ui.add_space(4.0);
                    ui.weak(truncate_middle(&current.display().to_string(), 70));
                });
            }
            AppState::Idle => {
                ui.centered_and_justified(|ui| {
                    ui.vertical_centered(|ui| {
                        ui.label(egui::RichText::new(icons::EMPTY).size(48.0));
                        ui.add_space(6.0);
                        ui.heading("Foldarion");
                        ui.label("Choose a folder or disk to scan — or drag a folder here.");
                    });
                });
            }
        });
    }

    /// Applies the actions collected during the frame. Scanning wins over
    /// drilling; drilling wins over a same-frame selection (a double-click
    /// also fires a single click) and resets the selection.
    fn apply_actions(&mut self, act: FrameActions) {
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

        // Move-to-trash: confirm, trash, then patch the tree in place — a full
        // rescan can take minutes on a whole-disk tree (the Rescan button stays
        // as the from-scratch fallback). A failure lands in `last_error`
        // (status bar) — never silently ignored.
        if let Some(id) = act.trash
            && let AppState::Loaded { tree, .. } = &self.state
        {
            let path = tree.path_of(id);
            match crate::actions::confirm_and_trash(&path) {
                TrashOutcome::Trashed => self.remove_node(id),
                TrashOutcome::Failed(e) => self.last_error = Some(e),
                TrashOutcome::Cancelled => {}
            }
        }
    }

    /// Patches the state after `id` was moved to the trash: detaches the
    /// subtree, refreshes the derived data (largest files, volume numbers),
    /// and drops caches that refer to the pre-detach tree.
    fn remove_node(&mut self, id: NodeId) {
        let AppState::Loaded {
            tree,
            selected,
            top,
            volume,
            volume_checked,
            ..
        } = &mut self.state
        else {
            return;
        };
        tree.detach(id);
        *selected = None;
        *top = largest_files(tree, TOP_FILES);
        // The freed space should show up in the volume indicator right away.
        *volume = volumes::containing(&tree.root_path);
        *volume_checked = Instant::now();
        // Cached layout and search results refer to the pre-detach tree.
        self.treemap_cache.invalidate();
        self.search_for.clear();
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
        storage.set_string(
            COLORBLIND_KEY,
            if self.opts.colorblind { "1" } else { "0" }.to_string(),
        );
    }

    /// Called before each `ui` (including when the window is hidden but a repaint
    /// was requested) — poll the scanner channel here, without drawing.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_scan(ctx);
        self.refresh_volume();
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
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
        let typing = ui.ctx().egui_wants_keyboard_input();
        let (mut go_up, mut esc) = (false, false);
        ui.input(|i| {
            go_up = !typing && i.key_pressed(egui::Key::Backspace);
            esc = !typing && i.key_pressed(egui::Key::Escape);
        });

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

        egui::Panel::top("toolbar").show_inside(ui, |ui| {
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
            egui::Panel::top("breadcrumbs").show_inside(ui, |ui| {
                if let Some(target) = breadcrumbs::show(ui, tree, *current) {
                    act.drill = Some(target);
                }
            });
        }

        // Status bar first among the bottom panels so it pins to the bottom edge.
        egui::Panel::bottom("status").show_inside(ui, |ui| self.status_ui(ui, opts.binary));
        self.details_ui(ui, opts.binary);
        self.side_panel_ui(ui, &mut act, opts.binary, show_top, &search);
        self.central_ui(ui, &mut act, opts, &search);

        // Esc: cancel a running scan, or clear the selection when loaded.
        if esc {
            match &mut self.state {
                AppState::Scanning { handle, .. } => handle.cancel(),
                AppState::Loaded { selected, .. } => *selected = None,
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

        self.apply_actions(act);

        // Write view controls back (they may have changed in the toolbar).
        self.opts = opts;
        self.theme = theme;
        self.show_top = show_top;
        self.search = search;
    }
}

/// The `n` largest files (not directories) in the tree, biggest first. Uses a
/// bounded min-heap so it stays O(nodes · log n) with O(n) extra memory.
fn largest_files(tree: &Tree, n: usize) -> Vec<NodeId> {
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;

    let mut heap: BinaryHeap<Reverse<(u64, NodeId)>> = BinaryHeap::with_capacity(n + 1);
    for (i, node) in tree.nodes.iter().enumerate() {
        if node.is_dir || node.size == 0 {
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

/// One-line scan progress: file count, throughput, and elapsed time.
fn scanning_stats(files: u64, started: Instant) -> String {
    let elapsed = started.elapsed().as_secs_f64();
    let rate = if elapsed > 0.0 {
        files as f64 / elapsed
    } else {
        0.0
    };
    format!("{files} files • {rate:.0} files/s • {elapsed:.1}s")
}

/// Bottom panel with details of `sel`. When nothing is selected the app passes
/// the current folder (`is_selection == false`), so the panel is always present
/// and the map does not resize on select/deselect.
fn details_panel(
    ui: &mut egui::Ui,
    tree: &Tree,
    current: NodeId,
    sel: NodeId,
    is_selection: bool,
    binary: bool,
) {
    let node = tree.node(sel);
    let parent_size = tree.node(node.parent).size.max(1);
    let current_size = tree.node(current).size.max(1);
    let root_size = tree.node(tree.root()).size.max(1);
    let share = |part: u64, whole: u64| part as f64 / whole as f64 * 100.0;

    ui.horizontal(|ui| {
        ui.strong(if node.is_dir {
            icons::FOLDER
        } else {
            icons::FILE
        });
        let name = &*node.name;
        ui.strong(if name.is_empty() { "/" } else { name });
        ui.separator();
        ui.label(format_bytes(node.size, binary));
        if node.is_dir {
            ui.separator();
            ui.weak(format!("{} items", tree.children(sel).count()));
        }
        if !is_selection {
            ui.weak("· click a block for details");
        }
    });
    ui.horizontal(|ui| {
        ui.weak(truncate_middle(
            &tree.path_of(sel).display().to_string(),
            90,
        ));
    });
    ui.horizontal(|ui| {
        ui.weak(format!(
            "Share — parent: {:.1}%   level: {:.1}%   root: {:.1}%",
            share(node.size, parent_size),
            share(node.size, current_size),
            share(node.size, root_size),
        ));
    });
}
