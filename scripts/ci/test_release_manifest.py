import contextlib
import io
import json
import pathlib
import sys
import tempfile
import unittest

RELEASE_DIR = pathlib.Path(__file__).resolve().parents[1] / "release"
if str(RELEASE_DIR) not in sys.path:
    sys.path.insert(0, str(RELEASE_DIR))

from build_manifest import generate_manifest, parse_image_spec  # noqa: E402
from extract_changelog import extract_notes  # noqa: E402
from resolve_pr_release import (  # noqa: E402
    main as resolve_pr_release_main,
    resolve_pr_release_tag,
    select_release_pr,
)
from verify_release import verify_release  # noqa: E402


class ReleaseManifestTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = pathlib.Path(self.tmp.name)
        self.artifacts = self.root / "artifacts"
        self.out = self.root / "out"
        self.artifacts.mkdir()
        (self.artifacts / "novadesk_0.1.0_amd64.deb").write_bytes(b"deb-payload-bytes")
        (self.artifacts / "novadesk_0.1.0_x64-setup.exe").write_bytes(b"win-payload-bytes")
        self.commit = "a" * 40
        self.images = [
            parse_image_spec(
                f"signal=v0.1.0-rc.1@sha256:{'b' * 64}"
            ),
            parse_image_spec(
                f"relay=v0.1.0-rc.1@sha256:{'c' * 64}"
            ),
        ]

    def tearDown(self):
        self.tmp.cleanup()

    def test_valid_manifest_and_checksums_pass(self):
        manifest_path, checksums_path = generate_manifest(
            "v0.1.0-rc.1", self.commit, self.artifacts, self.out, self.images
        )
        errors = verify_release(
            manifest_path, checksums_path, self.artifacts, "v0.1.0-rc.1", self.commit
        )
        self.assertEqual(errors, [])

    def test_alpha_prerelease_version_tag_passes(self):
        manifest_path, checksums_path = generate_manifest(
            "v0.1.0-Alpha.1", self.commit, self.artifacts, self.out, self.images
        )
        errors = verify_release(
            manifest_path, checksums_path, self.artifacts, "v0.1.0-Alpha.1", self.commit
        )
        self.assertEqual(errors, [])

    def test_detects_tampered_or_missing_artifact(self):
        manifest_path, checksums_path = generate_manifest(
            "v0.1.0", self.commit, self.artifacts, self.out, self.images
        )
        (self.artifacts / "novadesk_0.1.0_amd64.deb").write_bytes(b"deb-payload-tampered")
        errors = verify_release(
            manifest_path, checksums_path, self.artifacts, "v0.1.0", self.commit
        )
        self.assertTrue(any("mismatch" in e for e in errors))

        (self.artifacts / "novadesk_0.1.0_amd64.deb").unlink()
        errors = verify_release(manifest_path, checksums_path, self.artifacts)
        self.assertTrue(any("missing artifact" in e for e in errors))

    def test_rejects_version_commit_and_digest_mismatch(self):
        manifest_path, checksums_path = generate_manifest(
            "v0.1.0-rc.1", self.commit, self.artifacts, self.out, self.images
        )
        self.assertTrue(
            verify_release(manifest_path, checksums_path, self.artifacts, "v0.1.0", self.commit)
        )
        self.assertTrue(
            verify_release(manifest_path, checksums_path, self.artifacts, "v0.1.0-rc.1", "d" * 40)
        )

        with self.assertRaises(ValueError):
            parse_image_spec("signal=v0.1.0@sha256:short")

        data = json.loads(manifest_path.read_text(encoding="utf-8"))
        data["images"][0]["digest"] = "sha256:bad"
        manifest_path.write_text(json.dumps(data), encoding="utf-8")
        self.assertTrue(verify_release(manifest_path, checksums_path, self.artifacts))

    def test_extract_changelog_matches_version_and_falls_back(self):
        sample = (
            "# Changelog\n\n"
            "## [Unreleased]\n\n"
            "## [v0.1.0-Alpha.2] - 2026-12-15\n\n"
            "### Added\n"
            "- Bilingual zh-CN and en-US UI\n\n"
            "## [v0.1.0-Alpha.1] - 2026-12-15\n\n"
            "### Added\n"
            "- Initial release\n"
        )
        notes = extract_notes(sample, "v0.1.0-Alpha.2", "abcdef1234567890")
        self.assertIn("NovaDesk v0.1.0-Alpha.2 (commit `abcdef1`).", notes)
        self.assertIn("Bilingual zh-CN and en-US UI", notes)
        self.assertNotIn("Initial release", notes)
        self.assertIn("SHA256SUMS.txt", notes)

        fallback = extract_notes(sample, "v9.9.9", "abcdef1234567890")
        self.assertIn("NovaDesk v9.9.9 (commit `abcdef1`).", fallback)
        self.assertNotIn("Bilingual zh-CN and en-US UI", fallback)

    def test_resolve_pr_release_tag_validations(self):
        sample = (
            "# Changelog\n\n"
            "## [Unreleased]\n\n"
            "## [v0.1.0-Alpha.5] - 2026-12-16\n\n"
            "### Added\n"
            "- Automated PR-merge release workflow\n"
        )
        # Branch release/vX matches CHANGELOG
        self.assertEqual(
            resolve_pr_release_tag(sample, "release/v0.1.0-Alpha.5", False, {"v0.1.0-Alpha.4"}),
            "v0.1.0-Alpha.5",
        )
        # Branch release/X (no v prefix) normalizes to vX
        self.assertEqual(
            resolve_pr_release_tag(sample, "release/0.1.0-Alpha.5", False, set()),
            "v0.1.0-Alpha.5",
        )
        # Arbitrary branch with 'release' label resolves from CHANGELOG
        self.assertEqual(
            resolve_pr_release_tag(sample, "chore/prep-release", True, set()),
            "v0.1.0-Alpha.5",
        )
        # Mismatch between branch version and CHANGELOG top version fails
        with self.assertRaises(ValueError):
            resolve_pr_release_tag(sample, "release/v0.1.0-Alpha.6", False, set())
        # Duplicate existing tag fails
        with self.assertRaises(ValueError):
            resolve_pr_release_tag(sample, "release/v0.1.0-Alpha.5", False, {"v0.1.0-Alpha.5"})
        # Missing release branch and label fails
        with self.assertRaises(ValueError):
            resolve_pr_release_tag(sample, "feat/docs-only", False, set())
        # Empty release notes body fails
        empty_body = "# Changelog\n\n## [Unreleased]\n\n## [v0.1.0-Alpha.5] - 2026-12-16\n\n"
        with self.assertRaises(ValueError):
            resolve_pr_release_tag(empty_body, "release/v0.1.0-Alpha.5", True, set())

    def test_select_release_pr_and_cli_pulls_json_mode(self):
        repo = "luoqingciya/NovaDesk"
        sha = "77136be8758f9c2685d4f9ccaa39db21e4dab2c1"

        def make_pr(
            *,
            base_ref="main",
            head_ref="release/v0.1.0-Alpha.5",
            head_repo=repo,
            merged_at="2026-12-16T12:18:10Z",
            merge_commit_sha=sha,
            labels=None,
        ):
            return {
                "base": {"ref": base_ref},
                "head": {
                    "ref": head_ref,
                    "repo": None if head_repo is None else {"full_name": head_repo},
                },
                "merged_at": merged_at,
                "merge_commit_sha": merge_commit_sha,
                "labels": [{"name": name} for name in (labels or [])],
            }

        # 1. Merged release/v0.1.0-Alpha.5 PR into main from same repo
        self.assertEqual(
            select_release_pr([make_pr()], repo, sha),
            ("release/v0.1.0-Alpha.5", False),
        )

        # 2. Merged feature branch carrying 'release' label
        self.assertEqual(
            select_release_pr(
                [make_pr(head_ref="chore/prep-release", labels=["docs", "release"])],
                repo,
                sha,
            ),
            ("chore/prep-release", True),
        )

        # 3. Normal merged feature PR -> None
        normal_pulls = [make_pr(head_ref="feat/ui", labels=["enhancement"])]
        self.assertIsNone(select_release_pr(normal_pulls, repo, sha))

        # 4. Fork, deleted head repo, non-main base, unmerged, or mismatched SHA -> None
        ignored_pulls = [
            make_pr(head_repo="someone/NovaDesk"),
            make_pr(head_repo=None),
            make_pr(base_ref="develop"),
            make_pr(merged_at=None),
            make_pr(merge_commit_sha="0" * 40),
        ]
        self.assertIsNone(select_release_pr(ignored_pulls, repo, sha))

        # CLI --pulls-json-file mode: normal PR exits 0 with empty stdout
        changelog_path = self.root / "CHANGELOG.md"
        changelog_path.write_text(
            "# Changelog\n\n## [Unreleased]\n\n## [v0.1.0-Alpha.6] - 2026-12-16\n\n### Added\n- Next\n",
            encoding="utf-8",
        )
        tags_path = self.root / "tags.txt"
        tags_path.write_text("v0.1.0-Alpha.5\n", encoding="utf-8")
        pulls_path = self.root / "pulls.json"
        pulls_path.write_text(json.dumps(normal_pulls), encoding="utf-8")

        stdout = io.StringIO()
        with contextlib.redirect_stdout(stdout):
            rc = resolve_pr_release_main([
                "--changelog", str(changelog_path),
                "--pulls-json-file", str(pulls_path),
                "--repo", repo,
                "--commit-sha", sha,
                "--existing-tags-file", str(tags_path),
            ])
        self.assertEqual(rc, 0)
        self.assertEqual(stdout.getvalue().strip(), "")

        # CLI --pulls-json-file mode: release PR resolves and prints tag
        pulls_path.write_text(
            json.dumps([make_pr(head_ref="release/v0.1.0-Alpha.6")]),
            encoding="utf-8",
        )
        stdout = io.StringIO()
        with contextlib.redirect_stdout(stdout):
            rc = resolve_pr_release_main([
                "--changelog", str(changelog_path),
                "--pulls-json-file", str(pulls_path),
                "--repo", repo,
                "--commit-sha", sha,
                "--existing-tags-file", str(tags_path),
            ])
        self.assertEqual(rc, 0)
        self.assertEqual(stdout.getvalue().strip(), "v0.1.0-Alpha.6")


if __name__ == "__main__":
    unittest.main()
