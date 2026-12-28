//! User interface: the parts of the window and what they are drawn with.

pub mod category;
pub mod color;
pub mod icons;
pub mod outline;
pub mod style;
pub mod treemap;

use crate::model::Node;
use gpui_kit::SharedString;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Arrow {
    Up,
    Down,
    Left,
    Right,
}

/// A node's name for display; the filesystem root has an empty one. Line
/// breaks, which file names may contain, would tear labels apart.
pub fn shown_name(node: &Node) -> SharedString {
    if node.name.is_empty() {
        "/".into()
    } else if node.name.contains(char::is_control) {
        node.name.replace(char::is_control, "␤").into()
    } else {
        SharedString::from(&*node.name)
    }
}
