#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod capture;
mod mkv;
mod mp4;
mod recorder;
mod ui;
mod update;

fn main() -> eframe::Result<()> {
    if std::env::args().any(|argument| argument == "--smoke-test") {
        match recorder::smoke_test() {
            Ok(()) => std::process::exit(0),
            Err(error) => {
                eprintln!("Kadrin smoke test failed: {error}");
                std::process::exit(1);
            }
        }
    }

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
