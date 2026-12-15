# M5 Android 集成验证报告

## 实现摘要

1. **Android 仅主控插件 crate（`novadesk-platform-android`）**（[Cargo.toml](../client/plugins/platform-android/Cargo.toml)、[lib.rs](../client/plugins/platform-android/src/lib.rs)）
   - 保持纯 Rust、零桌面宿主依赖隔离，编译期与运行期强制 `can_control: true, can_host: false`。
   - **触控与旋转缩放映射**（[touch.rs](../client/plugins/platform-android/src/touch.rs)）：支持 `Portrait` / `Landscape` 屏幕方向切换与平移重置、`1.0..=5.0` 双指捏合缩放与拖拽，复用 `novadesk_domain::viewport_to_normalized` 完成 `Fit`/`Actual`/`Stretch` 下的精确归一坐标映射，支持单击、双击、长按右键、拖拽与双指滚轮。
   - **软键盘与粘滞修饰键**（[keyboard.rs](../client/plugins/platform-android/src/keyboard.rs)）：支持文本输入（含大写自动补齐 `Shift`、换行映射 `Enter`、制表符映射 `Tab` 及常见符号）与 `Ctrl`/`Alt`/`Shift`/`Meta` 粘滞组合键输入，组合完成后自动释放修饰键；支持后台/取消时 `release_all_modifiers()` 一键复位。
   - **远程画面解码与生命周期管理**（[decoder.rs](../client/plugins/platform-android/src/decoder.rs)、[lifecycle.rs](../client/plugins/platform-android/src/lifecycle.rs)）：`AndroidVideoDecoder` 基于 `BoundedFrameQueue(2)` 解码 `VideoFramePacket` 并转换为 RGBA；切后台调用 `on_background()` 立即触发 `RemoteInputEvent::ReleaseAll`、暂停解码并清空缓存（`buffered_bytes == 0`）；断网后按指数退避策略（250ms–4000ms，有界重试）调度重连。

2. **Android 权限边界清单与 CI 自动审计**（[AndroidManifest.xml](../client/packaging/android/AndroidManifest.xml)、[check_android_manifest.py](../scripts/ci/check_android_manifest.py)、[test_android_manifest.py](../scripts/ci/test_android_manifest.py)）
   - 仅声明 `android.permission.INTERNET` 与 `android.permission.ACCESS_NETWORK_STATE`。
   - CI 自动校验清单禁止出现 `BIND_ACCESSIBILITY_SERVICE`、`FOREGROUND_SERVICE_MEDIA_PROJECTION`、`AccessibilityService`、`mediaProjection`、`SYSTEM_ALERT_WINDOW` 等录屏或无障碍服务权限，同时校验 `src-tauri` 与 `platform-android` 不依赖 `novadesk-host` 及桌面适配器 crate。

3. **Tauri 2 & React 19 移动端交互与隐私保护**（[src-tauri/src/lib.rs](../client/app/src-tauri/src/lib.rs)、[App.tsx](../client/app/src/App.tsx)、[clientBridge.ts](../client/app/src/api/clientBridge.ts)）
   - 在 `capabilities.can_host == false` 时隐藏本地被控入站模拟面板，杜绝本机共享入口。
   - 新增方向、缩放、软键盘批量发送（仅在 `input_enabled` 时启用，且活动日志仅记录按键事件数量，不记录原始按键文本，遵循隐私规范）与切后台释放全部按键测试控件。

## 自动化验证覆盖

- `python3 -B -m unittest discover -s scripts/ci`（含 `test_android_manifest.py`）与 `scripts/ci/check_android_manifest.py`；
- `novadesk-platform-android` 单元测试（旋转、缩放、平移、手势映射、软键盘组合键、后台清缓冲与释放按键、退避重连、Manifest 正反例审计）；
- `client/app` Vitest（`enforces controller-only Android UI with orientation, zoom, soft keyboard, and background release`）；
- 跨进程 E2E [android_controller_e2e.rs](../client/plugins/platform-android/tests/android_controller_e2e.rs)（经 [android-e2e.sh](../scripts/e2e/android-e2e.sh) 驱动真实 Go `signal` 与 `relay`）：
  - 模拟 Android 主控端分别连接 Windows 与 Linux 桌面被控端，验证 720p 视频解码、横竖屏切换 + 1.5x 缩放触控、软键盘组合键输入与切后台 `ReleaseAll` 防卡键；
  - 桌面端呼叫 Android 设备返回 `hosting_not_supported`；
  - 拖拽按住期间模拟 Android 断网，验证被控端立即释放按键且 `AndroidLifecycleManager` 恢复重连后零会话泄漏。

## 待真机测试项

- Android APK 在物理真机上的软键盘 IME 兼容、系统横竖屏传感器切换、前后台切换以及真机触控控制 Windows / Linux 桌面的现场验收。
