# NovaDesk

**NovaDesk** 是一个可自托管的开源跨平台一对一远程桌面项目，客户端基于 **Rust + Tauri 2 + React 19** 构建，服务端基于 **Go** 实现，客户端、服务端与跨语言 Protobuf 契约均在同一单仓内协同维护。

**当前版本定位：`v0.1.0-Alpha.1` 抢先体验准备就绪** — 已完成 M0–M6 全里程碑研发、全平台包名规范化（`cn.luoqingciya.NovaDesk.<平台>`）、类 UU 远程双栏桌面与触控交互界面重构、端到端身份鉴权加密（Ed25519 + X25519 + ChaCha20-Poly1305）、局域网直连优先与受限网络中继自动回退、持久密钥运维、完整 E2E/CI 发布流水线与校验体系，待合并 `main` 并打上 `v0.1.0-Alpha.1` 标签发布后即可供实机下载体验。

## 核心特性与安全边界

- **强身份绑定与端到端加密**：
  - 设备使用本地 Ed25519 私钥签名注册质询（`HelloAck.challenge_nonce`），防止设备 ID 冒名顶替。
  - 会话通过短期单次签名中继凭证（`RelayGrant`）或局域网直连通道配对，双方完成临时 X25519 + Ed25519 双向握手后生成可核对的认证短码（SAS）与双向 ChaCha20-Poly1305 AEAD 密钥；TOFU 检测到对端公钥变化时立即硬阻断，绝不静默回退。
  - 中继服务仅验证绑定会话与角色的凭证并转发密文，不接触屏幕画面与输入明文。
- **最小权限与防卡键保护**：
  - 所有会话遵循一对一人工显式同意原则：被控端可拒绝、降级为 `ViewOnly`（仅查看）或在通话期间随时点击“撤权”。
  - 只读模式下阻断全部输入事件；降权、路径切换（直连 ↔ 中继）、切后台或断线均立即释放所有按下的键盘修饰键与鼠标按键。
- **中英文双语无缝切换（纯正简体中文 / 纯正英文）**：
  - 界面内所有导航、按钮、状态标签、弹窗及桌面托盘菜单均严格按所选语言完整本地化，绝不混杂中英文文案；支持偏好持久化与系统语言自动识别。
- **桌面端系统托盘常驻与最小化驻留**：
  - Windows 与 Linux 桌面端默认在系统托盘创建常驻图标，提供“显示主窗口 / 隐藏到托盘 / 退出”右键菜单（并随语言切换实时更新菜单文案）；支持“关闭窗口时驻留托盘”开关与显式退出控制。
- **Android 严格仅主控端与真实 APK 构建**：
  - Android 端编译期与服务端双重禁止作为被控端或共享屏幕；`AndroidManifest.xml` 仅申请 `INTERNET` 与 `ACCESS_NETWORK_STATE`，并通过 [build_android_apk.sh](scripts/release/build_android_apk.sh) 在发布流水线中输出已签名的 `.apk` 安装包。
- **在线 + 离线双模式生产级服务端部署**：
  - 支持在线部署（GHCR 预构建镜像 + 可选 Caddy 自动 HTTPS/WSS 或 Systemd 原生服务）与空气隔离离线部署（自带静态二进制 + Docker 离线镜像包 + `SHA256SUMS` 校验 + 无 Root 便携进程模式），配套 `novadesk-ctl` 运维工具。
- **类 UU 远程简洁工作台 UI**：
  - 采用清晰的左侧导航栏、常用设备快捷卡片、沉浸式暗色远程操作台以及自适应桌面与移动端响应布局。

## 平台支持与包名规范

| 平台 | 主控能力 | 被控能力 | 包名 / 产物标识 | 交付格式 |
| --- | --- | --- | --- | --- |
| **Windows** | 查看、多屏键鼠控制、缩放切换 | 屏幕采集、虚拟桌面 `SendInput` | `cn.luoqingciya.NovaDesk.windows` | NSIS (`.exe`)、MSI (`.msi`) |
| **Linux X11 / Wayland** | 查看、多屏键鼠控制、缩放切换 | X11（`X11InputBackend`）、Wayland Portal + 恢复令牌（GNOME/KDE） | `cn.luoqingciya.NovaDesk.linux` | Debian `.deb`、Fedora/RHEL `.rpm` |
| **Android** | 720p/1080p 解码、触控/手势映射、横竖屏与捏合缩放、软键盘 | **不支持**（编译期与协议层双重禁用） | `cn.luoqingciya.NovaDesk.android` | 已签名 `.apk` 安装包（`aarch64`） |
| **Go 服务端** | — | — | `signal` + `relay` 容器 / 静态二进制 | 在线镜像（GHCR + Caddy TLS）& 离线部署 `.tar.gz` 包 |

> 注：Tauri 基础配置文件 [tauri.conf.json](client/app/src-tauri/tauri.conf.json) 使用默认标识 `cn.luoqingciya.NovaDesk.client`，并分别通过 [tauri.windows.conf.json](client/app/src-tauri/tauri.windows.conf.json)、[tauri.linux.conf.json](client/app/src-tauri/tauri.linux.conf.json) 与 [tauri.android.conf.json](client/app/src-tauri/tauri.android.conf.json) 注入各平台包名。

