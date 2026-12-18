#!/usr/bin/env python3
"""Patch Tauri-generated MainActivity.kt to support WebView back navigation and Android window insets."""

from __future__ import annotations

import pathlib
import re
import sys

MARKER = "NOVADESK_SAFE_AREA_PATCH"

TEMPLATE = """package {package_name}

import android.content.res.Configuration
import android.os.Bundle
import android.view.View
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat

// {marker}
class MainActivity : TauriActivity() {{
  override val handleBackNavigation: Boolean = true

  override fun onCreate(savedInstanceState: Bundle?) {{
    super.onCreate(savedInstanceState)
    WindowCompat.setDecorFitsSystemWindows(window, true)
    val isNight = (resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) == Configuration.UI_MODE_NIGHT_YES
    WindowCompat.getInsetsController(window, window.decorView).apply {{
      isAppearanceLightStatusBars = !isNight
      isAppearanceLightNavigationBars = !isNight
    }}
    val content = findViewById<View>(android.R.id.content) ?: return
    ViewCompat.setOnApplyWindowInsetsListener(content) {{ view, windowInsets ->
      val bars = windowInsets.getInsets(
        WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout() or WindowInsetsCompat.Type.ime()
      )
      view.setPadding(bars.left, bars.top, bars.right, bars.bottom)
      WindowInsetsCompat.CONSUMED
    }}
    ViewCompat.requestApplyInsets(content)
  }}
}}
"""


def patch_main_activity_text(source: str) -> str:
    if MARKER in source:
        if "override val handleBackNavigation" not in source:
            source = source.replace(
                "  override fun onCreate",
                "  override val handleBackNavigation: Boolean = true\n\n  override fun onCreate",
                1,
            )
        if "WindowInsetsCompat.Type.ime()" not in source:
            source = source.replace(
                "WindowInsetsCompat.Type.displayCutout()",
                "WindowInsetsCompat.Type.displayCutout() or WindowInsetsCompat.Type.ime()",
                1,
            )
        return source
    match = re.search(r"^\s*package\s+([A-Za-z0-9_.]+)", source, flags=re.MULTILINE)
    if not match:
        raise ValueError("MainActivity.kt is missing a valid package declaration")
    package_name = match.group(1)
    return TEMPLATE.format(package_name=package_name, marker=MARKER)


def find_main_activity(gen_android_dir: pathlib.Path) -> pathlib.Path:
    matches = sorted((gen_android_dir / "app/src/main/java").rglob("MainActivity.kt"))
    if not matches:
        raise FileNotFoundError(
            f"MainActivity.kt not found under {gen_android_dir / 'app/src/main/java'}"
        )
    return matches[0]


def main(argv: list[str] | None = None) -> int:
    args = sys.argv[1:] if argv is None else argv
    if len(args) != 1:
        print("Usage: patch_android_activity.py <gen-android-dir>", file=sys.stderr)
        return 1
    gen_dir = pathlib.Path(args[0])
    activity_path = find_main_activity(gen_dir)
    original = activity_path.read_text(encoding="utf-8")
    updated = patch_main_activity_text(original)
    if updated != original:
        activity_path.write_text(updated, encoding="utf-8")
        print(f"Patched safe-area insets in {activity_path}")
    else:
        print(f"Safe-area insets already present in {activity_path}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
