//! Data model: the filesystem tree stored on an index arena.

mod aggregate;
mod tree;

pub use aggregate::aggregate_sizes;
pub use tree::{Node, NodeId, Tree, link};
