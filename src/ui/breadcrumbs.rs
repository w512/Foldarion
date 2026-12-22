//! Breadcrumbs + "up" button.

use crate::model::{NodeId, Tree};
use crate::ui::icons;
use eframe::egui;

/// Always show the root segment.
const HEAD: usize = 1;
/// …and the last few segments.
const TAIL: usize = 4;
/// Collapse the middle once the chain is longer than this.
const MAX: usize = HEAD + TAIL + 1;

/// Renders the path from the root to `current`. When the path is deep, the middle
/// segments collapse into a "…" menu so the bar never overflows. Returns the node
/// that was clicked (a segment, the menu, or "up") if navigation occurred.
pub fn show(ui: &mut egui::Ui, tree: &Tree, current: NodeId) -> Option<NodeId> {
    // Chain root..=current.
    let mut chain: Vec<NodeId> = Vec::new();
    let mut id = current;
    loop {
        chain.push(id);
        if id == tree.root() {
            break;
        }
        id = tree.node(id).parent;
    }
    chain.reverse();

    let n = chain.len();
    let collapse = n > MAX;
    let mut nav = None;

    ui.horizontal(|ui| {
        // Disabled rather than hidden at the root, so the path does not jump.
        if ui
            .add_enabled(current != tree.root(), egui::Button::new(icons::ARROW_UP))
            .on_hover_text("Up one level (Backspace)")
            .clicked()
        {
            nav = Some(tree.node(current).parent);
        }

        for (i, &id) in chain.iter().enumerate() {
            // Middle segments are hidden behind a single "…" menu.
            if collapse && (HEAD..n - TAIL).contains(&i) {
                if i == HEAD {
                    ui.weak("/");
                    ui.menu_button(icons::DOTS, |ui| {
                        for &hidden in &chain[HEAD..n - TAIL] {
                            if ui.button(seg_label(tree, hidden)).clicked() {
                                nav = Some(hidden);
                                ui.close();
                            }
                        }
                    });
                }
                continue;
            }

            if i > 0 {
                ui.weak("/");
            }
            let label = seg_label(tree, id);
            if i == n - 1 {
                ui.strong(label);
            } else if ui.link(label).clicked() {
                nav = Some(id);
            }
        }
    });
    nav
}

fn seg_label(tree: &Tree, id: NodeId) -> &str {
    let name = &*tree.node(id).name;
    if name.is_empty() { "/" } else { name }
}
