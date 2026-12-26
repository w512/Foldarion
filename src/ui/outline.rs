//! The folder tree next to the map: an expandable list of everything scanned,
//! largest first. It follows the map (whatever is opened or selected there is
//! unfolded and scrolled to) and opens things on the map when clicked.

use crate::model::{Marks, NodeId, Tree};
use crate::ui::category::{Category, CategoryFilter};
use crate::ui::treemap::{ColorScheme, ViewOpts, display_name, item_menu};
use crate::ui::{icons, style};
use crate::util::format_bytes;
use eframe::egui::text::{LayoutJob, TextWrapping};
use eframe::egui::{self, Color32, FontId, Key, Pos2, Rect, Sense, Stroke, Vec2};
use std::collections::HashSet;

const ROW_H: f32 = 22.0;
/// Horizontal shift per nesting level.
const INDENT: f32 = 14.0;
/// Width of the expand arrow's click area.
const ARROW_W: f32 = 18.0;

struct Row {
    id: NodeId,
    depth: usize,
}

/// Which folders are unfolded. Belongs to one tree, like any node id.
pub struct Outline {
    expanded: HashSet<NodeId>,
    /// The visible rows in display order, rebuilt only when `dirty`: folders
    /// may hold hundreds of thousands of files.
    rows: Vec<Row>,
    dirty: bool,
    /// The open folder and selection the list was last synchronized with.
    shown: (NodeId, Option<NodeId>),
    /// Whether the arrow keys move here rather than on the map: a click in
    /// either of them decides.
    pub active: bool,
}

/// What the list needs to know about the map.
pub struct OutlineView<'a> {
    pub current: NodeId,
    pub selected: Option<NodeId>,
    pub opts: ViewOpts,
    pub marks: &'a Marks,
    /// Entries with nothing of this category inside are dimmed.
    pub filter: Option<&'a CategoryFilter>,
    /// Whether keys may be used (not while a dialog is open).
    pub keyboard: bool,
}

/// What the user asked for in the list this frame.
#[derive(Default)]
pub struct OutlineAction {
    /// Show this item on the map.
    pub open: Option<NodeId>,
    pub mark: Option<NodeId>,
    pub trash: Option<NodeId>,
    pub rescan: Option<NodeId>,
}

impl Outline {
    /// The list with only the root unfolded.
    pub fn new(tree: &Tree) -> Self {
        Self {
            expanded: HashSet::from([tree.root()]),
            rows: Vec::new(),
            dirty: true,
            shown: (tree.root(), None),
            active: false,
        }
    }

    /// Must be called after the tree was changed in place.
    pub fn invalidate(&mut self) {
        self.dirty = true;
    }

    /// Moves everything to new ids after a rescan of a folder.
    pub fn remap(&mut self, new_id: impl Fn(NodeId) -> Option<NodeId>) {
        self.expanded = self.expanded.iter().filter_map(|&id| new_id(id)).collect();
        self.dirty = true;
    }

    /// The unfolded folders.
    pub fn expanded(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.expanded.iter().copied()
    }

    /// Takes the map's state as known, so that the list does not follow it.
    pub fn synchronized(&mut self, current: NodeId, selected: Option<NodeId>) {
        self.shown = (current, selected);
    }

    fn toggle(&mut self, id: NodeId) {
        if !self.expanded.remove(&id) {
            self.expanded.insert(id);
        }
        self.dirty = true;
    }

    /// If the map moved on since the last call, unfolds the folders around the
    /// item it now shows and returns that item, to be scrolled to.
    fn follow(&mut self, tree: &Tree, current: NodeId, selected: Option<NodeId>) -> Option<NodeId> {
        let before = std::mem::replace(&mut self.shown, (current, selected));
        let target = match selected {
            Some(id) if before.1 != selected => id,
            None if before.0 != current => current,
            // Unchanged, or the selection was merely cleared.
            _ => return None,
        };
        let mut cur = target;
        while cur != tree.root() {
            cur = tree.node(cur).parent;
            self.dirty |= self.expanded.insert(cur);
        }
        Some(target)
    }

