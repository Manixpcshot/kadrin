# Kadrin

![Kadrin Studio — فارسی](web/docs/studio-fa.png)

**کادرین** یک ضبط‌کنندهٔ صفحهٔ سبک برای ویندوز است که با Rust ساخته شده است. برای آموزش، دمو و ضبط کار با نرم‌افزارها طراحی شده: نمایشگر را انتخاب کنید، محل ذخیره را تعیین کنید و ضبط را 시작 کنید.

Kadrin is a lightweight Windows screen recorder written in Rust. It focuses on a quick workflow: choose a display and output folder, select MP4 or MKV, and start recording.

The interface is also available as a **web studio** (`web/`): a zero-dependency HTML/CSS/JS build with a scene rail, preview canvas, source strip, and control deck — Persian (RTL) by default, English on one click. See [web/README.md](web/README.md).

## Features — قابلیت‌ها

- Select any connected display, including monitors with negative desktop coordinates.
- Live recording timer and frame counter.
- Cursor halo that can be enabled or disabled before recording.
- The pointer and halo are drawn into the video frames, so they are visible in the final video.
- MP4 and MKV output at 30 FPS using Motion-JPEG; no FFmpeg installation is required.
- Automatic update check on launch using the latest GitHub release.
- Update dialog with **Update now**, **Later**, and **Ignore this version**.
- SHA-256 verification for downloaded updates when GitHub provides a digest.
- Native folder picker and one-click access to the output folder.
- Modern dark studio interface with a sidebar, display preview, settings cards, and a prominent capture timer.
- **Web studio** (`web/`) — OBS-inspired layout in plain HTML/CSS/JS, Persian-first RTL with a Vazirmatn + Inter type stack, self-hosted fonts, and a bridge contract for wiring it to the Rust recorder.
- Video-only recording; audio capture is planned for a later release.

## Use — روش استفاده

1. Run `Kadrin.exe`.
2. Choose the display, output folder, and **MP4** or **MKV** format.
3. Leave **Cursor halo** enabled if you want viewers to follow the pointer more easily.
4. Click **Start recording**.
5. Click **Stop recording** and wait for Kadrin to finalize the file.

Files are saved as:

```text
Kadrin-YYYY-MM-DD_HH-MM-SS.mp4
Kadrin-YYYY-MM-DD_HH-MM-SS.mkv
```

While a file is being finalized, it uses a temporary `.mp4.partial` or `.mkv.partial` name. Kadrin only gives it the final extension after the container has been completed successfully.

## Updates — آپدیت خودکار

When a newer GitHub release is available, Kadrin shows a dialog on launch:

- **Update now** downloads `Kadrin.exe`, verifies its SHA-256 digest when available, replaces the running executable after exit, and restarts Kadrin.
- **Later** dismisses the dialog for the current session.
- **Ignore this version** saves the version in `%APPDATA%\Kadrin\update.json` and does not prompt for it again.

You can also use **Check for updates** in the main window. Update checks run in the background and never block launching or recording.

## Build from source — ساخت از سورس

Kadrin currently targets Windows. On a Windows machine with the Rust stable toolchain and Visual Studio Build Tools:

```powershell
cargo test --release
cargo build --release
target\release\Kadrin.exe --smoke-test
```

The executable is written to:

```text
target\release\Kadrin.exe
```

The GitHub Actions workflow runs formatting, Clippy, tests, a real executable smoke test, and a release build on `windows-latest` for changes to `main` and pull requests.

## Project layout — ساختار پروژه

- `src/capture.rs` — display enumeration, GDI screen capture, cursor and halo rendering.
- `src/recorder.rs` — recording thread, frame pacing, JPEG encoding, format selection, and file lifecycle.
- `src/mp4.rs` — streaming MP4/Motion-JPEG muxer and container tests.
- `src/mkv.rs` — streaming Matroska/Motion-JPEG muxer and EBML tests.
- `src/update.rs` — GitHub release checks, update preferences, download verification, and Windows replacement helper.
- `src/ui.rs` — native egui interface, recording state, and update dialog.
- `web/` — the web studio: `index.html`, `css/` (tokens, layout, components, studio, RTL), `js/` (i18n, bridge, app). Open `web/index.html` or serve it with any static server.
- `.github/workflows/ci.yml` — Windows validation, smoke test, and executable artifact.

## v0.3.0 scope — محدودهٔ نسخهٔ ۰٫۳٫۰

This release focuses on a polished native UI: a modern dark theme, clearer recording states, better settings hierarchy, and redesigned update feedback. H.264, microphone/system audio, pause/resume, region capture, and configurable quality remain candidates for later versions.
