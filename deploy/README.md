# NovaDesk 服务端部署指南（在线 + 离线）

NovaDesk 服务端由 `signal`（设备注册租约、会话撮合与内置 RFC 5389 STUN 打洞探测）和 `relay`（签名凭证校验与加密数据中继）两个独立无状态服务组成。**在线部署与离线部署交付完全同源的 Go 服务端能力（含 IPv6、域名直连、`wss://` TLS、内置 UDP STUN 打洞辅助及 `novadesk-ctl` 运维工具）**，唯一区别在于是否能联网申请 Let's Encrypt 证书。

## 部署模式对比与功能对等性

| 模式 | 网络要求 | 权限要求 | 域名 / TLS / STUN 能力 | 入口命令 |
| --- | --- | --- | --- | --- |
| **在线 Docker（无 TLS）** | 需访问 GHCR | Docker | 支持 `--domain` / `--public-host` / `--stun-port 3478` | `deploy/online/install.sh --runtime docker` |
| **在线 Docker + 自动 TLS** | 需访问 GHCR + 公网 80/443 | Docker + 域名 | Caddy 自动签发 Let's Encrypt `wss://`（`/ws/v1` 与 `/ws/relay/v1`） | `deploy/online/install.sh --runtime docker --tls auto --domain <fqdn>` |
| **在线 Systemd / 自定义 TLS** | 需访问 GitHub Release | Root + systemd | 支持 `--domain`、`--tls custom --tls-cert --tls-key` 与内置 STUN | `deploy/online/install.sh --runtime systemd` |
| **离线 Docker（`pull_policy: never`）** | **完全断网** | Docker | 与在线等权，支持 `--domain`、`--tls custom`（自建/内网证书）、`--relay-public-url`、STUN | `./install-offline.sh --runtime docker` |
| **离线 Systemd 原生服务** | **完全断网** | Root + systemd | 与在线等权，支持 `--domain`、`--tls custom`、`--relay-public-url`、STUN | `./install-offline.sh --runtime systemd` |
| **离线便携二进制模式** | **完全断网** | **无需 Root** | 与在线等权，支持 `--domain`、`--tls custom`、`--relay-public-url`、STUN | `./install-offline.sh --runtime binary` |

> **说明**：纯断网环境下无法连接 Let's Encrypt CA 申请公网 ACME 证书（即在线独有 `--tls auto`）；若离线内网需要域名 `wss://` 加密，可使用 `--tls custom --tls-cert ... --tls-key ...` 或前置 Nginx/HAProxy 配合 `--relay-public-url wss://desk.internal/ws/relay/v1`，功能与在线完全对等。

---

## 方式一：在线部署（有公网环境）

### 1. Docker 在线部署（推荐，支持 Caddy 自动 HTTPS/WSS）

```bash
# 启用 Caddy 自动申请 Let's Encrypt HTTPS/WSS 证书（暴露 :80/:443 与 UDP :3478 STUN）：
./deploy/online/install.sh \
  --runtime docker \
  --domain desk.example.com \
  --tls auto \
  --version v0.1.0-Alpha.4 \
  --non-interactive

# 不启用 Caddy（暴露 :18081/:18082 TCP 与 :3478 UDP，可传入域名或公网 IPv4/IPv6）：
./deploy/online/install.sh \
  --runtime docker \
  --domain desk.example.com \
  --version v0.1.0-Alpha.4 \
  --non-interactive
```

如通过远程一键脚本安装：

```bash
curl -fsSL https://raw.githubusercontent.com/luoqingciya/NovaDesk/v0.1.0-Alpha.4/deploy/online/install.sh | \
  sudo bash -s -- --runtime docker --domain desk.example.com --tls auto
```

说明：
- 默认拉取 GHCR 预构建镜像（`ghcr.io/luoqingciya/novadesk/signal` 与 `ghcr.io/luoqingciya/novadesk/relay`）；若在本地源码仓库内构建，可追加 `--build-local`。
- 脚本会自动生成独立 Ed25519 密钥对（`0600` 私钥仅挂载至 `signal`，`0644` 公钥仅挂载至 `relay`），并运行 `novadesk-ctl doctor` 验证健康状态与双端指纹一致性。

