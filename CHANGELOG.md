# Changelog

## v0.2.0 — 2026-12-09

### Added

- MKV output alongside MP4, with a format selector in the main window.
- Automatic GitHub release check on launch.
- Update dialog with **Update now**, **Later**, and **Ignore this version** actions.
- Persistent ignored-version preference under `%APPDATA%\Kadrin\update.json`.
- Background update download with progress and SHA-256 verification when a release digest is available.
- Windows PowerShell replacement helper that waits for Kadrin to exit, installs the update, and restarts the app.
- Manual **Check for updates** button.
- Executable `--smoke-test` mode that captures a real frame and writes both MP4 and MKV files.
- Windows CI smoke-test step for the built `Kadrin.exe`.
- Unit tests for Matroska/EBML output, update version handling, ignored-version persistence, and both container writers.

### Changed

- Application version is now read from Cargo metadata instead of being hard-coded in the UI.
- Recording status and error messages are format-agnostic.
- Release workflow targets the v0.2.0 draft release.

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
