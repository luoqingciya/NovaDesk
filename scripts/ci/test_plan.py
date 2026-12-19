import unittest

from plan import plan


class PlanTests(unittest.TestCase):
    def test_docs(self):
        self.assertEqual(plan("quick", ["README.md"]), ["docs"])
        for stage in ("review", "main"):
            self.assertEqual(plan(stage, ["docs/example.md"]), [])

    def test_server(self):
        self.assertEqual(plan("review", ["server/go.mod"]),
                         ["compose-smoke", "go-race", "interop", "session-e2e"])

    def test_platforms(self):
        for name in ("linux", "windows", "android"):
            paths = [f"client/platforms/{name}/lib.rs"]
            self.assertEqual(plan("review", paths), ["test-" + name])
        self.assertNotIn("test-android", plan("review", ["client/crates/host/lib.rs"]))

    def test_union(self):
        paths = ["client/platforms/linux/a", "client/platforms/windows/b", "README.md"]
        self.assertEqual(plan("review", paths), ["test-linux", "test-windows"])

    def test_protocol(self):
        jobs = plan("review", ["protocol/novadesk/v1/session.proto"])
        self.assertTrue({"interop", "test-android", "go-race", "session-e2e"} <= set(jobs))

    def test_fallback(self):
        self.assertEqual(plan("review", []), plan("review", [".github/workflows/pr.yml"]))
        self.assertIn("package-windows", plan("review", ["scripts/build.sh"]))

    def test_presence_packaging(self):
        for path in ("server/cmd/novadesk-service/main.go", "client/packaging/service/manage-linux.sh",
                     "scripts/release/presence.py"):
            jobs = plan("review", [path])
            self.assertTrue({"go-race", "package-linux", "package-windows"} <= set(jobs))
            self.assertNotIn("package-android", jobs)

    def test_packaging(self):
        self.assertEqual(plan("review", ["client/packaging/linux/deb/control"]),
                         ["package-linux", "test-linux"])
