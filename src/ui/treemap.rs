//! The treemap: layout of nested blocks, hit-testing, arrow-key navigation, and
//! painting. The app owns the state and reacts to the mouse and the keyboard.

use crate::layout::{LRect, squarify};
use crate::model::{Node, NodeId, Tree};
use crate::state::Loaded;
use crate::ui::category::Category;
use crate::ui::color::{Rgb, heat_color, heat_g, lerp, rank_color};
use crate::ui::{Arrow, shown_name, style};
use crate::util::format_bytes;
use gpui_kit::{
    App, BorderStyle, Bounds, ContentMask, FontWeight, Hsla, Pixels, Point, ShapedLine,
    SharedString, TextAlign, TextRun, Window, fill, point, px, quad, size,
};
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::time::Duration;

/// Minimum block dimensions for which drawing a label makes sense.
const LABEL_MIN_W: f32 = 44.0;
const LABEL_MIN_H: f32 = 22.0;
/// Blocks at least this big show their content under a header strip.
const NEST_MIN_W: f32 = 96.0;
const NEST_MIN_H: f32 = 72.0;
/// With all levels shown, smaller blocks down to this side are divided too,
/// without a header.
const PLAIN_NEST_MIN: f64 = 12.0;
const PLAIN_NEST_PAD: f64 = 1.0;
/// Folders are no longer divided once there are this many blocks, which keeps
/// drawing fluent. The largest are divided first, so only small ones suffer.
const MAX_CELLS: usize = 12_000;
/// Value of [`ViewOpts::levels`] for "down to the files".
pub const ALL_LEVELS: u8 = u8::MAX;
/// Strip reserved at the top of a nested block for its own label, plus padding.
const NEST_HEADER: f64 = 22.0;
const NEST_PAD: f64 = 3.0;
/// Duration of the zoom-in animation on a level change.
const ANIM_TIME: Duration = Duration::from_millis(180);

/// How block fill colors are chosen.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum ColorScheme {
    /// Distinct hue per block, by size rank within the level (default).
    #[default]
    Rank,
    /// Color by file [`Category`]; folders are neutral.
    Type,
    /// Warm = large, cool = small, on a log scale of absolute size.
    Heat,
}

impl ColorScheme {
    pub const ALL: [ColorScheme; 3] = [ColorScheme::Rank, ColorScheme::Type, ColorScheme::Heat];

    pub fn label(self) -> &'static str {
        match self {
            ColorScheme::Rank => "By size rank",
            ColorScheme::Type => "By file type",
            ColorScheme::Heat => "By size (heat)",
        }
    }

    /// Stable string for persistence.
    pub fn as_key(self) -> &'static str {
        match self {
            ColorScheme::Rank => "rank",
            ColorScheme::Type => "type",
            ColorScheme::Heat => "heat",
        }
    }

    pub fn from_key(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.as_key() == s)
    }
}

/// How the map is drawn.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ViewOpts {
    pub scheme: ColorScheme,
    /// Draw threshold: blocks with a side smaller than this are not drawn.
    pub min_side: f32,
    /// Append each block's share of its parent to the label.
    pub show_percent: bool,
    /// Binary (GiB) vs decimal (GB) size units.
    pub binary: bool,
    /// Use a colorblind-safe palette (categorical Okabe–Ito, sequential viridis).
    pub colorblind: bool,
    /// Draw the color legend above the map.
    pub show_legend: bool,
    /// How many levels of folders are drawn inside each other.
    pub levels: u8,
}

impl Default for ViewOpts {
    fn default() -> Self {
        Self {
            scheme: ColorScheme::default(),
            min_side: 3.0,
            show_percent: true,
            binary: true,
            colorblind: false,
            show_legend: true,
            levels: 2,
        }
    }
}

