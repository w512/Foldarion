//! Data model: the filesystem tree stored on an index arena.

mod aggregate;
mod marks;
mod tree;

pub use aggregate::aggregate_sizes;
pub use marks::{Marks, is_inside};
pub use tree::{Node, NodeId, Tree, link};
