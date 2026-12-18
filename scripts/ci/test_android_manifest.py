import pathlib
import sys
import unittest

from check_android_manifest import audit_cargo_toml, audit_cargo_toml_text, audit_manifest_xml

RELEASE_DIR = pathlib.Path(__file__).resolve().parents[1] / "release"
if str(RELEASE_DIR) not in sys.path:
    sys.path.insert(0, str(RELEASE_DIR))

from patch_android_activity import MARKER, patch_main_activity_text  # noqa: E402


class AndroidManifestAuditTests(unittest.TestCase):
    def test_checked_in_manifest_and_cargo_are_controller_only(self):
        root = pathlib.Path(__file__).resolve().parents[2]
        manifest = root / "client/packaging/android/AndroidManifest.xml"
        self.assertEqual(audit_manifest_xml(manifest.read_text(encoding="utf-8")), [])
        self.assertEqual(audit_cargo_toml(root / "client/app/src-tauri/Cargo.toml"), [])
        self.assertEqual(audit_cargo_toml(root / "client/plugins/platform-android/Cargo.toml"), [])

    def test_rejects_unconditional_or_android_host_dependencies(self):
        bad_unconditional = """
[package]
name = "novadesk-app"
[dependencies]
novadesk-host = { path = "../../crates/host" }
"""
        self.assertTrue(audit_cargo_toml_text(bad_unconditional, "unconditional"))

        bad_unix = """
[package]
name = "novadesk-app"
[target.'cfg(unix)'.dependencies]
novadesk-platform-linux = { path = "../../crates/platform-linux" }
"""
        self.assertTrue(audit_cargo_toml_text(bad_unix, "unix"))

        bad_android = """
[package]
name = "novadesk-app"
[target.'cfg(target_os = "android")'.dependencies]
novadesk-host = { path = "../../crates/host" }
"""
        self.assertTrue(audit_cargo_toml_text(bad_android, "android"))

        good_desktop = """
[package]
name = "novadesk-app"
[target.'cfg(not(any(target_os = "android", target_os = "ios")))'.dependencies]
novadesk-host = { path = "../../crates/host" }
[target.'cfg(target_os = "linux")'.dependencies]
novadesk-platform-linux = { path = "../../crates/platform-linux" }
"""
        self.assertEqual(audit_cargo_toml_text(good_desktop, "desktop"), [])

    def test_rejects_accessibility_and_media_projection(self):
        bad_accessibility = """<?xml version="1.0" encoding="utf-8"?>
<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="cn.luoqingciya.NovaDesk.android">
  <uses-permission android:name="android.permission.INTERNET" />
  <uses-permission android:name="android.permission.BIND_ACCESSIBILITY_SERVICE" />
  <application><service android:name=".Acc" android:permission="android.permission.BIND_ACCESSIBILITY_SERVICE" /></application>
</manifest>"""
        self.assertTrue(audit_manifest_xml(bad_accessibility))

        bad_projection = """<?xml version="1.0" encoding="utf-8"?>
<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="cn.luoqingciya.NovaDesk.android">
  <uses-permission android:name="android.permission.FOREGROUND_SERVICE_MEDIA_PROJECTION" />
  <application><service android:name=".Cap" android:foregroundServiceType="mediaProjection" /></application>
</manifest>"""
        self.assertTrue(audit_manifest_xml(bad_projection))

        bad_package = """<?xml version="1.0" encoding="utf-8"?>
<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="org.novadesk.client">
  <uses-permission android:name="android.permission.INTERNET" />
</manifest>"""
        self.assertTrue(audit_manifest_xml(bad_package))

    def test_patch_android_activity_applies_safe_area_idempotently(self):
        sample = """package cn.luoqingciya.NovaDesk.android

class MainActivity : TauriActivity()
"""
        patched = patch_main_activity_text(sample)
        self.assertIn("package cn.luoqingciya.NovaDesk.android", patched)
        self.assertIn(MARKER, patched)
        self.assertIn("override val handleBackNavigation: Boolean = true", patched)
        self.assertIn("WindowCompat.setDecorFitsSystemWindows(window, true)", patched)
        self.assertIn("WindowInsetsCompat.Type.displayCutout()", patched)
        self.assertIn("WindowInsetsCompat.Type.ime()", patched)
        self.assertEqual(patch_main_activity_text(patched), patched)
        previous = patched.replace("  override val handleBackNavigation: Boolean = true\n\n", "")
        previous = previous.replace(" or WindowInsetsCompat.Type.ime()", "")
        self.assertEqual(patch_main_activity_text(previous), patched)


if __name__ == "__main__":
    unittest.main()