    /// Keys, as in a file manager: up and down go through the rows, right and
    /// left unfold and fold or step in and out, Enter does either, Space marks.
    /// Returns the row to scroll to.
    fn handle_keys(
        &mut self,
        ui: &egui::Ui,
        tree: &Tree,
        view: &OutlineView,
        action: &mut OutlineAction,
    ) -> Option<NodeId> {
        // The item may be folded away: start from the folder that hides it.
        let mut at = view.selected.unwrap_or(view.current);
        let i = loop {
            match self.rows.iter().position(|row| row.id == at) {
                Some(i) => break i,
                None if at == tree.root() => return None,
                None => at = tree.node(at).parent,
            }
        };
        let foldable = tree.node(at).first_child.is_some();
        let open = foldable && self.expanded.contains(&at);
        let pressed = |key| ui.input(|input| input.key_pressed(key));

        let mut go = None;
        if pressed(Key::ArrowDown) {
            go = self.rows.get(i + 1).map(|row| row.id);
        } else if pressed(Key::ArrowUp) {
            go = i.checked_sub(1).map(|i| self.rows[i].id);
        } else if pressed(Key::ArrowRight) {
            if open {
                go = self.rows.get(i + 1).map(|row| row.id);
            } else if foldable {
                self.toggle(at);
            }
        } else if pressed(Key::ArrowLeft) {
            if open {
                self.toggle(at);
            } else if at != tree.root() {
                go = Some(tree.node(at).parent);
            }
        } else if pressed(Key::Enter) && foldable {
            self.toggle(at);
        } else if pressed(Key::Space) {
            action.mark = Some(at);
        }
        action.open = go;
        go
    }

    fn rebuild(&mut self, tree: &Tree) {
        if !std::mem::take(&mut self.dirty) {
            return;
        }
        self.rows.clear();
        let mut stack = vec![Row {
            id: tree.root(),
            depth: 0,
        }];
        while let Some(Row { id, depth }) = stack.pop() {
            self.rows.push(Row { id, depth });
            if self.expanded.contains(&id) {
                let from = stack.len();
                stack.extend(tree.children(id).map(|id| Row {
                    id,
                    depth: depth + 1,
                }));
                // Largest first, then by name; reversed, as a stack pops from
                // the end.
                stack[from..].sort_unstable_by(|a, b| {
                    let (a, b) = (tree.node(a.id), tree.node(b.id));
                    a.size.cmp(&b.size).then_with(|| b.name.cmp(&a.name))
                });
            }
        }
    }
}

/// Draws the list into the remaining space of `ui`.
pub fn show(
    ui: &mut egui::Ui,
    tree: &Tree,
    view: &OutlineView,
    outline: &mut Outline,
) -> OutlineAction {
    let mut action = OutlineAction::default();
    let mut target = outline.follow(tree, view.current, view.selected);
    outline.rebuild(tree);
    if outline.active && view.keyboard && !ui.ctx().egui_wants_keyboard_input() {
        target = outline.handle_keys(ui, tree, view, &mut action).or(target);
        outline.rebuild(tree);
    }

    let mut toggled = None;
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show_viewport(ui, |ui, viewport| {
            ui.set_height(outline.rows.len() as f32 * ROW_H);
            let area = ui.max_rect();
            let row_rect = |i: usize| {
                Rect::from_min_size(
                    Pos2::new(area.min.x, area.min.y + i as f32 * ROW_H),
                    Vec2::new(area.width(), ROW_H),
                )
            };
            if let Some(i) =
                target.and_then(|target| outline.rows.iter().position(|row| row.id == target))
            {
                ui.scroll_to_rect(row_rect(i), None);
            }

            let first = (viewport.min.y / ROW_H).max(0.0) as usize;
            let last = ((viewport.max.y / ROW_H).ceil() as usize).min(outline.rows.len());
            for i in first..last {
                let row = &outline.rows[i];
                let state = RowState {
                    open: outline.expanded.contains(&row.id),
                    active: outline.active,
                };
                if row_ui(ui, tree, view, row, row_rect(i), state, &mut action) {
                    toggled = Some(row.id);
                }
            }
        });

    if let Some(id) = toggled {
        outline.toggle(id);
    }
    if let Some(id) = action.open {
        // The clicked row is in view already: do not scroll it away from under
        // the pointer once the map has followed.
        let node = tree.node(id);
        outline.shown = if node.is_dir {
            (id, None)
        } else {
            (node.parent, Some(id))
        };
    }
    action
}

