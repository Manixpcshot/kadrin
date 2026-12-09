# Changelog

## Unreleased

### Fixed

- A changelog entry without a `release:` marker now bumps **patch** (the
  documented default) instead of silently taking a minor version.
- The changelog sections are back in descending order, so the newest entry sits
  at the top.

## 0.5.0 — 2026-12-09

### Fixed

- Confirm the release pipeline end to end: a plain changelog entry on main now
  becomes v0.4.2 and the updater offers it to v0.4.0/v0.4.1 installs.

## 0.4.1 — 2026-12-09

### Fixed

- The release workflow now publishes on every push to main (patch bump when the
  changelog has no marker), so a change can no longer land without reaching the
  in-app updater.
- A forced release without fresh changelog entries no longer ships the
  placeholder text as its release notes.

### Added

- `--bump major|minor|patch` for `scripts/bump_version.py`, used by the
  workflow's manual dispatch.

## 0.4.0 — 2026-12-09

### Added

- Web studio under `web/`: a plain HTML/CSS/JS interface with a scene rail, preview canvas with cursor halo, source strip, and control deck.
- Persian-first right-to-left layout with a one-click English switch; self-hosted Inter and Vazirmatn fonts, no CDN.
- `web/js/bridge.js` defines the `window.kadrin` contract (monitors, folder picking, start/stop, progress/finished/failed events) so the web UI can drive the existing Rust recorder, with a demo adapter for browser preview.
- Design tokens, component layer, studio layer, and RTL overrides split across `web/css/`.

### Changed

- Releases are now automatic: `/release` drafts the changelog, bumps the version, tests, builds, and publishes so the in-app updater can see every update.
- The updater also accepts versioned asset names such as `Kadrin-0.4.0.exe`, not only `Kadrin.exe`.

## 0.3.0 — 2026-12-09

### Changed

- Completely redesigned the native interface as a modern recording studio.
- Added a persistent sidebar with recording status, update controls, and cursor-halo guidance.
- Added a large display preview card with connection state and capture information.
- Added compact recording cards for format, save location, and cursor-halo settings.
- Added a dedicated capture timer card with a prominent start/stop control.
- Restyled update notifications, download progress, errors, and recent-recording feedback.
- Added a custom dark theme with teal accents, rounded surfaces, and improved spacing.
- Increased the default window size while keeping a practical minimum size.

### Fixed

- Improved readability and visual hierarchy across recording, update, and error states.

## 0.2.0 — 2026-12-09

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

## 0.1.0 — 2026-12-09

### Added

- Initial Kadrin Windows application built with Rust and egui.
- Multi-monitor selection and native output-folder picker.
- Start/stop screen recording with a live timer and frame counter.
- Cursor pointer and optional teal cursor halo rendered into the recorded frames.
- Self-contained MP4 output at 30 FPS using Motion-JPEG; no external FFmpeg binary required.
- Temporary-file finalization so interrupted recordings do not appear as completed MP4 files.
- Unit tests for MP4 muxing, JPEG encoding, halo rendering, and timer formatting.
- Windows GitHub Actions workflow for formatting, Clippy, tests, release build, and executable artifact.
