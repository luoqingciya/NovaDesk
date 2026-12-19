"""Print the required suites for a stage given all changed paths, NUL-separated."""
import json
import sys

DESKTOP = {"linux", "windows"}
PLATFORMS = DESKTOP | {"android"}
CLIENT = PLATFORMS | {"rust", "ui", "session"}
ALL = CLIENT | {"go", "contract", "compose", "package", "docs"}


def impact(path):
    if path.startswith("docs/") or path in {"README.md", "LICENSE"}:
        return {"docs"}
    if path.startswith("protocol/"):
        return ALL - {"docs", "package", "ui"}
    if path.startswith(("deploy/docker/", "server/Dockerfile")):
        return {"compose", "session"}
    if path.startswith(("server/cmd/novadesk-service/", "client/packaging/service/",
                        "scripts/release/presence.py", "scripts/release/build_presence.sh")):
        return DESKTOP | {"package", "go", "session"}
    if path.startswith("server/"):
        return {"go", "contract", "compose", "session"}
    for platform in PLATFORMS:
        if path.startswith((f"client/platforms/{platform}/",
                            f"client/crates/platform-{platform}/",
                            f"client/plugins/platform-{platform}/")):
            return {platform}
        if path.startswith(f"client/packaging/{platform}/"):
            return {platform, "package"}
    if path.startswith("client/crates/host/"):
        return DESKTOP | {"rust", "session"}
    if path.startswith("client/crates/protocol/"):
        return CLIENT | {"contract"}
    if path.startswith("client/app/src/"):
        return {"ui"} | PLATFORMS
    if path.startswith("client/"):
        return CLIENT | {"contract", "package"}
    return ALL


def plan(stage, paths):
    affected = set().union(*(impact(path) for path in paths)) or ALL
    targets = affected & PLATFORMS
    jobs = set()
    if stage == "quick":
        jobs = affected & {"go", "rust", "ui", "docs", "contract"}
        if targets:
            jobs.add("rust-fmt")
        if "compose" in affected:
            jobs.add("compose-config")
        if "package" in affected:
            jobs.add("package-config")
    elif stage == "review":
        jobs = {"test-" + target for target in targets}
        if "go" in affected:
            jobs.add("go-race")
        if "contract" in affected:
            jobs.add("interop")
        if "session" in affected:
            jobs.add("session-e2e")
        if "compose" in affected:
            jobs.add("compose-smoke")
        if "package" in affected:
            jobs.update("package-" + target for target in targets)
    elif stage == "main":
        if affected - {"docs"}:
            jobs.add("merged-smoke")
            jobs.update("build-" + target for target in targets)
            if "compose" in affected:
                jobs.add("build-images")
    else:
        raise ValueError(stage)
    return sorted(jobs)


if __name__ == "__main__":
    names = sys.stdin.buffer.read().rstrip(b"\0").split(b"\0")
    print(json.dumps(plan(sys.argv[1], [p.decode(errors="replace") for p in names])))
