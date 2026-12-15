# NovaDesk

可自托管的跨平台远程桌面项目。客户端采用 Rust + Tauri 2，服务端采用 Go，二者与协议定义在同一个仓库维护。

**当前处于 M5 Android 集成阶段**：已完成纯 Rust 仅主控 `novadesk-platform-android` 插件（触控手势与横竖屏/捏合缩放映射、软键盘文本与粘滞修饰键、720p 视频帧解码、切后台全键释放与有界退避重连）、受限权限 `AndroidManifest.xml` 与 CI 自动审计脚本、Tauri/React 仅主控交互界面（隐藏共享入口、隐私保护日志），以及跨进程 Android 主控 E2E 测试。发布候选打包与长测将在 M6 推进。

## 文档索引

- [目录结构与架构](docs/architecture.md) — 模块职责、依赖方向与会话流程
- [首发开发计划](docs/roadmap.md) — 平台范围、里程碑和验收条件
- [测试与发布流水线](docs/ci.md) — CI 阶段检查、变更范围与发布条件
- [M0 原型评测报告](docs/m0-prototype-report.md) — Linux x86_64 基准、平台验证状态矩阵与初步门槛
- [M1 信令与授权报告](docs/m1-signaling-report.md) — Ed25519 注册鉴权、WebSocket 撮合与跨进程 E2E 测试
- [M2 中继只读会话报告](docs/m2-relay-report.md) — 签名中继凭证、E2E 加密通道与 720p 压测实测数据
- [M3 桌面双向控制报告](docs/m3-desktop-control-report.md) — 多屏缩放、只读切换、防卡键与 Wayland Portal 恢复令牌
- [M4 直连与回退报告](docs/m4-direct-fallback-report.md) — 候选地址协商、直连竞速、超时回退与路径状态展示
- [M5 Android 集成报告](docs/m5-android-integration-report.md) — 仅主控插件、触控与软键盘映射、权限审计与防卡键
- [ADR-0001 技术选型](docs/adr/0001-m0-tech-selection.md) — M0 技术选型与后续候选路径
- [服务端 Docker Compose 部署](deploy/docker/README.md) — `signal` 与 `relay` 容器运行说明

## 平台定位

首发 Windows 和 Linux（deb / rpm）支持主控与被控，Android 仅作主控端（编译期与服务端双重禁止被控与屏幕共享能力）。服务端使用 Docker 部署，macOS 留待后续版本。

## 本地开发与验证命令

```bash
# 1. CI 调度器单测、Android 清单权限审计与文档链接校验
python3 -B -m unittest discover -s scripts/ci
python3 scripts/ci/check_android_manifest.py
python3 scripts/ci/check_docs.py

# 2. 协议漂移检查与 Rust <-> Go 双向互通验证
./scripts/protocol/check.sh
./scripts/protocol/interop.sh

# 3. Go 服务端检查与竞态测试
cd server && gofmt -l . && go vet ./... && go test -race ./...

# 4. 前端类型、Lint、单测与构建
cd client/app && pnpm install && pnpm typecheck && pnpm lint && pnpm test && pnpm build

# 5. Rust 全工作区格式化、Clippy 与测试（需先完成第 4 步生成 dist/）
cd client && cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace

# 6. 跨进程 Rust <-> Go 信令、强制中继、双向控制、直连/回退与 Android 主控端到端测试
./scripts/e2e/signaling-e2e.sh
./scripts/e2e/relay-e2e.sh
./scripts/e2e/control-e2e.sh
./scripts/e2e/direct-e2e.sh
./scripts/e2e/android-e2e.sh

# 7. Docker Compose 容器构建与健康检查冒烟测试
./scripts/deploy/compose-smoke.sh
```

许可证见 [AGPLv3](LICENSE)。
