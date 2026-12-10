#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Kadrin — a calm Windows screen recorder.
//!
//! The engine (`capture`, `recorder`, `mp4`, `mkv`, `update`) is Rust; the
//! interface is a single WebView page in `frontend/`, driven by the commands in
//! `app.rs`.

mod aac;
mod app;
mod audio;
mod capture;
mod halo;
mod mkv;
mod model;
mod mp4;
mod recorder;
mod session;
mod settings;
mod sink;
mod update;
mod video;

use tauri::Manager;

fn main() {
    if std::env::args().any(|argument| argument == "--smoke-test") {
        match recorder::smoke_test() {
            Ok(()) => std::process::exit(0),
            Err(error) => {
                eprintln!("Kadrin smoke test failed: {error}");
                std::process::exit(1);
            }
        }
    }

    tauri::Builder::default()
        .manage(app::AppState::default())
        .setup(|app| {
            // A frameless, dark window: the header in `frontend/` provides its
            // own controls, exactly like the rest of the interface.
            let icon = tauri::image::Image::from_bytes(include_bytes!("../icons/icon.png"))
                .expect("the bundled icon is a valid PNG");
            tauri::WebviewWindowBuilder::new(
                app,
                "main",
                tauri::WebviewUrl::App("index.html".into()),
            )
            .title("کادرین")
            .inner_size(1120.0, 760.0)
            .min_inner_size(940.0, 660.0)
            .decorations(false)
            .transparent(false)
            .resizable(true)
            .center()
            .focused(true)
            .icon(icon)?
            .build()?;

            if let Some(window) = app.get_webview_window("main") {
                let _ = window.show();
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            app::list_monitors,
            app::snapshot,
            app::load_settings,
            app::save_settings,
            app::pick_folder,
            app::reveal_folder,
            app::start,
            app::stop,
            app::check_updates,
            app::install_update,
            app::ignore_update,
            app::list_clips,
            app::clip_info,
            app::play_clip,
            app::clip_size,
            app::reveal_file,
            app::delete_clip,
            app::audio_devices,
            app::hide_window,
            app::open_main,
            app::estimate_size,
        ])
        .run(tauri::generate_context!())
        .expect("Kadrin could not start its window");
}
