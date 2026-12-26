//! Treemap render + interaction.
//!
//! Draws nested levels of squarified blocks (how many is a view option), does hit-testing for
//! hover/selection, handles single-click (select) vs double-click (drill-down),
//! arrow-key navigation, a right-click context menu, and a short zoom-in
//! animation when the level changes.

use crate::actions;
use crate::layout::{LRect, squarify};
use crate::model::{Marks, Node, NodeId, Tree};
use crate::ui::category::{Category, CategoryFilter};
use crate::ui::{icons, style};
use crate::util::{format_bytes, truncate_end};
use eframe::egui::text::{LayoutJob, TextWrapping};
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Key, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2,
};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashSet};

/// Minimum block dimensions for which drawing a label makes sense.
const LABEL_MIN_W: f32 = 44.0;
const LABEL_MIN_H: f32 = 22.0;
/// Blocks at least this big show their content under a header strip.
const NEST_MIN_W: f32 = 96.0;
const NEST_MIN_H: f32 = 72.0;
/// With all levels shown, smaller blocks down to this side are divided too,
/// without a header.
const PLAIN_NEST_MIN: f64 = 12.0;
const PLAIN_NEST_PAD: f64 = 1.0;
/// Folders are no longer divided once there are this many blocks, which keeps
/// drawing fluent. The largest are divided first, so only small ones suffer.
const MAX_CELLS: usize = 12_000;
/// Value of [`ViewOpts::levels`] for "down to the files".
pub const ALL_LEVELS: u8 = u8::MAX;
/// Strip reserved at the top of a nested block for its own label, plus padding.
const NEST_HEADER: f64 = 22.0;
const NEST_PAD: f64 = 3.0;
/// Duration of the zoom-in animation on a level change, in seconds.
const ANIM_TIME: f64 = 0.18;

/// How block fill colors are chosen.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum ColorScheme {
    /// Distinct hue per block, by size rank within the level (default).
    #[default]
    Rank,
    /// Color by file [`Category`]; folders are neutral.
    Type,
    /// Warm = large, cool = small, on a log scale of absolute size.
    Heat,
}

impl ColorScheme {
    pub const ALL: [ColorScheme; 3] = [ColorScheme::Rank, ColorScheme::Type, ColorScheme::Heat];

    pub fn label(self) -> &'static str {
        match self {
            ColorScheme::Rank => "By size rank",
            ColorScheme::Type => "By file type",
            ColorScheme::Heat => "By size (heat)",
        }
    }

    /// Stable string for persistence.
    pub fn as_key(self) -> &'static str {
        match self {
            ColorScheme::Rank => "rank",
            ColorScheme::Type => "type",
            ColorScheme::Heat => "heat",
        }
    }

    pub fn from_key(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.as_key() == s)
    }
}

/// View knobs the app owns and passes in each frame.
#[derive(Clone, Copy)]
pub struct ViewOpts {
    pub scheme: ColorScheme,
    /// Draw threshold: blocks with a side smaller than this are not drawn.
    pub min_side: f32,
    /// Append each block's share of its parent to the label.
    pub show_percent: bool,
    /// Binary (GiB) vs decimal (GB) size units.
    pub binary: bool,
    /// Use a colorblind-safe palette (categorical Okabe–Ito, sequential viridis).
    pub colorblind: bool,
    /// Draw the color legend above the map.
    pub show_legend: bool,
    /// How many levels of folders are drawn inside each other.
    pub levels: u8,
}

impl Default for ViewOpts {
    fn default() -> Self {
        Self {
            scheme: ColorScheme::default(),
            min_side: 3.0,
            show_percent: true,
            binary: true,
            colorblind: false,
            show_legend: true,
            levels: 2,
        }
    }
}

/// One drawn rectangle: a child of the current node (`depth == 0`) or something
/// inside one.
struct Cell {
    id: NodeId,
    rect: LRect,
    depth: u8,
    /// Rank of the `depth == 0` ancestor within the level, used for coloring so
    /// nested cells share their parent's hue.
    rank: usize,
    content: Content,
}

/// What is drawn inside a cell.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Content {
    /// Nothing, there is room for a label.
    Label,
    /// Nested cells below a strip for the label.
    CellsUnderHeader,
    /// Nested cells only.
    Cells,
}

/// Everything the layout depends on, except changes inside the tree.
#[derive(Clone, Copy, PartialEq)]
struct LayoutKey {
    current: NodeId,
    width: u32,
    height: u32,
    /// Smaller blocks are left out.
    min_side: f32,
    levels: u8,
}

/// Cached layout + interaction state so the (potentially large) squarify pass is
/// not repeated on every frame. Layout is in *local* coordinates (origin `0,0`)
/// so it survives the panel being shifted around; everything else it depends on
/// is in the key.
#[derive(Default)]
pub struct TreemapCache {
    key: Option<LayoutKey>,
    cells: Vec<Cell>,
    /// Node the context menu currently targets (captured on right-click).
    menu_target: Option<NodeId>,
    /// Level shown last frame and when it last changed — drives the animation.
    last_level: Option<NodeId>,
    anim_start: f64,
}

