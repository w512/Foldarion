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
    /// Size in bytes by the measure in use, see [`Tree::on_disk`]. For a file —
    /// its size; for a folder — the aggregate of its descendants.
    pub size: u64,
    /// The same by the measure not in use.
    pub other_size: u64,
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
    /// What `Node::size` is: the space taken on the disk, or else the length of
    /// the files. Change it with [`measure`](Self::measure) only.
    pub on_disk: bool,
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
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Switches between the length of the files and their space on the disk.
    /// Everything that reads `size` follows.
    pub fn measure(&mut self, on_disk: bool) {
        if self.on_disk != on_disk {
            self.on_disk = on_disk;
            for node in &mut self.nodes {
                std::mem::swap(&mut node.size, &mut node.other_size);
            }
        }
    }

    /// The length and the space on the disk, whichever is in use.
    pub fn both_sizes(&self, id: NodeId) -> (u64, u64) {
        let node = self.node(id);
        if self.on_disk {
            (node.other_size, node.size)
        } else {
            (node.size, node.other_size)
        }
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
    /// `root_path`, not the root node's name. Removed nodes are never exact.
    pub fn path_is_exact(&self, id: NodeId) -> bool {
        let mut cur = id;
        while cur != self.root {
            let node = &self.nodes[cur as usize];
            if node.name_lossy || node.name.is_empty() {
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
        let removed = &self.nodes[id as usize];
        let (removed, removed_other) = (removed.size, removed.other_size);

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
            n.other_size = n.other_size.saturating_sub(removed_other);
            if cur == self.root {
                break;
            }
            cur = n.parent;
        }

        self.blank_below(id);
        let node = &mut self.nodes[id as usize];
        node.name = "".into();
        node.size = 0;
        node.other_size = 0;
    }

    /// Blanks everything inside `id`, which also frees the name strings. The
    /// links stay, so a removed node can still be traced to where it was.
    fn blank_below(&mut self, id: NodeId) {
        let mut stack: Vec<NodeId> = self.children(id).collect();
        while let Some(n) = stack.pop() {
            stack.extend(self.children(n));
            let node = &mut self.nodes[n as usize];
            node.name = "".into();
            node.size = 0;
            node.other_size = 0;
        }
    }

    /// Replaces the content of folder `id` with that of `fresh`, a new scan of
    /// it, and corrects the sizes above. Everything inside gets new ids: node
    /// `n` of `fresh` becomes the returned base plus `n` (its root stays `id`).
    pub fn replace(&mut self, id: NodeId, mut fresh: Tree) -> NodeId {
        fresh.measure(self.on_disk);
        self.blank_below(id);
        // Appending keeps every parent before its children.
        let base = self.nodes.len() as NodeId - 1;
        let moved = |l: Link| l.and_then(|n| link(base + n.get()));
        let mut nodes = fresh.nodes.into_iter();
        let root = nodes.next().expect("a scanned tree has a root");
        self.nodes.extend(nodes.map(|n| Node {
            parent: if n.parent == 0 { id } else { base + n.parent },
            first_child: moved(n.first_child),
            next_sibling: moved(n.next_sibling),
            ..n
        }));

        let node = &mut self.nodes[id as usize];
        let old = std::mem::replace(&mut node.size, root.size);
        let old_other = std::mem::replace(&mut node.other_size, root.other_size);
        node.first_child = moved(root.first_child);
        node.is_dir = root.is_dir;
        let mut cur = id;
        while cur != self.root {
            cur = self.nodes[cur as usize].parent;
            let n = &mut self.nodes[cur as usize];
            n.size = n.size.saturating_sub(old) + root.size;
            n.other_size = n.other_size.saturating_sub(old_other) + root.other_size;
        }
        base
    }

    /// The names leading from `folder` down to `id`, which lies inside it.
    pub fn names_below(&self, folder: NodeId, id: NodeId) -> Vec<Box<str>> {
        let mut names = Vec::new();
        let mut cur = id;
        while cur != folder {
            names.push(self.node(cur).name.clone());
            cur = self.node(cur).parent;
        }
        names.reverse();
        names
    }

    /// Follows `names` down from `folder`. If the way ends early, returns the
    /// last item found as the error.
    pub fn find_below(&self, folder: NodeId, names: &[Box<str>]) -> Result<NodeId, NodeId> {
        names.iter().try_fold(folder, |at, name| {
            self.children(at)
                .find(|&c| self.node(c).name == *name)
                .ok_or(at)
        })
    }

    /// Number of files and folders, without the slots of removed ones.
    pub fn count(&self) -> u64 {
        let removed = |n: &Node| n.name.is_empty();
        1 + self.nodes[1..].iter().filter(|n| !removed(n)).count() as u64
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
        // Box<str> (16) + 2 sizes (8+8) + parent (4) + 2 links (4+4) + 2 bools/pad.
        assert!(
            std::mem::size_of::<Node>() <= 48,
            "Node grew to {} bytes",
            std::mem::size_of::<Node>()
        );
    }

    #[test]
    fn detach_unlinks_updates_sizes_and_blanks() {
        let node = |name: &str, size: u64, parent, first_child, next_sibling, is_dir| Node {
            name: name.into(),
            size,
            other_size: 2 * size,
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
            on_disk: false,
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
    fn replace_swaps_the_content_of_a_folder() {
        let node = |name: &str, size, parent, first_child, next_sibling, is_dir| Node {
            name: name.into(),
            size,
            other_size: 2 * size,
            parent,
            first_child,
            next_sibling,
            is_dir,
            name_lossy: false,
        };
        // root(0) -> [a(1) -> [old(2) = 100], b(3) = 25]
        let mut tree = Tree {
            nodes: vec![
                node("root", 125, 0, link(1), None, true),
                node("a", 100, 0, link(2), link(3), true),
                node("old", 100, 1, None, None, false),
                node("b", 25, 0, None, None, false),
            ],
            root: 0,
            root_path: "/root".into(),
            on_disk: false,
        };
        // a(0) -> [sub(1) -> [x(2) = 7], y(3) = 3]
        let fresh = Tree {
            nodes: vec![
                node("a", 10, 0, link(1), None, true),
                node("sub", 7, 0, link(2), link(3), true),
                node("x", 7, 1, None, None, false),
                node("y", 3, 0, None, None, false),
            ],
            root: 0,
            root_path: "/root/a".into(),
            on_disk: false,
        };
        let base = tree.replace(1, fresh);
        assert_eq!((tree.node(0).size, tree.node(1).size), (35, 10));
        assert_eq!(tree.children(0).collect::<Vec<_>>(), [1, 3]);
        assert_eq!(tree.path_of(base + 2), PathBuf::from("/root/a/sub/x"));
        assert_eq!(tree.find_below(1, &["y".into()]), Ok(base + 3));
        assert_eq!(tree.names_below(0, base + 2).len(), 3);
        let gone = ["sub".into(), "z".into()];
        assert_eq!(tree.find_below(1, &gone), Err(base + 1));
        assert_eq!(tree.count(), 6);
        assert!(!tree.path_is_exact(2), "a removed node has no path");
    }

    #[test]
    fn lossy_segment_marks_paths_inexact() {
        let node = |parent: NodeId, name_lossy: bool| Node {
            name: "x".into(),
            size: 0,
            other_size: 0,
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
            on_disk: false,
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
