# Changelog

All notable changes to **NovaDesk** are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and releases follow Semantic Versioning with pre-release tags (e.g. `v0.1.0-Alpha.2`).

## [Unreleased]

## [v0.1.0-Alpha.10] - 2026-12-18

### Added
- Android now opens an in-app full-screen viewer after connection. Minimize to keep the session, resume from the device list or confirm disconnection in the control center.
- Tap to click, hold to right-click, drag with one finger and use two fingers to zoom or pan. The landscape toolbar includes keyboard input and window switching.
- Select Low latency in the control center to request up to 60 FPS at 1280 pixels wide. The performance overlay shows the codec, frame rate, bitrate, round-trip time and estimated capture-to-draw latency.

### Changed
- Updated peers negotiate stream settings and adapt resolution, quality and frame pacing to network conditions. Older peers continue using JPEG.
- Low latency can use a hardware H.264 encoder on the host and WebCodecs on the controller. FFmpeg is optional and is not bundled. If either end lacks support, the stream falls back to JPEG.

### Fixed
- Detect small desktop changes missed by sparse sampling, send the final drag position before releasing the mouse button and resume decoding after a damaged frame.

## [v0.1.0-Alpha.9] - 2026-12-18

### Added
- Added separate recent connections and saved devices, device search, pinning, alias editing, appearance preferences, and activity log filters.
- Added a connection mode selector, paste support for shared IDs and one-time passwords, and a frameless viewer with a compact title bar, live stream metrics and a pinnable control center.

### Fixed
- Record outgoing connections after transport establishment. Canceled and rejected requests no longer populate the device list.
- Clear credentials when switching peers and preserve unsaved network and security settings during unrelated actions.

## [v0.1.0-Alpha.8] - 2026-12-18

### Added
- **Desktop Popup Remote Viewer Window**: Added dedicated desktop remote-viewer popup (`index.html?view=remote`, Tauri `open_remote_window` / `close_remote_window` commands, and in-app fallback overlay in [RemoteViewerWindow.tsx](client/app/src/components/RemoteViewerWindow.tsx), [lib.rs](client/app/src-tauri/src/lib.rs), and [engine.rs](client/app/src-tauri/src/engine.rs)) while showing a UU-style live connection preview card on the main window.
- **Settings Sub-Tabs & Horizontal Switch Rows**: Added `全部 / 常规 / 安全 / 网络` underlined sub-tabs and UU-style horizontal icon/toggle rows in [App.tsx](client/app/src/App.tsx), [i18n/index.ts](client/app/src/i18n/index.ts), and [app.css](client/app/src/styles/app.css).

### Changed
- **UU-Style Desktop & Mobile UI Refinement**: Redesigned the main workspace with stacked two-tier device/connection cards, horizontal split saved-device cards, a bottom-pinned sidebar Settings entry with cool-gray active indicators, and moved desktop tray residency controls ("关闭窗口时驻留托盘" / "隐藏到托盘") into Settings → General ([App.tsx](client/app/src/App.tsx), [app.css](client/app/src/styles/app.css)).
- **Low-Latency Capture & Input Pipeline**: Decoupled screen capture onto a dedicated thread with a single-slot latest-frame mailbox, enabled zero-queue leaky GStreamer buffers (`max-buffers=2`, `leaky=downstream`, `sync=false`), separated lock-free Wayland input injection (`WaylandInputHandle`) with `PointerMove` coalescing, raised FPS presets to `30/35/30`, and added leading-edge ~16ms pointer throttling in [wayland_live.rs](client/crates/platform-linux/src/wayland_live.rs), [host_runtime.rs](client/app/src-tauri/src/host_runtime.rs), [engine.rs](client/app/src-tauri/src/engine.rs), [config.rs](client/app/src-tauri/src/config.rs), and [RemoteCanvas.tsx](client/app/src/components/RemoteCanvas.tsx).

## [v0.1.0-Alpha.7] - 2026-12-17

