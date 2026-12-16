#!/usr/bin/env python3
"""Resolve and validate release tag & CHANGELOG.md notes for a release PR."""

from __future__ import annotations

import argparse
import pathlib
import re
import subprocess
import sys

SEMVER_TAG_RE = re.compile(
    r"^v[0-9]+\.[0-9]+\.[0-9]+(-[A-Za-z0-9]+(\.[0-9A-Za-z-]+)*)?$"
)
SECTION_RE = re.compile(r"^##\s+\[([^\]]+)\]")


def normalize_tag(raw: str) -> str:
    cleaned = raw.strip()
    if cleaned.startswith("v"):
        return cleaned
    return f"v{cleaned}"


def find_top_changelog_release(changelog_text: str) -> tuple[str, str]:
    """Return (normalized_tag, section_body) for the first non-Unreleased heading."""
    lines = changelog_text.splitlines()
    selected_heading: str | None = None
    body_lines: list[str] = []

    for line in lines:
        match = SECTION_RE.match(line.strip())
        if match:
            if selected_heading is not None:
                break
            heading = match.group(1).strip()
            if heading.lower() == "unreleased":
                continue
            selected_heading = heading
            continue
        if selected_heading is not None:
            body_lines.append(line)

    if selected_heading is None:
        raise ValueError("CHANGELOG.md contains no released version section (e.g. '## [v0.1.0-Alpha.5]')")

    tag = normalize_tag(selected_heading)
    if not SEMVER_TAG_RE.match(tag):
        raise ValueError(f"Top CHANGELOG.md version {selected_heading!r} is not valid SemVer")

    body = "\n".join(body_lines).strip()
    if not body:
        raise ValueError(f"CHANGELOG.md section [{selected_heading}] has empty release notes")

    return tag, body


def load_existing_tags(existing_tags_file: pathlib.Path | None) -> set[str]:
    if existing_tags_file is not None:
        return {
            line.strip()
            for line in existing_tags_file.read_text(encoding="utf-8").splitlines()
            if line.strip()
        }
    proc = subprocess.run(
        ["git", "tag", "-l"],
        check=True,
        capture_output=True,
        text=True,
    )
    return {line.strip() for line in proc.stdout.splitlines() if line.strip()}


def resolve_pr_release_tag(
    changelog_text: str,
    branch: str,
    has_release_label: bool,
    existing_tags: set[str],
) -> str:
    branch_clean = branch.strip()
    changelog_tag, _ = find_top_changelog_release(changelog_text)

    if branch_clean.startswith("release/"):
        suffix = branch_clean.removeprefix("release/").strip()
        if not suffix:
            raise ValueError(f"Release branch {branch!r} is missing a version suffix")
        branch_tag = normalize_tag(suffix)
        if not SEMVER_TAG_RE.match(branch_tag):
            raise ValueError(
                f"Release branch version {suffix!r} is not valid SemVer (expected e.g. release/v0.1.0-Alpha.5)"
            )
        if branch_tag != changelog_tag:
            raise ValueError(
                f"Branch version {branch_tag} does not match top CHANGELOG.md version {changelog_tag}"
            )
        resolved = branch_tag
    elif has_release_label:
        resolved = changelog_tag
    else:
        raise ValueError(
            "PR must either use a 'release/<version>' branch or carry the 'release' label"
        )

    if resolved in existing_tags:
        raise ValueError(
            f"Tag {resolved} already exists; bump CHANGELOG.md to a new version"
        )

    return resolved


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--changelog", default="CHANGELOG.md", type=pathlib.Path)
    parser.add_argument("--branch", required=True)
    parser.add_argument("--has-release-label", default="false")
    parser.add_argument("--existing-tags-file", default=None, type=pathlib.Path)
    args = parser.parse_args(argv)

    has_label = args.has_release_label.strip().lower() in {"1", "true", "yes"}
    if not args.changelog.is_file():
        print(f"ERROR: changelog file not found: {args.changelog}", file=sys.stderr)
        return 1

    try:
        changelog_text = args.changelog.read_text(encoding="utf-8")
        existing_tags = load_existing_tags(args.existing_tags_file)
        tag = resolve_pr_release_tag(changelog_text, args.branch, has_label, existing_tags)
    except Exception as exc:  # noqa: BLE001
        print(f"ERROR: {exc}", file=sys.stderr)
        return 1

    print(tag)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
