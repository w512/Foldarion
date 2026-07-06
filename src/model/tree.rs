//! Index-based arena.
//!
//! The whole tree is a single `Vec<Node>`. Links between nodes are indices
//! (`NodeId`) rather than pointers / `Rc<RefCell<>>`: this sidesteps the borrow
//! checker for a recursive, bottom-up-aggregated structure and gives good data
//! locality.
//!
//! A node stores only its short relative name segment; the full path is
//! reconstructed by walking parents (`path_of`), so path strings are not
//! duplicated across millions of nodes.

use std::num::NonZeroU32;
use std::path::PathBuf;

/// Index of a node inside `Tree::nodes`. `u32` saves memory compared to `usize`
/// while still covering trees of up to ~4 billion nodes.
pub type NodeId = u32;

/// Link to another node, stored as `Option<NonZeroU32>` so `None` occupies the
/// `0` niche and the field is 4 bytes instead of 8. This is sound because index
/// `0` is always the root, which is never a child or sibling of any node.
pub type Link = Option<NonZeroU32>;

/// Wraps a child/sibling id into a [`Link`]. Panics only if handed `0`, which by
/// construction (index 0 == root) never appears as a child or sibling.
#[inline]
pub fn link(id: NodeId) -> Link {
    Some(NonZeroU32::new(id).expect("node 0 is the root and is never a child/sibling"))
}

#[derive(Clone, Debug)]
pub struct Node {
    /// Relative name segment (not the full path).
    pub name: Box<str>,
    /// Size in bytes. For a file — its size; for a folder — the aggregate of its descendants.
    pub size: u64,
    /// Parent index. For the root, `parent == its own id`.
    pub parent: NodeId,
    /// First child (children form a singly linked list via `next_sibling`).
    pub first_child: Link,
    /// Next sibling in the parent's child list.
    pub next_sibling: Link,
    pub is_dir: bool,
    /// `true` if `name` lost characters converting from the OS encoding
    /// (invalid UTF-8): a path reconstructed through this node does not name
    /// the real file, so path-based actions must be disabled for it.
    pub name_lossy: bool,
}

#[derive(Clone, Debug)]
pub struct Tree {
    pub nodes: Vec<Node>,
    pub root: NodeId,
    /// Absolute path of the root (stored once).
    pub root_path: PathBuf,
}

impl Tree {
    #[inline]
    pub fn root(&self) -> NodeId {
        self.root
    }

    #[inline]
    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id as usize]
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Iterator over a node's children (walks the singly linked sibling list).
    pub fn children(&self, id: NodeId) -> Children<'_> {
        Children {
            tree: self,
            next: self.nodes[id as usize].first_child,
        }
    }

    /// Reconstructs a node's absolute path by walking parents up to the root.
    pub fn path_of(&self, id: NodeId) -> PathBuf {
        let mut segments: Vec<&str> = Vec::new();
        let mut cur = id;
        while cur != self.root {
            let node = &self.nodes[cur as usize];
            segments.push(&node.name);
            cur = node.parent;
        }
        let mut path = self.root_path.clone();
        for seg in segments.iter().rev() {
            path.push(seg);
        }
        path
    }

    /// Whether [`path_of`](Self::path_of) names the real file exactly: `false`
    /// if any segment between `id` and the root was lossily decoded from the
    /// OS encoding. The root itself is excluded — `path_of` uses the stored
    /// `root_path`, not the root node's name.
    pub fn path_is_exact(&self, id: NodeId) -> bool {
        let mut cur = id;
        while cur != self.root {
            let node = &self.nodes[cur as usize];
            if node.name_lossy {
                return false;
            }
            cur = node.parent;
        }
        true
    }

    /// Detaches the subtree rooted at `id` in place (after e.g. a successful
    /// move-to-trash): unlinks it from its parent's child list, subtracts its
    /// aggregated size from every ancestor, and blanks the detached nodes
    /// (empty name, zero size) so the linear passes over the arena (search,
    /// largest-files) no longer see them. The arena slots are not reclaimed.
    /// `id` must not be the root.
    pub fn detach(&mut self, id: NodeId) {
        debug_assert_ne!(id, self.root, "cannot detach the root");
        if id == self.root {
            return;
        }
        let parent = self.nodes[id as usize].parent;
        let removed = self.nodes[id as usize].size;

        // Unlink from the parent's singly linked child list.
        let next = self.nodes[id as usize].next_sibling;
        if self.nodes[parent as usize].first_child == link(id) {
            self.nodes[parent as usize].first_child = next;
        } else {
            let mut cur = self.nodes[parent as usize].first_child;
            while let Some(c) = cur {
                let c = c.get();
                if self.nodes[c as usize].next_sibling == link(id) {
                    self.nodes[c as usize].next_sibling = next;
                    break;
                }
                cur = self.nodes[c as usize].next_sibling;
            }
        }

        // Subtract the removed size from every ancestor up to the root.
        let mut cur = parent;
        loop {
            let n = &mut self.nodes[cur as usize];
            n.size = n.size.saturating_sub(removed);
            if cur == self.root {
                break;
            }
            cur = n.parent;
        }

        // Blank the whole detached subtree (this also frees the name strings).
        let mut stack = vec![id];
        while let Some(n) = stack.pop() {
            let mut child = self.nodes[n as usize].first_child;
            while let Some(c) = child {
                stack.push(c.get());
                child = self.nodes[c.get() as usize].next_sibling;
            }
            let node = &mut self.nodes[n as usize];
            node.name = "".into();
            node.size = 0;
        }
    }
}

