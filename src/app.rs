//! The bridge between the WebView and the engine: every command the interface
//! can call, plus the events it listens to.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::model::{DiskRecordingSettings, Monitor, SessionState};
use crate::recorder::{self, RecorderEvent};
use crate::session;
use crate::settings::{self, Settings};
use crate::update::{self, UpdateSummary};

/// Shared state, held by Tauri and guarded by a single mutex so a double-click
/// on "stop" can never tear the recorder in half.
#[derive(Default)]
pub struct AppState {
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    settings: Settings,
    settings_path: Option<PathBuf>,
    stop: Option<Arc<AtomicBool>>,
    state: SessionState,
    started_at: Option<Instant>,
    frames: usize,
    last_output: Option<String>,
    /// Written by tests instead of touching the real screen.
    source_override: Option<Monitor>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DisplayInfo {
    pub index: usize,
    pub label: String,
    pub width: i32,
    pub height: i32,
    pub left: i32,
    pub top: i32,
    pub primary: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub version: String,
    pub platform: String,
    pub state: &'static str,
    pub frames: usize,
    pub elapsed: u64,
    pub halo: bool,
    pub format: String,
    pub fps: u32,
    pub output_dir: String,
    pub countdown: u32,
    pub monitor_index: usize,
    pub last_output: Option<String>,
    pub recording_dir_exists: bool,
}

fn display_label(index: usize, monitor: &Monitor, primary: bool) -> String {
    let mark = if primary { " · اصلی" } else { "" };
    format!(
        "نمایشگر {} — {}×{}{}",
        index + 1,
        monitor.width,
        monitor.height,
        mark
    )
}

/// Windows reports the primary display first; the UI marks it so the user can
/// tell two identical 1920×1080 screens apart.
pub fn displays(monitors: &[Monitor], primary: Option<usize>) -> Vec<DisplayInfo> {
    monitors
        .iter()
        .enumerate()
        .map(|(index, monitor)| DisplayInfo {
            index,
            label: display_label(index, monitor, Some(index) == primary),
            width: monitor.width,
            height: monitor.height,
            left: monitor.left,
            top: monitor.top,
            primary: Some(index) == primary,
        })
        .collect()
}

fn monitors_or_fallback() -> Vec<Monitor> {
    crate::capture::list_monitors()
        .ok()
        .filter(|monitors| !monitors.is_empty())
        .unwrap_or_else(|| vec![Monitor::primary(1920, 1080)])
}

fn emit_progress(app: &AppHandle, frame_count: usize) {
    let _ = app.emit(
        "kadrin://progress",
        serde_json::json!({
            "frames": frame_count,
            "seconds": session::seconds_for_frames(frame_count, recorder::FPS),
            "clock": session::clock(session::seconds_for_frames(frame_count, recorder::FPS)),
        }),
    );
}

pub fn build_snapshot(state: &AppState, version: &str) -> Snapshot {
    let inner = state
        .inner
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let elapsed = inner
        .started_at
        .map(|started| started.elapsed().as_secs())
        .unwrap_or(0);
    let output_dir = inner.settings.resolved_output_dir();
    Snapshot {
        version: version.to_string(),
        platform: std::env::consts::OS.to_string(),
        state: inner.state.as_str(),
        frames: inner.frames,
        elapsed,
        halo: inner.settings.halo,
        format: inner.settings.format.clone(),
        fps: inner.settings.fps,
        output_dir: output_dir.to_string_lossy().to_string(),
        countdown: inner.settings.countdown,
        monitor_index: inner.settings.monitor_index,
        last_output: inner.last_output.clone(),
        recording_dir_exists: output_dir.is_dir(),
    }
}

pub fn start_recording(state: &AppState, app: &AppHandle) -> Result<(), String> {
    let mut inner = state
        .inner
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    if inner.state != SessionState::Idle {
        return Err("A recording is already running.".to_string());
    }

    let monitors = monitors_or_fallback();
    let last_display = monitors.len().saturating_sub(1);
    let index = inner.settings.monitor_index.min(last_display);
    let monitor = inner
        .source_override
        .clone()
        .unwrap_or_else(|| monitors[index].clone());

    let output_dir = inner.settings.resolved_output_dir();
    std::fs::create_dir_all(&output_dir)
        .map_err(|error| format!("Could not create the recordings folder: {error}"))?;

    let settings = DiskRecordingSettings {
        monitor,
        output_dir,
        halo_enabled: inner.settings.halo,
        format: inner.settings.disk_format(),
    };

    let stop = Arc::new(AtomicBool::new(false));
    let (sender, receiver) = std::sync::mpsc::channel();
    recorder::spawn_recorder(settings, stop.clone(), sender);

    inner.stop = Some(stop);
    inner.state = SessionState::Recording;
    inner.started_at = Some(Instant::now());
    inner.frames = 0;
    drop(inner);

    let app_handle = app.clone();
    std::thread::spawn(move || {
        for event in receiver {
            match event {
                RecorderEvent::Progress(frames) => {
                    if let Some(state) = app_handle.try_state::<AppState>() {
                        let mut inner = state
                            .inner
                            .lock()
                            .unwrap_or_else(|poison| poison.into_inner());
                        inner.frames = frames;
                    }
                    emit_progress(&app_handle, frames);
                }
                RecorderEvent::Preview(jpeg) => {
                    let _ = app_handle.emit("kadrin://preview", encode_base64(&jpeg));
                }
                RecorderEvent::Finished(path) => {
                    finish_session(&app_handle, Some(path), None);
                    return;
                }
                RecorderEvent::Failed(error) => {
                    finish_session(&app_handle, None, Some(error));
                    return;
                }
            }
        }
    });

    let _ = app.emit("kadrin://state", "recording");
    Ok(())
}

pub fn stop_recording(state: &AppState, app: &AppHandle) -> Result<(), String> {
    let mut inner = state
        .inner
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    if inner.state == SessionState::Idle {
        return Err("There is nothing to stop.".to_string());
    }
    if inner.state == SessionState::Stopping {
        return Ok(());
    }
    if let Some(stop) = inner.stop.clone() {
        stop.store(true, Ordering::Relaxed);
        inner.state = SessionState::Stopping;
    }
    drop(inner);
    let _ = app.emit("kadrin://state", "stopping");
    Ok(())
}

fn finish_session(app: &AppHandle, path: Option<PathBuf>, error: Option<String>) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let (elapsed, frames) = {
        let mut inner = state
            .inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        inner.state = SessionState::Idle;
        inner.stop = None;
        let elapsed = inner
            .started_at
            .map(|started| started.elapsed().as_secs())
            .unwrap_or(0);
        inner.started_at = None;
        if let Some(path) = &path {
            inner.last_output = Some(path.to_string_lossy().to_string());
        }
        (elapsed, inner.frames)
    };

