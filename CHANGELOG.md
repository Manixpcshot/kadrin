# Changelog

## v0.1.0 — 2026-12-09

### Added

- Initial Kadrin Windows application built with Rust and egui.
- Multi-monitor selection and native output-folder picker.
- Start/stop screen recording with a live timer and frame counter.
- Cursor pointer and optional teal cursor halo rendered into the recorded frames.
- Self-contained MP4 output at 30 FPS using Motion-JPEG; no external FFmpeg binary required.
- Temporary-file finalization so interrupted recordings do not appear as completed MP4 files.
- Unit tests for MP4 muxing, JPEG encoding, halo rendering, and timer formatting.
- Windows GitHub Actions workflow for formatting, Clippy, tests, release build, and executable artifact.
