# NovaDesk

**NovaDesk** 是一个可自托管的开源跨平台一对一远程桌面项目，客户端基于 **Rust + Tauri 2 + React 19** 构建，服务端基于 **Go** 实现，客户端、服务端与跨语言 Protobuf 契约均在同一单仓内协同维护。

> **快速导航**：[核心特性](#核心特性与安全边界) · [平台矩阵与包名](#平台支持与包名规范) · [发行产物命名](#发行产物命名规范与镜像地址) · [服务端部署（在线/离线）](#1-部署自托管-signal-与-relay-服务端在线--离线) · [客户端体验](#2-本地源码运行或下载体验客户端) · [更新日志](CHANGELOG.md)

**当前主线**：已完成真实端到端远程桌面画面采集与键鼠控制、**IPv6 P2P 直连 + UDP NAT 打洞（内置 STUN）**、**域名 / 自定义 SSL 证书 `wss://` 连接**、中英文双语完整本地化、桌面系统托盘驻留、Android 已签名 APK 构建以及**功能对等的在线 / 离线双模式**服务端生产部署套件。

## 核心特性与安全边界

- **强身份绑定与端到端加密**：
  - 设备使用本地 Ed25519 私钥签名注册质询（`HelloAck.challenge_nonce`），防止设备 ID 冒名顶替。
  - 会话通过短期单次签名中继凭证（`RelayGrant`）或局域网直连通道配对，双方完成临时 X25519 + Ed25519 双向握手后生成可核对的认证短码（SAS）与双向 ChaCha20-Poly1305 AEAD 密钥；TOFU 检测到对端公钥变化时立即硬阻断，绝不静默回退。
  - 中继服务仅验证绑定会话与角色的凭证并转发密文，不接触屏幕画面与输入明文。
- **最小权限与防卡键保护**：
  - 所有会话遵循一对一人工显式同意原则：被控端可拒绝、降级为 `ViewOnly`（仅查看）或在通话期间随时点击“撤权”。
  - 只读模式下阻断全部输入事件；降权、路径切换（直连 ↔ 中继）、切后台或断线均立即释放所有按下的键盘修饰键与鼠标按键。
- **中英文双语无缝切换（纯正简体中文 / 纯正英文）**：
  - 界面内所有导航、按钮、状态指标、弹窗及桌面托盘菜单均严格按所选语言完整本地化，绝不混杂中英文文案；支持偏好持久化与系统语言自动识别。
- **桌面端系统托盘驻留**：
  - Windows 与 Linux 桌面端默认在系统托盘创建常驻图标，提供“显示主窗口 / 隐藏到托盘 / 退出”右键菜单（随界面语言实时更新），并支持“关闭窗口时驻留托盘”开关。
- **Android 严格仅主控端与已签名 APK 构建**：
  - Android 端编译期与服务端双重禁止作为被控端或共享屏幕；`AndroidManifest.xml` 仅申请 `INTERNET` 与 `ACCESS_NETWORK_STATE`，并通过 [build_android_apk.sh](scripts/release/build_android_apk.sh) 在发布流水线中输出已签名的 `arm64` APK。
- **IPv6 P2P 直连、UDP NAT 打洞与无感中继回落**：
  - 支持双栈 IPv6 Global Unicast / LAN TCP 直连竞速，并内置基于 RFC 5389（`signal` UDP `:3478`）+ 公共 STUN 的对称 UDP NAT 打洞与 SACK 可靠有序分片传输；仅在对称型 NAT 或严格防火墙阻断时无缝切换至加密中继。
- **支持域名、反代与自有 SSL 证书（`ws://` / `wss://`）**：
  - 客户端设置页直接输入裸域名（如 `desk.example.com`）即可自动规范化为 `wss://desk.example.com/ws/v1`，服务端同时支持 Caddy 自动免费证书、Nginx/1Panel 前置反代与 `--tls custom` 原生挂载自有 PEM 证书。
- **在线 + 离线全功能对等服务端部署**：
  - 支持在线部署（GHCR 预构建镜像 + 可选 Caddy 自动 HTTPS/WSS 或 Systemd 原生服务）与空气隔离离线部署（自带静态二进制 + Docker 离线镜像包 + `SHA256SUMS` 校验 + 无 Root 便携进程模式），两者共享相同的域名、自定义 SSL、STUN 与 `novadesk-ctl` 运维能力。

## 平台支持与包名规范

| 平台 | 主控能力 | 被控能力 | 包名 / 产物标识 | 交付格式 |
| --- | --- | --- | --- | --- |
| **Windows (`x64`)** | 查看、多屏键鼠控制、缩放切换 | 屏幕采集、虚拟桌面 `SendInput` | `cn.luoqingciya.NovaDesk.windows` | NSIS (`.exe`)、MSI (`.msi`) |
| **Linux (`amd64`)** | 查看、多屏键鼠控制、缩放切换 | X11（`X11InputBackend`）、Wayland Portal + 恢复令牌（GNOME/KDE） | `cn.luoqingciya.NovaDesk.linux` | Debian `.deb`、Fedora/RHEL `.rpm` |
| **Android (`arm64`)** | 720p/1080p 解码、触控/手势映射、横竖屏与捏合缩放、软键盘 | **不支持**（编译期与协议层双重禁用） | `cn.luoqingciya.NovaDesk.android` | 已签名 `.apk` |
| **Go 服务端** | — | — | `ghcr.io/luoqingciya/novadesk/{signal,relay}` | GHCR 镜像 & 离线 `.tar.gz` 部署包 |

> 注：Tauri 基础配置文件 [tauri.conf.json](client/app/src-tauri/tauri.conf.json) 使用默认标识 `cn.luoqingciya.NovaDesk.client`，并分别通过 [tauri.windows.conf.json](client/app/src-tauri/tauri.windows.conf.json)、[tauri.linux.conf.json](client/app/src-tauri/tauri.linux.conf.json) 与 [tauri.android.conf.json](client/app/src-tauri/tauri.android.conf.json) 注入各平台包名。

## 发行产物命名规范与镜像地址

自后续版本起，GitHub Release 与 GHCR 产物统一采用如下命名（其中 `<version>` 为去掉前缀 `v` 的 SemVer 版本号，例如 `0.1.0-Alpha.2`）：

| 平台 / 组件 | 标准产物文件名 / 镜像地址 | 校验说明 |
| --- | --- | --- |
| **Linux DEB** | `NovaDesk-<version>-linux-amd64.deb` | 见 `SHA256SUMS.txt` |
| **Linux RPM** | `NovaDesk-<version>-linux-amd64.rpm` | 见 `SHA256SUMS.txt` |
| **Windows 安装器 (NSIS)** | `NovaDesk-<version>-windows-x64-setup.exe` | 见 `SHA256SUMS.txt` |
| **Windows 安装器 (MSI)** | `NovaDesk-<version>-windows-x64.msi` | 产品版本号遵循 Windows 数值段规范 |
| **Android APK** | `NovaDesk-<version>-android-arm64.apk` | 已签名，支持直接实机安装 |
| **服务端离线交付包** | `NovaDesk-server-offline-<version>-linux-amd64.tar.gz` | 含静态二进制 + Docker 镜像 + 安装器 |
| **服务端容器镜像 (GHCR)** | `ghcr.io/luoqingciya/novadesk/signal:v<version>`<br>`ghcr.io/luoqingciya/novadesk/relay:v<version>` | Digest 记录于 `release-manifest.json` |

## 系统架构

```mermaid
flowchart LR
    Controller["主控端（Windows / Linux / Android）"]
    Host["被控端（Windows / Linux）"]
    Signal["Go 信令 + STUN 服务 signal (/ws/v1, UDP :3478)"]
    Relay["Go 中继服务 relay (/ws/relay/v1)"]

    Controller <-->|"1. Ed25519 注册 / 呼叫 / 双向 CandidateOffer / STUN"| Signal
    Host <-->|"1. Ed25519 注册 / 应答 / 双向 CandidateOffer / STUN"| Signal
    Controller <-->|"2a. IPv6 P2P / LAN TCP / UDP NAT 打洞直连 + ChaCha20 密文"| Host
    Controller <-->|"2b. 对称 NAT 回落: 签名凭证 + 仅密文转发"| Relay
    Relay <-->|"2b. 密文双向转发"| Host
```

### 目录结构

```text
NovaDesk/
├── client/
│   ├── Cargo.toml                   # Rust 工作区
│   ├── app/                         # React 19 + Vite UI 与 Tauri 2 入口（含双语 i18n、托盘与图标）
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
├── scripts/                         # 协议生成/检查、CI 选择器、Android/离线构建与发版校验
├── tests/e2e/                       # 跨进程 E2E 测试说明文档
├── .github/workflows/               # PR Quick、PR Review、Main、Nightly、RC 与 Release 工作流
├── CHANGELOG.md                     # 版本更新日志
└── docs/                            # 架构、计划、运维手册与各阶段验收报告
```

## 快速体验指南

### 1. 部署自托管 `signal` 与 `relay` 服务端（在线 / 离线）

- **在线部署（支持 Caddy 自动免费 SSL / 自有证书 `--tls custom` / Systemd）**：

```bash
# 方式 A：绑定公网域名 + Caddy 自动申请 HTTPS/WSS 证书（暴露 :80/:443 与 :3478/udp）：
./deploy/online/install.sh \
  --runtime docker \
  --domain desk.example.com \
  --tls auto \
  --version v0.1.0-Alpha.11 \
  --non-interactive

# 方式 B：直接传入自己的 SSL 证书（阿里云/腾讯云/Let's Encrypt fullchain.pem + privkey.pem）：
./deploy/online/install.sh \
  --runtime docker \
  --domain desk.example.com \
  --tls custom \
  --tls-cert /path/to/fullchain.pem \
  --tls-key /path/to/privkey.pem \
  --version v0.1.0-Alpha.11 \
  --non-interactive

# 方式 C：本地源码 Compose 快速验证（开发/测试）：
./scripts/deploy/gen-keys.sh ./deploy/docker/keys
cp deploy/docker/.env.example deploy/docker/.env
docker compose -f deploy/docker/compose.yaml --env-file deploy/docker/.env up -d --build
```

- **离线部署（内网 / 断网环境，与在线功能完全对等）**：

```bash
# 联网机打包完整离线包（或从 GitHub Release 下载 NovaDesk-server-offline-<version>-linux-amd64.tar.gz）：
./scripts/deploy/build-offline-bundle.sh --version v0.1.0-Alpha.11 --with-docker-images

# 离线服务器解压并一键安装（支持 --runtime docker | systemd | binary，支持 --domain 与 --tls custom）：
tar -xzf NovaDesk-server-offline-0.1.0-Alpha.11-linux-amd64.tar.gz
cd NovaDesk-server-offline-0.1.0-Alpha.11-linux-amd64
sudo ./install-offline.sh --runtime docker --public-host <内网IP或域名>
```

包含**防火墙放行、Nginx/1Panel 反代配置、自有 SSL 证书挂载、IPv6/STUN 验证与客户端连接速查表**的完整教程请见 [服务端部署完整指南（在线 + 离线）](deploy/README.md)、[Docker Compose 说明](deploy/docker/README.md) 与 [运维手册](docs/operations.md)。

### 2. 本地源码运行或下载体验客户端

> 前置条件：Rust `stable`、Node.js `24`、`pnpm 11`；Linux 另需 GTK/WebKit2GTK 系统开发库（`libgtk-3-dev libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev pkg-config`）。

```bash
# 构建前端资源
cd client/app && pnpm install --frozen-lockfile && pnpm build

# 运行桌面客户端
cd .. && cargo run -p novadesk-app

# 如需打本地发行包（Linux deb/rpm 或 Windows exe/msi）：
cd app && pnpm dlx @tauri-apps/cli@^2 build
```

本地构建可选在线服务需要 Go 1.24 或更高版本和 Python 3.10 或更高版本。在仓库根目录执行以下命令，可将服务工具一起打入 Linux 安装包。Windows 正式版和候选版流水线通过同一脚本生成 NSIS 和 MSI 的资源配置。

```bash
python3 scripts/release/presence.py --tauri linux
cd client/app
pnpm dlx @tauri-apps/cli@^2 build --bundles deb,rpm --config src-tauri/gen/presence-linux.json
```

桌面安装包不会自动启用在线服务。已有实例请按照[安装、升级和故障恢复说明](docs/presence.md)单独升级。

#### 快速连接和设备管理

- 在「我的设备」中选择「远程控制」或「仅查看」。按回车和点击连接按钮都会使用当前模式，常用设备的快捷连接也会沿用该模式。
- 对方可点击「复制识别码和密码」。把整段内容粘贴到识别码输入框后，客户端会分别填入识别码和一次性密码，核对后再发起请求。
- 「最近连接」按时间列出最近 32 台成功连接过的远端设备。点击星标并保存即可加入「常用设备」。两份列表可以独立移除，连接记录不保存访问密码。
- 桌面远控窗口顶部显示设备名、当前屏幕和连接时长。点击信号图标可切换性能浮窗。打开「控制中心」可调节画质和缩放、发送快捷键、核对校验码或结束会话。点击图钉后，操作远程画面时面板会保持展开。关闭桌面窗口会保留连接，可从主窗口重新打开。

#### 切换屏幕与共享系统声音

- 双方升级后，Windows 和 Linux X11 被控端会在连接时报告屏幕布局。控制端打开「控制中心 → 显示器」，可选「全部屏幕」或单个屏幕。切换会释放按键和鼠标按钮，点击和触摸按所选屏幕定位。调整布局后请重连。
- 单屏查看在控制端裁剪，网络仍传输完整虚拟桌面，其他屏幕内容仍会发给对方。Wayland 仅显示系统授权的画面。只有一个可用画面时隐藏切换选项。
- 桌面控制端点击远控窗口顶部的声音图标发起请求。被控端在 NovaDesk 主窗口点「允许共享」或「拒绝」。等待期间 NovaDesk 暂停接收远程键鼠输入，30 秒未确认自动取消。无人值守连接也需要本次确认。此提示位于共享桌面内，无法验证点击者的身份。
- 声音默认关闭。开启后共享默认播放设备上的全部声音，包括其他应用和通知。任一端可随时停止，关闭查看窗口或结束会话也会停止。不会改用麦克风。
- Windows 使用 WASAPI 回环，当前支持 8–96 kHz 浮点输出。Linux 需要 PulseAudio 或 PipeWire 的 PulseAudio 兼容服务及 `parec`（Debian / Ubuntu 的 `pulseaudio-utils`）。音频通过现有加密连接传输，采用单声道 PCM16，每帧 20 毫秒，48 kHz 时约占 768 kbit/s，未计协议开销。

#### 手动传输剪贴板文本和文件

Windows 和 Linux 的主控端及被控端均可发起传输。两端都需升级到支持传输的桌面版本，并处于可控制会话中。使用「会话 → 剪贴板与文件」，主控端也可在远程窗口控制中心操作。只读会话、Android 和未实现传输功能的旧版对端不支持传输。

- 点击「粘贴」或手动输入，检查文本后点击「发送文本」。每次限 64 KiB 的 UTF-8 纯文本。接收后需手动点击「复制到剪贴板」。若系统不允许应用读写剪贴板，可在文本框中手动粘贴或选中复制。
- 点击「选择并发送文件」。新版桌面端每批最多 16 个文件，单个文件最大 512 MiB，整批合计不超过 1 GiB。只支持非空普通文件。如对端只支持上一版的单文件传输，界面会显示 8 MiB 上限。Linux 需要可用的文件选择器门户。
- 发送端先将所选文件复制到临时文件并计算 SHA-256，随后依次发出请求。接收端确认后才发送文件内容。每个文件接收完成并通过校验后，选择「另存为」或「清除」，再处理下一项。已有文件不会被覆盖。请为发送端的整批快照、接收端的临时文件和保存副本预留空间。
- 「清空待发送队列」保留当前传输。拒收、取消传输、校验失败或两分钟无进度会停止当前批次。已保存的文件和已复制到系统剪贴板的内容不受影响。
- **断线续传**适用于双方均支持新版传输的会话。若传输因连接中断而停止，接收端会临时保留最近一个未完成文件的已接收部分，最多 10 分钟。保持接收端应用运行，重新建立可控制会话，发送方重新选择原文件。设备识别码、公钥、文件名、大小和内容摘要一致时，接收端会显示已收大小，点击「继续接收」才恢复。其他情况从头开始。未发送的队列不会跨会话恢复。主动取消、撤销控制或退出接收端应用后无法续传。
- 「本次会话传输记录」在本机内存中保留最近 20 条结果，仅含时间、方向、文件名或纯文本标记、大小和结果。点击「清空记录」可删除，结束会话时自动清空。
- 传输使用既有端到端加密连接，信令服务器无需升级。程序不会在后台监听剪贴板，也不会自动打开收到的文件。被控桌面上的按钮可被获准控制该桌面的人操作，接收按钮无法独立核验本机操作者的身份。仅向可信设备授予控制权限。

#### 桌面无人值守访问

Windows 和 Linux 被控端默认关闭无人值守。升级旧配置后也需要重新选择是否开启。关闭时，密码验证通过后仍需本机确认。

1. 在被控端打开「服务器与设置」→「安全」，设置长期访问密码，开启「无人值守访问」。如需键鼠控制，另行勾选「允许无人值守远程控制」，然后点击「保存安全策略」。默认自动接听只允许查看。
2. 在控制端输入设备识别码和长期密码连接。已启用的一次性密码也可自动接听，验证成功后立即轮换。未提供密码且没有信任授权时仍需人工确认。
3. 如需免密访问，先成功连接一次，核对控制端设备识别码及公钥指纹，再在被控端勾选对应设备并保存。勾选「仅允许密码连接」后，信任设备也需输入密码。收藏设备不会自动授予信任。
4. 取消勾选设备并保存可撤销免密授权。关闭无人值守并保存可停止后续自动接听。要断开已有连接，请选择「结束会话」。
5. 可在「常规」中开启「登录系统后自动启动 NovaDesk」和「关闭窗口时驻留托盘」。自启在用户登录桌面后生效，退出程序后无法接听。Wayland 仍受系统屏幕共享和输入权限限制，首次连接或恢复令牌失效时可能需要本机确认。

#### 锁屏和切换用户

桌面被控端使用 [Windows 会话状态](https://learn.microsoft.com/en-us/windows/win32/api/wtsapi32/ns-wtsapi32-wtsinfoex_level1_w) 或 [Linux logind](https://www.freedesktop.org/software/systemd/man/latest/org.freedesktop.login1.html) 检查当前桌面。收到呼叫时检查一次，等待确认或共享期间约每 750 毫秒检查一次。

- 检测到锁屏或当前用户会话不再活跃时，拒绝来电，停止正在进行的共享，释放按下的键鼠。解锁或切回原用户后需要重新发起连接。
- 收到呼叫时无法读取会话状态，改为本机人工确认。已监测到活动桌面后丢失状态会停止共享。Linux 的锁屏提示由桌面环境提供，短暂状态变化或未上报的锁屏可能无法检测。
- 检测到桌面不可用时，控制端可选择系统远程登录。NovaDesk 不会自动尝试系统登录，也不会把已有控制权限转给新用户。

#### 登录前保持设备识别码在线

可选的 [NovaDesk 在线服务](docs/presence.md) 支持 Windows 服务和 Linux systemd。升级信令服务器、安装在线服务并开启无人值守后，启动桌面客户端之前呼叫原识别码可收到「设备在线，桌面尚未就绪」。桌面客户端上线后自动接管。选择「等待桌面就绪」可在 5 分钟内为已核验且允许免密访问的设备自动重连一次，无需 RDP。服务仅维护在线状态，暂不支持识别码控制系统登录界面。

#### 重启后或锁屏时使用系统远程登录

桌面版可调用操作系统的远程桌面服务（RDP）。服务在被控端由系统管理，控制端无需登录 NovaDesk 信令服务器。需要能通过可信局域网或 VPN 访问被控端。请勿将 RDP 端口直接暴露到公网。

1. 在被控端的「服务器与设置 → 安全 → 系统远程登录」查看本机服务状态，点击「打开系统设置」。仅检查状态不会启用服务。状态反映本机服务配置及运行情况，无法确认网络、防火墙或账号权限。
2. Windows 专业版、企业版、教育版及 Windows Server 可在[系统远程桌面设置](https://learn.microsoft.com/windows-server/remote/remote-desktop-services/remotepc/remote-desktop-allow-access)启用远程桌面并选择允许访问的用户。保留网络级别身份验证。Windows 家庭版仅支持作为控制端。
3. GNOME 在「系统 → 远程桌面 → [远程登录](https://help.ubuntu.com/stable/ubuntu-help/remote-login.html.en)」中解锁设置并配置凭据。选择系统级远程登录，记录界面显示的地址和端口。桌面共享是另一个选项，依赖现有用户会话。其他 Linux 桌面可使用已有的兼容 RDP 服务，应用仅检测 GNOME 系统服务。
4. 在控制端展开「我的设备 → 系统远程登录（RDP）」，填写主机名或 IP 地址及端口（默认 3389）。Windows 使用系统远程桌面客户端，Linux 使用 GNOME 连接或 Remmina。在客户端中核对主机身份并登录。NovaDesk 不收集系统密码。
5. 如希望下次免填地址，在「我的设备」先输入对方识别码，或在「桌面尚未就绪」的呼叫结果页展开系统远程登录。填写地址并勾选「启动时在本机记住此设备的地址和端口」。系统客户端启动后，本机按服务器地址、本机指纹和对方识别码记录地址及端口。请核对实际目标再连接。要删除记录，请选中同一识别码并点击「忘记地址」。
6. 要让 NovaDesk 在登录桌面后重新上线，提前启用「登录系统后自动启动 NovaDesk」。之前的 NovaDesk 会话不会自动续接。远程登录可能新建会话或锁定本地控制台，是否能接续原锁屏桌面由系统决定。

**两套访问权限彼此独立。** 系统远程登录不经过 NovaDesk 中继，不支持通过设备识别码登录，NovaDesk 的信任列表、仅查看限制和结束会话按钮均不管理 RDP。如需停止系统远程访问，请断开系统客户端并在被控端系统设置中关闭远程登录。

#### Android 连接与返回

1. 打开「远程协助」，输入伙伴的设备 ID。需要密码时一并填写，选择远程控制或仅查看后发起连接。也可以从「我的设备」选择收藏或最近连接的设备。
2. 连接成功后自动进入应用内全屏窗口。轻点执行左键，长按后松开执行右键，单指拖动，双指缩放或平移。仅查看时仍可缩放和平移。横屏右侧的「切换窗口」会向远端发送 Alt+Tab。
3. 返回键优先关闭面板或输入栏。在远控画面返回会收起窗口并保留连接。点「返回远控」或在设备详情中点「进入桌面」即可继续。只有当前已连接设备显示在线标识，收起时的预览图在会话结束后清除。
4. 要断开连接，打开「控制中心」（横屏点「操作」），选择「结束会话」并确认。切换语言和查看运行日志可进入「我的」。

#### 低延迟模式

连接后打开「控制中心」，在「画质与帧率预设」中选择「低延迟」。新版本两端会协商最高 1280 像素宽、60 FPS 的视频流。实际帧率取决于桌面变化、采集速度、编解码和网络。静止画面会跳过重复帧。老版本对端沿用 JPEG，无法协商时以被控端设置为准。

- 被控端可选安装带硬件编码器的 FFmpeg，确保启动 NovaDesk 的环境能找到 `ffmpeg`。Linux 依次尝试 VA-API（`/dev/dri/renderD128`）、NVENC 和 QSV，Windows 依次尝试 NVENC、QSV 和 AMF。安装包未内置 FFmpeg。控制端通过 WebCodecs 优先请求硬件解码，系统也可能选择软件解码。编码器不可用、解码不支持或解码失败时自动使用 JPEG。
- 使用可独立解码的 H.264 帧，便于丢弃过时画面。高运动场景下带宽需求可能较大。每 500 毫秒探测一次加密链路，拥塞时分档降低码率、帧率和分辨率。连续 6 次探测良好后恢复一档。
- 点击「性能浮窗」查看编码格式、实际与目标帧率、码率、往返延迟和分段耗时。传输及采集到绘制的延迟根据两端时钟偏差估算，路径不对称会影响精度。绘制计时止于画布提交，未计入显示器刷新。Wayland 从读取到完整的 PipeWire 管线输出帧开始计时。

在有可用 GPU 的被控端，可进入 `client` 目录执行 `cargo test -p novadesk-app --lib gpu_encodes_independent_frames -- --ignored`，单独验证硬件编码器。

### 3. 校验下载产物与触发正式预发布

从 GitHub Release 下载桌面端/Android/服务端安装包与 `SHA256SUMS.txt`、`release-manifest.json` 后可执行本地完整性校验：

```bash
sha256sum -c SHA256SUMS.txt
python3 scripts/release/verify_release.py \
  --manifest release-manifest.json \
  --checksums SHA256SUMS.txt \
  --artifacts-dir ./artifacts \
  --expected-version v0.1.0-Alpha.11
```

仓库维护者可通过以下**任意一种方式**触发 [Release 工作流](.github/workflows/release.yml)（自动校验产物、从 [CHANGELOG.md](CHANGELOG.md) 提取更新说明并发布全平台安装器、`SHA256SUMS.txt` 与 GHCR 镜像）：

1. **方式一：合并发版 PR 自动发版（推荐）**
   - 创建专门的发版 PR（更新 `CHANGELOG.md` 新增 `## [v<version>] - YYYY-MM-DD` 章节并将 `[未发布]` 内容归档其中）；
   - 将该 PR 分支命名为 `release/v<version>`（例如 `release/v0.1.0-Alpha.11`），**或**为 PR 打上 `release` 标签；
   - PR 合并前会自动运行 `validate-release-pr` 校验分支版本号与 `CHANGELOG.md` 一致且不重复；合入 `main` 后由 [release-on-pr.yml](.github/workflows/release-on-pr.yml) 自动创建并推送 Tag，随即触发全平台构建与 GitHub Release 发布。

2. **方式二：手动推送受保护版本标签（兜底方式）**

```bash
git checkout main && git pull --ff-only git@github.com:luoqingciya/NovaDesk.git main
git tag -a v0.1.0-Alpha.11 -m "NovaDesk v0.1.0-Alpha.11"
git push git@github.com:luoqingciya/NovaDesk.git refs/tags/v0.1.0-Alpha.11
```

## 文档与验收报告索引

| 阶段 / 文档 | 内容摘要 |
| --- | --- |
| [更新日志 (CHANGELOG)](CHANGELOG.md) | 各版本功能增量、修复记录与产物变更历史 |
| [服务端部署指南（在线 + 离线）](deploy/README.md) | 6 种部署模式对比、在线 TLS、离线包制作与 `novadesk-ctl` 运维 |
| [Docker Compose 说明](deploy/docker/README.md) | 本地开发、`prod`、`tls` 与 `offline` 四套 Compose 清单说明 |
| [运维、升级与故障排查手册](docs/operations.md) | 持久密钥、升级回滚、安装包校验与常见问题排查 |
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
| [端到端测试文档](tests/e2e/README.md) | 全部 6 组跨进程 Rust ↔ Go E2E 用例说明 |

## 本地开发与全量验证命令

```bash
# 1. CI 调度器、Android 清单权限、发布清单单测与文档链接校验
python3 -B -m unittest discover -s scripts/ci
python3 scripts/ci/check_android_manifest.py
python3 scripts/ci/check_docs.py
node --test scripts/release/msi_version.test.mjs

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

## 当前已知范围与限制

1. 首版采用单节点内存态维护在线租约与等待配对记录，服务端重启后客户端会自动重新注册；断网前保存的 TOFU 对端身份不会丢失。
2. 暂不包含 macOS 构建、剪贴板自动同步与通过 NovaDesk 设备识别码控制系统登录界面。
3. 严苛对称型 NAT（Symmetric NAT）或完全阻断 UDP 的企业防火墙环境会按安全策略自动切换至签名凭证加密中继。
4. 客户端 `wss://` 默认校验证书链与公共根证书库（`webpki-roots`），请勿使用自签名叶子证书直接暴露 `wss://`（公信 CA 签发的 `fullchain.pem` 均可正常连接）。
5. 真机长时间多网络切换与各厂商桌面 Wayland Portal 兼容性仍在随 Alpha 版本持续验证中。

许可证见 [AGPLv3](LICENSE)。
