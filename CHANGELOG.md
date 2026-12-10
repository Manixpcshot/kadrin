# Changelog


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

## Unreleased

_Nothing yet — add bullets here and the next push to main publishes a release._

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