impl TreemapCache {
    /// Drops the cached layout after the tree changed in place
    /// (e.g. a subtree was detached), so the next frame rebuilds from fresh
    /// data even though the level and widget size are unchanged. Also closes the
    /// context menu, as its item may be gone.
    pub fn invalidate(&mut self) {
        self.key = None;
        self.menu_target = None;
    }

    /// The folder on the map got a new id: do not animate it as a new level.
    pub fn level_renamed(&mut self, id: NodeId) {
        self.last_level = Some(id);
    }
}

/// Selection change requested by the treemap this frame.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum SelectAction {
    /// Leave the selection as it is.
    #[default]
    Keep,
    /// Clear the selection (clicked empty space).
    Clear,
    /// Select this node.
    Set(NodeId),
}

/// What the user asked the treemap to do this frame. All fields default to
/// "nothing"; the app applies whichever are set.
#[derive(Default)]
pub struct TreemapAction {
    /// Drill into this directory (double-click, or Enter on a selected dir).
    pub drill_into: Option<NodeId>,
    /// Selection change (single click, arrow key, or click on empty space).
    pub select: SelectAction,
    /// Move this node to the trash (context menu) — the app asks to confirm.
    pub trash: Option<NodeId>,
    /// Mark or unmark this node for a joint move to the trash.
    pub mark: Option<NodeId>,
    /// Scan this folder again.
    pub rescan: Option<NodeId>,
}

/// What to show and how; owned by the app and passed in each frame.
pub struct MapView<'a> {
    /// The folder whose content is shown.
    pub current: NodeId,
    /// The highlighted node, if any.
    pub selected: Option<NodeId>,
    pub opts: ViewOpts,
    /// Nodes matching the active search (empty when not searching).
    pub matches: &'a HashSet<NodeId>,
    pub marks: &'a Marks,
    /// Dims everything that has nothing of this category inside.
    pub filter: Option<&'a CategoryFilter>,
    /// Whether keys control the map (not while typing or in a dialog).
    pub keyboard: bool,
}

/// Draws the treemap of the current folder and returns the requested actions.
pub fn show(
    ui: &mut egui::Ui,
    tree: &Tree,
    view: &MapView,
    cache: &mut TreemapCache,
) -> TreemapAction {
    let &MapView {
        current,
        selected,
        opts,
        ..
    } = view;
    let size = ui.available_size();
    let (response, painter) = ui.allocate_painter(size, Sense::click());
    let rect = response.rect;
    let now = ui.input(|i| i.time);

    // A change of level (re)starts the zoom animation.
    if cache.last_level != Some(current) {
        cache.last_level = Some(current);
        cache.anim_start = now;
    }

    let key = LayoutKey {
        current,
        width: rect.width().round() as u32,
        height: rect.height().round() as u32,
        min_side: opts.min_side,
        levels: opts.levels,
    };
    if cache.key != Some(key) {
        cache.cells = build_cells(tree, &key);
        cache.key = Some(key);
    }

    let mut action = TreemapAction::default();

    if cache.cells.is_empty() {
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            if tree.node(current).size == 0 {
                "(empty)"
            } else {
                "Everything here is too small to show"
            },
            FontId::proportional(14.0),
            Color32::GRAY,
        );
        return action;
    }

    let origin = rect.min.to_vec2();
    let to_screen = |lr: &LRect| {
        Rect::from_min_size(
            Pos2::new(lr.x as f32, lr.y as f32) + origin,
            Vec2::new(lr.w as f32, lr.h as f32),
        )
    };

    // Hit-test in reverse so the deepest (topmost-drawn) cell under the cursor
    // wins over the parent it sits inside.
    let hover_pos = response.hover_pos();
    let hovered = hover_pos.and_then(|p| {
        cache
            .cells
            .iter()
            .rev()
            .find(|c| to_screen(&c.rect).contains(p))
            .map(|c| c.id)
    });

    // Zoom-in animation: blocks grow from slightly small to full size on a level
    // change. Kept subtle; repaint until it settles.
    let t = ((now - cache.anim_start) / ANIM_TIME).clamp(0.0, 1.0);
    if t < 1.0 {
        ui.ctx().request_repaint();
    }
    let scale = lerp(0.93, 1.0, ease_out_cubic(t as f32));
    let center = rect.center();
    let anim = |r: Rect| {
        Rect::from_min_max(
            center + (r.min - center) * scale,
            center + (r.max - center) * scale,
        )
    };

    for cell in &cache.cells {
        let r = anim(to_screen(&cell.rect));
        let node = tree.node(cell.id);
        let mut fill = cell_color(opts.scheme, node, cell.rank, opts.colorblind);
        if cell.content != Content::Label {
            // A darker backdrop makes the nested cells stand out inside it; two
            // shades take turns so that nested backdrops differ as well.
            let shade = if cell.depth % 2 == 0 { 0.4 } else { 0.55 };
            fill = mix(fill, Color32::BLACK, shade);
        }
        let dimmed = view.filter.is_some_and(|f| f.bytes_in(cell.id) == 0);
        if dimmed {
            fill = mix(fill, ui.visuals().panel_fill, 0.8);
        }
        if view.marks.covers(tree, cell.id) {
            fill = mix(fill, Color32::BLACK, 0.6);
        }
        // Picked before the hover tint so the text does not flip under the mouse.
        let mut text = text_color_for(fill);
        if dimmed {
            text = mix(text, fill, 0.5);
        }
        if hovered == Some(cell.id) {
            fill = mix(fill, Color32::WHITE, 0.16);
        }

        let inner = r.shrink(1.0);
        painter.rect_filled(inner, block_radius(inner), fill);

        // Highlight blocks matching the active search (the same capped result
        // set the side panel lists, so map and panel stay in sync).
        if view.matches.contains(&cell.id) {
            painter.rect_stroke(
                inner,
                block_radius(inner),
                Stroke::new(2.0_f32, Color32::from_rgb(255, 214, 64)),
                StrokeKind::Inside,
            );
        }

        if view.marks.ids().contains(&cell.id) {
            painter.rect_stroke(
                inner,
                block_radius(inner),
                Stroke::new(3.0_f32, style::DANGER),
                StrokeKind::Inside,
            );
        }

        let labeled = r.width() >= LABEL_MIN_W && r.height() >= LABEL_MIN_H;
        if labeled && cell.content != Content::Cells {
            let container = cell.content == Content::CellsUnderHeader;
            draw_label(&painter, inner, node, container, text, opts, tree);
        }
    }

    // Selection highlight, drawn on top of everything.
    if let Some(sel) = selected
        && let Some(cell) = cache.cells.iter().find(|c| c.id == sel)
    {
        let r = anim(to_screen(&cell.rect)).shrink(1.0);
        // White with a dark inner edge stays visible on any fill and theme.
        painter.rect_stroke(
            r,
            block_radius(r),
            Stroke::new(3.5_f32, Color32::from_black_alpha(170)),
            StrokeKind::Inside,
        );
        painter.rect_stroke(
            r,
            block_radius(r),
            Stroke::new(2.0_f32, Color32::WHITE),
            StrokeKind::Inside,
        );
    }

    handle_pointer(&response, tree, hovered, view, &mut action, cache);
    if view.keyboard {
        handle_keyboard(ui, tree, view, cache, &mut action);
    }
    hover_tooltip(&response, tree, hovered, view);

    action
}