### 2. Systemd 原生在线部署（无 Docker）

```bash
sudo ./deploy/online/install.sh \
  --runtime systemd \
  --domain desk.example.com \
  --tls custom --tls-cert /path/to/fullchain.pem --tls-key /path/to/privkey.pem \
  --version v0.1.0-Alpha.4
```

---

## 方式二：离线部署（内网 / 空气隔离 / 断网环境）

### 1. 准备离线部署包

可直接从 GitHub Release 下载 `NovaDesk-server-offline-<version>-linux-amd64.tar.gz`，或在联网机器自行构建（支持 `amd64` / `arm64`）：

```bash
# 包含静态 Go 二进制、Systemd 单元、Compose 离线清单与完整 Docker 镜像包：
./scripts/deploy/build-offline-bundle.sh \
  --version v0.1.0-Alpha.4 \
  --arch amd64 \
  --with-docker-images \
  --output-dir ./dist-server
```

脚本会在 `./dist-server` 下生成 `NovaDesk-server-offline-0.1.0-Alpha.4-linux-amd64.tar.gz` 及其 `.sha256` 校验文件。

### 2. 在目标离线服务器校验并部署

先将压缩包拷贝至内网服务器，核验 SHA-256（对照 Release `SHA256SUMS.txt` 或同目录 `.sha256` 文件）后解压：

```bash
tar -xzf NovaDesk-server-offline-0.1.0-Alpha.4-linux-amd64.tar.gz
cd NovaDesk-server-offline-0.1.0-Alpha.4-linux-amd64
```

随后按目标服务器环境任选一种离线模式（均支持 `--domain`、`--public-host`（含 IPv6）、`--tls custom` 与 `--relay-public-url`）：

- **离线 Docker 模式（加载本地镜像包，`pull_policy: never`）**：

```bash
sudo ./install-offline.sh --runtime docker --domain desk.internal
```

- **离线 Docker + 自备内网 TLS 证书（启用 `wss://`）**：

```bash
sudo ./install-offline.sh \
  --runtime docker \
  --domain desk.internal \
  --tls custom \
  --tls-cert /path/to/internal.crt \
  --tls-key /path/to/internal.key
```

- **离线 Systemd 模式（无 Docker，原生系统服务）**：

```bash
sudo ./install-offline.sh --runtime systemd --public-host 10.0.1.10
```

- **便携无 Root 进程模式（无需 Docker 与 Root 权限）**：

```bash
./install-offline.sh --runtime binary --install-dir ~/novadesk-srv --public-host 10.0.1.10
```

---

## 端口与防火墙要求

| 服务 | 默认端口 | 协议 | 用途 |
| --- | --- | --- | --- |
| `signal` | `18081` | HTTP/HTTPS · WS/WSS (`/ws/v1`, `/healthz`, `/readyz`, `/info`) | 设备注册与呼叫撮合 |
| `signal (STUN)` | `3478` | **UDP（IPv4 + IPv6）** | 客户端公网反射端点探测与 NAT 打洞辅助（可用 `--stun-port 0` 关闭） |
| `relay` | `18082` | HTTP/HTTPS · WS/WSS (`/ws/relay/v1`, `/healthz`, `/readyz`, `/info`) | 签名凭证校验与密文中继 |
| `caddy`（仅 `--tls auto`） | `80`, `443` | HTTPS / WSS | 自动 TLS 终止与反代路由 |

## `novadesk-ctl` 运维管理 CLI

安装完成后，可通过 `novadesk-ctl`（或指定 `--config <install.conf>`）管理生命周期：

```bash
novadesk-ctl status       # 查看服务运行状态
novadesk-ctl logs         # 查看日志（支持 logs signal / logs relay）
novadesk-ctl doctor       # 校验 /healthz、/readyz、/info 与双方 Ed25519 指纹一致
novadesk-ctl rotate-keys  # 备份旧密钥、生成新 Ed25519 密钥对并重启服务
novadesk-ctl restart      # 重启服务并自动校验健康与指纹
novadesk-ctl uninstall    # 停止并卸载服务（保留配置与密钥目录）
```

更多升级、回滚与排障流程见 [运维、升级与故障排查手册](../docs/operations.md) 与 [Docker Compose 配置说明](docker/README.md)。
