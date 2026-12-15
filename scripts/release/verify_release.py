#!/usr/bin/env python3
"""Verify NovaDesk release-manifest.json, SHA256SUMS.txt, and artifact integrity."""

import argparse
import hashlib
import json
import pathlib
import re
import sys

IMAGE_DIGEST_RE = re.compile(r"^sha256:[0-9a-f]{64}$")
SHA256_RE = re.compile(r"^[0-9a-f]{64}$")


def sha256_file(path: pathlib.Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        while True:
            chunk = fh.read(65536)
            if not chunk:
                break
            h.update(chunk)
    return h.hexdigest()


def verify_release(
    manifest_path: pathlib.Path,
    checksums_path: pathlib.Path,
    artifacts_dir: pathlib.Path,
    expected_version: str | None = None,
    expected_commit: str | None = None,
) -> list[str]:
    errors: list[str] = []
    if not manifest_path.is_file():
        return [f"missing manifest: {manifest_path}"]
    if not checksums_path.is_file():
        return [f"missing checksums: {checksums_path}"]
    if not artifacts_dir.is_dir():
        return [f"missing artifacts directory: {artifacts_dir}"]

    try:
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    except json.JSONDecodeError as exc:
        return [f"invalid manifest JSON: {exc}"]

    if expected_version and manifest.get("version") != expected_version:
        errors.append(
            f"version mismatch: expected {expected_version!r}, got {manifest.get('version')!r}"
        )
    if expected_commit and manifest.get("commit_sha") != expected_commit:
        errors.append(
            f"commit_sha mismatch: expected {expected_commit!r}, got {manifest.get('commit_sha')!r}"
        )

    artifacts = manifest.get("artifacts", [])
    if not artifacts:
        errors.append("manifest contains zero artifacts")

    manifest_map: dict[str, str] = {}
    for entry in artifacts:
        rel = entry.get("filename", "")
        digest = entry.get("sha256", "")
        size_bytes = entry.get("size_bytes", -1)
        if not rel or not SHA256_RE.match(digest):
            errors.append(f"invalid artifact entry: {entry}")
            continue
        target = artifacts_dir / rel
        if not target.is_file():
            errors.append(f"missing artifact file: {target}")
            continue
        actual_size = target.stat().st_size
        if actual_size != size_bytes:
            errors.append(
                f"size mismatch for {rel}: expected {size_bytes}, got {actual_size}"
            )
        actual_sha = sha256_file(target)
        if actual_sha != digest:
            errors.append(
                f"sha256 mismatch for {rel}: expected {digest}, got {actual_sha}"
            )
        manifest_map[rel] = digest

    checksum_map: dict[str, str] = {}
    for idx, line in enumerate(checksums_path.read_text(encoding="utf-8").splitlines(), 1):
        if not line.strip():
            continue
        parts = line.split("  ", 1)
        if len(parts) != 2 or not SHA256_RE.match(parts[0]):
            errors.append(f"malformed checksum line {idx}: {line!r}")
            continue
        checksum_map[parts[1]] = parts[0]

    if checksum_map != manifest_map:
        errors.append(
            f"SHA256SUMS.txt does not match manifest artifacts: "
            f"missing_in_sums={set(manifest_map) - set(checksum_map)}, "
            f"extra_in_sums={set(checksum_map) - set(manifest_map)}"
        )

    for img in manifest.get("images", []):
        digest = img.get("digest", "")
        if not img.get("name") or not img.get("tag") or not IMAGE_DIGEST_RE.match(digest):
            errors.append(f"invalid image metadata: {img}")

    return errors


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--manifest", required=True, type=pathlib.Path)
    parser.add_argument("--checksums", required=True, type=pathlib.Path)
    parser.add_argument("--artifacts-dir", required=True, type=pathlib.Path)
    parser.add_argument("--expected-version", default=None)
    parser.add_argument("--expected-commit", default=None)
    args = parser.parse_args(argv)

    errors = verify_release(
        args.manifest,
        args.checksums,
        args.artifacts_dir,
        args.expected_version,
        args.expected_commit,
    )
    if errors:
        for err in errors:
            print(f"ERROR: {err}", file=sys.stderr)
        return 1

    print(f"Verified release manifest and checksums cleanly: {args.manifest}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
