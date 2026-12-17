#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
APP_DIR="${ROOT_DIR}/client/app"
TAURI_DIR="${APP_DIR}/src-tauri"
GEN_ANDROID_DIR="${TAURI_DIR}/gen/android"

DEFAULT_VERSION="$(python3 -c 'import json, pathlib; print(json.loads(pathlib.Path("'"${TAURI_DIR}/tauri.conf.json"'").read_text())["version"])')"
VERSION="${VERSION:-${1:-${DEFAULT_VERSION}}}"
VERSION="${VERSION#v}"
OUT_DIR_RAW="${OUT_DIR:-${2:-dist-android}}"
ANDROID_TARGET="${ANDROID_TARGET:-${3:-aarch64}}"

if [[ "${OUT_DIR_RAW}" = /* ]]; then
  OUT_DIR="${OUT_DIR_RAW}"
else
  OUT_DIR="${ROOT_DIR}/${OUT_DIR_RAW}"
fi

if [[ -z "${ANDROID_HOME:-}" || ! -d "${ANDROID_HOME}" ]]; then
  echo "ERROR: ANDROID_HOME must be set to a valid Android SDK directory." >&2
  exit 1
fi
export ANDROID_SDK_ROOT="${ANDROID_SDK_ROOT:-${ANDROID_HOME}}"

if [[ -z "${NDK_HOME:-}" ]]; then
  LATEST_NDK="$(ls -1d "${ANDROID_HOME}/ndk/"* 2>/dev/null | sort -V | tail -n 1 || true)"
  if [[ -z "${LATEST_NDK}" || ! -d "${LATEST_NDK}" ]]; then
    echo "ERROR: NDK_HOME is not set and no NDK found under ${ANDROID_HOME}/ndk/." >&2
    exit 1
  fi
  export NDK_HOME="${LATEST_NDK}"
fi

BUILD_TOOLS_DIR="$(ls -1d "${ANDROID_HOME}/build-tools/"* 2>/dev/null | sort -V | tail -n 1 || true)"
if [[ -z "${BUILD_TOOLS_DIR}" || ! -x "${BUILD_TOOLS_DIR}/zipalign" || ! -x "${BUILD_TOOLS_DIR}/apksigner" ]]; then
  echo "ERROR: zipalign/apksigner not found under ${ANDROID_HOME}/build-tools/." >&2
  exit 1
fi
ZIPALIGN="${BUILD_TOOLS_DIR}/zipalign"
APKSIGNER="${BUILD_TOOLS_DIR}/apksigner"

TMP_DIR="$(mktemp -d)"
VER_OVERRIDE="${TAURI_DIR}/tauri.android-ver.tmp.conf.json"
GRADLE_INIT_DIR="${GRADLE_USER_HOME:-${HOME}/.gradle}/init.d"
GRADLE_INIT_SCRIPT="${GRADLE_INIT_DIR}/novadesk-maven-mirror.gradle"
cleanup() {
  rm -rf "${TMP_DIR}"
  rm -f "${VER_OVERRIDE}"
  rm -f "${GRADLE_INIT_SCRIPT}"
}
trap cleanup EXIT

cd "${ROOT_DIR}"
python3 scripts/ci/check_android_manifest.py

cd "${APP_DIR}"
export NOVADESK_APP_VERSION="${VERSION}"
pnpm install --frozen-lockfile
pnpm build

if [[ ! -d "${GEN_ANDROID_DIR}" ]]; then
  pnpm dlx @tauri-apps/cli@^2 android init --ci --skip-targets-install
fi
python3 "${ROOT_DIR}/scripts/release/patch_android_activity.py" "${GEN_ANDROID_DIR}"
if [[ -f "${TAURI_DIR}/icons/app-icon.png" ]]; then
  pnpm dlx @tauri-apps/cli@^2 icon src-tauri/icons/app-icon.png
fi

GEN_MANIFEST="${GEN_ANDROID_DIR}/app/src/main/AndroidManifest.xml"
if [[ ! -f "${GEN_MANIFEST}" ]]; then
  echo "ERROR: generated AndroidManifest.xml missing at ${GEN_MANIFEST}" >&2
  exit 1
fi

for forbidden in \
  BIND_ACCESSIBILITY_SERVICE \
  FOREGROUND_SERVICE_MEDIA_PROJECTION \
  SYSTEM_ALERT_WINDOW \
  CAPTURE_VIDEO_OUTPUT \
  PROJECT_MEDIA \
  INJECT_EVENTS \
  RECORD_AUDIO \
  AccessibilityService \
  mediaProjection; do
  if grep -q "${forbidden}" "${GEN_MANIFEST}"; then
    echo "ERROR: forbidden token '${forbidden}' found in generated ${GEN_MANIFEST}" >&2
    exit 1
  fi
done

GRADLE_FILE="${GEN_ANDROID_DIR}/app/build.gradle.kts"
if [[ ! -f "${GRADLE_FILE}" ]]; then
  GRADLE_FILE="${GEN_ANDROID_DIR}/app/build.gradle"
fi
if [[ ! -f "${GRADLE_FILE}" ]] || ! grep -q "cn.luoqingciya.NovaDesk.android" "${GRADLE_FILE}"; then
  echo "ERROR: expected applicationId 'cn.luoqingciya.NovaDesk.android' missing in ${GRADLE_FILE}" >&2
  exit 1
fi

MAVEN_CENTRAL_MIRROR="${NOVADESK_MAVEN_CENTRAL_MIRROR:-https://maven-central.storage-download.googleapis.com/maven2}"
if [[ "${MAVEN_CENTRAL_MIRROR}" != "none" ]]; then
  mkdir -p "${GRADLE_INIT_DIR}"
  cat > "${GRADLE_INIT_SCRIPT}" <<EOF
def mirrorUrl = "${MAVEN_CENTRAL_MIRROR}"
def mirrorUri = java.net.URI.create(mirrorUrl)
def failOnProjectRepos = java.util.Collections.synchronizedMap(new java.util.WeakHashMap())

def rewriteRepoUrl = { repo ->
    if (repo instanceof org.gradle.api.artifacts.repositories.MavenArtifactRepository) {
        def u = repo.url.toString()
        if (u.startsWith("https://repo.maven.apache.org/maven2") || u.startsWith("https://repo1.maven.org/maven2")) {
            repo.url = mirrorUri
        }
    }
}

def rewriteAndPrependMirror = { repos ->
    if (repos.isEmpty()) {
        return
    }
    repos.each { rewriteRepoUrl(it) }
    def firstRepo = repos.iterator().next()
    def firstIsMirror = (firstRepo instanceof org.gradle.api.artifacts.repositories.MavenArtifactRepository) &&
        firstRepo.url.toString().startsWith(mirrorUrl)
    if (!firstIsMirror) {
        def existing = new ArrayList(repos)
        repos.clear()
        repos.maven {
            name = "GoogleMavenCentralMirror"
            url = mirrorUri
        }
        existing.each { r ->
            if (!(r instanceof org.gradle.api.artifacts.repositories.MavenArtifactRepository && r.name == "GoogleMavenCentralMirror")) {
                repos.add(r)
            }
        }
    }
}

gradle.settingsEvaluated { settings ->
    def pmRepos = settings.pluginManagement.repositories
    if (pmRepos.isEmpty()) {
        pmRepos.maven {
            name = "GoogleMavenCentralMirror"
            url = mirrorUri
        }
        pmRepos.gradlePluginPortal()
    } else {
        rewriteAndPrependMirror(pmRepos)
    }

    def drm = settings.dependencyResolutionManagement
    def mode = drm.repositoriesMode.getOrNull()
    failOnProjectRepos.put(settings.gradle, mode == org.gradle.api.initialization.resolve.RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    if (!drm.repositories.isEmpty()) {
        rewriteAndPrependMirror(drm.repositories)
    }
}

gradle.beforeProject { project ->
    project.buildscript.repositories.maven {
        name = "GoogleMavenCentralMirror"
        url = mirrorUri
    }
    project.buildscript.repositories.all { rewriteRepoUrl(it) }
    project.repositories.all { rewriteRepoUrl(it) }
}

gradle.afterProject { project ->
    if (!Boolean.TRUE.equals(failOnProjectRepos.get(project.gradle)) && !project.repositories.isEmpty()) {
        rewriteAndPrependMirror(project.repositories)
    }
}
EOF
  echo "Configured Gradle Maven Central mirror init script: ${GRADLE_INIT_SCRIPT} -> ${MAVEN_CENTRAL_MIRROR}"
fi

export GRADLE_OPTS="${GRADLE_OPTS:-} -Dorg.gradle.workers.max=2"

python3 -c 'import json, pathlib, sys; pathlib.Path(sys.argv[1]).write_text(json.dumps({"version": sys.argv[2]}) + "\n")' "${VER_OVERRIDE}" "${VERSION}"

APK_BUILD_OK=false
for attempt in 1 2 3; do
  echo "Building Android APK (attempt ${attempt}/3)..."
  if pnpm dlx @tauri-apps/cli@^2 android build --apk --target "${ANDROID_TARGET}" --config "${VER_OVERRIDE}" --ci; then
    APK_BUILD_OK=true
    break
  fi
  if [[ "${attempt}" -lt 3 ]]; then
    WAIT_SEC=$((attempt * 15))
    echo "Android Gradle build failed (attempt ${attempt}/3); retrying in ${WAIT_SEC}s..." >&2
    sleep "${WAIT_SEC}"
  fi
done
if [[ "${APK_BUILD_OK}" != "true" ]]; then
  echo "ERROR: Android APK build failed after 3 attempts." >&2
  exit 1
fi

APK_OUTPUT_DIR="${GEN_ANDROID_DIR}/app/build/outputs/apk"
RAW_APK="$(find "${APK_OUTPUT_DIR}" -type f -name '*-release*.apk' | sort | head -n 1 || true)"
if [[ -z "${RAW_APK}" ]]; then
  RAW_APK="$(find "${APK_OUTPUT_DIR}" -type f -name '*.apk' | sort | head -n 1 || true)"
fi
if [[ -z "${RAW_APK}" || ! -f "${RAW_APK}" ]]; then
  echo "ERROR: no APK artifact found under ${APK_OUTPUT_DIR}" >&2
  exit 1
fi
echo "Found built APK: ${RAW_APK}"

ALIGNED_APK="${TMP_DIR}/aligned.apk"
"${ZIPALIGN}" -p -f 4 "${RAW_APK}" "${ALIGNED_APK}"

KEYSTORE_PATH="${TMP_DIR}/signing.keystore"
REQUIRE_RELEASE_SIGNING="${REQUIRE_RELEASE_SIGNING:-false}"
if [[ -n "${ANDROID_KEYSTORE_BASE64:-}" && -n "${ANDROID_KEYSTORE_PASSWORD:-}" && -n "${ANDROID_KEY_ALIAS:-}" && -n "${ANDROID_KEY_PASSWORD:-}" ]]; then
  printf '%s' "${ANDROID_KEYSTORE_BASE64}" | tr -d ' \t\r\n' | base64 -d > "${KEYSTORE_PATH}"
  KS_PASS="${ANDROID_KEYSTORE_PASSWORD}"
  KEY_ALIAS="${ANDROID_KEY_ALIAS}"
  KEY_PASS="${ANDROID_KEY_PASSWORD}"
  echo "Signing APK with configured release keystore (alias: ${KEY_ALIAS})..."
elif [[ "${REQUIRE_RELEASE_SIGNING}" == "true" ]]; then
  echo "ERROR: REQUIRE_RELEASE_SIGNING=true, but one or more signing secrets are missing:" >&2
  echo "  ANDROID_KEYSTORE_BASE64, ANDROID_KEYSTORE_PASSWORD, ANDROID_KEY_ALIAS, ANDROID_KEY_PASSWORD" >&2
  exit 1
else
  KS_PASS="novadesk-alpha-store"
  KEY_PASS="${KS_PASS}"
  KEY_ALIAS="novadesk-alpha"
  keytool -genkeypair -v \
    -keystore "${KEYSTORE_PATH}" \
    -storetype PKCS12 \
    -storepass "${KS_PASS}" \
    -alias "${KEY_ALIAS}" \
    -keypass "${KEY_PASS}" \
    -keyalg RSA \
    -keysize 2048 \
    -validity 3650 \
    -dname "CN=NovaDesk Alpha, O=NovaDesk, C=CN" >/dev/null 2>&1
  echo "Signing APK with ephemeral Alpha debug/testing keystore..."
fi

case "${ANDROID_TARGET}" in
  aarch64) ABI_LABEL="arm64" ;;
  armv7) ABI_LABEL="armv7" ;;
  x86_64) ABI_LABEL="x86_64" ;;
  i686) ABI_LABEL="x86" ;;
  *) ABI_LABEL="${ANDROID_TARGET}" ;;
esac

mkdir -p "${OUT_DIR}"
FINAL_APK="${OUT_DIR}/NovaDesk-${VERSION}-android-${ABI_LABEL}.apk"
"${APKSIGNER}" sign \
  --ks "${KEYSTORE_PATH}" \
  --ks-pass "pass:${KS_PASS}" \
  --ks-key-alias "${KEY_ALIAS}" \
  --key-pass "pass:${KEY_PASS}" \
  --out "${FINAL_APK}" \
  "${ALIGNED_APK}"

"${APKSIGNER}" verify --print-certs "${FINAL_APK}"
echo "Built and signed Android APK: ${FINAL_APK}"
