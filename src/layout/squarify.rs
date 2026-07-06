//! Squarified treemap (Bruls, Huizing, van Wijk).
//!
//! Rectangles whose area is proportional to size, laid out so that the aspect
//! ratio is as close to 1 as possible (squares read better than long strips).
//! A pure function with no egui dependency — covered by unit tests.

use crate::model::NodeId;

/// A rectangle in widget coordinates (f64 to accumulate without loss).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// Lays out `items` (expected to be sorted by descending size) within `area`.
/// Returns a rectangle for each item. Areas are proportional to sizes; the sum
/// of the areas equals the area of `area`.
pub fn squarify(items: &[(NodeId, u64)], area: LRect) -> Vec<(NodeId, LRect)> {
    let mut out = Vec::with_capacity(items.len());
    if items.is_empty() || area.w <= 0.0 || area.h <= 0.0 {
        return out;
    }
    let total: f64 = items.iter().map(|(_, s)| *s as f64).sum();
    if total <= 0.0 {
        return out;
    }

    // Convert sizes into pixel areas.
    let scale = (area.w * area.h) / total;
    let areas: Vec<f64> = items.iter().map(|(_, s)| *s as f64 * scale).collect();

    let mut remaining = area; // the not-yet-filled remainder of the area
    let mut start = 0usize; // index of the first item in the current row
    // Running aggregates of the current row (areas `areas[start..i]`), maintained
    // incrementally so each step is O(1) instead of re-scanning the row (which
    // made the whole pass O(n²) for directories with many children).
    let mut row_len = 0usize;
    let mut row_sum = 0.0f64;
    let mut row_min = f64::INFINITY;
    let mut row_max = 0.0f64;

    let mut i = 0usize;
    while i < items.len() {
        let a = areas[i];
        let side = remaining.w.min(remaining.h);
        // Add item i to the current row if it does not worsen the aspect ratio.
        let with = worst_ratio(row_sum + a, row_min.min(a), row_max.max(a), side);
        let cur = worst_ratio(row_sum, row_min, row_max, side);
        if row_len == 0 || with <= cur {
            row_sum += a;
            row_min = row_min.min(a);
            row_max = row_max.max(a);
            row_len += 1;
            i += 1;
        } else {
            layout_row(items, start, &areas[start..i], &mut remaining, &mut out);
            start = i;
            row_len = 0;
            row_sum = 0.0;
            row_min = f64::INFINITY;
            row_max = 0.0;
        }
    }
    if row_len > 0 {
        layout_row(items, start, &areas[start..], &mut remaining, &mut out);
    }
    out
}

/// The worst (maximum) aspect ratio of a row laid out along `side`, given the
/// row's aggregate `sum`, smallest `min` and largest `max` element areas.
fn worst_ratio(sum: f64, min: f64, max: f64, side: f64) -> f64 {
    if side <= 0.0 || sum <= 0.0 {
        return f64::INFINITY;
    }
    let s2 = sum * sum;
    let side2 = side * side;
    f64::max((side2 * max) / s2, s2 / (side2 * min))
}

/// Lays out a row along the shorter side of `rect`, cutting a strip off the remainder.
fn layout_row(
    items: &[(NodeId, u64)],
    start: usize,
    row: &[f64],
    rect: &mut LRect,
    out: &mut Vec<(NodeId, LRect)>,
) {
    let row_sum: f64 = row.iter().sum();
    if row_sum <= 0.0 {
        return;
    }

    if rect.w <= rect.h {
        // Horizontal strip across the top, full width of the remainder.
        let strip_h = row_sum / rect.w;
        let mut x = rect.x;
        for (k, &a) in row.iter().enumerate() {
            let w = a / strip_h; // = a * rect.w / row_sum
            out.push((
                items[start + k].0,
                LRect {
                    x,
                    y: rect.y,
                    w,
                    h: strip_h,
                },
            ));
            x += w;
        }
        rect.y += strip_h;
        rect.h -= strip_h;
    } else {
        // Vertical strip on the left, full height of the remainder.
        let strip_w = row_sum / rect.h;
        let mut y = rect.y;
        for (k, &a) in row.iter().enumerate() {
            let h = a / strip_w;
            out.push((
                items[start + k].0,
                LRect {
                    x: rect.x,
                    y,
                    w: strip_w,
                    h,
                },
            ));
            y += h;
        }
        rect.x += strip_w;
        rect.w -= strip_w;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: LRect = LRect {
        x: 0.0,
        y: 0.0,
        w: 600.0,
        h: 400.0,
    };

    fn items(sizes: &[u64]) -> Vec<(NodeId, u64)> {
        sizes
            .iter()
            .enumerate()
            .map(|(i, &s)| (i as NodeId, s))
            .collect()
    }

    #[test]
    fn empty_input_yields_empty() {
        assert!(squarify(&[], AREA).is_empty());
        assert!(squarify(&items(&[0, 0]), AREA).is_empty());
    }

    #[test]
    fn single_item_fills_area() {
        let placed = squarify(&items(&[10]), AREA);
        assert_eq!(placed.len(), 1);
        let r = placed[0].1;
        assert!((r.w - AREA.w).abs() < 1e-6);
        assert!((r.h - AREA.h).abs() < 1e-6);
    }

    #[test]
    fn conserves_area() {
        let placed = squarify(&items(&[100, 60, 40, 30, 20, 10, 5, 5]), AREA);
        let sum: f64 = placed.iter().map(|(_, r)| r.w * r.h).sum();
        let expected = AREA.w * AREA.h;
        assert!(
            (sum - expected).abs() < 1e-3,
            "area sum {sum} != {expected}"
        );
    }

    #[test]
    fn all_rects_within_bounds() {
        let placed = squarify(&items(&[50, 50, 25, 25, 10, 8, 4, 2, 1]), AREA);
        let eps = 1e-6;
        for (_, r) in &placed {
            assert!(r.x >= AREA.x - eps && r.y >= AREA.y - eps);
            assert!(
                r.x + r.w <= AREA.x + AREA.w + eps,
                "out of the right edge: {r:?}"
            );
            assert!(
                r.y + r.h <= AREA.y + AREA.h + eps,
                "out of the bottom edge: {r:?}"
            );
            assert!(r.w > 0.0 && r.h > 0.0);
        }
    }

    #[test]
    fn areas_proportional_to_sizes() {
        let placed = squarify(&items(&[200, 100]), AREA);
        let a0 = placed[0].1.w * placed[0].1.h;
        let a1 = placed[1].1.w * placed[1].1.h;
        // The first is twice as large as the second.
        assert!((a0 / a1 - 2.0).abs() < 1e-3, "a0={a0} a1={a1}");
    }
}
