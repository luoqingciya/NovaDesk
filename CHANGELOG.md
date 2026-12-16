# Changelog

All notable changes to **NovaDesk** are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and releases follow Semantic Versioning with pre-release tags (e.g. `v0.1.0-Alpha.2`).

## [Unreleased]

## [v0.1.0-Alpha.3] - 2026-12-16

### Changed
- Standardized all GitHub Release asset filenames to `NovaDesk-<version>-<platform>-<arch>.<ext>` (`NovaDesk-<version>-linux-amd64.deb`/`.rpm`, `NovaDesk-<version>-windows-x64-setup.exe`/`.msi`, `NovaDesk-<version>-android-arm64.apk`, `NovaDesk-server-offline-<version>-linux-amd64.tar.gz`) and removed duplicate `.tar.gz.sha256` asset uploads in favor of `SHA256SUMS.txt`.
- Injected the release tag version dynamically into Vite (`__APP_VERSION__`), Tauri desktop/Android bundles, and `release-manifest.json` so build artifacts always match the Git tag.
- Added automated GitHub Release Notes extraction via [extract_changelog.py](scripts/release/extract_changelog.py) and expanded `CHANGELOG.md`, [README.md](README.md), [deploy/README.md](deploy/README.md), [deploy/docker/README.md](deploy/docker/README.md), and [docs/operations.md](docs/operations.md).

### Fixed
- Routed Android Gradle Maven Central resolution (including `:buildSrc` and plugin repositories) through Google's Maven Central mirror (`https://maven-central.storage-download.googleapis.com/maven2`) via a temporary Gradle init script in [build_android_apk.sh](scripts/release/build_android_apk.sh) to avoid `repo.maven.apache.org` HTTP 429 rate limits on CI runners.

## [v0.1.0-Alpha.2] - 2026-12-15

### Added
- **Bilingual UI (`zh-CN` / `en-US`)**: Full Simplified Chinese and English localization in [client/app/src/i18n/index.ts](client/app/src/i18n/index.ts) covering navigation, controls, status badges, session metrics, incoming authorization modal, and desktop system tray menus with zero mixed-language copy.
- **Desktop System Tray Residency**: Windows and Linux desktop builds now initialize a persistent system tray icon with localized menu actions (`Show` / `Hide to Tray` / `Quit`), left-click toggle, and a `Minimize to tray on close` toggle isolated cleanly from Android targets.
- **Signed Android APK Pipeline**: Added [build_android_apk.sh](scripts/release/build_android_apk.sh) and CI/Release jobs (`package-android`) producing controller-only signed `arm64` APKs with `android-signing` GitHub Environment secrets and strict manifest audits.
- **Online & Offline Server Deployment**:
  - Online production Compose ([compose.prod.yaml](deploy/docker/compose.prod.yaml)), Caddy automatic HTTPS/WSS overlay ([compose.tls.yaml](deploy/docker/compose.tls.yaml)), Systemd hardened units ([deploy/systemd/](deploy/systemd/novadesk-signal.service)), unified online installer ([install.sh](deploy/online/install.sh)), and `novadesk-ctl` operations CLI ([novadesk-ctl.sh](deploy/scripts/novadesk-ctl.sh)).
  - Air-gapped offline bundle builder ([build-offline-bundle.sh](scripts/deploy/build-offline-bundle.sh)), [compose.offline.yaml](deploy/docker/compose.offline.yaml), offline installer ([install-offline.sh](deploy/offline/install-offline.sh)) supporting `docker` / `systemd` / rootless `binary` modes, and E2E verification ([offline-bundle-smoke.sh](scripts/deploy/offline-bundle-smoke.sh)).
- **Brand Icon Integration**: Generated cross-platform icons (`.png`, `.ico`, `.icns`, Android `mipmap-*`, Web favicon, and sidebar logo) from the new 1024x1024 NovaDesk icon.

### Fixed
- Disambiguated `WebSocketStream::close` against `futures_util::SinkExt::close` in [e2e_channel.rs](client/crates/transport/src/e2e_channel.rs) and [signaling.rs](client/crates/transport/src/signaling.rs) for Android/Linux release builds.
- Resolved PKCS12 keystore store/key password mismatch in [build_android_apk.sh](scripts/release/build_android_apk.sh).
- Added OCI `org.opencontainers.image.source` labels to [server/Dockerfile](server/Dockerfile) and pushed GHCR images to `ghcr.io/<owner>/novadesk/{signal,relay}`.
- Added `gradle/actions/setup-gradle` caching and bounded-worker backoff retries for Maven Central HTTP 429 rate limits.

## [v0.1.0-Alpha.1] - 2026-12-15

### Added
- Completed M0–M6 workspace implementation across Rust (`domain`, `application`, `host`, `protocol`, `media`, `transport`, `platform-windows`, `platform-linux`, `platform-android`), Tauri 2 + React 19 UI, and Go (`signal`, `relay`).
- Standardized platform bundle identifiers (`cn.luoqingciya.NovaDesk.{client,linux,windows,android}`).
- Redesigned two-column UU-style client workspace with device quick-connect tiles, remote desktop stage, and host sharing simulator.
- Added WiX/MSI pre-release numeric version resolver ([msi_version.mjs](scripts/release/msi_version.mjs)) and `SHA256SUMS.txt` / `release-manifest.json` verification pipeline.