/// Mouse interaction: single-click selects, double-click drills into a dir,
/// Cmd/Ctrl-click marks, right-click opens the context menu for the block.
fn handle_pointer(
    response: &egui::Response,
    tree: &Tree,
    hovered: Option<NodeId>,
    view: &MapView,
    action: &mut TreemapAction,
    cache: &mut TreemapCache,
) {
    if response.clicked() && response.ctx.input(|i| i.modifiers.command) {
        action.mark = hovered;
    } else if response.double_clicked()
        && let Some(id) = hovered
        && tree.node(id).is_dir
    {
        action.drill_into = Some(id);
    } else if response.clicked() {
        // Single click selects; clicking empty space clears the selection.
        action.select = match hovered {
            Some(id) => SelectAction::Set(id),
            None => SelectAction::Clear,
        };
    }

    if response.secondary_clicked() {
        cache.menu_target = hovered;
        if let Some(id) = hovered {
            action.select = SelectAction::Set(id);
        }
    }

    let menu_target = cache.menu_target;
    response.context_menu(|ui| {
        let Some(id) = menu_target else {
            ui.close();
            return;
        };
        let asked = item_menu(ui, tree, id, view.marks, view.opts.binary);
        action.mark = action.mark.or(asked.mark);
        action.trash = action.trash.or(asked.trash);
        action.rescan = asked.rescan;
    });
}

/// What was picked in [`item_menu`] and is up to the app to do.
#[derive(Default)]
pub struct MenuAction {
    pub mark: Option<NodeId>,
    pub trash: Option<NodeId>,
    pub rescan: Option<NodeId>,
}