/// One drawn rectangle: a child of the current node (`depth == 0`) or something
/// inside one.
struct Cell {
    id: NodeId,
    rect: LRect,
    depth: u8,
    /// Rank of the `depth == 0` ancestor within the level, used for coloring so
    /// nested cells share their parent's hue.
    rank: usize,
    content: Content,
}

/// What is drawn inside a cell.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Content {
    /// Nothing, there is room for a label.
    Label,
    /// Nested cells below a strip for the label.
    CellsUnderHeader,
    /// Nested cells only.
    Cells,
}

/// Everything the layout depends on.
#[derive(Clone, Copy, PartialEq)]
struct LayoutKey {
    /// See [`Loaded::revision`].
    revision: u64,
    current: NodeId,
    width: u32,
    height: u32,
    /// Smaller blocks are left out.
    min_side: f32,
    levels: u8,
}

/// The laid out blocks, kept until something they depend on changes, as the
/// layout of a large tree is not free. In coordinates of the map.
#[derive(Default)]
pub struct MapLayout {
    key: Option<LayoutKey>,
    cells: Vec<Cell>,
    /// Where the map was last drawn in the window.
    bounds: Bounds<Pixels>,
}

impl MapLayout {
    /// Lays the blocks out for a map drawn at `bounds`.
    pub fn update(&mut self, loaded: &Loaded, opts: ViewOpts, bounds: Bounds<Pixels>) {
        self.bounds = bounds;
        let key = LayoutKey {
            revision: loaded.revision,
            current: loaded.current,
            width: f32::from(bounds.size.width).round() as u32,
            height: f32::from(bounds.size.height).round() as u32,
            min_side: opts.min_side,
            levels: opts.levels,
        };
        if self.key != Some(key) {
            self.cells = build_cells(&loaded.tree, &key);
            self.key = Some(key);
        }
    }

    /// Whether the blocks still belong to what is shown. Between a change and
    /// the next frame they do not, and their ids may mean something else.
    fn is_current(&self, loaded: &Loaded) -> bool {
        self.key
            .is_some_and(|key| key.revision == loaded.revision && key.current == loaded.current)
    }

    /// The block at a position in the window.
    pub fn hit(&self, loaded: &Loaded, position: Point<Pixels>) -> Option<NodeId> {
        if !self.is_current(loaded) || !self.bounds.contains(&position) {
            return None;
        }
        let at = position - self.bounds.origin;
        let (x, y) = (f32::from(at.x) as f64, f32::from(at.y) as f64);
        // In reverse, so that the innermost block under the pointer wins over
        // the ones it sits in.
        self.cells
            .iter()
            .rev()
            .find(|c| {
                let r = &c.rect;
                x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h
            })
            .map(|c| c.id)
    }

    /// The block an arrow key leads to from the selected one. Goes over the
    /// top-level blocks only, for predictability.
    pub fn neighbor(&self, loaded: &Loaded, arrow: Arrow) -> Option<NodeId> {
        if !self.is_current(loaded) {
            return None;
        }
        let tops: Vec<(NodeId, (f32, f32))> = self
            .cells
            .iter()
            .filter(|c| c.depth == 0)
            .map(|c| (c.id, center(&c.rect)))
            .collect();
        // A nested selection moves from the top-level block it sits in.
        let from = loaded
            .selected
            .and_then(|s| self.cells.iter().find(|c| c.id == s))
            .and_then(|sel| {
                let mut cells = self.cells.iter();
                cells.find(|c| c.depth == 0 && c.rank == sel.rank)
            });
        match from {
            // At the edge there is nowhere to go: the selection stays put.
            Some(from) => nearest_in_direction(&tops, center(&from.rect), arrow),
            None => tops.first().map(|&(id, _)| id),
        }
    }

    #[cfg(test)]
    pub fn center_of(&self, id: NodeId) -> Option<Point<Pixels>> {
        let (x, y) = center(&self.cells.iter().find(|c| c.id == id)?.rect);
        Some(self.bounds.origin + point(px(x), px(y)))
    }
}

