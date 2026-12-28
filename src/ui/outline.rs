//! The folder tree next to the map: an expandable list of everything scanned,
//! largest first. It follows the map (whatever is opened or selected there is
//! unfolded and scrolled to). This is the state of the list; the app draws it.

use crate::model::{NodeId, Tree};
use crate::ui::Arrow;
use std::collections::HashSet;

#[derive(Clone, Copy)]
pub struct Row {
    pub id: NodeId,
    pub depth: usize,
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

/// A key pressed in the list.
#[derive(Clone, Copy)]
pub enum ListKey {
    Arrow(Arrow),
    Enter,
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

    pub fn is_expanded(&self, id: NodeId) -> bool {
        self.expanded.contains(&id)
    }

    /// The visible rows, as of the last [`update`](Self::update).
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// Takes the map's state as known, so that the list does not follow it.
    pub fn synchronized(&mut self, current: NodeId, selected: Option<NodeId>) {
        self.shown = (current, selected);
    }

    pub fn toggle(&mut self, id: NodeId) {
        if !self.expanded.remove(&id) {
            self.expanded.insert(id);
        }
        self.dirty = true;
    }

    /// Brings the rows up to date before they are drawn. Returns the row to
    /// scroll to if the map has moved on.
    pub fn update(
        &mut self,
        tree: &Tree,
        current: NodeId,
        selected: Option<NodeId>,
    ) -> Option<usize> {
        let target = self.follow(tree, current, selected);
        self.rebuild(tree);
        target.and_then(|id| self.position(id))
    }

    fn position(&self, id: NodeId) -> Option<usize> {
        self.rows.iter().position(|row| row.id == id)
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

    /// The row the keys start from: `at`, or the folder that hides it.
    pub fn visible(&mut self, tree: &Tree, mut at: NodeId) -> Option<(usize, NodeId)> {
        self.rebuild(tree);
        loop {
            match self.position(at) {
                Some(i) => return Some((i, at)),
                None if at == tree.root() => return None,
                None => at = tree.node(at).parent,
            }
        }
    }

    /// Keys, as in a file manager: up and down go through the rows, right and
    /// left unfold and fold or step in and out, Enter does either. Returns the
    /// item to go to from `at`.
    pub fn handle_key(&mut self, tree: &Tree, at: NodeId, key: ListKey) -> Option<NodeId> {
        let (i, at) = self.visible(tree, at)?;
        let foldable = tree.node(at).first_child.is_some();
        let open = foldable && self.expanded.contains(&at);
        match key {
            ListKey::Arrow(Arrow::Down) => return self.rows.get(i + 1).map(|row| row.id),
            ListKey::Arrow(Arrow::Up) => return i.checked_sub(1).map(|i| self.rows[i].id),
            ListKey::Arrow(Arrow::Right) if open => {
                return self.rows.get(i + 1).map(|row| row.id);
            }
            ListKey::Arrow(Arrow::Left) if !open => {
                return (at != tree.root()).then(|| tree.node(at).parent);
            }
            ListKey::Arrow(_) | ListKey::Enter => {
                if foldable {
                    self.toggle(at);
                }
            }
        }
        None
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Node, link};

    /// root(0) -> [small(1), dir(2) -> [inner(3) -> [deep(4)]]]
    fn tree() -> Tree {
        let node = |name: &str, size, parent, child: u32, next: u32| Node {
            name: name.into(),
            size,
            other_size: 2 * size,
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
            on_disk: false,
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