/// Content of the context menu of a file or folder.
pub fn item_menu(
    ui: &mut egui::Ui,
    tree: &Tree,
    id: NodeId,
    marks: &Marks,
    binary: bool,
) -> MenuAction {
    let mut action = MenuAction::default();
    let path = tree.path_of(id);
    // A lossily-decoded segment means `path` does not name the real file —
    // acting on it would hit the wrong target, so path actions are disabled.
    let path_exact = tree.path_is_exact(id);
    const LOSSY_NOTE: &str = "The real name contains characters that could not \
                                  be decoded, so the path cannot be reconstructed.";
    ui.label(truncated_menu_title(tree, id, binary));
    ui.separator();
    if ui
        .add_enabled(
            path_exact,
            egui::Button::new(format!("{} Reveal in file manager", icons::REVEAL)),
        )
        .on_disabled_hover_text(LOSSY_NOTE)
        .clicked()
    {
        actions::reveal_in_file_manager(&path);
        ui.close();
    }
    if ui
        .add_enabled(
            path_exact,
            egui::Button::new(format!("{} Copy path", icons::COPY)),
        )
        .on_disabled_hover_text(LOSSY_NOTE)
        .clicked()
    {
        ui.ctx().copy_text(path.display().to_string());
        ui.close();
    }
    // The scanned folder itself is not up for deletion, and the toolbar has a
    // button to scan it again.
    if id == tree.root() {
        return action;
    }
    if tree.node(id).is_dir
        && ui
            .add_enabled(
                path_exact,
                egui::Button::new(format!("{} Rescan this folder", icons::REFRESH)),
            )
            .on_disabled_hover_text(LOSSY_NOTE)
            .clicked()
    {
        action.rescan = Some(id);
        ui.close();
    }
    ui.separator();
    let mark_label = if marks.covers(tree, id) {
        "Unmark"
    } else {
        "Mark for deletion"
    };
    if ui
        .add_enabled(path_exact, egui::Button::new(mark_label))
        .on_disabled_hover_text(LOSSY_NOTE)
        .clicked()
    {
        action.mark = Some(id);
        ui.close();
    }
    if ui
        .add_enabled(
            path_exact,
            egui::Button::new(format!("{} Move to trash…", icons::TRASH)),
        )
        .on_disabled_hover_text(LOSSY_NOTE)
        .clicked()
    {
        action.trash = Some(id);
        ui.close();
    }
    action
}

/// Keyboard: arrows move the selection to the nearest top-level block, Enter
/// drills into the selected directory, Space marks the selected block.
/// (Backspace/Esc are handled by the app.)
fn handle_keyboard(
    ui: &egui::Ui,
    tree: &Tree,
    view: &MapView,
    cache: &TreemapCache,
    action: &mut TreemapAction,
) {
    let (current, selected) = (view.current, view.selected);
    // Don't steal keys while a text field (e.g. search) is focused.
    if ui.ctx().egui_wants_keyboard_input() {
        return;
    }
    let dir = ui.input(|i| {
        if i.key_pressed(Key::ArrowRight) {
            Some(Vec2::RIGHT)
        } else if i.key_pressed(Key::ArrowLeft) {
            Some(Vec2::LEFT)
        } else if i.key_pressed(Key::ArrowDown) {
            Some(Vec2::DOWN)
        } else if i.key_pressed(Key::ArrowUp) {
            Some(Vec2::UP)
        } else {
            None
        }
    });

    if let Some(dir) = dir {
        // Navigate over the top-level blocks only, for predictability.
        let tops: Vec<(NodeId, Pos2)> = cache
            .cells
            .iter()
            .filter(|c| c.depth == 0)
            .map(|c| (c.id, local_center(&c.rect)))
            .collect();
        if !tops.is_empty() {
            // A nested selection moves from the top-level block it sits in.
            let from = selected
                .and_then(|s| cache.cells.iter().find(|c| c.id == s))
                .and_then(|sel| {
                    let mut cells = cache.cells.iter();
                    cells.find(|c| c.depth == 0 && c.rank == sel.rank)
                });
            action.select = match from {
                // At the edge there is nowhere to go: the selection stays put.
                Some(from) => nearest_in_direction(&tops, local_center(&from.rect), dir)
                    .map_or(SelectAction::Keep, SelectAction::Set),
                None => SelectAction::Set(tops[0].0),
            };
        }
    }

    if ui.input(|i| i.key_pressed(Key::Space)) {
        action.mark = selected;
    }

    if ui.input(|i| i.key_pressed(Key::Enter)) {
        // Enter drills into the selected directory (may be a grandchild — that is
        // a convenient two-level jump).
        let target = match action.select {
            SelectAction::Set(id) => Some(id),
            SelectAction::Clear => None,
            SelectAction::Keep => selected,
        };
        if let Some(id) = target
            && id != current
            && tree.node(id).is_dir
        {
            action.drill_into = Some(id);
        }
    }
}

