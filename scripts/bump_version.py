#!/usr/bin/env python3
"""Kadrin release helper.

Runs inside GitHub Actions on every push to main, *before* the Windows build.
It decides whether the pushed change deserves a release and, if so, writes the
next version into Cargo.toml and freezes the changelog section.

Why before the build? `src/update.rs` compares the running executable's
`env!("CARGO_PKG_VERSION")` with the latest GitHub release tag. Bumping the
version before compiling means the freshly published Kadrin.exe reports the new
version, so the next release is actually offered as an update. If we bumped
after the build, every executable would claim to be the previous version.

Release rules
-------------
* `<!-- release: major|minor|patch -->` inside the `## Unreleased` section picks
  the bump explicitly (the comment is removed when consumed).
* Without that marker, an `Unreleased` section containing at least one bullet
  releases with the default bump (patch). Use `<!-- release: minor -->` when a
  change deserves a feature-level version.
* No `Unreleased` section, or one without bullets (docs, CI tweaks, typography
  only) releases nothing — this stops the updater from nagging users about
  builds that do not change the application.
* `--force` releases even when there is nothing new, using the requested bump.
* `$KADRIN_VERSION_FLOOR` (usually the latest release tag) guarantees the new
  version is strictly greater, even when Cargo.toml is stale in the checkout.
* `--bump major|minor|patch` forces that bump (implies `--force`). The release
  workflow passes `--bump patch` for any push to main that has no explicit
  marker, so every shipped change reaches the in-app updater.

Outputs (to $GITHUB_OUTPUT when available, otherwise stdout):
    released=true|false
    version=0.4.0
    tag=v0.4.0
    previous=0.3.0
    notes=<release body>
"""

from __future__ import annotations

import os
import re
import sys
import datetime
from pathlib import Path

CARGO_TOML = Path("Cargo.toml")
CHANGELOG = Path("CHANGELOG.md")
MARKER = re.compile(r"<!--\s*release:\s*(major|minor|patch)\s*-->", re.I)
UNRELEASED = re.compile(r"^##\s+Unreleased\s*$(.*?)(?=^##\s|\Z)", re.M | re.S)
VERSION_LINE = re.compile(r'^version\s*=\s*"([^"]+)"', re.M)
DEFAULT_BUMP = "patch"


def fail(message: str) -> "None":
    print(f"release: {message}", file=sys.stderr)
    sys.exit(1)


def current_version(cargo: str) -> str:
    match = VERSION_LINE.search(cargo)
    if not match:
        fail("could not find a `version = \"x.y.z\"` line in Cargo.toml")
    return match.group(1)


def parse_semver(version: str) -> tuple[int, int, int]:
    match = re.fullmatch(r"(\d+)\.(\d+)\.(\d+)(?:[-+].*)?", version.strip())
    if not match:
        fail(f"Cargo.toml version `{version}` is not semver")
    return int(match.group(1)), int(match.group(2)), int(match.group(3))


def next_version(version: str, bump: str) -> str:
    major, minor, patch = parse_semver(version)
    if bump == "major":
        return f"{major + 1}.0.0"
    if bump == "minor":
        return f"{major}.{minor + 1}.0"
    return f"{major}.{minor}.{patch + 1}"


def unreleased_body(changelog: str) -> str | None:
    match = UNRELEASED.search(changelog)
    return match.group(1) if match else None


def strip_markers(text: str) -> str:
    return MARKER.sub("", text)


def has_bullets(text: str) -> bool:
    for line in strip_markers(text).splitlines():
        stripped = line.strip()
        if stripped.startswith(("-", "*")) and stripped.lstrip("-* ").strip():
            return True
    return False


def floor_with_tag(version: str, floor_tag: str | None) -> str:
    """Keep the new version strictly above `floor_tag` (e.g. the latest release).

    Protects against a stale Cargo.toml in the checkout: if the repository has
    already shipped v0.5.0 but the branch still says 0.4.1, publishing 0.4.2
    would make the updater ignore the release entirely.
    """
    if not floor_tag:
        return version
    tag = floor_tag.strip().lstrip("v")
    match = re.fullmatch(r"(\d+)\.(\d+)\.(\d+)(?:[-+].*)?", tag)
    if not match:
        return version
    floor = tuple(int(part) for part in match.groups())
    candidate = parse_semver(version)
    if candidate > floor:
        return version
    print(
        f"release: Cargo.toml says {version} but the release floor is "
        f"{floor_tag}; using a patch above the floor"
    )
    return f"{floor[0]}.{floor[1]}.{floor[2] + 1}"


