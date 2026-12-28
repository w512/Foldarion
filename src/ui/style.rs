//! Look and feel shared by the whole UI: the light and dark palettes, and a few
//! small widgets.

use crate::settings::ThemePref;
use crate::ui::color::Rgb;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{
    App, Div, FontWeight, Hsla, IntoElement, ParentElement, SharedString, Styled, Window, div, px,
    relative,
};

/// Brand color: primary buttons, meters, focus and drop highlights.
pub const ACCENT: Rgb = Rgb(63, 111, 216);

/// Marks and buttons for deleting things.
pub const DANGER: Rgb = Rgb(214, 58, 58);

/// The colors that differ between the themes.
pub struct Palette {
    pub panel: Rgb,
    pub window: Rgb,
    pub text: Rgb,
    pub strong: Rgb,
    pub weak: Rgb,
    pub line: Rgb,
    pub link: Rgb,
    pub button: Rgb,
    pub hover: Rgb,
    pub active: Rgb,
    pub warning: Rgb,
    pub error: Rgb,
}

const DARK: Palette = Palette {
    panel: Rgb(22, 24, 29),
    window: Rgb(31, 34, 41),
    text: Rgb(214, 218, 226),
    strong: Rgb(245, 247, 250),
    weak: Rgb(150, 158, 173),
    line: Rgb(45, 49, 58),
    link: Rgb(126, 164, 248),
    button: Rgb(40, 44, 53),
    hover: Rgb(52, 58, 70),
    active: Rgb(63, 70, 85),
    warning: Rgb(255, 170, 60),
    error: Rgb(255, 110, 100),
};

const LIGHT: Palette = Palette {
    panel: Rgb(246, 247, 249),
    window: Rgb::WHITE,
    text: Rgb(38, 43, 54),
    strong: Rgb(12, 15, 22),
    weak: Rgb(88, 96, 112),
    line: Rgb(216, 220, 227),
    link: ACCENT,
    button: Rgb(228, 231, 237),
    hover: Rgb(214, 219, 228),
    active: Rgb(200, 206, 218),
    warning: Rgb(170, 92, 0),
    error: Rgb(190, 30, 30),
};

/// The colors of the active theme.
pub fn palette(cx: &App) -> &'static Palette {
    if Theme::global(cx).is_dark() {
        &DARK
    } else {
        &LIGHT
    }
}

/// Switches to the preferred theme and gives the components our colors. Must
/// be called again when the appearance of the system changes.
pub fn apply_theme(theme: ThemePref, window: &Window, cx: &mut App) {
    let mode = match theme {
        ThemePref::System => window.appearance().into(),
        ThemePref::Dark => ThemeMode::Dark,
        ThemePref::Light => ThemeMode::Light,
    };
    Theme::change(mode, None, cx);
    let p = palette(cx);
    Theme::update(cx, |theme| {
        theme.font_size = px(14.0);
        theme.radius = px(6.0);
        let c = &mut theme.colors;
        for (target, color) in [
            (&mut c.background, p.panel),
            (&mut c.foreground, p.text),
            (&mut c.popover, p.window),
            (&mut c.popover_foreground, p.text),
            (&mut c.muted, p.button),
            (&mut c.muted_foreground, p.weak),
            (&mut c.border, p.line),
            (&mut c.input, p.active),
            (&mut c.accent, p.hover),
            (&mut c.accent_foreground, p.strong),
            (&mut c.ring, ACCENT),
            (&mut c.link, p.link),
            (&mut c.button, p.button),
            (&mut c.button_foreground, p.text),
            (&mut c.button_hover, p.hover),
            (&mut c.button_active, p.active),
            (&mut c.secondary, p.button),
            (&mut c.secondary_foreground, p.text),
            (&mut c.secondary_hover, p.hover),
            (&mut c.secondary_active, p.active),
            (&mut c.button_secondary, p.button),
            (&mut c.button_secondary_foreground, p.text),
            (&mut c.button_secondary_hover, p.hover),
            (&mut c.button_secondary_active, p.active),
            (&mut c.primary, ACCENT),
            (&mut c.primary_foreground, Rgb::WHITE),
            (&mut c.primary_hover, ACCENT.mix(Rgb::WHITE, 0.1)),
            (&mut c.primary_active, ACCENT.mix(Rgb::BLACK, 0.12)),
            (&mut c.button_primary, ACCENT),
            (&mut c.button_primary_foreground, Rgb::WHITE),
            (&mut c.button_primary_hover, ACCENT.mix(Rgb::WHITE, 0.1)),
            (&mut c.button_primary_active, ACCENT.mix(Rgb::BLACK, 0.12)),
            (&mut c.button_danger, DANGER),
            (&mut c.button_danger_foreground, Rgb::WHITE),
            (&mut c.button_danger_hover, DANGER.mix(Rgb::WHITE, 0.1)),
            (&mut c.button_danger_active, DANGER.mix(Rgb::BLACK, 0.12)),
            (&mut c.slider_bar, ACCENT),
        ] {
            *target = color.into();
        }
    });
}

/// A button of the toolbars.
pub fn button(id: &'static str) -> Button {
    Button::new(id).secondary()
}

/// Text in the quieter color.
pub fn weak(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .flex_none()
        .whitespace_nowrap()
        .text_color(Hsla::from(palette(cx).weak))
        .child(text.into())
}

/// Text that stands out.
pub fn strong(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .flex_none()
        .whitespace_nowrap()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(Hsla::from(palette(cx).strong))
        .child(text.into())
}

/// A thin horizontal bar filled to `share` (`0..=1`).
pub fn meter(share: f32, width: f32, cx: &App) -> impl IntoElement {
    div()
        .flex_none()
        .w(px(width))
        .h(px(6.0))
        .rounded(px(3.0))
        .overflow_hidden()
        .bg(Hsla::from(palette(cx).hover))
        .child(
            div()
                .h_full()
                .w(relative(share.clamp(0.0, 1.0)))
                .rounded(px(3.0))
                .bg(Hsla::from(ACCENT)),
        )
}
