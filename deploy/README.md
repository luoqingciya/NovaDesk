# NovaDesk 服务端部署指南（在线 + 离线）

NovaDesk 服务端由 `signal`（设备注册租约与会话撮合）和 `relay`（签名凭证校验与加密数据中继）两个独立无状态服务组成。本文档对比所有**在线部署**与**离线部署**模式，并给出标准化运维操作指引。

## 部署模式对比与选型

| 模式 | 网络要求 | 权限要求 | 适用场景 | 入口命令 |
| --- | --- | --- | --- | --- |
| **在线 Docker（无 TLS）** | 需访问 GHCR | Docker | 前置已有 Nginx/SLB 反代或内测 | `deploy/online/install.sh --runtime docker` |
| **在线 Docker + 自动 TLS（推荐）** | 需访问 GHCR + 公网 80/443 | Docker + 域名 | 公网生产开箱启用 `https://` 与 `wss://` | `deploy/online/install.sh --runtime docker --tls auto --domain <fqdn>` |
| **在线 Systemd 原生服务** | 需访问 GitHub Release | Root + systemd | 无 Docker 的传统 Linux 云主机 | `deploy/online/install.sh --runtime systemd` |
| **离线 Docker（`pull_policy: never`）** | **完全断网** | Docker | 内网隔离环境容器化交付 | `./install-offline.sh --runtime docker` |
| **离线 Systemd 原生服务** | **完全断网** | Root + systemd | 内网裸机/虚拟机系统级托管 | `./install-offline.sh --runtime systemd` |
| **离线便携二进制模式** | **完全断网** | **无需 Root** | 受限账号或快速验证环境 | `./install-offline.sh --runtime binary` |

---

## 方式一：在线部署（有公网环境）

### 1. Docker 在线部署（推荐，支持 Caddy 自动 HTTPS/WSS）

```bash
# 不启用 TLS（暴露 :18081 与 :18082）：
./deploy/online/install.sh \
  --runtime docker \
  --public-host <你的服务器公网IP> \
  --version v0.1.0-Alpha.2 \
  --non-interactive

# 启用 Caddy 自动申请 Let's Encrypt HTTPS/WSS 证书（暴露 :80/:443）：
./deploy/online/install.sh \
  --runtime docker \
  --domain desk.example.com \
  --tls auto \
  --version v0.1.0-Alpha.2 \
  --non-interactive
```

如通过远程一键脚本安装：

```bash
curl -fsSL https://raw.githubusercontent.com/luoqingciya/NovaDesk/v0.1.0-Alpha.2/deploy/online/install.sh | \
  sudo bash -s -- --runtime docker --domain desk.example.com --tls auto
```

说明：
- 默认拉取 GHCR 预构建镜像（`ghcr.io/luoqingciya/novadesk/signal` 与 `ghcr.io/luoqingciya/novadesk/relay`）；若在本地源码仓库内构建，可追加 `--build-local`。
- 脚本会自动生成独立 Ed25519 密钥对（`0600` 私钥仅挂载至 `signal`，`0644` 公钥仅挂载至 `relay`），并运行 `novadesk-ctl doctor` 验证健康状态与双端指纹一致性。

### 2. Systemd 原生在线部署（无 Docker）

```bash
sudo ./deploy/online/install.sh \
  --runtime systemd \
  --public-host <你的服务器IP> \
  --version v0.1.0-Alpha.2
```

---

## 方式二：离线部署（内网 / 空气隔离 / 断网环境）

### 1. 准备离线部署包

可直接从 GitHub Release 下载 `NovaDesk-server-offline-<version>-linux-amd64.tar.gz`，或在联网机器自行构建（支持 `amd64` / `arm64`）：

```bash
# 包含静态 Go 二进制、Systemd 单元、Compose 离线清单与完整 Docker 镜像包：
./scripts/deploy/build-offline-bundle.sh \
  --version v0.1.0-Alpha.2 \
  --arch amd64 \
  --with-docker-images \
  --output-dir ./dist-server
```

脚本会在 `./dist-server` 下生成 `NovaDesk-server-offline-0.1.0-Alpha.2-linux-amd64.tar.gz` 及其 `.sha256` 校验文件。

### 2. 在目标离线服务器校验并部署

先将压缩包拷贝至内网服务器，核验 SHA-256（对照 Release `SHA256SUMS.txt` 或同目录 `.sha256` 文件）后解压：

```bash
tar -xzf NovaDesk-server-offline-0.1.0-Alpha.2-linux-amd64.tar.gz
cd NovaDesk-server-offline-0.1.0-Alpha.2-linux-amd64
```

随后按目标服务器环境任选一种离线模式（安装脚本会自动校验内部 `SHA256SUMS.txt`、生成独立密钥并执行 `doctor` 健康检查）：

- **离线 Docker 模式（加载本地镜像包，`pull_policy: never`）**：

```bash
sudo ./install-offline.sh --runtime docker --public-host 10.0.1.10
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
| `signal` | `18081` | HTTP / WS (`/ws/v1`, `/healthz`, `/readyz`, `/info`) | 设备注册与呼叫撮合 |
| `relay` | `18082` | HTTP / WS (`/ws/relay/v1`, `/healthz`, `/readyz`, `/info`) | 签名凭证校验与密文中继 |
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
