//! Opaque colors for the map. Blending happens here, in plain sRGB bytes, so
//! that the result can be tested and the label color derived from it.

use gpui_kit::{Hsla, Rgba};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub const WHITE: Rgb = Rgb(255, 255, 255);
    pub const BLACK: Rgb = Rgb(0, 0, 0);

    /// Blend from `self` (`t == 0`) to `other` (`t == 1`).
    pub fn mix(self, other: Rgb, t: f32) -> Rgb {
        let ch = |a: u8, b: u8| lerp(a as f32, b as f32, t).round() as u8;
        Rgb(
            ch(self.0, other.0),
            ch(self.1, other.1),
            ch(self.2, other.2),
        )
    }

    /// White where it is readable enough on this color, near-black otherwise
    /// (WCAG contrast).
    pub fn text_on(self) -> Rgb {
        let linear = |c: u8| {
            let c = c as f32 / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        let luminance = 0.2126 * linear(self.0) + 0.7152 * linear(self.1) + 0.0722 * linear(self.2);
        if 1.05 / (luminance + 0.05) >= 4.0 {
            Rgb::WHITE
        } else {
            Rgb(16, 16, 16)
        }
    }

    pub fn alpha(self, a: f32) -> Hsla {
        Rgba {
            r: self.0 as f32 / 255.0,
            g: self.1 as f32 / 255.0,
            b: self.2 as f32 / 255.0,
            a,
        }
        .into()
    }
}

impl From<Rgb> for Hsla {
    fn from(color: Rgb) -> Self {
        color.alpha(1.0)
    }
}

pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Default categorical palette: distinct hues, all dark enough for white text.
const CATEGORICAL: [Rgb; 10] = [
    Rgb(63, 111, 216), // blue
    Rgb(15, 138, 126), // teal
    Rgb(176, 104, 8),  // amber
    Rgb(196, 72, 58),  // red
    Rgb(122, 87, 199), // violet
    Rgb(62, 133, 64),  // green
    Rgb(184, 74, 131), // pink
    Rgb(31, 127, 168), // cyan
    Rgb(123, 122, 31), // olive
    Rgb(92, 107, 133), // slate
];
/// Okabe–Ito colorblind-safe categorical palette (black omitted — poor for text).
const OKABE_ITO: [Rgb; 7] = [
    Rgb(230, 159, 0),   // orange
    Rgb(86, 180, 233),  // sky blue
    Rgb(0, 158, 115),   // bluish green
    Rgb(240, 228, 66),  // yellow
    Rgb(0, 114, 178),   // blue
    Rgb(213, 94, 0),    // vermillion
    Rgb(204, 121, 167), // reddish purple
];
/// Viridis control points — a perceptually-uniform, colorblind-safe sequential map.
const VIRIDIS: [Rgb; 5] = [
    Rgb(68, 1, 84),
    Rgb(59, 82, 139),
    Rgb(33, 145, 140),
    Rgb(94, 201, 98),
    Rgb(253, 231, 37),
];

/// Color by size rank within the level.
pub fn rank_color(rank: usize, colorblind: bool) -> Rgb {
    if colorblind {
        OKABE_ITO[rank % OKABE_ITO.len()]
    } else {
        CATEGORICAL[rank % CATEGORICAL.len()]
    }
}

/// Position of a size on the heat gradient: ~1 byte → 0, ~1 TB → 1 (log scale).
pub fn heat_g(size: u64) -> f32 {
    ((size.max(1) as f64).log10() / 12.0).clamp(0.0, 1.0) as f32
}

/// Heat color for `g` in `0..=1`. Colorblind mode uses viridis; otherwise a
/// cool-blue → warm-red hue ramp.
pub fn heat_color(g: f32, colorblind: bool) -> Rgb {
    if colorblind {
        viridis(g)
    } else {
        hsv(lerp(218.0, 4.0, g), 0.62, 0.74)
    }
}

fn viridis(g: f32) -> Rgb {
    let pos = g.clamp(0.0, 1.0) * (VIRIDIS.len() - 1) as f32;
    let i = (pos.floor() as usize).min(VIRIDIS.len() - 2);
    VIRIDIS[i].mix(VIRIDIS[i + 1], pos - i as f32)
}

fn hsv(h: f32, s: f32, v: f32) -> Rgb {
    let c = v * s;
    let h2 = h / 60.0;
    let x = c * (1.0 - (h2 % 2.0 - 1.0).abs());
    let (r, g, b) = match h2 as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let byte = |ch: f32| ((ch + v - c) * 255.0) as u8;
    Rgb(byte(r), byte(g), byte(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_palette_keeps_white_labels_readable() {
        for rank in 0..CATEGORICAL.len() {
            let fill = rank_color(rank, false);
            assert_eq!(fill.text_on(), Rgb::WHITE, "color {rank}");
        }
        // Light fills from the colorblind palette get dark text instead.
        assert_ne!(rank_color(3, true).text_on(), Rgb::WHITE);
    }

    #[test]
    fn viridis_hits_its_endpoints() {
        assert_eq!(viridis(0.0), Rgb(68, 1, 84));
        assert_eq!(viridis(1.0), Rgb(253, 231, 37));
    }

    #[test]
    fn palettes_cycle() {
        assert_eq!(rank_color(0, true), rank_color(OKABE_ITO.len(), true));
        assert_ne!(rank_color(0, true), rank_color(1, true));
    }
}
