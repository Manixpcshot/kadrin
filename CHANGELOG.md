# Changelog

## 0.5.8 — 2026-12-10

### Changed

- Maintenance release.

## Unreleased

_Nothing yet — add bullets here and the next push to main publishes a release._

## 0.5.7 — 2026-12-10

### Fixed

- **The format bug.** Recordings could not play: JPEG frames were muxed into an
  MP4, which Windows Media Player, Chrome and the in-app player all refuse. The
  video track is now real H.264 (`avc1` + `avcC`, per-sample durations, a
  keyframe table for seeking), in MP4 and in MKV alike.
- **Auto-update did nothing.** The helper script waited for Kadrin to quit, and
  Kadrin never quit. The helper now announces that it is ready, the app waits
  for that handshake, shows "restarting" and exits, and the swap retries while
  Windows releases the old executable.
- **Auto-update could not reach an installed copy.** If Kadrin was running from
  a build folder or a downloaded zip, the update replaced *that* file and the
  same window opened again. An update now only swaps an installed copy; from
  anywhere else it saves the new build, selects it in Explorer and says so, and
  a helper that dies immediately reports the reason it wrote instead of leaving
  the window waiting forever.

### Changed

- **Much less lag.** The video path is Baseline/CAVLC H.264 at the fastest
  search effort, and every sample carries the time it really covered, so a
  dropped frame no longer makes the video outrun its audio. The encoder's
  motion search now runs on every core, the quantiser is capped so flat desktop
  content stays sharp, and a display larger than 1080p is coded at 1080p (with
  the take's aspect ratio) so a 4K desktop cannot blow the frame budget — the
  popup says so once at the start.
- The preview stays a small JPEG (one image, not a stream), but the video track
  no longer pays for a JPEG per frame.

## 0.5.6 — 2026-12-10

### Changed

- Maintenance release.

## 0.5.5 — 2026-12-10

### Added

- **Audio recording.** System sound (WASAPI loopback) and the microphone are
  captured, mixed with independent gain, and written into the MP4 as an AAC
  track — pure Rust, nothing to install.
- **Dawn theme.** A light palette built from the same design language, with
  night, dawn and "follow Windows" as options.
- **A real library.** Takes are listed with size and date, each has a scratch
  thumbnail, and a built-in player (with a scrub bar and volume) plays them in
  the window instead of sending you to Explorer.
- **Simple and advanced modes.** Simple keeps the essentials; advanced exposes
  quality, frame rate, bitrate and gains.
- Live audio meters while recording, so you can see the take has sound.
- More settings: JPEG quality, audio bitrate, countdown length, and theme.

### Changed

- The preview is encoded on a timer (about five frames a second at 640px)
  instead of every tenth capture, which removes the stutter it caused on large
  displays.
- The window controls are flush against the top-right corner, in the order
  Windows uses, with no text beside them.

### Fixed

- **Preview and playback.** The window chrome no longer overlaps content, and
  the player can actually load a file: the asset protocol is enabled and scoped
  to video files, and the CSP allows media.

_Nothing yet — add bullets here and the next push to main publishes a release._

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
