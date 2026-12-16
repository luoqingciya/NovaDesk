#!/usr/bin/env python3
"""Extract release notes for a specific version from CHANGELOG.md."""

import argparse
import pathlib
import re
import sys

SECTION_RE = re.compile(r"^##\s+\[([^\]]+)\]")


def extract_notes(changelog_text: str, version: str, commit_sha: str = "") -> str:
    clean_target = version.lstrip("v").strip()
    lines = changelog_text.splitlines()
    captured: list[str] = []
    in_section = False

    for line in lines:
        match = SECTION_RE.match(line.strip())
        if match:
            if in_section:
                break
            heading_ver = match.group(1).lstrip("v").strip()
            if heading_ver == clean_target:
                in_section = True
                continue
        elif in_section:
            captured.append(line)

    body = "\n".join(captured).strip()
    short_commit = commit_sha[:7] if commit_sha else ""
    header = (
        f"NovaDesk {version} (commit `{short_commit}`)."
        if short_commit
        else f"NovaDesk {version}."
    )
    footer = "Verify downloads against `SHA256SUMS.txt` and `release-manifest.json`."

    if body:
        return f"{header}\n\n{body}\n\n---\n{footer}\n"
    return f"{header}\n\n{footer}\n"


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--changelog", default="CHANGELOG.md", type=pathlib.Path)
    parser.add_argument("--version", required=True)
    parser.add_argument("--commit", default="")
    parser.add_argument("--output", required=True, type=pathlib.Path)
    args = parser.parse_args(argv)

    changelog_text = ""
    if args.changelog.is_file():
        changelog_text = args.changelog.read_text(encoding="utf-8")

    notes = extract_notes(changelog_text, args.version, args.commit)
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(notes, encoding="utf-8")
    print(f"Wrote release notes for {args.version} to {args.output}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
