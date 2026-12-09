# Changelog

## 0.5.1 — 2026-12-09

### Fixed

- A changelog entry without a `release:` marker now bumps **patch** (the
  documented default) instead of silently taking a minor version.
- The changelog sections are back in descending order, so the newest entry sits
  at the top.

## Unreleased

_Nothing yet — add bullets here and the next push to main publishes a release._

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
