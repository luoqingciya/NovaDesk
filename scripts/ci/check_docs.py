"""Validate relative markdown links in README.md and docs/."""
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parents[2]
LINK_RE = re.compile(r"!?\[[^\]]*\]\(([^)]+)\)")


def check_markdown_links() -> list[str]:
    errors: list[str] = []
    files = [
        ROOT / "README.md",
        ROOT / "CHANGELOG.md",
        ROOT / "deploy" / "README.md",
        ROOT / "deploy" / "docker" / "README.md",
    ]
    docs_dir = ROOT / "docs"
    if docs_dir.exists():
        files.extend(sorted(docs_dir.rglob("*.md")))

    for md_path in files:
        if not md_path.exists():
            errors.append(f"missing expected doc: {md_path.relative_to(ROOT)}")
            continue
        text = md_path.read_text(encoding="utf-8")
        # Strip fenced code blocks before scanning links
        cleaned = re.sub(r"```.*?```", "", text, flags=re.DOTALL)
        for match in LINK_RE.finditer(cleaned):
            raw_target = match.group(1).strip()
            if not raw_target or raw_target.startswith(("#", "http://", "https://", "mailto:")):
                continue
            target_path_str = raw_target.split("#", 1)[0].split(" ", 1)[0]
            resolved = (md_path.parent / target_path_str).resolve()
            if not resolved.exists():
                errors.append(
                    f"{md_path.relative_to(ROOT)}: broken relative link -> {raw_target}"
                )
    return errors


def main() -> int:
    errors = check_markdown_links()
    if errors:
        for err in errors:
            print(f"ERROR: {err}", file=sys.stderr)
        return 1
    print("Documentation link checks passed.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
