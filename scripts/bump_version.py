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

# Windows consoles default to cp1252 (or similar) and cannot print "—" or "→",
# which used to abort a release *after* the version bump had been written.
# Reconfiguring to UTF-8 (with replacement) makes logging harmless everywhere.
for stream in (sys.stdout, sys.stderr):
    try:
        stream.reconfigure(encoding="utf-8", errors="replace")
    except (AttributeError, ValueError):
        pass

CARGO_TOML = Path("Cargo.toml")
CHANGELOG = Path("CHANGELOG.md")
MARKER = re.compile(r"<!--\s*release:\s*(major|minor|patch)\s*-->", re.I)
SECTION = re.compile(
    r"^##\s+(?P<heading>[^\n]*)\n(?P<body>.*?)(?=^##\s|\Z)", re.M | re.S
)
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


def top_section(changelog: str) -> tuple[str, str] | None:
    """Return (heading, body) of the newest section — the one right after the
    `# Changelog` title.

    Only the top section counts. If a stale `## Unreleased` block ever ends up
    lower in the file (a bad merge), it must not hijack an unrelated release, so
    we never search the whole document for it.
    """
    match = SECTION.search(changelog)
    if not match:
        return None
    return match.group("heading").strip(), match.group("body")


def notes_for_version(changelog: str, version: str) -> str:
    """Return the body of the `## <version>` section, if the changelog has one."""
    for match in SECTION.finditer(changelog):
        heading = match.group("heading").strip()
        if heading.startswith(version):
            return strip_markers(match.group("body")).strip()
    return ""


def is_unreleased(heading: str) -> bool:
    return heading.lstrip("#").strip().lower().startswith("unreleased")


def unreleased_body(changelog: str) -> str | None:
    top = top_section(changelog)
    if top is None or not is_unreleased(top[0]):
        return None
    return top[1]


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
    changelog = CHANGELOG.read_text(encoding="utf-8").replace("\r\n", "\n").replace("\r", "\n")
    changelog, repairs = normalize(changelog)
    for repair in repairs:
        print(f"release: changelog repair — {repair}")
    previous = current_version(cargo)
    body = unreleased_body(changelog)

    marker = MARKER.search(body) if body is not None else None
    bump = forced_bump or (marker.group(1).lower() if marker else DEFAULT_BUMP)

    changelog_notes = strip_markers(body).strip() if body is not None else ""
    if not has_bullets(changelog_notes):
        # A retry for a version that was already written into the changelog (an
        # earlier run failed after bumping) must still produce real notes.
        existing = notes_for_version(changelog, previous)
        if existing:
            changelog_notes = existing
            print(f"release: reusing the changelog entry for {previous}")
    if not has_bullets(body or ""):
        if not force:
            CHANGELOG.write_text(changelog, encoding="utf-8")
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
    entries = strip_markers(body).strip() if body is not None and has_bullets(body) else ""
    if entries:
        CHANGELOG.write_text(
            freeze_entry(changelog, version, today, entries), encoding="utf-8"
        )
    else:
        entry = f"## {version} — {today}\n\n### Changed\n\n- Maintenance release.\n"
        CHANGELOG.write_text(
            insert_after_title(changelog, entry).rstrip() + "\n", encoding="utf-8"
        )

    print(f"release: {previous} -> {version} ({bump})")
    write_output(released="true", version=version, tag=tag, previous=previous, notes=notes)


PLACEHOLDER = "_Nothing yet — add bullets here and the next push to main publishes a release._"
TITLE = re.compile(r"^#\s+Changelog\s*$", re.M)


def split_title(changelog: str) -> tuple[str, str]:
    """Split into (title block, rest) so entries always land right under the title."""
    match = TITLE.search(changelog)
    if not match:
        return "# Changelog\n", changelog
    return changelog[: match.end()], changelog[match.end():]


def insert_after_title(changelog: str, entry: str) -> str:
    title, rest = split_title(changelog)
    return f"{title.rstrip()}\n\n{entry.rstrip()}\n\n{rest.lstrip()}\n"


def freeze_entry(changelog: str, version: str, today: str, entries: str) -> str:
    """Turn the newest section into `## <version>` and reopen an empty Unreleased.

    Written by hand rather than with one regex substitution: the old approach
    only replaced a `## Unreleased` block wherever it happened to be, which left
    duplicate sections and a misplaced Unreleased block after a bad merge.
    """
    title, rest = split_title(changelog)
    top = top_section(rest)
    current = f"## {version} — {today}\n\n{entries}\n"
    if top is None:
        return f"{title}\n\n{current}\n## Unreleased\n\n{PLACEHOLDER}\n"
    _, body = top
    _, remainder = split_title_section(rest)
    return (
        f"{title}\n\n{current}\n"
        f"## Unreleased\n\n{PLACEHOLDER}\n\n"
        f"{remainder.lstrip()}"
    )


def split_title_section(rest: str) -> tuple[str, str]:
    """Split `rest` into (newest section, everything after it)."""
    match = SECTION.search(rest)
    if not match:
        return "", rest
    head = rest[: match.start()]
    return match.group(0), rest[match.end():] or ""


def normalize(changelog: str) -> tuple[str, list[str]]:
    """Sort sections newest-first, drop duplicates/near-duplicates, tidy blanks.

    Returns the rewritten document plus a human readable list of what changed,
    so a release run can report the repair.
    """
    title, rest = split_title(changelog)
    notes: list[str] = []
    sections: list[tuple[str, str]] = []
    seen: dict[str, int] = {}
    for match in SECTION.finditer(rest):
        heading = match.group("heading").strip()
        body = match.group("body").strip()
        key = heading.split("—")[0].strip().lower()
        fingerprint = re.sub(r"\s+", " ", body)
        if key in seen:
            index = seen[key]
            previous_body = sections[index][1]
            if re.sub(r"\s+", " ", previous_body) == fingerprint:
                notes.append(f"removed duplicate section for {heading}")
                continue
            # same version heading, different content: merge the bullets
            merged = previous_body + "\n\n" + body
            sections[index] = (sections[index][0], merged)
            notes.append(f"merged two sections for {heading}")
            continue
        seen[key] = len(sections)
        sections.append((heading, body))

    def sort_key(item: tuple[str, str]) -> tuple[int, tuple[int, ...]]:
        heading = item[0]
        if is_unreleased(heading):
            return (0, ())
        version = re.match(r"(\d+)\.(\d+)\.(\d+)", heading)
        if version:
            return (1, tuple(-int(part) for part in version.groups()))
        return (2, ())

    ordered = sorted(sections, key=sort_key)
    if [item[0] for item in ordered] != [item[0] for item in sections]:
        notes.append("re-sorted sections newest-first")

    blocks = [f"## {heading}\n\n{body}\n" for heading, body in ordered if body]
    blocks += [f"## {heading}\n" for heading, body in ordered if not body]
    document = title.rstrip() + "\n\n" + "\n".join(blocks)
    document = re.sub(r"\n{3,}", "\n\n", document).rstrip() + "\n"
    return document, notes


if __name__ == "__main__":
    main(sys.argv[1:])
