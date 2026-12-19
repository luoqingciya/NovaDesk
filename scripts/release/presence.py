"""Stage optional NovaDesk presence tools for Tauri or standalone distribution."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import zipfile

ROOT = Path(__file__).resolve().parents[2]
TAURI = ROOT / "client/app/src-tauri"
FILES = ROOT / "client/packaging/service"
TOOLS = {
    "linux": ("manage-linux.sh", "novadesk-presence@.service"),
    "windows": ("manage-windows.ps1",),
}


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def stage(platform, version):
    if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+(?:[-+][0-9A-Za-z.+-]+)?", version):
        raise ValueError("invalid service version")
    dest = TAURI / "gen" / "presence" / platform
    dest.mkdir(parents=True, exist_ok=True)
    exe = dest / ("novadesk-service.exe" if platform == "windows" else "novadesk-service")
    subprocess.run([
        "go", "build", "-mod=readonly", "-trimpath",
        "-ldflags", f"-s -w -X main.version={version}",
        "-o", str(exe), "./cmd/novadesk-service",
    ], cwd=ROOT / "server", check=True,
        env={**os.environ, "CGO_ENABLED": "0", "GOOS": platform, "GOARCH": "amd64"})
    checksum = dest / "service.sha256"
    checksum.write_text(f"{digest(exe)}  {exe.name}\n", encoding="ascii", newline="\n")
    paths = [exe, checksum]
    for name in TOOLS[platform]:
        paths.append(Path(shutil.copy2(FILES / name, dest / name)))
    paths.append(Path(shutil.copy2(ROOT / "docs/presence.md", dest / "README.md")))
    return paths


def add_resources(config, paths):
    data = json.loads(config.read_text(encoding="utf-8"))
    resources = data.setdefault("bundle", {}).setdefault("resources", {})
    for path in paths:
        resources[path.relative_to(TAURI).as_posix()] = f"presence/{path.name}"
    config.write_text(json.dumps(data, indent=2) + "\n", encoding="utf-8")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--tauri", choices=TOOLS)
    mode.add_argument("--archives", type=Path)
    parser.add_argument("--config", type=Path)
    parser.add_argument("--msi", type=Path)
    args = parser.parse_args()
    config = args.config or TAURI / "tauri.conf.json"
    version = json.loads(config.read_text(encoding="utf-8"))["version"]
    if args.tauri and not args.config:
        config = TAURI / "gen" / f"presence-{args.tauri}.json"
        config.parent.mkdir(parents=True, exist_ok=True)
        config.write_text(json.dumps({"version": version}), encoding="utf-8")
    if args.tauri:
        paths = stage(args.tauri, version)
        add_resources(config, paths)
        if args.msi and args.msi.exists():
            add_resources(args.msi, paths)
        return
    args.archives.mkdir(parents=True, exist_ok=True)
    sums = []
    for platform in TOOLS:
        paths = stage(platform, version)
        archive = args.archives / f"novadesk-service-{platform}-amd64.zip"
        with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED) as output:
            for path in paths:
                output.write(path, path.name)
        sums.append(f"{digest(archive)}  {archive.name}\n")
    (args.archives / "SHA256SUMS").write_text("".join(sums), encoding="ascii")


if __name__ == "__main__":
    main()
