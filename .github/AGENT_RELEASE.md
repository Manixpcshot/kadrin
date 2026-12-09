# Release procedure (for the maintainer and the coding agent)

Kadrin ships **one release per meaningful change**. The in-app updater reads
`GET /repos/Manixpcshot/kadrin/releases/latest` and only prompts when that tag is
semver-greater than the running executable's `CARGO_PKG_VERSION`. Because the
release workflow bumps the version *before* compiling, every published
`Kadrin.exe` reports the version it was tagged with.

## Automatic path (default)

Push to `main` → `release.yml` runs → if `CHANGELOG.md` has bullets under
`## Unreleased`, it bumps, tests, builds, publishes `Kadrin.exe`, and commits
`release: vX.Y.Z` back to `main`. Nothing else to do.

## Manual path (when working on a branch / PR)

Do this after the change is verified, so users actually receive it:

1. **Write the changelog first.** Under `## Unreleased` in `CHANGELOG.md`, add
   bullets grouped under `### Added` / `### Changed` / `### Fixed`, and pick the
   bump with `<!-- release: patch|minor|major -->` (omit for minor).

2. **Sanity-check the bump locally** (no Rust needed):

   ```bash
   tmp=$(mktemp -d)
   cp Cargo.toml CHANGELOG.md scripts/bump_version.py "$tmp"/
   (cd "$tmp" && python3 bump_version.py)   # prints released=true, version, tag, notes
   ```

   Running it in place also works and writes the bump; undo with
   `git checkout -- Cargo.toml CHANGELOG.md`.

3. **Merge the change to `main`** (squash or merge commit — either triggers the
   release workflow).

4. **Watch the release** and confirm the asset is attached:

   ```bash
   gh run list --workflow release.yml --limit 3
   gh release view --json tagName,isLatest,assets
   ```

5. **Verify the updater sees it.** `isLatest` must be true, the tag must be
   `vX.Y.Z`, and the assets must contain `Kadrin.exe`. The app's check is
   equivalent to:

   ```bash
   gh api repos/Manixpcshot/kadrin/releases/latest \
     --jq '{tag: .tag_name, asset: (.assets[].name)}'
   ```

## Emergency / forced release

```bash
gh workflow run release.yml -f bump=patch -f force=true
```

Use this only to repair a broken release (for example, an asset that failed to
upload). It cuts a fresh patch version rather than editing a published tag,
because the updater compares versions, not release timestamps.

## Rules of thumb

- **Never force-move or delete a published tag.** Somebody's app may already be
  running that version; a new patch release is the safe repair.
- **Do not attach assets to a release by hand** — `ci.yml` no longer publishes,
  and hand-uploaded files skip the version bump, so the updater would ignore them.
- **Docs/CI-only changes should not release.** Leave `## Unreleased` empty; the
  workflow then exits with `released=false` and users are not interrupted.
- **Version lives in one place:** `Cargo.toml`. Everything else
  (`env!("CARGO_PKG_VERSION")`, the sidebar label, the update dialog) reads it.
  The web studio's demo strings in `web/index.html` mirror the current version —
  bump them in the same commit when the visible version changes.
