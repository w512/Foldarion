//! The set of items marked for a joint move to the trash.

use super::tree::{NodeId, Tree};

/// Marked nodes. No marked node ever lies inside another one, so sizes add up
/// without double counting and every item is trashed exactly once.
#[derive(Default)]
pub struct Marks {
    ids: Vec<NodeId>,
}

impl Marks {
    pub fn ids(&self) -> &[NodeId] {
        &self.ids
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    pub fn clear(&mut self) {
        self.ids.clear();
    }

    /// Whether `id` would be trashed: it is marked, or lies in a marked folder.
    pub fn covers(&self, tree: &Tree, id: NodeId) -> bool {
        self.ids.iter().any(|&mark| is_inside(tree, id, mark))
    }

    /// Marks `id`, replacing any marks inside it. If it is already covered, the
    /// covering mark is removed instead. The root cannot be marked.
    pub fn toggle(&mut self, tree: &Tree, id: NodeId) {
        if id == tree.root() {
            return;
        }
        let before = self.ids.len();
        self.ids.retain(|&mark| !is_inside(tree, id, mark));
        if self.ids.len() == before {
            self.forget(tree, id);
            self.ids.push(id);
        }
    }

    /// Drops the marks on `id` and on everything inside it.
    pub fn forget(&mut self, tree: &Tree, id: NodeId) {
        self.ids.retain(|&mark| !is_inside(tree, mark, id));
    }

    /// Moves the marks to new ids after a rescan, dropping those without one.
    pub fn remap(&mut self, new_id: impl Fn(NodeId) -> Option<NodeId>) {
        self.ids = self.ids.iter().filter_map(|&id| new_id(id)).collect();
    }

    pub fn total_size(&self, tree: &Tree) -> u64 {
        self.ids.iter().map(|&id| tree.node(id).size).sum()
    }
}

/// Whether `id` is `folder` or lies somewhere inside it.
pub fn is_inside(tree: &Tree, id: NodeId, folder: NodeId) -> bool {
    let mut cur = id;
    loop {
        if cur == folder {
            return true;
        }
        if cur == tree.root() {
            return false;
        }
        cur = tree.node(cur).parent;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Node;

    /// root(0) -> [a(1) -> [f(2) = 10, g(3) = 20], b(4) = 5]
    fn tree() -> Tree {
        let node = |size, parent| Node {
            name: "n".into(),
            size,
            other_size: 2 * size,
            parent,
            first_child: None,
            next_sibling: None,
            is_dir: false,
            name_lossy: false,
        };
        Tree {
            nodes: vec![
                node(35, 0),
                node(30, 0),
                node(10, 1),
                node(20, 1),
                node(5, 0),
            ],
            root: 0,
            root_path: "/r".into(),
            on_disk: false,
        }
    }

    #[test]
    fn marking_a_folder_absorbs_the_marks_inside_it() {
        let (tree, mut marks) = (tree(), Marks::default());
        marks.toggle(&tree, 2);
        marks.toggle(&tree, 4);
        assert_eq!(marks.total_size(&tree), 15);
        marks.toggle(&tree, 1);
        assert_eq!(marks.ids(), [4, 1]);
        assert_eq!(marks.total_size(&tree), 35);
        assert!(marks.covers(&tree, 3));
        assert!(!marks.covers(&tree, 0));
    }

    #[test]
    fn toggling_a_covered_item_removes_the_covering_mark() {
        let (tree, mut marks) = (tree(), Marks::default());
        marks.toggle(&tree, 1);
        marks.toggle(&tree, 3);
        assert!(marks.is_empty());
        marks.toggle(&tree, 0);
        assert!(marks.is_empty(), "the root must not be markable");
    }
}
