# ADR-0001: NovaDesk M0 技术选型与工程基线

- 状态：已采纳（M0 阶段）
- 日期：2026-12-15
- 关联文档：[首发开发计划](../roadmap.md)、[目录结构与架构](../architecture.md)、[M0 原型评测报告](../m0-prototype-report.md)

## 1. 客户端 UI 与桌面/移动壳层

- **选型**：Tauri 2 + React 19 + TypeScript + Vite（包管理使用 `pnpm`）。
- **依据**：
  - 满足桌面端（Windows / Linux）和移动端主控（Android）共仓共 UI 的结构约束。
  - 前端与原生层通过受控的 Tauri Command/Event 边界通信，私钥、设备身份和媒体缓冲保留在原生 Rust 侧。
  - 原生 `<dialog>` 与 CSS `color-scheme: light dark` / `light-dark()` 配合降级规则可减少自定义覆盖层的可访问性与主题闪白问题。

## 2. 跨语言信令契约与校验

- **选型**：Protobuf v3（`protocol/novadesk/v1/signaling.proto` 作为唯一来源）。
  - Rust：`prost` + `prost-build` + `protoc-bin-vendored`（无需宿主机预装 `protoc`）。
  - Go：`google.golang.org/protobuf` + `protoc-gen-go@v1.36.6`。
- **依据**：
  - 通过 `scripts/protocol/gen.sh`、`scripts/protocol/check.sh` 与 `scripts/protocol/interop.sh` 实现零漂移校验、正反向固定样例验证和 Rust ↔ Go 实时管道互通。
  - 协议解码后在双端执行一致的语义校验（版本号 `protocol_version == 1`、非空 `message_id`、禁止 `AcceptViewOnly` 越权授予 `Control`、拒绝 Android 声明托管能力）。

## 3. Android 主控端编译期隔离

- **选型**：在 `novadesk-domain` 与 `novadesk-app` 中通过 `#[cfg(target_os = "android")]` 编译期强制 `can_host = false`，并结合服务端 `platform != "android"` 规则双重阻断入站控制请求。
- **依据**：首版 Android 仅作主控端，不编译、不注册被控能力，不引入录屏与无障碍服务权限。

## 4. 服务端与部署形态

- **选型**：Go 单模块双入口（`cmd/signal`、`cmd/relay`），多阶段 Alpine 容器镜像 + Docker Compose 部署。
- **依据**：`signal` 与 `relay` 在内部领域/应用层解耦，共享 `go.mod` 与构建缓存；容器内使用二进制 `-healthcheck` 参数自检，非 root 用户运行并启用只读根文件系统。

## 5. 后续里程碑（M1–M2）候选方案

以下组件在 M0 完成接口预留与吞吐基线验证，在 M1–M2 按实测替换占位实现：

- **视频编解码（M2 实测定型）**：优先评估 H.264 / VP8 / AV1 软硬编解码路径（Windows Media Foundation/DXGI、Linux PipeWire/VAAPI 与 x264/openh264 软件回退、Android MediaCodec 硬解）。
- **传输与加密（M1–M2）**：信令使用 TLS 保护的持久连接；端点间采用基于 X25519 / Noise 模式的端到端认证加密与认证短码核对，中继仅转发密文并校验单次绑定凭证；M4 再引入直连探测与中继回退。
- **桌面采集与输入（M3）**：Windows 采用 DXGI Desktop Duplication + SendInput；Linux X11 采用 XShm/XDamage + XTest；Linux Wayland 采用 `xdg-desktop-portal`（ScreenCast / RemoteDesktop）+ PipeWire 与恢复令牌管理。
