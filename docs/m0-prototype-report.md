# M0 工程与平台原型报告

- 日期：2026-12-15
- 关联计划：[首发开发计划](roadmap.md)
- 技术选型记录：[ADR-0001](adr/0001-m0-tech-selection.md)

## 1. 测试主机与环境

| 项 | 实测值 |
| --- | --- |
| 操作系统 | Fedora Linux 45 (Workstation Edition) |
| 内核 | `7.3.8-300.fc45.x86_64` |
| CPU / 架构 | `Intel(R) Core(TM) Ultra 5 225H`（14 逻辑核心，`x86_64`） |
| 桌面会话 | `XDG_SESSION_TYPE=wayland`，`WAYLAND_DISPLAY=wayland-0`，`DISPLAY=:0` |
| Rust 工具链 | `rustc 1.100.1` / `cargo 1.100.1` |
| Go 工具链 | `go1.27.5`（服务端 `go.mod` 基线 `go 1.24`） |
| 前端工具链 | `node v24.22.3` / `pnpm 11.7.0` |
| 容器环境 | Docker `29.10.2` / Docker Compose `v5.8.1` |
| Linux 图形/多媒体库 | `gtk+-3.0 3.24.52`，`webkit2gtk-4.1 2.54.3`，`libpipewire-0.3 1.6.12`，`x11 1.8.13`，`xtst 1.2.5` |

## 2. Linux 会话与能力探测结果

通过 `cargo run --release -p novadesk-platform-linux --bin novadesk-linux-probe` 实测输出：

- `display_server`: `wayland`
- `desktop_env`: `GNOME`
- `wayland.available`: `true`（检测到 `WAYLAND_DISPLAY=wayland-0`、`pipewire-0` 套接字与 `xdg-desktop-portal`）
- `x11.available`: `true`（检测到 `DISPLAY=:0`，可用于 XWayland/X11 环境探测）
- `recommended_host_backend`: `portal_pipewire`

说明：M0 阶段仅完成了静态能力与运行时环境探测；GNOME / KDE 交互式 Portal 弹窗选屏、恢复令牌持久化与撤权中断测试留待 M3 在桌面会话内实机交互验证。

## 3. 720p / 1080p 帧复制、有界队列与撤权释放基准

通过 `cargo run --release -p novadesk-media --bin novadesk-media-bench`（各 60 帧迭代，队列容量上限 3 帧，BGRA→RGBA 通道转换 + 内存复制路径）实测：

| 分辨率 | 单帧大小 | min (ms) | avg (ms) | p50 (ms) | p95 (ms) | p99 (ms) | 吞吐 (MB/s) | 背压丢弃 (推入 10 帧) | 撤权清理后缓存字节 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 720p (`1280x720`) | 3,686,400 B (3.52 MiB) | 0.290 | 0.361 | 0.298 | 0.443 | 1.200 | 9726.19 | 7（保留最新 3 帧） | 0 |
| 1080p (`1920x1080`) | 8,294,400 B (7.91 MiB) | 1.261 | 1.899 | 1.387 | 4.320 | 4.623 | 4165.93 | 7（保留最新 3 帧） | 0 |

结论：
- 在受测 `x86_64` 主机上，原生内存复制与 BGRA→RGBA 转换在 1080p 下 `p95` 为 `4.320 ms`、`p99` 为 `4.623 ms`，远低于 60 fps（`16.67 ms`）与 30 fps（`33.33 ms`）的帧间隔预算。
- `BoundedFrameQueue` 在队列满时丢弃最旧帧（推入 10 帧保留 3 帧，丢弃 7 帧），调用 `clear()` 后缓存立即归零（`0 B`）。
- 若 M2 将大分辨率（≥1080p 60fps）原始帧直接通过 JSON/Base64 经 Tauri IPC 传给 WebView，序列化与复制开销会显著放大；因此 M2 渲染链路优先采用独立二进制帧通道或原生窗口渲染，不经 JSON IPC 传帧。

## 4. 服务端容器与跨语言协议验证

- **Docker Compose 启动与健康检查（`./scripts/deploy/compose-smoke.sh`）**：
  - `signal` 与 `relay` 多阶段 Alpine 镜像构建成功，2.5s 内进入 `Healthy`。
  - `GET /healthz`、`GET /readyz`、`GET /info` 均返回 HTTP `200`。
- **协议漂移与 Rust ↔ Go 互通（`./scripts/protocol/check.sh` 与 `./scripts/protocol/interop.sh`）**：
  - 校验 9 个合法 `.pb` 样例和 5 个非法 `.pb` 样例（含未知版本 `v99`、空载荷、空 `device_id`、越权授予 `Control`、截断报文）。
  - 9 类 `novadesk.v1.Envelope` 消息通过标准输入/输出完成 Rust → Go 与 Go → Rust 双向实时编解码校验。

## 5. 平台验证状态矩阵（已验证 vs. 待目标机验证）

| 平台 / 能力 | M0 状态 | 说明 |
| --- | --- | --- |
| Linux `x86_64`（Fedora 45 / Wayland） | **已本地验证** | Rust 全工作区 `clippy`/`test`、Tauri 2 应用编译、前端 `vitest`/构建、`novadesk-linux-probe`、`novadesk-media-bench`、Compose 与 Go `-race` 全部通过 |
| Go 服务端（`signal` / `relay`） | **已本地验证** | 单元测试、`-race` 竞态检查、容器镜像构建与健康检查通过 |
| Windows `x86_64`（构建、采集、输入、安装包） | **待目标宿主机 / CI 验证** | 当前宿主机为 Linux，未在 Windows 上运行 `test-windows`、DXGI 采集与 MSI/NSIS 打包 |
| Linux GNOME / KDE Portal 授权恢复与撤权交互 | **待 M3 桌面实机交互验证** | M0 仅完成环境探测，ScreenCast / RemoteDesktop 交互会话与恢复令牌留待 M3 |
| Android `aarch64`（APK 构建、触控、软键盘、横竖屏） | **待 Android SDK / 真机验证** | 领域层与 Tauri 层已在编译期隔离（`can_host = false`），APK 构建与真机触控渲染留待 M0/M5 真机及 CI 环境 |

## 6. 初步性能门槛建议（用于 M2–M5 验收基线）

基于 M0 原型数据，暂定后续里程碑门槛（M2 端到端链路接通后复核调整）：

| 指标 | 720p 目标 | 1080p 目标 |
| --- | --- | --- |
| 主机侧单帧转换/入队耗时（p95） | ≤ 4 ms | ≤ 8 ms |
| 局域网中继端到端帧延迟（p95） | ≤ 80 ms | ≤ 100 ms |
| 稳定帧率 | ≥ 30 fps | ≥ 30 fps |
| 撤权或断开后残留输入/待发送帧 | 0 次输入、0 帧残留 | 0 次输入、0 帧残留 |