### Added
- **Bilingual Activity & Audit Logs**: Added `formatLogEntry` in [i18n/index.ts](client/app/src/i18n/index.ts) so connection, password-auth, transport, capture, and lifecycle log entries render in Simplified Chinese (`zh-CN`) or English (`en-US`) alongside semantic severity accents in [App.tsx](client/app/src/App.tsx) and [app.css](client/app/src/styles/app.css).
- **Smooth UI Transitions**: Added directional tab transitions (`View Transitions API` with compositor `@keyframes` fallback), top-layer `<dialog>` `@starting-style` + `allow-discrete` animations in [IncomingCallModal.tsx](client/app/src/components/IncomingCallModal.tsx), dismissible error banners, and `prefers-reduced-motion` support.

### Changed
- **Desktop & Mobile UI Modernization**: Redesigned [App.tsx](client/app/src/App.tsx) and [app.css](client/app/src/styles/app.css) with frosted-glass navigation surfaces, animated `.uu-switch` toggle switches, pill-tray segmented controls, mobile-first connection card ordering (`order: -1` on `<=860px`), active bottom-dock icon pills, and horizontally scrollable mobile remote-control touch bars.
- **Streamlined Interface Copy**: Removed redundant page subtitles and verbose field-hint paragraphs across desktop and mobile forms ([App.tsx](client/app/src/App.tsx), [i18n/index.ts](client/app/src/i18n/index.ts)).

### Fixed
- **Linux Wayland Portal Capture (`ScreenCast.SelectSources` InvalidArgument)**: Separated `RemoteDesktop` vs `ScreenCast` session creation interfaces, omitted `persist_mode`/`restore_token` from `SelectSources` on control sessions (`RemoteDesktop` owns persistence in `SelectDevices`), added atomic `handle_token` uniqueness, and added automatic fallback retries on `InvalidArgument`/stale restore tokens in [wayland_live.rs](client/crates/platform-linux/src/wayland_live.rs).
- **Incoming Call Acceptance Race**: Transitioned `SessionState::Active` (`Host` role) immediately upon sending `Accept*` / auto-accepting via password in [engine.rs](client/app/src-tauri/src/engine.rs), preventing stale modal clicks (`"No incoming call waiting for authorization"`).

## [v0.1.0-Alpha.6] - 2026-12-17

### Added
- **One-Time & Permanent Password Connections**:
  - Added session-bound SHA-256 `access_password_proof` to `CallRequest` ([signaling.proto](protocol/novadesk/v1/signaling.proto), [handler.go](server/internal/adapters/wsserver/handler.go)), iterated key derivation & constant-time verification ([password_auth.rs](client/crates/transport/src/password_auth.rs)).
  - Added 6-character auto-rotating one-time passwords, locally hashed permanent passwords (never stored or transmitted in plaintext), `require_password` mode, brute-force rate limiting, and localized rejection reasons in [engine.rs](client/app/src-tauri/src/engine.rs) and [App.tsx](client/app/src/App.tsx).
- **Android Native Safe-Area & Bottom Tab Pagination**:
  - Added [patch_android_activity.py](scripts/release/patch_android_activity.py) (`WindowCompat` / `WindowInsetsCompat` system-bar + cutout padding) in [build_android_apk.sh](scripts/release/build_android_apk.sh), `viewport-fit=cover` in [index.html](client/app/index.html), and a compact mobile top bar + fixed 4-tab bottom navigation bar in [App.tsx](client/app/src/App.tsx) and [app.css](client/app/src/styles/app.css).

### Changed
- Optimized desktop UI layout with a sticky full-height sidebar, centered `1120px` workspace container, header subtitles, balanced two-column identity/connect/settings cards, and calm amber relay-fallback notices (`.uu-stage-notice`) in [App.tsx](client/app/src/App.tsx) and [app.css](client/app/src/styles/app.css).

### Fixed
- Fixed Linux Wayland `0 FPS` PipeWire screen capture by forcing system-memory `video/x-raw` negotiation, `format=I420`, `pixel-aspect-ratio=1/1`, `keepalive-time=1000`, `stderr` capture, early-exit detection, and 1s static-frame keepalive in [wayland_live.rs](client/crates/platform-linux/src/wayland_live.rs) and [host_runtime.rs](client/app/src-tauri/src/host_runtime.rs).
- Fixed controller first-frame loss via `last_video_payload` replay on `attach_video_channel` ([engine.rs](client/app/src-tauri/src/engine.rs)), added TypedArray/`number[]` decoding and `HTMLImageElement` + `blob:` fallback in [clientBridge.ts](client/app/src/api/clientBridge.ts) / [RemoteCanvas.tsx](client/app/src/components/RemoteCanvas.tsx), and locked [IncomingCallModal.tsx](client/app/src/components/IncomingCallModal.tsx) buttons while awaiting authorization.
- Fixed PR-merge release workflow to run `prepare-release` and `release` on `push: branches: [main]` (`refs/heads/main`) so `android-signing` environment deployment policies pass cleanly ([release-on-pr.yml](.github/workflows/release-on-pr.yml)).