    match path {
        Some(path) => {
            let _ = app.emit(
                "kadrin://saved",
                serde_json::json!({
                    "path": path.to_string_lossy(),
                    "name": path
                        .file_name()
                        .map(|name| name.to_string_lossy().to_string())
                        .unwrap_or_default(),
                    "bytes": std::fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0),
                    "seconds": elapsed.max(session::seconds_for_frames(frames, recorder::FPS)),
                }),
            );
        }
        None => {
            let _ = app.emit(
                "kadrin://failed",
                error.unwrap_or_else(|| "Recording failed.".to_string()),
            );
        }
    }
    let _ = app.emit("kadrin://state", "idle");
}

/// JPEG is a couple of dozen bytes of base64 overhead; the popup coalesces
/// frames anyway, so this stays cheap.
pub fn encode_base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(*chunk.get(1).unwrap_or(&0));
        let b2 = u32::from(*chunk.get(2).unwrap_or(&0));
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(ALPHABET[((triple >> 18) & 63) as usize] as char);
        out.push(ALPHABET[((triple >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            ALPHABET[((triple >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            ALPHABET[(triple & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

// ── Tauri commands ───────────────────────────────────────────────────────────

#[tauri::command]
pub fn list_monitors() -> Vec<DisplayInfo> {
    displays(&monitors_or_fallback(), Some(0))
}

#[tauri::command]
pub fn snapshot(state: State<'_, AppState>) -> Snapshot {
    build_snapshot(&state, env!("CARGO_PKG_VERSION"))
}

#[tauri::command]
pub fn load_settings(state: State<'_, AppState>) -> Snapshot {
    let path = settings::settings_path(None);
    let loaded = settings::load_from(&path);
    {
        let mut inner = state
            .inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        inner.settings = loaded;
        inner.settings_path = Some(path);
    }
    build_snapshot(&state, env!("CARGO_PKG_VERSION"))
}

#[tauri::command]
pub fn save_settings(state: State<'_, AppState>, settings: Settings) -> Result<Snapshot, String> {
    let sanitized = settings.sanitized();
    let path = {
        let inner = state
            .inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        inner
            .settings_path
            .clone()
            .unwrap_or_else(|| settings::settings_path(None))
    };
    settings::save_to(&path, &sanitized)?;
    {
        let mut inner = state
            .inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        inner.settings = sanitized;
        inner.settings_path = Some(path);
    }
    Ok(build_snapshot(&state, env!("CARGO_PKG_VERSION")))
}

#[tauri::command]
pub fn pick_folder(state: State<'_, AppState>) -> Option<String> {
    let start = state
        .inner
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .settings
        .resolved_output_dir();
    let picked = rfd::FileDialog::new()
        .set_title("پوشهٔ ذخیرهٔ ضبط‌ها")
        .set_directory(start)
        .pick_folder()?;
    Some(picked.to_string_lossy().to_string())
}

#[tauri::command]
pub fn reveal_folder(path: String) -> Result<(), String> {
    let target = PathBuf::from(&path);
    if !target.exists() {
        return Err("That folder does not exist yet.".to_string());
    }
    #[cfg(target_os = "windows")]
    let program = ("explorer.exe", vec![target.to_string_lossy().to_string()]);
    #[cfg(target_os = "macos")]
    let program = ("open", vec![target.to_string_lossy().to_string()]);
    #[cfg(all(unix, not(target_os = "macos")))]
    let program = ("xdg-open", vec![target.to_string_lossy().to_string()]);

    std::process::Command::new(program.0)
        .args(program.1)
        .spawn()
        .map_err(|error| error.to_string())?;
    Ok(())
}

#[tauri::command]
pub fn start(state: State<'_, AppState>, app: AppHandle) -> Result<(), String> {
    start_recording(&state, &app)
}

#[tauri::command]
pub fn stop(state: State<'_, AppState>, app: AppHandle) -> Result<(), String> {
    stop_recording(&state, &app)
}

#[tauri::command]
pub async fn check_updates() -> Result<Option<UpdateSummary>, String> {
    tauri::async_runtime::spawn_blocking(update::check_now)
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn install_update(app: AppHandle) -> Result<String, String> {
    let handle = app.clone();
    let tag = tauri::async_runtime::spawn_blocking(move || {
        update::download_and_install(move |downloaded, total| {
            let _ = handle.emit(
                "kadrin://update-progress",
                serde_json::json!({ "downloaded": downloaded, "total": total }),
            );
        })
    })
    .await
    .map_err(|error| error.to_string())??;
    let _ = app.emit("kadrin://restarting", ());
    Ok(tag)
}

/// The popup's "keep recording" dismissal and window chrome all land here.
/// "Do not ask me about this version again."
#[tauri::command]
pub fn ignore_update(tag: String) -> Result<(), String> {
    update::UpdateConfig::ignore(&tag)
}

#[tauri::command]
pub fn hide_window(app: AppHandle) {
    if let Some(window) = app.get_webview_window("popup") {
        let _ = window.hide();
    }
}

#[tauri::command]
pub fn open_main(app: AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.set_focus();
    }
}

/// Long capture guard used by the UI's pre-flight estimate.
#[tauri::command]
pub fn estimate_size(width: u32, height: u32, seconds: u64, fps: u32) -> u64 {
    session::estimated_bytes(width, height, seconds, fps)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_the_reference_padding() {
        assert_eq!(encode_base64(b""), "");
        assert_eq!(encode_base64(b"f"), "Zg==");
        assert_eq!(encode_base64(b"fo"), "Zm8=");
        assert_eq!(encode_base64(b"foo"), "Zm9v");
        assert_eq!(encode_base64(b"foob"), "Zm9vYg==");
        assert_eq!(encode_base64(b"fooba"), "Zm9vYmE=");
        assert_eq!(encode_base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn base64_survives_bytes_above_ascii() {
        // 0xFF 0xD8 is a JPEG start-of-image; the encoder must not sign-extend.
        assert_eq!(encode_base64(&[0xFF, 0xD8, 0xFF]), "/9j/");
    }

    #[test]
    fn displays_are_labelled_with_their_index_and_primary_mark() {
        let monitors = [Monitor::primary(1920, 1080), Monitor::primary(2560, 1440)];
        let listed = displays(&monitors, Some(0));
        assert_eq!(listed.len(), 2);
        assert!(listed[0].primary);
        assert!(!listed[1].primary);
        assert!(listed[0].label.contains("1920×1080"), "{}", listed[0].label);
        assert!(listed[1].label.contains("2560×1440"), "{}", listed[1].label);
        assert!(listed[0].label.contains("اصلی"), "{}", listed[0].label);
    }

    #[test]
    fn a_snapshot_of_a_fresh_session_is_idle() {
        let state = AppState::default();
        let snapshot = build_snapshot(&state, "1.2.3");
        assert_eq!(snapshot.state, "idle");
        assert_eq!(snapshot.version, "1.2.3");
        assert_eq!(snapshot.frames, 0);
        assert_eq!(snapshot.elapsed, 0);
        assert!(snapshot.halo, "the halo is on by default");
        assert_eq!(snapshot.format, "mp4");
    }

    #[test]
    fn a_recording_session_survives_a_snapshot() {
        let state = AppState::default();
        {
            let mut inner = state.inner.lock().expect("fresh state");
            inner.state = SessionState::Recording;
        }
        let snapshot = build_snapshot(&state, "1.0.0");
        assert_eq!(snapshot.state, "recording");
    }
}