## 系统架构

```mermaid
flowchart LR
    Controller["主控端（Windows / Linux / Android）"]
    Host["被控端（Windows / Linux）"]
    Signal["Go 信令服务 signal (/ws/v1)"]
    Relay["Go 中继服务 relay (/ws/relay/v1)"]

    Controller <-->|"1. Ed25519 认证注册 / Call / CandidateOffer / RelayGrant"| Signal
    Host <-->|"1. Ed25519 认证注册 / CallResponse / CandidateOffer / RelayGrant"| Signal
    Controller <-->|"2a. LAN 优先直连 TCP + NDK1 握手 + ChaCha20 密文"| Host
    Controller <-->|"2b. 受限网络回退: 签名凭证 + 仅密文转发"| Relay
    Relay <-->|"2b. 密文双向转发"| Host
```

### 目录结构

```text
NovaDesk/
├── client/
│   ├── Cargo.toml                   # Rust 工作区
│   ├── app/                         # React 19 + Vite UI 与 Tauri 2 入口
│   ├── crates/
│   │   ├── domain/                  # 设备身份、会话状态机、多屏缩放、连接路径
│   │   ├── application/             # 主控/被控用例编排与端口接口
│   │   ├── host/                    # 桌面被控控制器与防卡键释放
│   │   ├── protocol/                # Rust Protobuf 绑定、校验与互操作工具
│   │   ├── media/                   # 帧队列、zlib 视频包编解码与性能压测
│   │   ├── transport/               # 信令客户端、直连 TCP 竞速、中继回退、E2E 通道
│   │   ├── platform-windows/        # Windows SendInput 与虚拟桌面拓扑
│   │   └── platform-linux/          # Linux X11 输入与 Wayland Portal 恢复令牌管理
│   ├── plugins/platform-android/    # 纯 Rust 仅主控端触控/软键盘/生命周期/解码插件
│   └── packaging/android/           # 受限权限 AndroidManifest.xml
├── server/                          # Go 单模块（cmd/signal、cmd/relay、cmd/protointerop）
├── protocol/                        # 唯一来源 signaling.proto 与双向编解码固定样例
├── deploy/                          # 在线/离线服务端部署脚本、Systemd、Docker Compose 与运维 CLI
├── scripts/                         # 协议生成/检查、CI 选择器与清单审计、E2E、发版校验
├── tests/e2e/                       # 跨进程 E2E 测试说明文档
├── .github/workflows/               # PR Quick、PR Review、Main、Nightly、RC 与 Release 工作流
└── docs/                            # 架构、计划、运维手册与各阶段验收报告
```

## 快速体验指南（`v0.1.0-Alpha.1`）

### 1. 部署自托管 `signal` 与 `relay` 服务端（在线 / 离线）

- **在线部署（Docker + 可选自动 TLS 或 Systemd）**：

```bash
# 带自动 HTTPS/WSS 证书的 Docker 在线部署：
./deploy/online/install.sh --runtime docker --domain desk.example.com --tls auto --non-interactive

# 本地 Docker Compose 快速起服（开发/验证）：
./scripts/deploy/gen-keys.sh ./deploy/docker/keys
cp deploy/docker/.env.example deploy/docker/.env
docker compose -f deploy/docker/compose.yaml --env-file deploy/docker/.env up -d --build
```

- **离线部署（内网 / 断网环境）**：

```bash
# 联网机制作完整离线交付包（含静态 Go 二进制 + Docker 镜像包）：
./scripts/deploy/build-offline-bundle.sh --version v0.1.0-Alpha.1 --with-docker-images

# 离线服务器校验并部署（支持 --runtime docker | systemd | binary）：
tar -xzf novadesk-server-offline-v0.1.0-Alpha.1-linux-amd64.tar.gz
cd novadesk-server-offline-v0.1.0-Alpha.1-linux-amd64
sudo ./install-offline.sh --runtime docker --public-host <内网IP>
```

详细操作与 `novadesk-ctl` 日常管理命令请参见 [服务端部署指南（在线 + 离线）](deploy/README.md)、[Docker Compose 说明](deploy/docker/README.md) 与 [运维手册](docs/operations.md)。

### 2. 本地源码运行或构建桌面客户端

> 前置条件：Rust `stable`、Node.js `24`、`pnpm 11`；Linux 另需 GTK/WebKit2GTK 系统开发库（`libgtk-3-dev libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev pkg-config`）。

```bash
# 构建前端资源
cd client/app && pnpm install --frozen-lockfile && pnpm build

# 运行桌面客户端
cd .. && cargo run -p novadesk-app

# 如需打本地发行包（Linux deb/rpm 或 Windows exe/msi）：
cd app && pnpm dlx @tauri-apps/cli@^2 build
```

### 3. 校验下载产物与触发 `v0.1.0-Alpha.1` 发布

