import pathlib
import unittest

from check_android_manifest import audit_cargo_toml, audit_manifest_xml


class AndroidManifestAuditTests(unittest.TestCase):
    def test_checked_in_manifest_and_cargo_are_controller_only(self):
        root = pathlib.Path(__file__).resolve().parents[2]
        manifest = root / "client/packaging/android/AndroidManifest.xml"
        self.assertEqual(audit_manifest_xml(manifest.read_text(encoding="utf-8")), [])
        self.assertEqual(audit_cargo_toml(root / "client/app/src-tauri/Cargo.toml"), [])
        self.assertEqual(audit_cargo_toml(root / "client/plugins/platform-android/Cargo.toml"), [])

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


if __name__ == "__main__":
    unittest.main()
