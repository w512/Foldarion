// Foldarion — a disk usage visualizer (treemap).

// Release builds on Windows are GUI-only: without this a console window opens
// next to the app. Debug builds keep the console for panics and logs.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod actions;
mod app;
mod layout;
mod model;
mod scan;
mod ui;
mod util;
mod volumes;

use eframe::egui;

fn main() -> eframe::Result {
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon/icon.png"))
        .expect("the embedded icon is a valid PNG");
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1000.0, 700.0])
            .with_min_inner_size([640.0, 480.0])
            .with_title("Foldarion")
            .with_icon(icon),
        ..Default::default()
    };

    eframe::run_native(
        "Foldarion",
        native_options,
        Box::new(|cc| Ok(Box::new(app::FoldarionApp::new(cc)) as Box<dyn eframe::App>)),
    )
}
