#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ui;

use eframe::egui;

fn main() -> eframe::Result {
    let open = std::env::args_os().nth(1).map(std::path::PathBuf::from).filter(|p| p.is_file());
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("ArduLog")
        .with_inner_size([1280.0, 820.0])
        .with_min_inner_size([620.0, 440.0])
        .with_drag_and_drop(true);
    if !cfg!(target_os = "macos") {
        // On a Mac the icon comes from the app bundle.
        viewport = viewport.with_icon(
            eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon-small.png")).expect("built-in icon"),
        );
    }
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    eframe::run_native("ArduLog", options, Box::new(|cc| Ok(Box::new(ui::App::new(cc, open)))))
}