/// Paints the blocks laid out last. `hovered` is the one under the pointer.
pub fn paint(
    layout: &MapLayout,
    loaded: &Loaded,
    opts: ViewOpts,
    hovered: Option<NodeId>,
    window: &mut Window,
    cx: &mut App,
) {
    let tree = &loaded.tree;
    let bounds = layout.bounds;
    if layout.cells.is_empty() {
        let text = if tree.node(loaded.current).size == 0 {
            "(empty)"
        } else {
            "Everything here is too small to show"
        };
        let line = shape(text.into(), 14.0, false, Rgb(128, 128, 128).into(), window);
        let origin = bounds.center() - point(line.width() / 2.0, px(9.0));
        paint_line(&line, origin, window, cx);
        return;
    }

    // Blocks grow from slightly small to full size on a change of level.
    let t = loaded.opened.elapsed().as_secs_f32() / ANIM_TIME.as_secs_f32();
    if t < 1.0 {
        window.request_animation_frame();
    }
    let scale = lerp(0.93, 1.0, ease_out_cubic(t.min(1.0)));
    let middle = bounds.center();
    let place = |r: &LRect| {
        let origin = bounds.origin + point(px(r.x as f32), px(r.y as f32));
        Bounds {
            origin: middle + (origin - middle) * scale,
            size: size(px(r.w as f32 * scale), px(r.h as f32 * scale)),
        }
    };
    let background = style::palette(cx).panel;
    let filter = loaded.filter.as_ref().map(|f| &f.map);

    let mask = ContentMask { bounds };
    window.with_content_mask(Some(mask), |window| {
        for cell in &layout.cells {
            let node = tree.node(cell.id);
            let mut color = cell_color(opts.scheme, node, cell.rank, opts.colorblind);
            if cell.content != Content::Label {
                // A darker backdrop makes the nested cells stand out inside it;
                // two shades take turns so that nested backdrops differ as well.
                let shade = if cell.depth % 2 == 0 { 0.4 } else { 0.55 };
                color = color.mix(Rgb::BLACK, shade);
            }
            let dimmed = filter.is_some_and(|f| f.bytes_in(cell.id) == 0);
            if dimmed {
                color = color.mix(background, 0.8);
            }
            if loaded.marks.covers(tree, cell.id) {
                color = color.mix(Rgb::BLACK, 0.6);
            }
            // Picked before the hover tint so the text does not flip under the
            // mouse.
            let mut text = color.text_on();
            if dimmed {
                text = text.mix(color, 0.5);
            }
            if hovered == Some(cell.id) {
                color = color.mix(Rgb::WHITE, 0.16);
            }

            let outer = place(&cell.rect);
            let inner = shrink(outer, 1.0);
            let radius = block_radius(inner);
            window.paint_quad(fill(inner, Hsla::from(color)).corner_radii(radius));

            // The same capped result set that the side panel lists.
            if loaded.search.matches.contains(&cell.id) {
                paint_frame(inner, 2.0, Rgb(255, 214, 64).into(), window);
            }
            if loaded.marks.ids().contains(&cell.id) {
                paint_frame(inner, 3.0, style::DANGER.into(), window);
            }

            let labeled =
                outer.size.width >= px(LABEL_MIN_W) && outer.size.height >= px(LABEL_MIN_H);
            if labeled && cell.content != Content::Cells {
                let container = cell.content == Content::CellsUnderHeader;
                paint_label(tree, node, inner, container, text.into(), opts, window, cx);
            }
        }

        // The selection, on top of everything.
        if let Some(selected) = loaded.selected
            && let Some(cell) = layout.cells.iter().find(|c| c.id == selected)
        {
            let r = shrink(place(&cell.rect), 1.0);
            // White with a dark inner edge stays visible on any fill and theme.
            paint_frame(r, 3.5, Rgb::BLACK.alpha(0.67), window);
            paint_frame(r, 2.0, Rgb::WHITE.into(), window);
        }
    });
}