从 GitHub Release 下载桌面端安装包与 `SHA256SUMS.txt`、`release-manifest.json` 后可执行本地完整性校验：

```bash
sha256sum -c SHA256SUMS.txt
python3 scripts/release/verify_release.py \
  --manifest release-manifest.json \
  --checksums SHA256SUMS.txt \
  --artifacts-dir ./artifacts \
  --expected-version v0.1.0-Alpha.1
```

仓库维护者在 PR 合并进 `main` 后，可通过推送受保护标签触发 [Release 工作流](.github/workflows/release.yml) 自动构建并发布 `v0.1.0-Alpha.1` 预发布版本（含 Linux `.deb`/`.rpm`、Windows `.exe`/`.msi` 与摘要清单）：

```bash
git checkout main && git pull --ff-only origin main
git tag -a v0.1.0-Alpha.1 -m "NovaDesk v0.1.0-Alpha.1"
git push origin v0.1.0-Alpha.1
```

## 里程碑与文档索引

| 阶段 / 文档 | 内容摘要 |
| --- | --- |
| [目录结构与架构](docs/architecture.md) | 单仓分层约束、协议契约与会话安全流 |
| [首发开发计划](docs/roadmap.md) | 平台矩阵、M0–M6 验收门槛与发布策略 |
| [测试与发布流水线](docs/ci.md) | 变更范围选择器与分级 CI/CD 规范 |
| [M0 原型评测报告](docs/m0-prototype-report.md) | Linux x86_64 720p/1080p 基准数据与技术选型 |
| [ADR-0001 技术选型](docs/adr/0001-m0-tech-selection.md) | Tauri 2、Go、Protobuf、ChaCha20-Poly1305 选型决策 |
| [M1 信令与授权报告](docs/m1-signaling-report.md) | Ed25519 注册证明、呼叫撮合与跨进程 E2E |
| [M2 中继只读会话报告](docs/m2-relay-report.md) | 签名凭证配对、E2E 加密信道与 720p 压测数据 |
| [M3 桌面双向控制报告](docs/m3-desktop-control-report.md) | 多屏缩放映射、只读护栏、防卡键与 Wayland Portal |
| [M4 直连与回退报告](docs/m4-direct-fallback-report.md) | `CandidateOffer` 协商、TCP 直连竞速与自动回退 |
| [M5 Android 集成报告](docs/m5-android-integration-report.md) | 仅主控插件、触控/软键盘映射、清单权限零越界审计 |
| [M6 发布候选验收报告](docs/m6-release-candidate-report.md) | 重启指纹一致性、发布清单校验与待签署真机矩阵 |
| [运维、升级与故障排查手册](docs/operations.md) | 持久密钥、Compose 升级回滚、安装包核验与排障 |
| [端到端测试文档](tests/e2e/README.md) | 全部 6 组跨进程 Rust ↔ Go E2E 用例说明 |

## 本地开发与全量验证命令

```bash
# 1. CI 调度器、Android 清单权限、发布清单单测与文档链接校验
python3 -B -m unittest discover -s scripts/ci
python3 scripts/ci/check_android_manifest.py
python3 scripts/ci/check_docs.py

# 2. 协议漂移检查与 Rust <-> Go 双向互通验证
./scripts/protocol/check.sh
./scripts/protocol/interop.sh

# 3. Go 服务端检查与竞态测试
cd server && gofmt -l . && go vet ./... && go test -race ./...

# 4. 前端类型、Lint、单测与构建（须先于第 5 步执行以生成 dist/）
cd client/app && pnpm install && pnpm typecheck && pnpm lint && pnpm test && pnpm build

# 5. Rust 全工作区格式化、Clippy 与单元测试
cd client && cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace

# 6. 6 组跨进程 Rust <-> Go E2E 测试（信令 / 强制中继 / 双向控制 / 直连回退 / Android 主控 / 服务重启）
./scripts/e2e/signaling-e2e.sh
./scripts/e2e/relay-e2e.sh
./scripts/e2e/control-e2e.sh
./scripts/e2e/direct-e2e.sh
./scripts/e2e/android-e2e.sh
./scripts/e2e/restart-e2e.sh

# 7. Docker Compose 与离线服务端交付包全流程冒烟测试
./scripts/deploy/compose-smoke.sh
./scripts/deploy/offline-bundle-smoke.sh
```

## `v0.1.0-Alpha.1` 已知范围与限制

1. 首版采用单节点内存态维护在线租约与等待配对记录，服务端重启后客户端需重新发起注册。
2. 暂不包含 macOS 构建、文件传输、远程音频、剪贴板同步与无人值守访问。
3. 局域网直连基于 TCP 候选协商，暂不包含跨 NAT UDP/STUN/TURN 打洞穿透；无法直连时自动回退签名凭证中继。
4. 发布流水线自动构建并签名 `aarch64` 测试版 APK；后续将配置受保护正式签名密钥并持续完善物理多机（Windows ↔ Linux ↔ Android）真机兼容性验证。

许可证见 [AGPLv3](LICENSE)。
