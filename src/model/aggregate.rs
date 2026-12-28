//! Bottom-up size aggregation.

use super::tree::Tree;

/// Sums sizes bottom-up: after the call, each folder's sizes equal the sum of
/// all its descendants' sizes.
///
/// Runs in a single O(n) pass without recursion. The tree is built in DFS
/// pre-order, so a parent's index is always smaller than its descendants'. We
/// walk nodes in decreasing index order and add each node's size to its parent:
/// by the time a node is processed, all its descendants (with larger indices)
/// have already been summed into it.
pub fn aggregate_sizes(tree: &mut Tree) {
    debug_assert!(!tree.is_empty(), "aggregating an empty tree");
    debug_assert_eq!(tree.root, 0, "root is expected to be node index 0");
    for id in (1..tree.nodes.len()).rev() {
        let (size, other_size) = (tree.nodes[id].size, tree.nodes[id].other_size);
        let parent = tree.nodes[id].parent as usize;
        // The single-pass sum is only correct if every parent precedes its
        // children (DFS pre-order); guard the invariant in debug builds.
        debug_assert!(parent < id, "parent {parent} must precede child {id}");
        tree.nodes[parent].size += size;
        tree.nodes[parent].other_size += other_size;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Node, Tree};
    use std::path::PathBuf;

    fn node(name: &str, size: u64, parent: u32, is_dir: bool) -> Node {
        Node {
            name: name.into(),
            size,
            other_size: 2 * size,
            parent,
            first_child: None,
            next_sibling: None,
            is_dir,
            name_lossy: false,
        }
    }

    #[test]
    fn aggregates_bottom_up() {
        // root(0) -> [a(1, dir) -> [f1(2)=100, f2(3)=50], b(4)=25]
        let nodes = vec![
            node("root", 0, 0, true),
            node("a", 0, 0, true),
            node("f1", 100, 1, false),
            node("f2", 50, 1, false),
            node("b", 25, 0, false),
        ];
        let mut tree = Tree {
            nodes,
            root: 0,
            root_path: PathBuf::from("/root"),
            on_disk: false,
        };
        aggregate_sizes(&mut tree);
        assert_eq!(tree.node(1).size, 150); // a = f1 + f2
        assert_eq!(tree.node(0).size, 175); // root = a + b
    }

    #[test]
    fn handles_deep_chain() {
        // root(0) -> a(1) -> b(2) -> c(3)=42
        let nodes = vec![
            node("root", 0, 0, true),
            node("a", 0, 0, true),
            node("b", 0, 1, true),
            node("c", 42, 2, false),
        ];
        let mut tree = Tree {
            nodes,
            root: 0,
            root_path: PathBuf::from("/root"),
            on_disk: false,
        };
        aggregate_sizes(&mut tree);
        assert_eq!(tree.node(0).size, 42);
        assert_eq!(tree.node(1).size, 42);
        assert_eq!(tree.node(2).size, 42);
    }
}