/// Persistent hover tooltip: path, size, and shares of parent and root.
fn hover_tooltip(response: &egui::Response, tree: &Tree, hovered: Option<NodeId>, view: &MapView) {
    let Some(id) = hovered else { return };
    let binary = view.opts.binary;
    let node = tree.node(id);
    let path = tree.path_of(id);
    let parent_size = tree.node(node.parent).size.max(1);
    let root_size = tree.node(tree.root()).size.max(1);
    let share_parent = node.size as f64 / parent_size as f64 * 100.0;
    let share_root = node.size as f64 / root_size as f64 * 100.0;
    // Direct-child breakdown for folders (cheap — one level, no deep walk).
    let child_counts = node.is_dir.then(|| {
        let (mut files, mut dirs) = (0u32, 0u32);
        for c in tree.children(id) {
            if tree.node(c).is_dir {
                dirs += 1;
            } else {
                files += 1;
            }
        }
        (files, dirs)
    });

    response.clone().on_hover_ui_at_pointer(|ui| {
        ui.set_max_width(420.0);
        ui.strong(display_name(node));
        ui.weak(path.display().to_string());
        ui.add_space(4.0);
        egui::Grid::new("treemap_tooltip")
            .num_columns(2)
            .spacing([16.0, 4.0])
            .show(ui, |ui| {
                ui.weak("Size");
                ui.strong(format_bytes(node.size, binary));
                ui.end_row();
                if !node.is_dir {
                    ui.weak("Type");
                    ui.label(Category::of(node).label());
                    ui.end_row();
                }
                ui.weak("Share of parent");
                ui.label(format!("{share_parent:.1}%"));
                ui.end_row();
                ui.weak("Share of total");
                ui.label(format!("{share_root:.1}%"));
                ui.end_row();
                if let Some(filter) = view.filter
                    && node.is_dir
                {
                    ui.weak(format!("{} inside", filter.category.label()));
                    ui.strong(format_bytes(filter.bytes_in(id), binary));
                    ui.end_row();
                }
                if let Some((files, dirs)) = child_counts {
                    ui.weak("Contains");
                    ui.label(format!("{files} files, {dirs} folders"));
                    ui.end_row();
                }
            });
    });
}

/// Builds the (cached) list of cells: parents before what is inside them, and
/// only those that reach the draw threshold, so that nothing invisible reacts
/// to the mouse or keyboard.
fn build_cells(tree: &Tree, key: &LayoutKey) -> Vec<Cell> {
    let min_side = key.min_side as f64;
    let fits = |r: &LRect| r.w >= min_side && r.h >= min_side;
    let area = LRect {
        x: 0.0,
        y: 0.0,
        w: key.width as f64,
        h: key.height as f64,
    };
    let mut cells: Vec<Cell> = layout_children(tree, key.current, area)
        .into_iter()
        .enumerate()
        .filter(|(_, (_, rect))| fits(rect))
        .map(|(rank, (id, rect))| Cell {
            id,
            rect,
            depth: 0,
            rank,
            content: Content::Label,
        })
        .collect();

    // Folders still to be divided, largest block first.
    let by_area = |i: usize, r: &LRect| ((r.w * r.h) as u64, Reverse(i));
    let mut queue: BinaryHeap<(u64, Reverse<usize>)> = cells
        .iter()
        .enumerate()
        .map(|(i, cell)| by_area(i, &cell.rect))
        .collect();
    while let Some((_, Reverse(i))) = queue.pop() {
        if cells.len() >= MAX_CELLS {
            break;
        }
        let Cell {
            id,
            rect: r,
            depth,
            rank,
            ..
        } = cells[i];
        if !tree.node(id).is_dir || depth.saturating_add(1) >= key.levels {
            continue;
        }
        let (content, pad, top) = if r.w >= NEST_MIN_W as f64 && r.h >= NEST_MIN_H as f64 {
            (Content::CellsUnderHeader, NEST_PAD, NEST_HEADER)
        } else if key.levels == ALL_LEVELS && r.w.min(r.h) >= PLAIN_NEST_MIN {
            (Content::Cells, PLAIN_NEST_PAD, PLAIN_NEST_PAD)
        } else {
            continue;
        };
        let inside = LRect {
            x: r.x + pad,
            y: r.y + top,
            w: r.w - 2.0 * pad,
            h: r.h - top - pad,
        };
        for (id, rect) in layout_children(tree, id, inside) {
            if fits(&rect) {
                queue.push(by_area(cells.len(), &rect));
                cells.push(Cell {
                    id,
                    rect,
                    depth: depth + 1,
                    rank,
                    content: Content::Label,
                });
                cells[i].content = content;
            }
        }
    }
    cells
}

/// Squarified layout of `node`'s non-empty children (descending size, id-stable
/// tie-break) within `area`.
fn layout_children(tree: &Tree, node: NodeId, area: LRect) -> Vec<(NodeId, LRect)> {
    let mut items: Vec<(NodeId, u64)> = tree
        .children(node)
        .map(|id| (id, tree.node(id).size))
        .filter(|(_, s)| *s > 0)
        .collect();
    items.sort_unstable_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    squarify(&items, area)
}

fn truncated_menu_title(tree: &Tree, id: NodeId, binary: bool) -> String {
    let node = tree.node(id);
    format!(
        "{} — {}",
        truncate_end(display_name(node), 48),
        format_bytes(node.size, binary)
    )
}

/// A node's name for display; the filesystem root has an empty one.
pub fn display_name(node: &Node) -> &str {
    if node.name.is_empty() {
        "/"
    } else {
        &node.name
    }
}

