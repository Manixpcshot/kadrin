# Kadrin

**کادرین** یک ضبط‌کنندهٔ صفحهٔ سبک برای ویندوز است که با Rust ساخته شده است. نسخهٔ اول برای آموزش، دمو و ضبط کار با نرم‌افزارها طراحی شده: نمایشگر را انتخاب کنید، محل ذخیره را تعیین کنید و ضبط را شروع کنید.

Kadrin is a lightweight Windows screen recorder written in Rust. The first release focuses on a quick workflow: choose a display, choose an output folder, and start recording.

## Features — قابلیت‌ها

- Select any connected display, including monitors with negative desktop coordinates.
- Live recording timer and frame counter.
- Cursor halo that can be enabled or disabled before recording.
- The pointer and halo are drawn into the video frames, so they are visible in the final MP4.
- Direct MP4 output; no FFmpeg installation is required.
- Native folder picker and one-click access to the output folder.
- Video-only recording at 30 FPS using Motion-JPEG inside an MP4 container.

## Use — روش استفاده

1. Run `Kadrin.exe`.
2. Choose the display and output folder.
3. Leave **Cursor halo** enabled if you want viewers to follow the pointer more easily.
4. Click **Start recording**.
5. Click **Stop recording** and wait for Kadrin to finalize the MP4.

Files are saved as:

```text
Kadrin-YYYY-MM-DD_HH-MM-SS.mp4
```

While a file is being finalized, it uses a temporary `.mp4.partial` name. Kadrin only gives it the final `.mp4` name after the container has been completed successfully.

## Build from source — ساخت از سورس

Kadrin currently targets Windows. On a Windows machine with the Rust stable toolchain and Visual Studio Build Tools:

```powershell
cargo test --release
cargo build --release
```

The executable is written to:

```text
target\release\Kadrin.exe
```

The GitHub Actions workflow runs formatting, Clippy, tests, and a release build on `windows-latest` for changes to `main` and pull requests.

## Project layout — ساختار پروژه

- `src/capture.rs` — display enumeration, GDI screen capture, cursor and halo rendering.
- `src/recorder.rs` — recording thread, frame pacing, JPEG encoding, file lifecycle.
- `src/mp4.rs` — streaming MP4/Motion-JPEG muxer and container tests.
- `src/ui.rs` — native egui interface and recording state.
- `.github/workflows/ci.yml` — Windows validation and executable artifact.

## v0.1.0 scope — محدودهٔ نسخهٔ اول

This is intentionally a small first release. It records video without audio and uses Motion-JPEG to keep the application self-contained. H.264, microphone/system audio, pause/resume, region capture, and configurable quality are candidates for later versions.
