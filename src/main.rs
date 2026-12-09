#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod capture;
mod mp4;
mod recorder;
mod ui;

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([560.0, 390.0])
            .with_min_inner_size([480.0, 330.0]),
        ..Default::default()
    };

    eframe::run_native(
        "Kadrin",
        options,
        Box::new(|_cc| Ok(Box::new(ui::KadrinApp::new()))),
    )
}
