#!/usr/bin/env python3
"""Generate SHA256SUMS.txt and release-manifest.json for NovaDesk release candidates."""

import argparse
import datetime
import hashlib
import json
import pathlib
import re
import sys

VERSION_RE = re.compile(r"^v[0-9]+\.[0-9]+\.[0-9]+(-[A-Za-z0-9]+(\.[0-9A-Za-z-]+)*)?$")
COMMIT_RE = re.compile(r"^[0-9a-f]{40}$")
IMAGE_DIGEST_RE = re.compile(r"^sha256:[0-9a-f]{64}$")
EXCLUDED_FILES = {"SHA256SUMS.txt", "release-manifest.json"}


def sha256_file(path: pathlib.Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        while True:
            chunk = fh.read(65536)
            if not chunk:
                break
            h.update(chunk)
    return h.hexdigest()


def parse_image_spec(spec: str) -> dict:
    if "=" not in spec or "@" not in spec:
        raise ValueError(f"invalid --image spec {spec!r}; expected name=tag@sha256:...")
    name, ref = spec.split("=", 1)
    tag, digest = ref.split("@", 1)
    if not name.strip() or not tag.strip():
        raise ValueError(f"empty image name or tag in {spec!r}")
    if not IMAGE_DIGEST_RE.match(digest):
        raise ValueError(f"invalid image digest {digest!r}; expected sha256:<64 hex chars>")
    return {"name": name.strip(), "tag": tag.strip(), "digest": digest}


def generate_manifest(
    version: str,
    commit_sha: str,
    artifacts_dir: pathlib.Path,
    output_dir: pathlib.Path,
    images: list[dict] | None = None,
) -> tuple[pathlib.Path, pathlib.Path]:
    if not VERSION_RE.match(version):
        raise ValueError(
            f"invalid release version {version!r}; expected vX.Y.Z or vX.Y.Z-prerelease"
        )
    if not COMMIT_RE.match(commit_sha):
        raise ValueError(f"invalid commit SHA {commit_sha!r}; expected 40 lowercase hex chars")
    if not artifacts_dir.is_dir():
        raise ValueError(f"artifacts directory does not exist: {artifacts_dir}")

    files = sorted(
        p for p in artifacts_dir.rglob("*")
        if p.is_file() and p.name not in EXCLUDED_FILES
    )
    if not files:
        raise ValueError(f"no release artifacts found in {artifacts_dir}")

    artifacts = []
    checksum_lines = []
    for p in files:
        rel = p.relative_to(artifacts_dir).as_posix()
        digest = sha256_file(p)
        size_bytes = p.stat().st_size
        artifacts.append({
            "filename": rel,
            "sha256": digest,
            "size_bytes": size_bytes,
        })
        checksum_lines.append(f"{digest}  {rel}")

    manifest = {
        "version": version,
        "commit_sha": commit_sha,
        "generated_at": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "artifacts": artifacts,
        "images": images or [],
    }

    output_dir.mkdir(parents=True, exist_ok=True)
    checksums_path = output_dir / "SHA256SUMS.txt"
    manifest_path = output_dir / "release-manifest.json"
    checksums_path.write_text("\n".join(checksum_lines) + "\n", encoding="utf-8")
    manifest_path.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    return manifest_path, checksums_path


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--version", required=True)
    parser.add_argument("--commit", required=True)
    parser.add_argument("--artifacts-dir", required=True, type=pathlib.Path)
    parser.add_argument("--output-dir", required=True, type=pathlib.Path)
    parser.add_argument("--image", action="append", default=[])
    args = parser.parse_args(argv)

    try:
        parsed_images = [parse_image_spec(spec) for spec in args.image]
        manifest_path, checksums_path = generate_manifest(
            args.version,
            args.commit,
            args.artifacts_dir,
            args.output_dir,
            parsed_images,
        )
    except ValueError as exc:
        print(f"ERROR: {exc}", file=sys.stderr)
        return 1

    print(f"Wrote {manifest_path} and {checksums_path}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
