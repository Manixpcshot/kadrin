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
    pub theme: String,
    pub simple_mode: bool,
    pub quality: u8,
    pub audio_system: bool,
    pub audio_microphone: bool,
    pub audio_bitrate: u32,
    pub system_gain: f32,
    pub mic_gain: f32,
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
        theme: inner.settings.theme.clone(),
        simple_mode: inner.settings.simple_mode,
        quality: inner.settings.quality,
        audio_system: inner.settings.audio_system,
        audio_microphone: inner.settings.audio_microphone,
        audio_bitrate: inner.settings.audio_bitrate,
        system_gain: inner.settings.system_gain,
        mic_gain: inner.settings.mic_gain,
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
        fps: inner.settings.fps,
        quality: inner.settings.quality,
        audio_bitrate: inner.settings.audio_bitrate,
        audio: inner.settings.audio_plan(),
        system_gain: inner.settings.system_gain,
        mic_gain: inner.settings.mic_gain,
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
                RecorderEvent::Levels(system, mic) => {
                    let _ = app_handle.emit(
                        "kadrin://levels",
                        serde_json::json!({ "system": system, "mic": mic }),
                    );
                }
                RecorderEvent::Warning(message) => {
                    let _ = app_handle.emit("kadrin://warning", message);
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
    let stage = tauri::async_runtime::spawn_blocking(move || {
        update::download_and_install(move |downloaded, total| {
            let _ = handle.emit(
                "kadrin://update-progress",
                serde_json::json!({ "downloaded": downloaded, "total": total }),
            );
        })
    })
    .await
    .map_err(|error| error.to_string())??;

    let tag = stage.tag.clone();
    let ready = stage.ready.clone();
    let handoff = app.clone();
    // Wait for the helper, tell the window, then let go of the process. Without
    // the exit the helper waits for a Kadrin that is still running, which is
    // why the old updater downloaded and then did nothing visible.
    tauri::async_runtime::spawn_blocking(move || {
        let proceeded = update::wait_for_handshake(&ready);
        if !proceeded {
            let _ = handoff.emit(
                "kadrin://warning",
                "The update helper did not start. Try again, or run Kadrin as administrator."
                    .to_string(),
            );
            return;
        }
        let _ = handoff.emit("kadrin://restarting", ());
        // Give the event a moment to reach the window before the process ends.
        std::thread::sleep(std::time::Duration::from_millis(600));
        handoff.exit(0);
    });

    Ok(tag)
}

/// The popup's "keep recording" dismissal and window chrome all land here.

// ── library ─────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipInfo {
    pub path: String,
    pub name: String,
    pub bytes: u64,
    /// Modification time, seconds since the Unix epoch, so the UI can sort.
    pub modified: u64,
    pub format: String,
    pub has_audio: bool,
}

fn clip_from(path: &std::path::Path) -> Option<ClipInfo> {
    let metadata = std::fs::metadata(path).ok()?;
    if !metadata.is_file() {
        return None;
    }
    let name = path.file_name()?.to_string_lossy().to_string();
    let extension = path
        .extension()
        .map(|value| value.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if extension != "mp4" && extension != "mkv" {
        return None;
    }
    let modified = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    Some(ClipInfo {
        path: path.to_string_lossy().to_string(),
        name,
        bytes: metadata.len(),
        modified,
        format: extension,
        // AAC only travels in MP4 for now, so an MP4 made by Kadrin may have
        // audio; the player discovers the truth in a moment anyway.
        has_audio: true,
    })
}

/// Every take in the output folder, newest first.
///
/// Listing also grants the player read access: the asset protocol scope is the
/// only way a WebView can load a file from disk, and the scope starts empty.
#[tauri::command]
pub fn list_clips(app: tauri::AppHandle, state: State<'_, AppState>) -> Vec<ClipInfo> {
    let directory = state
        .inner
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .settings
        .resolved_output_dir();
    let Ok(entries) = std::fs::read_dir(&directory) else {
        return Vec::new();
    };
    let mut clips: Vec<ClipInfo> = entries
        .flatten()
        .filter_map(|entry| clip_from(&entry.path()))
        .collect();
    clips.sort_by_key(|clip| std::cmp::Reverse(clip.modified));
    clips.truncate(200);
    allow_in_player(&app, &clips);
    clips
}

/// Lets the in-app player read these files. Best effort: a failure only means
/// the player falls back to a warning, never a crash.
fn allow_in_player(app: &tauri::AppHandle, clips: &[ClipInfo]) {
    let scope = app.asset_protocol_scope();
    for clip in clips {
        let _ = scope.allow_file(&clip.path);
    }
}

/// One take, by path, for the player.
#[tauri::command]
pub fn clip_info(path: String) -> Option<ClipInfo> {
    clip_from(&PathBuf::from(path))
}

/// Plays a take through the asset protocol, one file at a time.
#[tauri::command]
pub fn play_clip(app: tauri::AppHandle, path: String) -> Result<String, String> {
    let target = PathBuf::from(&path);
    if !target.is_file() {
        return Err("That take is gone.".to_string());
    }
    app.asset_protocol_scope()
        .allow_file(&target)
        .map_err(|error| error.to_string())?;
    Ok(path)
}

#[tauri::command]
pub fn clip_size(path: String) -> u64 {
    std::fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0)
}

#[tauri::command]
pub fn reveal_file(path: String) -> Result<(), String> {
    // Select the file itself rather than opening the folder blind.
    let target = PathBuf::from(&path);
    if !target.exists() {
        return Err("That file is gone.".to_string());
    }
    #[cfg(target_os = "windows")]
    let mut command = {
        let mut command = std::process::Command::new("explorer.exe");
        command.arg(format!("/select,{}", target.to_string_lossy()));
        command
    };
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut command = std::process::Command::new("open");
        command.arg("-R").arg(&target);
        command
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut command = {
        let mut command = std::process::Command::new("xdg-open");
        command.arg(target.parent().unwrap_or(&target));
        command
    };
    command.spawn().map_err(|error| error.to_string())?;
    Ok(())
}

#[tauri::command]
pub fn delete_clip(path: String) -> Result<(), String> {
    std::fs::remove_file(&path).map_err(|error| error.to_string())
}

// ── audio ───────────────────────────────────────────────────────────────────

/// Whether the machine actually has a microphone and an output device.
#[tauri::command]
pub fn audio_devices() -> serde_json::Value {
    let (system, microphones) = crate::audio::devices();
    serde_json::json!({ "system": system, "microphones": microphones })
}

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