#[derive(Clone, Copy)]
struct RowState {
    /// Unfolded.
    open: bool,
    /// The arrow keys move in the list.
    active: bool,
}

/// Draws one row; returns whether it is to be folded or unfolded.
fn row_ui(
    ui: &egui::Ui,
    tree: &Tree,
    view: &OutlineView,
    row: &Row,
    rect: Rect,
    state: RowState,
    action: &mut OutlineAction,
) -> bool {
    let id = row.id;
    let node = tree.node(id);
    let binary = view.opts.binary;
    let selected = view.selected.unwrap_or(view.current) == id;
    let bytes = format_bytes(node.size, binary);

    // Deep levels share the last indent, so the name always has some room.
    let indent = (row.depth as f32 * INDENT).min(rect.width() * 0.45);
    let arrow = Rect::from_min_size(
        Pos2::new(rect.min.x + indent, rect.min.y),
        Vec2::new(ARROW_W, ROW_H),
    );

    // Ids by node, not by position: rows move when a folder is unfolded.
    let widget_id = ui.id().with(("row", id));
    let response = ui
        .interact(rect, widget_id, Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| {
        let text = format!("{} {bytes}", display_name(node));
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, text)
    });
    let foldable = node.first_child.is_some();
    // Added after the row, so it gets the clicks where they overlap.
    let arrow_clicked = foldable
        && ui
            .interact(arrow, widget_id.with("arrow"), Sense::click())
            .clicked();

    if response.clicked() {
        if ui.input(|i| i.modifiers.command) {
            action.mark = Some(id);
        } else {
            action.open = Some(id);
        }
    }
    response.context_menu(|ui| {
        let asked = item_menu(ui, tree, id, view.marks, binary);
        action.mark = action.mark.or(asked.mark);
        action.trash = action.trash.or(asked.trash);
        action.rescan = action.rescan.or(asked.rescan);
    });

    let visuals = ui.visuals();
    let painter = ui.painter();
    if selected {
        let strength = if state.active { 0.5 } else { 0.25 };
        painter.rect_filled(rect, 4.0, style::ACCENT.gamma_multiply(strength));
    } else if response.hovered() || response.has_focus() {
        painter.rect_filled(rect, 4.0, visuals.text_color().gamma_multiply(0.09));
    }

    let marked = view.marks.covers(tree, id);
    let dimmed = view.filter.is_some_and(|f| f.bytes_in(id) == 0);
    let fade = if dimmed { 0.45 } else { 1.0 };
    let weak = visuals.weak_text_color().gamma_multiply(fade);
    let text = if marked {
        style::DANGER
    } else {
        visuals.text_color().gamma_multiply(fade)
    };

    if foldable {
        let c = arrow.center();
        let points = if state.open {
            [(-4.0, -2.0), (0.0, 2.0), (4.0, -2.0)]
        } else {
            [(-2.0, -4.0), (2.0, 0.0), (-2.0, 4.0)]
        };
        let points = points.map(|(x, y)| c + Vec2::new(x, y)).to_vec();
        painter.line(points, Stroke::new(1.5_f32, weak));
    }

    let line = |text: String, size: f32, color: Color32, width: f32| {
        let mut job = LayoutJob::simple_singleline(text, FontId::proportional(size), color);
        job.wrap = TextWrapping::truncate_at_width(width);
        painter.layout_job(job)
    };
    let put = |x: f32, galley: std::sync::Arc<egui::Galley>| {
        let y = rect.center().y - galley.size().y / 2.0;
        painter.galley(Pos2::new(x, y), galley, Color32::PLACEHOLDER);
    };

    let (icon, icon_color) = if node.is_dir {
        (icons::FOLDER, style::ACCENT.gamma_multiply(fade))
    } else if view.opts.scheme == ColorScheme::Type && !dimmed {
        // The same colors as on the map.
        (icons::FILE, Category::of(node).color(view.opts.colorblind))
    } else {
        (icons::FILE, weak)
    };
    put(
        arrow.max.x,
        line(icon.to_owned(), 14.0, icon_color, f32::INFINITY),
    );

    let size = line(bytes, 12.5, weak, f32::INFINITY);
    let name_x = arrow.max.x + 20.0;
    let size_x = rect.max.x - 6.0 - size.size().x;
    let name = display_name(node).to_owned();
    put(
        name_x,
        line(name, 13.0, text, (size_x - 8.0 - name_x).max(0.0)),
    );
    put(size_x, size);

    let double_clicked = foldable && response.double_clicked();
    response.on_hover_ui(|ui| {
        ui.label(tree.path_of(id).display().to_string());
    });
    arrow_clicked || double_clicked
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Node, link};

    /// root(0) -> [small(1), dir(2) -> [inner(3) -> [deep(4)]]]
    fn tree() -> Tree {
        let node = |name: &str, size, parent, child: u32, next: u32| Node {
            name: name.into(),
            size,
            parent,
            first_child: (child > 0).then(|| link(child)).flatten(),
            next_sibling: (next > 0).then(|| link(next)).flatten(),
            is_dir: child > 0,
            name_lossy: false,
        };
        Tree {
            nodes: vec![
                node("root", 10, 0, 1, 0),
                node("small", 1, 0, 0, 2),
                node("dir", 9, 0, 3, 0),
                node("inner", 9, 2, 4, 0),
                node("deep", 9, 3, 0, 0),
            ],
            root: 0,
            root_path: "/r".into(),
        }
    }

    fn ids(outline: &mut Outline, tree: &Tree) -> Vec<NodeId> {
        outline.rebuild(tree);
        outline.rows.iter().map(|row| row.id).collect()
    }

    #[test]
    fn unfolds_largest_first() {
        let tree = tree();
        let mut outline = Outline::new(&tree);
        assert_eq!(ids(&mut outline, &tree), [0, 2, 1]);
        outline.toggle(2);
        assert_eq!(ids(&mut outline, &tree), [0, 2, 3, 1]);
        outline.toggle(0);
        assert_eq!(ids(&mut outline, &tree), [0]);
    }

    #[test]
    fn follows_the_map_but_lets_the_user_fold_again() {
        let tree = tree();
        let mut outline = Outline::new(&tree);
        assert_eq!(outline.follow(&tree, 0, None), None);
        assert_eq!(outline.follow(&tree, 0, Some(4)), Some(4));
        assert_eq!(ids(&mut outline, &tree), [0, 2, 3, 4, 1]);

        // Folding the selection away holds until the map changes again.
        outline.toggle(2);
        assert_eq!(outline.follow(&tree, 0, Some(4)), None);
        assert_eq!(ids(&mut outline, &tree), [0, 2, 1]);
        // Clearing the selection does not move the list.
        assert_eq!(outline.follow(&tree, 0, None), None);
        assert_eq!(outline.follow(&tree, 3, None), Some(3));
        assert_eq!(ids(&mut outline, &tree), [0, 2, 3, 4, 1]);
    }
}