def write_output(**values: str) -> None:
    """Write step outputs.

    GitHub only accepts ``key=value`` for single-line values; anything else has
    to use the ``key<<DELIMITER`` heredoc form, otherwise the whole output file
    becomes invalid and the step fails. Release notes are always multi-line.
    """
    target = os.environ.get("GITHUB_OUTPUT")
    chunks: list[str] = []
    for key, value in values.items():
        text = str(value)
        if "\n" in text:
            delimiter = f"EOF_{key}"
            while delimiter in text:
                delimiter += "_"
            chunks.append(f"{key}<<{delimiter}\n{text}\n{delimiter}")
        else:
            chunks.append(f"{key}={text}")
    block = "\n".join(chunks)
    if target:
        with open(target, "a", encoding="utf-8") as handle:
            handle.write(block + "\n")
    print(block)


def requested_from_args(argv: list[str]) -> str | None:
    if "--bump" in argv:
        index = argv.index("--bump")
        if index + 1 < len(argv) and argv[index + 1] in ("major", "minor", "patch"):
            return argv[index + 1]
    return None


def main(argv: list[str]) -> None:
    force = "--force" in argv
    forced_bump = requested_from_args(argv)
    if forced_bump:
        force = True
    if not CARGO_TOML.exists():
        fail("Cargo.toml not found; run from the repository root")
    if not CHANGELOG.exists():
        fail("CHANGELOG.md not found; run from the repository root")

    cargo = CARGO_TOML.read_text(encoding="utf-8")
    changelog = CHANGELOG.read_text(encoding="utf-8")
    previous = current_version(cargo)
    body = unreleased_body(changelog)

    marker = MARKER.search(body) if body is not None else None
    bump = forced_bump or (marker.group(1).lower() if marker else DEFAULT_BUMP)

    changelog_notes = strip_markers(body).strip() if body is not None else ""
    if not has_bullets(body or ""):
        if not force:
            write_output(released="false")
            print(
                "release: nothing to release (no changelog bullets under `## Unreleased`)"
                " — pass --force to cut one anyway"
            )
            return
        # A release with no fresh entries still deserves an honest description:
        # either the already-frozen notes of the current version, or a plain
        # maintenance note. This is the path taken when Cargo.toml was bumped by
        # hand and the changelog entry already describes the release.
        notes = (
            changelog_notes
            if has_bullets(changelog_notes)
            else f"- Maintenance release based on {previous}."
        )
    else:
        notes = changelog_notes

    version = floor_with_tag(next_version(previous, bump), os.environ.get("KADRIN_VERSION_FLOOR"))
    tag = f"v{version}"
    today = datetime.date.today().isoformat()

    # 1. version bump
    cargo_updated = VERSION_LINE.sub(f'version = "{version}"', cargo, count=1)
    CARGO_TOML.write_text(cargo_updated, encoding="utf-8")

    # 2. freeze the changelog entry
    if body is not None and has_bullets(body):
        cleaned = strip_markers(body).strip()
        placeholder = "_Nothing yet — add bullets here and the next push to main publishes a release._"
        section = (
            f"## {version} — {today}\n\n{cleaned}\n\n"
            f"## Unreleased\n\n{placeholder}\n"
        )
        changelog_updated = UNRELEASED.sub(section + "\n", changelog, count=1)
    else:
        entry = f"## {version} — {today}\n\n### Changed\n\n- Maintenance release.\n\n"
        changelog_updated = CHANGELOG_NEXT(changelog, entry)
    CHANGELOG.write_text(changelog_updated.rstrip() + "\n", encoding="utf-8")

    print(f"release: {previous} -> {version} ({bump})")
    write_output(released="true", version=version, tag=tag, previous=previous, notes=notes)


def CHANGELOG_NEXT(changelog: str, entry: str) -> str:
    """Insert `entry` right after the `# Changelog` heading."""
    heading = re.search(r"^#\s+Changelog\s*$", changelog, re.M)
    if not heading:
        return entry + "\n" + changelog
    cut = heading.end()
    return changelog[:cut] + "\n\n" + entry + changelog[cut:].lstrip("\n")


if __name__ == "__main__":
    main(sys.argv[1:])