/// Corner rounding, reduced on small blocks so they do not turn into dots.
fn block_radius(r: Rect) -> CornerRadius {
    CornerRadius::same((r.width().min(r.height()) / 6.0).clamp(0.0, 4.0) as u8)
}

fn local_center(r: &LRect) -> Pos2 {
    Pos2::new((r.x + r.w / 2.0) as f32, (r.y + r.h / 2.0) as f32)
}

/// Picks the candidate closest to `from` in the pressed `dir`: it must lie in
/// that half-plane, and is scored by along-axis distance plus a penalty for
/// lateral offset (so "right" prefers the block most directly to the right).
fn nearest_in_direction(cands: &[(NodeId, Pos2)], from: Pos2, dir: Vec2) -> Option<NodeId> {
    cands
        .iter()
        .filter_map(|(id, c)| {
            let d = *c - from;
            let along = d.dot(dir);
            if along <= 1.0 {
                return None; // not in the pressed direction
            }
            let perp = (d - dir * along).length();
            Some((along + 2.0 * perp, *id))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, id)| id)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn ease_out_cubic(t: f32) -> f32 {
    let u = 1.0 - t;
    1.0 - u * u * u
}

/// Draws a block's label, never outside the block. A container has only its
/// header strip free: name on the left, size on the right if both fit. Other
/// blocks show the name with the size (and share of the parent) underneath,
/// dropping whatever does not fit.
fn draw_label(
    painter: &egui::Painter,
    inner: Rect,
    node: &Node,
    container: bool,
    color: Color32,
    opts: ViewOpts,
    tree: &Tree,
) {
    // One line, elided with "…" at `width`.
    let line = |text: String, size: f32, width: f32| {
        let mut job = LayoutJob::simple_singleline(text, FontId::proportional(size), color);
        job.wrap = TextWrapping::truncate_at_width(width);
        painter.layout_job(job)
    };
    let area = inner.shrink2(Vec2::new(6.0, 4.0));
    let bytes = format_bytes(node.size, opts.binary);
    let with_share = if opts.show_percent {
        let parent = tree.node(node.parent).size.max(1);
        let pct = node.size as f64 / parent as f64 * 100.0;
        format!("{bytes} · {pct:.0}%")
    } else {
        bytes.clone()
    };

    if container {
        let name = line(display_name(node).to_owned(), 12.5, area.width());
        let left = area.width() - name.size().x - 12.0;
        painter.galley(area.min, name, color);
        let info = [with_share, bytes]
            .into_iter()
            .map(|text| line(text, 11.5, f32::INFINITY))
            .find(|galley| galley.size().x <= left);
        if let Some(info) = info {
            let pos = Pos2::new(area.max.x - info.size().x, area.min.y + 1.0);
            painter.galley(pos, info, color);
        }
        return;
    }

    // Bigger blocks get bigger names, which makes the map easier to scan.
    let name_size = if area.width() > 180.0 && area.height() > 90.0 {
        15.0
    } else {
        12.5
    };
    let name = line(display_name(node).to_owned(), name_size, area.width());
    let below = area.min + Vec2::new(0.0, name.size().y + 1.0);
    painter.galley(area.min, name, color);
    let info = [with_share, bytes]
        .into_iter()
        .map(|text| line(text, 11.5, f32::INFINITY))
        .find(|galley| galley.size().x <= area.width());
    if let Some(info) = info
        && below.y + info.size().y <= area.max.y
    {
        painter.galley(below, info, color);
    }
}

/// White text where it is readable enough, near-black otherwise (WCAG contrast).
fn text_color_for(fill: Color32) -> Color32 {
    let linear = egui::Rgba::from(fill);
    let luminance = 0.2126 * linear.r() + 0.7152 * linear.g() + 0.0722 * linear.b();
    if 1.05 / (luminance + 0.05) >= 4.0 {
        Color32::WHITE
    } else {
        Color32::from_gray(16)
    }
}

/// Default categorical palette: distinct hues, all dark enough for white text.
const CATEGORICAL: [(u8, u8, u8); 10] = [
    (63, 111, 216), // blue
    (15, 138, 126), // teal
    (176, 104, 8),  // amber
    (196, 72, 58),  // red
    (122, 87, 199), // violet
    (62, 133, 64),  // green
    (184, 74, 131), // pink
    (31, 127, 168), // cyan
    (123, 122, 31), // olive
    (92, 107, 133), // slate
];
/// Okabe–Ito colorblind-safe categorical palette (black omitted — poor for text).
const OKABE_ITO: [(u8, u8, u8); 7] = [
    (230, 159, 0),   // orange
    (86, 180, 233),  // sky blue
    (0, 158, 115),   // bluish green
    (240, 228, 66),  // yellow
    (0, 114, 178),   // blue
    (213, 94, 0),    // vermillion
    (204, 121, 167), // reddish purple
];
/// Viridis control points — a perceptually-uniform, colorblind-safe sequential map.
const VIRIDIS: [(u8, u8, u8); 5] = [
    (68, 1, 84),
    (59, 82, 139),
    (33, 145, 140),
    (94, 201, 98),
    (253, 231, 37),
];

/// Fill color for a block under the chosen [`ColorScheme`].
fn cell_color(scheme: ColorScheme, node: &Node, rank: usize, colorblind: bool) -> Color32 {
    match scheme {
        ColorScheme::Rank => rank_color(rank, colorblind),
        ColorScheme::Type => Category::of(node).color(colorblind),
        ColorScheme::Heat => heat_color(heat_g(node.size), colorblind),
    }
}

/// Color by size rank within the level.
fn rank_color(rank: usize, colorblind: bool) -> Color32 {
    if colorblind {
        okabe_ito(rank)
    } else {
        let (r, g, b) = CATEGORICAL[rank % CATEGORICAL.len()];
        Color32::from_rgb(r, g, b)
    }
}

fn okabe_ito(i: usize) -> Color32 {
    let (r, g, b) = OKABE_ITO[i % OKABE_ITO.len()];
    Color32::from_rgb(r, g, b)
}

/// Position of a size on the heat gradient: ~1 byte → 0, ~1 TB → 1 (log scale).
fn heat_g(size: u64) -> f32 {
    ((size.max(1) as f64).log10() / 12.0).clamp(0.0, 1.0) as f32
}

/// Heat color for `g` in `0..=1`. Colorblind mode uses viridis; otherwise a
/// cool-blue → warm-red hue ramp.
fn heat_color(g: f32, colorblind: bool) -> Color32 {
    if colorblind {
        viridis(g)
    } else {
        hsv_to_color(lerp(218.0, 4.0, g), 0.62, 0.74)
    }
}

fn viridis(g: f32) -> Color32 {
    let g = g.clamp(0.0, 1.0);
    let span = (VIRIDIS.len() - 1) as f32;
    let pos = g * span;
    let i = (pos.floor() as usize).min(VIRIDIS.len() - 2);
    let f = pos - i as f32;
    let (r0, g0, b0) = VIRIDIS[i];
    let (r1, g1, b1) = VIRIDIS[i + 1];
    mix(
        Color32::from_rgb(r0, g0, b0),
        Color32::from_rgb(r1, g1, b1),
        f,
    )
}

/// One clickable category of the legend. Swatch and text are a single widget,
/// so wrapping never separates them.
fn legend_entry(ui: &mut egui::Ui, color: Color32, text: &str, active: bool) -> egui::Response {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), font, Color32::PLACEHOLDER);
    let size = Vec2::new(28.0 + galley.size().x, galley.size().y + 4.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, active, text)
    });

    let visuals = ui.visuals();
    let highlighted = active || response.hovered() || response.has_focus();
    if highlighted {
        let fill = visuals.widgets.hovered.weak_bg_fill;
        ui.painter().rect_filled(rect, CornerRadius::same(6), fill);
    }
    let text_color = if highlighted {
        visuals.strong_text_color()
    } else {
        visuals.weak_text_color()
    };
    let swatch = Rect::from_center_size(
        Pos2::new(rect.min.x + 11.0, rect.center().y),
        Vec2::splat(10.0),
    );
    ui.painter()
        .rect_filled(swatch, CornerRadius::same(3), color);
    ui.painter()
        .galley(rect.min + Vec2::new(22.0, 2.0), galley, text_color);
    response
}

