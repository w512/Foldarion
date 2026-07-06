//! Tabler icon glyphs (https://tabler.io/icons, MIT) used across the UI.
//!
//! Instead of OS/font-dependent emoji, we bundle a **subset** of the Tabler
//! webfont containing only the ~17 glyphs we reference (see the constants
//! below) — see `assets/tabler-icons-subset.ttf` and `assets/tabler-icons-LICENSE`.
//! Each icon lives in the Unicode Private Use Area; the constants are the raw
//! glyph strings so they compose in `format!`/button labels like any text.
//!
//! Call [`install`] once at startup to register the font as the first fallback
//! for the default families. Because the subset contains *only* these PUA
//! glyphs (no latin/digits), placing it first is safe: for ordinary characters
//! it has no glyph and egui falls through to the real text font, while our
//! codepoints always resolve here (never lost to egui's built-in emoji font).

use eframe::egui::{self, FontData, FontFamily};
use std::sync::Arc;

/// The subset webfont, embedded in the binary.
const FONT: &[u8] = include_bytes!("../../assets/tabler-icons-subset.ttf");
/// Internal name of the registered font family.
const FAMILY: &str = "tabler-icons";

/// Registers the bundled Tabler subset as the first fallback for the
/// proportional and monospace families. Idempotent enough to call once on
/// startup (see `main`).
pub fn install(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    fonts
        .font_data
        .insert(FAMILY.to_owned(), Arc::new(FontData::from_static(FONT)));
    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        fonts
            .families
            .entry(family)
            .or_default()
            .insert(0, FAMILY.to_owned());
    }
    ctx.set_fonts(fonts);
}

// Glyph constants (Tabler name → PUA codepoint). Keep in sync with the subset
// font's `--unicodes` list in the build notes.
/// `folder-open` — choose a folder to scan.
pub const FOLDER_OPEN: &str = "\u{faf7}";
/// `server` — the whole-disk / volume picker menu.
pub const DISK: &str = "\u{eb1f}";
/// `database` — free/used volume indicator in the status bar.
pub const VOLUME: &str = "\u{ea88}";
/// `refresh` — rescan.
pub const REFRESH: &str = "\u{eb13}";
/// `circle-x` — cancel a running scan.
pub const CANCEL: &str = "\u{ea6a}";
/// `x` — clear the search field.
pub const CLEAR: &str = "\u{eb55}";
/// `chevron-down` — dropdown menu caret.
pub const CARET_DOWN: &str = "\u{ea5f}";
/// `search` — search field.
pub const SEARCH: &str = "\u{eb1c}";
/// `alert-triangle` — skipped/inaccessible entries warning.
pub const WARNING: &str = "\u{ea06}";
/// `folder-search` — empty-state illustration.
pub const EMPTY: &str = "\u{f918}";
/// `folder` — a directory (details panel / blocks).
pub const FOLDER: &str = "\u{eaad}";
/// `file` — a file (details panel / blocks).
pub const FILE: &str = "\u{eaa4}";
/// `arrow-up` — go up one level (breadcrumbs).
pub const ARROW_UP: &str = "\u{ea25}";
/// `dots` — collapsed breadcrumb segments menu.
pub const DOTS: &str = "\u{ea95}";
/// `external-link` — reveal in the file manager.
pub const REVEAL: &str = "\u{ea99}";
/// `copy` — copy the path.
pub const COPY: &str = "\u{ea7a}";
/// `trash` — move to trash.
pub const TRASH: &str = "\u{eb41}";