/// Iterator over a node's children.
pub struct Children<'a> {
    tree: &'a Tree,
    next: Link,
}

impl Iterator for Children<'_> {
    type Item = NodeId;

    fn next(&mut self) -> Option<NodeId> {
        let cur = self.next?.get();
        self.next = self.tree.nodes[cur as usize].next_sibling;
        Some(cur)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The child/sibling links use the `0` niche of `NonZeroU32`, so a `Node`
    /// stays compact (per-node budget matters for trees of millions of nodes).
    #[test]
    fn node_stays_compact() {
        // Box<str> (16) + size (8) + parent (4) + 2 links (4+4) + 2 bools/pad.
        assert!(
            std::mem::size_of::<Node>() <= 40,
            "Node grew to {} bytes",
            std::mem::size_of::<Node>()
        );
    }

    #[test]
    fn detach_unlinks_updates_sizes_and_blanks() {
        let node = |name: &str, size: u64, parent, first_child, next_sibling, is_dir| Node {
            name: name.into(),
            size,
            parent,
            first_child,
            next_sibling,
            is_dir,
            name_lossy: false,
        };
        // root(0) -> a(1, dir) -> [f1(2)=100, f2(3)=50]; root -> b(4)=25.
        // Sizes pre-aggregated: a=150, root=175.
        let mut tree = Tree {
            nodes: vec![
                node("root", 175, 0, link(1), None, true),
                node("a", 150, 0, link(2), link(4), true),
                node("f1", 100, 1, None, link(3), false),
                node("f2", 50, 1, None, None, false),
                node("b", 25, 0, None, None, false),
            ],
            root: 0,
            root_path: PathBuf::from("/root"),
        };

        // Detach a middle/last sibling (f2): unlinked via its previous sibling.
        tree.detach(3);
        assert_eq!(tree.node(1).size, 100);
        assert_eq!(tree.node(0).size, 125);
        assert_eq!(tree.children(1).collect::<Vec<_>>(), vec![2]);
        assert_eq!(&*tree.node(3).name, "");
        assert_eq!(tree.node(3).size, 0);

        // Detach a whole directory (a): unlinked as the first child; its
        // remaining descendant (f1) is blanked too.
        tree.detach(1);
        assert_eq!(tree.node(0).size, 25);
        assert_eq!(tree.children(0).collect::<Vec<_>>(), vec![4]);
        assert_eq!(&*tree.node(1).name, "");
        assert_eq!(&*tree.node(2).name, "");
        assert_eq!(tree.node(2).size, 0);
    }

    #[test]
    fn lossy_segment_marks_paths_inexact() {
        let node = |parent: NodeId, name_lossy: bool| Node {
            name: "x".into(),
            size: 0,
            parent,
            first_child: None,
            next_sibling: None,
            is_dir: true,
            name_lossy,
        };
        // root(0) -> a(1, lossy) -> b(2); root(0) -> c(3)
        let tree = Tree {
            nodes: vec![
                node(0, false),
                node(0, true),
                node(1, false),
                node(0, false),
            ],
            root: 0,
            root_path: PathBuf::from("/root"),
        };
        assert!(!tree.path_is_exact(1), "the lossy node itself");
        assert!(!tree.path_is_exact(2), "a child below a lossy segment");
        assert!(tree.path_is_exact(3), "an unaffected sibling branch");
        assert!(
            tree.path_is_exact(0),
            "the root uses root_path, never its name"
        );
    }
}