/// Renders the legend of the active color scheme above the map. For "By file
/// type" it lists `categories` (those of the whole scan with their sizes) and
/// returns the one that was clicked, to toggle highlighting it.
pub fn legend_ui(
    ui: &mut egui::Ui,
    opts: ViewOpts,
    categories: &[(Category, u64)],
    active: Option<Category>,
) -> Option<Category> {
    if !opts.show_legend {
        return None;
    }
    let mut clicked = None;
    ui.horizontal_wrapped(|ui| {
        ui.weak(opts.scheme.label());
        ui.separator();
        match opts.scheme {
            ColorScheme::Rank => {
                ui.weak("each item has its own color, largest first");
            }
            ColorScheme::Type => {
                ui.spacing_mut().item_spacing.x = 2.0;
                for &(category, size) in categories {
                    let color = category.color(opts.colorblind);
                    let on = active == Some(category);
                    let hint = if on {
                        "click to show everything again"
                    } else {
                        "click to highlight"
                    };
                    if legend_entry(ui, color, category.label(), on)
                        .on_hover_text(format!(
                            "{} in total, {hint}",
                            format_bytes(size, opts.binary)
                        ))
                        .clicked()
                    {
                        clicked = Some(category);
                    }
                }
            }
            ColorScheme::Heat => {
                ui.weak("small");
                let (rect, _) = ui.allocate_exact_size(Vec2::new(140.0, 10.0), Sense::hover());
                let steps = 28;
                let w = rect.width() / steps as f32;
                for i in 0..steps {
                    let x = rect.min.x + w * i as f32;
                    let step = Rect::from_min_size(Pos2::new(x, rect.min.y), Vec2::new(w, 10.0));
                    let g = i as f32 / (steps - 1) as f32;
                    let color = heat_color(g, opts.colorblind);
                    ui.painter().rect_filled(step, CornerRadius::ZERO, color);
                }
                ui.weak("large");
            }
        }
    });
    clicked
}