fn paint_frame(bounds: Bounds<Pixels>, width: f32, color: Hsla, window: &mut Window) {
    window.paint_quad(quad(
        bounds,
        block_radius(bounds),
        Hsla::transparent_black(),
        px(width),
        color,
        BorderStyle::Solid,
    ));
}

fn shrink(b: Bounds<Pixels>, by: f32) -> Bounds<Pixels> {
    let side = |s: Pixels| (s - px(2.0 * by)).max(px(0.0));
    Bounds {
        origin: b.origin + point(px(by), px(by)),
        size: size(side(b.size.width), side(b.size.height)),
    }
}

/// Paints a block's label, never outside the block. A container has only its
/// header strip free: name on the left, size on the right if both fit. Other
/// blocks show the name with the size (and share of the parent) underneath,
/// dropping whatever does not fit.
#[allow(clippy::too_many_arguments)]
fn paint_label(
    tree: &Tree,
    node: &Node,
    inner: Bounds<Pixels>,
    container: bool,
    color: Hsla,
    opts: ViewOpts,
    window: &mut Window,
    cx: &mut App,
) {
    let origin = inner.origin + point(px(6.0), px(4.0));
    let width = inner.size.width - px(12.0);
    let height = inner.size.height - px(8.0);
    // Bigger blocks get bigger names, which makes the map easier to scan.
    let big = !container && width > px(180.0) && height > px(90.0);
    let font_size = if big { 15.0 } else { 12.5 };
    let name = elided(shown_name(node), font_size, big, color, width, window);
    paint_line(&name, origin, window, cx);

    let below = line_height(font_size) + px(1.0);
    let room = if container {
        width - name.width() - px(12.0)
    } else if below + line_height(11.5) <= height {
        width
    } else {
        return;
    };
    let bytes = format_bytes(node.size, opts.binary);
    let share = opts.show_percent.then(|| {
        let parent = tree.node(node.parent).size.max(1);
        let percent = node.size as f64 / parent as f64 * 100.0;
        format!("{bytes} · {percent:.0}%")
    });
    let info = share
        .into_iter()
        .chain([bytes])
        .map(|text| shape(text.into(), 11.5, false, color, window))
        .find(|line| line.width() <= room);
    if let Some(info) = info {
        let offset = if container {
            point(width - info.width(), px(1.0))
        } else {
            point(px(0.0), below)
        };
        paint_line(&info, origin + offset, window, cx);
    }
}

fn line_height(font_size: f32) -> Pixels {
    px((font_size * 1.3).round())
}

