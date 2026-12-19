"""Exercise service upgrades without privileges or access to a live systemd."""
import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
FILES = ROOT / "client/packaging/service"


@unittest.skipUnless(sys.platform.startswith("linux"), "Linux service manager")
class PresenceTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.exe = self.root / "installed"
        self.template = self.root / "installed.service"
        self.active = self.root / "active"
        self.log = self.root / "operations"
        self.script = self.root / "manage.sh"
        manager = (FILES / "manage-linux.sh").read_text()
        manager = manager.replace("/usr/local/libexec/novadesk-service", str(self.exe))
        manager = manager.replace("/etc/systemd/system/novadesk-presence@.service", str(self.template))
        manager = manager.replace("/run/novadesk-presence.lock", str(self.root / "lock"))
        self.assertNotIn("/etc/systemd/", manager)
        self.assertNotIn("/usr/local/", manager)
        self.script.write_text(manager)
        shutil.copy(FILES / "novadesk-presence@.service", self.root)
        self.exe.write_bytes(b"old")
        self.template.write_bytes(b"old unit")
        self.active.touch()
        self.stage(b"new")
        for name, code in [
            ("sleep", "exit 0"),
            ("id", "echo 1000"),
            ("systemctl", """
echo "$*" >>operations
case "$1" in
    list-units) if [[ -e active ]]; then echo novadesk-presence@alice.service; fi ;;
    is-enabled) [[ -e active ]] ;;
    is-active) [[ -e active && $(cat installed) != broken ]] ;;
    enable) touch active ;;
    disable) rm -f active ;;
    restart) touch active ;;
esac
"""),
        ]:
            path = self.root / name
            path.write_text("#!/bin/bash\n" + code + "\n")
            path.chmod(0o755)

    def stage(self, data):
        (self.root / "novadesk-service").write_bytes(data)
        (self.root / "service.sha256").write_text(
            hashlib.sha256(data).hexdigest() + "  novadesk-service\n"
        )

    def manage(self, action="upgrade", success=True):
        result = subprocess.run(
            ["bash", str(self.script), action, "alice"], capture_output=True, text=True,
            env={**os.environ, "PATH": str(self.root) + ":" + os.environ["PATH"]},
        )
        self.assertEqual(result.returncode == 0, success, result.stdout + result.stderr)

    @unittest.skipUnless(shutil.which("pwsh"), "PowerShell Core is not available")
    def test_windows_upgrade_with_mock_service_manager(self):
        subprocess.run(
            ["pwsh", "-NoProfile", "-File", "scripts/ci/presence_upgrade_test.ps1"],
            cwd=ROOT, check=True, timeout=30,
        )

    def test_upgrade_restarts_running_instance(self):
        self.manage()
        self.assertEqual(self.exe.read_bytes(), b"new")
        self.assertIn("restart novadesk-presence@alice.service", self.log.read_text())

    def test_upgrade_preserves_stopped_instance(self):
        self.active.unlink()
        self.manage()
        self.assertFalse(self.active.exists())
        self.assertEqual(self.exe.read_bytes(), b"new")

    def test_corrupt_package_never_replaces_binary(self):
        (self.root / "novadesk-service").write_bytes(b"damaged")
        self.manage(success=False)
        self.assertEqual(self.exe.read_bytes(), b"old")
        self.assertFalse(self.log.exists())

    def test_startup_failure_restores_binary_and_unit(self):
        self.stage(b"broken")
        self.manage(success=False)
        self.assertEqual(self.exe.read_bytes(), b"old")
        self.assertEqual(self.template.read_bytes(), b"old unit")
        self.assertEqual(self.log.read_text().count("restart "), 2)

    def test_fresh_install_and_removal(self):
        for path in [self.exe, self.template, self.active]:
            path.unlink()
        self.manage("install")
        self.assertTrue(self.active.exists())
        self.manage("uninstall")
        for path in [self.exe, self.template, self.active]:
            self.assertFalse(path.exists())