## [v0.1.0-Alpha.5] - 2026-12-16

### Added
- **IPv6 P2P & UDP NAT Hole Punching**:
  - Built-in dual-stack RFC 5389 STUN responder on `signal` (`UDP :3478`, [stunserver/server.go](server/internal/adapters/stunserver/server.go)) plus pure-Rust STUN client ([stun.rs](client/crates/transport/src/stun.rs)).
  - Symmetric UDP hole punching & SACK-based reliable ordered `UdpFrameChannel` ([udp_punch.rs](client/crates/transport/src/udp_punch.rs)), dual-stack IPv6 Global Unicast / ULA + IPv4 discovery ([direct.rs](client/crates/transport/src/direct.rs)), and zero-split-brain bilateral candidate racing in [connector.rs](client/crates/transport/src/connector.rs).
- **Offline/Online Deployment Parity & Custom SSL**:
  - Native PEM TLS support (`NOVADESK_TLS_CERT_FILE` / `NOVADESK_TLS_KEY_FILE`) in [httpserver/server.go](server/internal/adapters/httpserver/server.go) and [compose.tls-custom.yaml](deploy/docker/compose.tls-custom.yaml), plus `--domain`, `--tls custom`, `--relay-public-url`, `--stun-port`, and IPv6 bracket handling across both [install.sh](deploy/online/install.sh) and [install-offline.sh](deploy/offline/install-offline.sh).
- **Domain Connection Auto-Normalization**:
  - Added `normalize_signal_url`, `derive_stun_servers`, and `wss://` reverse-proxy handling to [engine.rs](client/app/src-tauri/src/engine.rs) so bare domains (e.g. `desk.example.com`) resolve automatically to `wss://desk.example.com/ws/v1` and `wss://desk.example.com/ws/relay/v1`.
- **Release-on-PR Automation**:
  - Added [release-on-pr.yml](.github/workflows/release-on-pr.yml) and [resolve_pr_release.py](scripts/release/resolve_pr_release.py) with `workflow_call` reuse in [release.yml](.github/workflows/release.yml) so merging `release/*` or `release`-labeled PRs into `main` automatically tags and publishes full-platform releases.

### Changed
- Polished UI layout, visual hierarchy, P2P path badges (`IPv6 P2P Direct`, `P2P Hole Punch (UDP)`), grouped 9-digit local ID card, CSS subgrid saved-device cards, and coarse-pointer touch targets in [App.tsx](client/app/src/App.tsx) and [app.css](client/app/src/styles/app.css).
- Expanded [deploy/README.md](deploy/README.md), [deploy/docker/README.md](deploy/docker/README.md), and [docs/operations.md](docs/operations.md) with step-by-step domain, SSL, Nginx/1Panel, and offline deployment manuals.

### Fixed
- Fixed [Caddyfile.template](deploy/docker/Caddyfile.template) missing direct `/ws/v1` proxy routing to `signal:8080`.

## [v0.1.0-Alpha.4] - 2026-12-16

### Added
- **Real End-to-End Remote Desktop**: Replaced desktop simulators with live Windows GDI/`SendInput` & Linux X11/`zbus` Wayland Portal capture & input injection, live `SignalingClient` actor, full-duplex ChaCha20-Poly1305 AEAD streams, and `wss://` WebSocket client TLS via `rustls` (`ring` + `webpki-roots`).

### Fixed
- Forwarded `CalleePublicKey` in `CallResponse` across Protobuf, Go `wsserver`, and Rust `SignalingClient`.
- Configured Android NDK clang toolchain environment variables across CI/release workflows (`pr-review`, `main`, `release-candidate`, `nightly`).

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