fn shape(
    text: SharedString,
    font_size: f32,
    bold: bool,
    color: Hsla,
    window: &Window,
) -> ShapedLine {
    let mut font = window.text_style().font();
    if bold {
        font.weight = FontWeight::MEDIUM;
    }
    let run = TextRun {
        len: text.len(),
        font,
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let system = window.text_system();
    system.shape_line(text, px(font_size), &[run], None)
}

/// One line of text, cut off with "…" at `width`.
fn elided(
    text: SharedString,
    font_size: f32,
    bold: bool,
    color: Hsla,
    width: Pixels,
    window: &Window,
) -> ShapedLine {
    let line = shape(text.clone(), font_size, bold, color, window);
    if line.width() <= width {
        return line;
    }
    let dots = shape("…".into(), font_size, bold, color, window);
    let mut end = line.index_for_x(width - dots.width()).unwrap_or(0);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let cut = format!("{}…", text[..end].trim_end());
    shape(cut.into(), font_size, bold, color, window)
}

fn paint_line(line: &ShapedLine, origin: Point<Pixels>, window: &mut Window, cx: &mut App) {
    let height = line_height(f32::from(line.font_size));
    // Fails only if a glyph cannot be drawn, which costs that label.
    let _ = line.paint(origin, height, TextAlign::Left, None, window, cx);
}

/// Builds the (cached) list of cells: parents before what is inside them, and
/// only those that reach the draw threshold, so that nothing invisible reacts
/// to the mouse or keyboard.
fn build_cells(tree: &Tree, key: &LayoutKey) -> Vec<Cell> {
    let min_side = key.min_side as f64;
    let fits = |r: &LRect| r.w >= min_side && r.h >= min_side;
    let area = LRect {
        x: 0.0,
        y: 0.0,
        w: key.width as f64,
        h: key.height as f64,
    };
    let mut cells: Vec<Cell> = layout_children(tree, key.current, area)
        .into_iter()
        .enumerate()
        .filter(|(_, (_, rect))| fits(rect))
        .map(|(rank, (id, rect))| Cell {
            id,
            rect,
            depth: 0,
            rank,
            content: Content::Label,
        })
        .collect();

    // Folders still to be divided, largest block first.
    let by_area = |i: usize, r: &LRect| ((r.w * r.h) as u64, Reverse(i));
    let mut queue: BinaryHeap<(u64, Reverse<usize>)> = cells
        .iter()
        .enumerate()
        .map(|(i, cell)| by_area(i, &cell.rect))
        .collect();
    while let Some((_, Reverse(i))) = queue.pop() {
        if cells.len() >= MAX_CELLS {
            break;
        }
        let Cell {
            id,
            rect: r,
            depth,
            rank,
            ..
        } = cells[i];
        if !tree.node(id).is_dir || depth.saturating_add(1) >= key.levels {
            continue;
        }
        let (content, pad, top) = if r.w >= NEST_MIN_W as f64 && r.h >= NEST_MIN_H as f64 {
            (Content::CellsUnderHeader, NEST_PAD, NEST_HEADER)
        } else if key.levels == ALL_LEVELS && r.w.min(r.h) >= PLAIN_NEST_MIN {
            (Content::Cells, PLAIN_NEST_PAD, PLAIN_NEST_PAD)
        } else {
            continue;
        };
        let inside = LRect {
            x: r.x + pad,
            y: r.y + top,
            w: r.w - 2.0 * pad,
            h: r.h - top - pad,
        };
        for (id, rect) in layout_children(tree, id, inside) {
            if fits(&rect) {
                queue.push(by_area(cells.len(), &rect));
                cells.push(Cell {
                    id,
                    rect,
                    depth: depth + 1,
                    rank,
                    content: Content::Label,
                });
                cells[i].content = content;
            }
        }
    }
    cells
}

/// Squarified layout of `node`'s non-empty children (descending size, id-stable
/// tie-break) within `area`.
fn layout_children(tree: &Tree, node: NodeId, area: LRect) -> Vec<(NodeId, LRect)> {
    let mut items: Vec<(NodeId, u64)> = tree
        .children(node)
        .map(|id| (id, tree.node(id).size))
        .filter(|(_, s)| *s > 0)
        .collect();
    items.sort_unstable_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    squarify(&items, area)
}

/// Corner rounding, reduced on small blocks so they do not turn into dots.
fn block_radius(b: Bounds<Pixels>) -> Pixels {
    (b.size.width.min(b.size.height) / 6.0).clamp(px(0.0), px(4.0))
}

fn center(r: &LRect) -> (f32, f32) {
    ((r.x + r.w / 2.0) as f32, (r.y + r.h / 2.0) as f32)
}

/// Picks the candidate closest to `from` in the direction of `arrow`: it must
/// lie in that half-plane, and is scored by distance along the axis plus a
/// penalty for lateral offset (so "right" prefers the block most directly to
/// the right).
fn nearest_in_direction(
    candidates: &[(NodeId, (f32, f32))],
    from: (f32, f32),
    arrow: Arrow,
) -> Option<NodeId> {
    candidates
        .iter()
        .filter_map(|&(id, (x, y))| {
            let (dx, dy) = (x - from.0, y - from.1);
            let (along, aside) = match arrow {
                Arrow::Right => (dx, dy),
                Arrow::Left => (-dx, dy),
                Arrow::Down => (dy, dx),
                Arrow::Up => (-dy, dx),
            };
            (along > 1.0).then_some((along + 2.0 * aside.abs(), id))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, id)| id)
}

fn ease_out_cubic(t: f32) -> f32 {
    let u = 1.0 - t;
    1.0 - u * u * u
}

/// Fill color for a block under the chosen [`ColorScheme`].
fn cell_color(scheme: ColorScheme, node: &Node, rank: usize, colorblind: bool) -> Rgb {
    match scheme {
        ColorScheme::Rank => rank_color(rank, colorblind),
        ColorScheme::Type => Category::of(node).color(colorblind),
        ColorScheme::Heat => heat_color(heat_g(node.size), colorblind),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{aggregate_sizes, link};

    /// A chain of `depth` folders, the last one with `files` files of 1 byte.
    fn chain(depth: u32, files: u32) -> Tree {
        let node = |parent, is_dir: bool| Node {
            name: "n".into(),
            size: u64::from(!is_dir),
            other_size: u64::from(!is_dir),
            parent,
            first_child: None,
            next_sibling: None,
            is_dir,
            name_lossy: false,
        };
        let mut nodes = vec![node(0, true)];
        for id in 1..=depth {
            nodes[id as usize - 1].first_child = link(id);
            nodes.push(node(id - 1, true));
        }
        for i in 1..=files {
            let id = nodes.len() as NodeId;
            let mut file = node(depth, false);
            file.next_sibling = if i == 1 { None } else { link(id - 1) };
            nodes.push(file);
            nodes[depth as usize].first_child = link(id);
        }
        let mut tree = Tree {
            nodes,
            root: 0,
            root_path: "/r".into(),
            on_disk: false,
        };
        aggregate_sizes(&mut tree);
        tree
    }

    #[test]
    fn draws_as_many_levels_as_asked() {
        let tree = chain(5, 3);
        let depths = |levels| {
            let key = LayoutKey {
                revision: 0,
                current: 0,
                width: 800,
                height: 600,
                min_side: 3.0,
                levels,
            };
            let cells = build_cells(&tree, &key);
            for cell in &cells {
                assert!(cell.rect.x >= 0.0 && cell.rect.x + cell.rect.w <= 800.0);
            }
            cells.iter().map(|c| c.depth).max().unwrap() + 1
        };
        assert_eq!(depths(2), 2);
        assert_eq!(depths(4), 4);
        assert_eq!(depths(ALL_LEVELS), 6, "five folders and the files");
    }

    #[test]
    fn small_blocks_are_divided_only_with_all_levels() {
        let tree = chain(2, 4);
        let cells = |levels| {
            build_cells(
                &tree,
                &LayoutKey {
                    revision: 0,
                    current: 0,
                    width: 40,
                    height: 40,
                    min_side: 3.0,
                    levels,
                },
            )
        };
        assert_eq!(cells(4).len(), 1);
        let all = cells(ALL_LEVELS);
        assert_eq!(all.len(), 6);
        assert!(all[0].content == Content::Cells && all[5].content == Content::Label);
    }

    #[test]
    fn nearest_in_direction_picks_the_aligned_neighbor() {
        let from = (0.0, 0.0);
        let cands = vec![
            (1, (10.0, 0.0)),  // directly right
            (2, (10.0, 40.0)), // right but far off-axis
            (3, (-10.0, 0.0)), // left (wrong direction)
        ];
        assert_eq!(nearest_in_direction(&cands, from, Arrow::Right), Some(1));
        assert_eq!(nearest_in_direction(&cands, from, Arrow::Left), Some(3));
        assert_eq!(nearest_in_direction(&cands, from, Arrow::Up), None);
    }
}
