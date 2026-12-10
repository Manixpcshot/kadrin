# Changelog


## 0.5.4 — 2026-12-10

### Changed

- **Kadrin is rebuilt from zero on a WebView.** The interface is now a Persian,
  right-to-left page drawn by the WebView inside a real Tauri v2 window: the
  dawn-over-indigo palette, drifting light, a glass sidebar, a live preview of
  the display and a frameless titlebar with its own window controls. The old
  egui screen and the separate `web/` prototype are gone.
- The recorder engine is unchanged in behaviour but now sits behind a clean
  seam: capture, halo maths, frame pipeline, container writers, settings and the
  self-updater are separate modules, and the frame pipeline is tested against a
  stub source instead of a real screen.
- Recording shows a live, coarse preview of the display while it runs, so the
  window is useful during a take instead of only before it.
- Settings (output folder, halo, container, frame rate, countdown, last display)
  persist across launches in `settings.json`.
- Every interface module is covered by `tests/ui_harness.mjs`, which drives the
  real scripts against a small DOM and a fake engine; CI and the release job run
  it before building.

### Fixed

- A recording can no longer leave a truncated file that looks finished: frames
  are written to a `.partial` file and renamed only when the take ends well.
- Clicking record twice during the countdown can no longer start two recorders.

_Nothing yet — add bullets here and the next push to main publishes a release._

## Unreleased

_Nothing yet — add bullets here and the next push to main publishes a release._

## 0.5.3 — 2026-12-10

### Fixed

- Releases no longer die on Windows over a console encoding error: the version
  bump printed an em dash to a cp1252 console and raised UnicodeEncodeError
  *after* writing Cargo.toml, so main kept a bump that never shipped.
- A retry after a failed bump reuses the frozen changelog entry instead of
  falling back to "Maintenance release" notes.
- Release notes are no longer lost: the version bump only reads the section at
  the top of the changelog, so a stale `Unreleased` block left by a merge can
  never hijack an unrelated release with "Maintenance release" notes.
- The release script now repairs the changelog as part of every run: duplicate
  version headings are merged and sections are re-sorted newest-first (v0.5.1
  and v0.5.2 had drifted out of order).

### Changed

- The web studio shows the real version in its sidebar and update dialog
  (v0.5.2 → v0.5.3), plus the matching Persian strings.

## 0.5.2 — 2026-12-09

### Changed

- Maintenance release.

## 0.5.1 — 2026-12-09

### Changed

- Docs: README explains the current release status and the three steps a change
  needs to reach users.

### Fixed

- A changelog entry without a `release:` marker now bumps **patch** (the
  documented default) instead of silently taking a minor version.
- The release workflow reads the latest published tag and never publishes a
  version the updater would ignore (`KADRIN_VERSION_FLOOR`).
- The changelog sections are back in descending order, so the newest entry sits
  at the top.

## 0.5.0 — 2026-12-09

### Fixed

- Confirm the release pipeline end to end: a plain changelog entry on main now
  becomes a new release and the updater offers it to older installs.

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