/// Opaque blend from `a` (`t == 0`) to `b` (`t == 1`).
fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let ch = |a: u8, b: u8| lerp(a as f32, b as f32, t).round() as u8;
    Color32::from_rgb(ch(a.r(), b.r()), ch(a.g(), b.g()), ch(a.b(), b.b()))
}

fn hsv_to_color(h: f32, s: f32, v: f32) -> Color32 {
    let c = v * s;
    let h2 = h / 60.0;
    let x = c * (1.0 - (h2 % 2.0 - 1.0).abs());
    let (r1, g1, b1) = match h2 as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    Color32::from_rgb(
        ((r1 + m) * 255.0) as u8,
        ((g1 + m) * 255.0) as u8,
        ((b1 + m) * 255.0) as u8,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{aggregate_sizes, link};

    /// A chain of `depth` folders, the last one with `files` files of 1 byte.
    fn chain(depth: u32, files: u32) -> Tree {
        let node = |parent, is_dir: bool| Node {
            name: "n".into(),
            size: u64::from(!is_dir),
            parent,
            first_child: None,
            next_sibling: None,
            is_dir,
            name_lossy: false,
        };
        let mut nodes = vec![node(0, true)];
        for id in 1..=depth {
            nodes[id as usize - 1].first_child = link(id);
            nodes.push(node(id - 1, true));
        }
        for i in 1..=files {
            let id = nodes.len() as NodeId;
            let mut file = node(depth, false);
            file.next_sibling = if i == 1 { None } else { link(id - 1) };
            nodes.push(file);
            nodes[depth as usize].first_child = link(id);
        }
        let mut tree = Tree {
            nodes,
            root: 0,
            root_path: "/r".into(),
        };
        aggregate_sizes(&mut tree);
        tree
    }

    #[test]
    fn draws_as_many_levels_as_asked() {
        let tree = chain(5, 3);
        let depths = |levels| {
            let key = LayoutKey {
                current: 0,
                width: 800,
                height: 600,
                min_side: 3.0,
                levels,
            };
            let cells = build_cells(&tree, &key);
            for cell in &cells {
                assert!(cell.rect.x >= 0.0 && cell.rect.x + cell.rect.w <= 800.0);
            }
            cells.iter().map(|c| c.depth).max().unwrap() + 1
        };
        assert_eq!(depths(2), 2);
        assert_eq!(depths(4), 4);
        assert_eq!(depths(ALL_LEVELS), 6, "five folders and the files");
    }

    #[test]
    fn small_blocks_are_divided_only_with_all_levels() {
        let tree = chain(2, 4);
        let cells = |levels| {
            build_cells(
                &tree,
                &LayoutKey {
                    current: 0,
                    width: 40,
                    height: 40,
                    min_side: 3.0,
                    levels,
                },
            )
        };
        assert_eq!(cells(4).len(), 1);
        let all = cells(ALL_LEVELS);
        assert_eq!(all.len(), 6);
        assert!(all[0].content == Content::Cells && all[5].content == Content::Label);
    }

    #[test]
    fn nearest_in_direction_picks_the_aligned_neighbor() {
        let from = Pos2::new(0.0, 0.0);
        let cands = vec![
            (1, Pos2::new(10.0, 0.0)),  // directly right
            (2, Pos2::new(10.0, 40.0)), // right but far off-axis
            (3, Pos2::new(-10.0, 0.0)), // left (wrong direction)
        ];
        assert_eq!(nearest_in_direction(&cands, from, Vec2::RIGHT), Some(1));
        assert_eq!(nearest_in_direction(&cands, from, Vec2::LEFT), Some(3));
        assert_eq!(nearest_in_direction(&cands, from, Vec2::UP), None);
    }

    #[test]
    fn default_palette_keeps_white_labels_readable() {
        for rank in 0..CATEGORICAL.len() {
            let fill = rank_color(rank, false);
            assert_eq!(text_color_for(fill), Color32::WHITE, "color {rank}");
        }
        // Light fills from the colorblind palette get dark text instead.
        assert_ne!(text_color_for(okabe_ito(3)), Color32::WHITE);
    }

    #[test]
    fn viridis_hits_its_endpoints() {
        assert_eq!(viridis(0.0), Color32::from_rgb(68, 1, 84));
        assert_eq!(viridis(1.0), Color32::from_rgb(253, 231, 37));
    }

    #[test]
    fn okabe_ito_palette_cycles() {
        assert_eq!(okabe_ito(0), okabe_ito(OKABE_ITO.len()));
        assert_ne!(okabe_ito(0), okabe_ito(1));
    }
}
