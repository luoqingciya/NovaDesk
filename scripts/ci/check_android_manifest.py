#!/usr/bin/env python3
"""Audit Android manifest permissions and controller-only Cargo dependencies."""

import pathlib
import sys
import xml.etree.ElementTree as ET

ANDROID_NS = "{http://schemas.android.com/apk/res/android}"
EXPECTED_ANDROID_PACKAGE = "cn.luoqingciya.NovaDesk.android"

ALLOWED_PERMISSIONS = {
    "android.permission.INTERNET",
    "android.permission.ACCESS_NETWORK_STATE",
}

FORBIDDEN_TOKENS = (
    "BIND_ACCESSIBILITY_SERVICE",
    "FOREGROUND_SERVICE_MEDIA_PROJECTION",
    "SYSTEM_ALERT_WINDOW",
    "CAPTURE_VIDEO_OUTPUT",
    "PROJECT_MEDIA",
    "INJECT_EVENTS",
    "RECORD_AUDIO",
    "AccessibilityService",
    "mediaProjection",
)

FORBIDDEN_CRATES = (
    "novadesk-host",
    "novadesk-platform-linux",
    "novadesk-platform-windows",
)


def audit_manifest_xml(xml_text: str) -> list[str]:
    errors: list[str] = []
    for token in FORBIDDEN_TOKENS:
        if token in xml_text:
            errors.append(f"forbidden Android token detected: {token}")
    try:
        root = ET.fromstring(xml_text)
    except ET.ParseError as exc:
        errors.append(f"invalid AndroidManifest.xml: {exc}")
        return errors

    pkg = root.attrib.get("package", "")
    if pkg != EXPECTED_ANDROID_PACKAGE:
        errors.append(
            f"unexpected Android package {pkg!r}, expected {EXPECTED_ANDROID_PACKAGE!r}"
        )

    for elem in root.findall("uses-permission"):
        name = elem.attrib.get(f"{ANDROID_NS}name") or elem.attrib.get("android:name", "")
        if name not in ALLOWED_PERMISSIONS:
            errors.append(f"unexpected Android <uses-permission>: {name!r}")

    for svc in root.findall(".//service"):
        perm = svc.attrib.get(f"{ANDROID_NS}permission") or svc.attrib.get("android:permission", "")
        fg_type = svc.attrib.get(f"{ANDROID_NS}foregroundServiceType") or svc.attrib.get(
            "android:foregroundServiceType", ""
        )
        if "ACCESSIBILITY" in perm or "mediaProjection" in fg_type:
            errors.append(f"forbidden Android <service> attributes: perm={perm!r}, fg={fg_type!r}")

    return errors


def audit_cargo_toml(path: pathlib.Path) -> list[str]:
    text = path.read_text(encoding="utf-8")
    return [
        f"{path}: controller-only crate must not depend on {crate}"
        for crate in FORBIDDEN_CRATES
        if crate in text
    ]


def main() -> int:
    root = pathlib.Path(__file__).resolve().parents[2]
    manifest = root / "client/packaging/android/AndroidManifest.xml"
    cargo_files = [
        root / "client/app/src-tauri/Cargo.toml",
        root / "client/plugins/platform-android/Cargo.toml",
    ]

    errors: list[str] = []
    if not manifest.is_file():
        errors.append(f"missing AndroidManifest.xml at {manifest}")
    else:
        errors.extend(audit_manifest_xml(manifest.read_text(encoding="utf-8")))

    android_tauri_conf = root / "client/app/src-tauri/tauri.android.conf.json"
    if not android_tauri_conf.is_file():
        errors.append(f"missing tauri.android.conf.json at {android_tauri_conf}")
    else:
        import json
        try:
            conf_data = json.loads(android_tauri_conf.read_text(encoding="utf-8"))
            if conf_data.get("identifier") != EXPECTED_ANDROID_PACKAGE:
                errors.append(
                    f"tauri.android.conf.json identifier must be {EXPECTED_ANDROID_PACKAGE!r}, got {conf_data.get('identifier')!r}"
                )
        except json.JSONDecodeError as exc:
            errors.append(f"invalid tauri.android.conf.json: {exc}")

    for cf in cargo_files:
        if not cf.is_file():
            errors.append(f"missing Cargo.toml at {cf}")
        else:
            errors.extend(audit_cargo_toml(cf))

    if errors:
        for err in errors:
            print(f"ERROR: {err}", file=sys.stderr)
        return 1

    print("Android controller-only manifest and Cargo dependency audit passed.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
