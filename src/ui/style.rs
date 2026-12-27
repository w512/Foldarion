//! Look and feel shared by the whole UI: the light/dark palettes, spacing, and
//! a few small painted widgets.

use crate::ui::icons;
use eframe::egui::{
    self, Color32, CornerRadius, Margin, Rect, RichText, Sense, Stroke, Theme, Vec2,
};

/// Brand color: primary buttons, meters, focus and drop highlights.
pub const ACCENT: Color32 = Color32::from_rgb(63, 111, 216);

/// Marks and buttons for deleting things.
pub const DANGER: Color32 = Color32::from_rgb(214, 58, 58);

/// Registers the icon font and both themes. Call once at startup.
pub fn install(ctx: &egui::Context) {
    icons::install(ctx);
    ctx.set_visuals_of(Theme::Dark, dark());
    ctx.set_visuals_of(Theme::Light, light());
    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = Vec2::new(8.0, 6.0);
        style.spacing.button_padding = Vec2::new(10.0, 5.0);
        style.spacing.menu_margin = Margin::same(8);
        // Debug builds of egui flash a red frame where one widget replaces
        // another. In the folder tree rows do so whenever one is unfolded.
        #[cfg(debug_assertions)]
        {
            style.debug.warn_if_rect_changes_id = false;
        }
    });
}

/// The few colors that differ between the themes.
struct Palette {
    panel: Color32,
    window: Color32,
    field: Color32,
    text: Color32,
    strong: Color32,
    weak: Color32,
    line: Color32,
    link: Color32,
    button: Color32,
    hover: Color32,
    active: Color32,
}

fn dark() -> egui::Visuals {
    themed(
        egui::Visuals::dark(),
        &Palette {
            panel: Color32::from_rgb(22, 24, 29),
            window: Color32::from_rgb(31, 34, 41),
            field: Color32::from_rgb(14, 16, 20),
            text: Color32::from_rgb(214, 218, 226),
            strong: Color32::from_rgb(245, 247, 250),
            weak: Color32::from_rgb(150, 158, 173),
            line: Color32::from_rgb(45, 49, 58),
            link: Color32::from_rgb(126, 164, 248),
            button: Color32::from_rgb(40, 44, 53),
            hover: Color32::from_rgb(52, 58, 70),
            active: Color32::from_rgb(63, 70, 85),
        },
    )
}

fn light() -> egui::Visuals {
    themed(
        egui::Visuals::light(),
        &Palette {
            panel: Color32::from_rgb(246, 247, 249),
            window: Color32::WHITE,
            field: Color32::WHITE,
            text: Color32::from_rgb(38, 43, 54),
            strong: Color32::from_rgb(12, 15, 22),
            weak: Color32::from_rgb(88, 96, 112),
            line: Color32::from_rgb(216, 220, 227),
            link: ACCENT,
            button: Color32::from_rgb(228, 231, 237),
            hover: Color32::from_rgb(214, 219, 228),
            active: Color32::from_rgb(200, 206, 218),
        },
    )
}

fn themed(mut v: egui::Visuals, p: &Palette) -> egui::Visuals {
    v.panel_fill = p.panel;
    v.window_fill = p.window;
    v.window_stroke = Stroke::new(1.0_f32, p.line);
    v.window_corner_radius = CornerRadius::same(8);
    v.menu_corner_radius = CornerRadius::same(8);
    v.extreme_bg_color = p.field;
    v.hyperlink_color = p.link;
    v.weak_text_color = Some(p.weak);
    v.selection.bg_fill = ACCENT;
    v.selection.stroke = Stroke::new(1.0_f32, Color32::WHITE);

    let radius = CornerRadius::same(6);
    let w = &mut v.widgets;
    w.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.line);
    w.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.text);
    w.noninteractive.corner_radius = radius;
    for (state, fill, text) in [
        (&mut w.inactive, p.button, p.text),
        (&mut w.hovered, p.hover, p.strong),
        (&mut w.active, p.active, p.strong),
        (&mut w.open, p.hover, p.strong),
    ] {
        state.bg_fill = fill;
        state.weak_bg_fill = fill;
        state.bg_stroke = Stroke::NONE;
        state.fg_stroke = Stroke::new(1.0_f32, text);
        state.corner_radius = radius;
        state.expansion = 0.0;
    }
    // Checkboxes, radio buttons and slider rails are small: make them stand out.
    w.inactive.bg_fill = p.active;
    // Text fields take their outline from the widget state.
    w.inactive.bg_stroke = Stroke::new(1.0_f32, p.line);
    v
}

/// Frame for the horizontal bars around the map.
pub fn bar_frame(ui: &egui::Ui) -> egui::Frame {
    egui::Frame::new()
        .fill(ui.visuals().panel_fill)
        .inner_margin(Margin::symmetric(12, 8))
}

/// The accent-colored button for a screen's main action.
pub fn primary_button(text: String) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text).color(Color32::WHITE)).fill(ACCENT)
}

/// The button of a destructive action.
pub fn danger_button(text: String) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text).color(Color32::WHITE)).fill(DANGER)
}

/// A thin horizontal bar filled to `share` (`0..=1`).
pub fn meter(ui: &mut egui::Ui, share: f32, width: f32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 6.0), Sense::hover());
    let radius = CornerRadius::same(3);
    let track = ui.visuals().widgets.hovered.bg_fill;
    ui.painter().rect_filled(rect, radius, track);
    let filled = Rect::from_min_size(
        rect.min,
        Vec2::new(rect.width() * share.clamp(0.0, 1.0), rect.height()),
    );
    ui.painter().rect_filled(filled, radius, ACCENT);
    response
}
