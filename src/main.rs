// Foldarion — a disk usage visualizer (treemap).

// Release builds on Windows are GUI-only: without this a console window opens
// next to the app. Debug builds keep the console for panics and logs.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod actions;
mod app;
mod layout;
mod model;
mod scan;
mod settings;
mod state;
mod ui;
mod update;
mod util;
mod volumes;

use app::FoldarionApp;
use gpui_kit::{
    App, AppContext, Bounds, KeyBinding, Menu, MenuItem, QuitMode, TaskExt, TitlebarOptions,
    WindowBounds, WindowOptions, actions as define_actions, point, px, size,
};
use settings::{Settings, WindowPlace};
use std::sync::Arc;

define_actions!(foldarion, [Quit, Hide, Minimize, CloseWindow]);
#[cfg(target_os = "macos")]
define_actions!(foldarion, [CheckForUpdates, CheckAutomatically]);

/// The updater of the packaged app for macOS.
#[cfg(target_os = "macos")]
struct Updates(update::Updater);
#[cfg(target_os = "macos")]
impl gpui_kit::Global for Updates {}

fn main() {
    // The scripts that make the packages try them out with these.
    match std::env::args().nth(1).as_deref() {
        Some("--version") => return println!("Foldarion {}", env!("CARGO_PKG_VERSION")),
        Some("--updater-probe") => return println!("updater: {}", update::probe()),
        _ => {}
    }
    let app = gpui_kit::application().with_assets(ui::icons::Assets);
    app.run(|cx| {
        gpui_kit::init(cx);
        cx.set_quit_mode(QuitMode::LastWindowClosed);
        install_menu(cx);

        let path = Settings::default_path();
        let settings = path.as_deref().map(Settings::load).unwrap_or_default();
        let options = window_options(settings.window.as_ref(), cx);
        gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| FoldarionApp::new(settings, path, window, cx))
        })
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}

/// The menu bar of macOS with the shortcuts every app has there. Other systems
/// close windows by themselves.
fn install_menu(cx: &mut App) {
    if !cfg!(target_os = "macos") {
        return;
    }
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &Minimize, cx| {
        with_active_window(cx, |window| window.minimize_window());
    });
    cx.on_action(|_: &CloseWindow, cx| {
        // The only window: closing it quits, and quitting saves the settings.
        cx.quit();
    });
    cx.bind_keys([
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-h", Hide, None),
        KeyBinding::new("cmd-m", Minimize, None),
        KeyBinding::new("cmd-w", CloseWindow, None),
    ]);
    #[cfg(target_os = "macos")]
    if let Some(updater) = update::Updater::start() {
        cx.set_global(Updates(updater));
        cx.on_action(|_: &CheckForUpdates, cx| cx.global::<Updates>().0.check());
        cx.on_action(|_: &CheckAutomatically, cx| {
            let updater = &cx.global::<Updates>().0;
            updater.set_automatic(!updater.automatic());
            set_menus(cx);
        });
    }
    set_menus(cx);
}

fn set_menus(cx: &mut App) {
    let menu = |name: &'static str, items| Menu {
        name: name.into(),
        items,
        disabled: false,
    };
    let mut own = Vec::new();
    #[cfg(target_os = "macos")]
    if let Some(Updates(updater)) = cx.try_global::<Updates>() {
        own.extend([
            MenuItem::action("Check for Updates…", CheckForUpdates),
            MenuItem::action("Check for Updates Automatically", CheckAutomatically)
                .checked(updater.automatic()),
            MenuItem::separator(),
        ]);
    }
    own.extend([
        MenuItem::action("Hide Foldarion", Hide),
        MenuItem::separator(),
        MenuItem::action("Quit Foldarion", Quit),
    ]);
    cx.set_menus([
        menu("Foldarion", own),
        menu(
            "Window",
            vec![
                MenuItem::action("Minimize", Minimize),
                MenuItem::action("Close", CloseWindow),
            ],
        ),
    ]);
}

fn with_active_window(cx: &mut App, run: impl FnOnce(&mut gpui_kit::Window)) {
    if let Some(window) = cx.active_window() {
        let _ = window.update(cx, |_, window, _| run(window));
    }
}

/// Opens the window where it was closed, if that monitor is still there.
fn window_options(place: Option<&WindowPlace>, cx: &App) -> WindowOptions {
    let min_size = size(px(640.0), px(480.0));
    let saved = place.and_then(|place| {
        let display = cx.displays().into_iter().find(|d| {
            let id = d.uuid().ok().map(|id| id.to_string());
            id.is_some() && id == place.display
        })?;
        let [x, y, width, height] = place.bounds.map(px);
        let bounds = Bounds {
            origin: point(x, y),
            size: size(width.max(min_size.width), height.max(min_size.height)),
        };
        // The resolution may have changed since.
        let visible = display.bounds().intersect(&bounds).size;
        if visible.width < px(100.0) || visible.height < px(100.0) {
            return None;
        }
        let bounds = if place.maximized {
            WindowBounds::Maximized(bounds)
        } else {
            WindowBounds::Windowed(bounds)
        };
        Some((bounds, display.id()))
    });
    let (bounds, display_id) = match saved {
        Some((bounds, display)) => (bounds, Some(display)),
        None => {
            let default = Bounds::centered(None, size(px(1000.0), px(700.0)), cx);
            (WindowBounds::Windowed(default), None)
        }
    };
    WindowOptions {
        window_bounds: Some(bounds),
        display_id,
        window_min_size: Some(min_size),
        titlebar: Some(TitlebarOptions {
            title: Some("Foldarion".into()),
            ..Default::default()
        }),
        app_id: Some("foldarion".into()),
        // Only X11 uses it; the others take the icon of the app itself.
        icon: image::load_from_memory(include_bytes!("../assets/icon/icon.png"))
            .ok()
            .map(|icon| Arc::new(icon.into_rgba8())),
        ..Default::default()
    }
}
