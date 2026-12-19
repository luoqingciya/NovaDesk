# NovaDesk 服务端部署完整指南（在线 + 离线 / 域名 / 自定义 SSL / NAT 打洞）

NovaDesk 服务端由两个独立 Go 微服务组成：
- **`signal`**：设备身份租约注册（`/ws/v1`）、会话呼叫撮合、Relay 凭证签发、内置双栈 RFC 5389 STUN 服务（默认 `UDP :3478`）与健康检查（`/healthz`、`/readyz`、`/info`）。
- **`relay`**：Ed25519 凭证校验与端到端加密流量中继转发（`/ws/relay/v1`）。

**在线部署与离线部署交付完全同源的服务端程序与能力**，均支持域名直连、IPv6 双栈、`wss://` TLS 加密、内置 UDP STUN 打洞辅助以及 `novadesk-ctl` 全套运维指令。

---

## 目录

1. [前置准备与端口放行矩阵](#1-前置准备与端口放行矩阵)
2. [在线部署与离线部署能力对照表](#2-在线部署与离线部署能力对照表)
3. [场景一：公网域名 + 自动免费 SSL（Docker + Caddy，443 端口）](#3-场景一公网域名--自动免费-ssldocker--caddy443-端口)
4. [场景二：使用自己的 SSL 证书（`--tls custom`，免额外反代）](#4-场景二使用自己的-ssl-证书--tls-custom免额外反代)
5. [场景三：挂载到已有 Nginx / 1Panel / OpenResty / Caddy 反代后面](#5-场景三挂载到已有-nginx--1panel--openresty--caddy-反代后面)
6. [场景四：内网 / 断网环境空气隔离离线部署](#6-场景四内网--断网环境空气隔离离线部署)
7. [IPv6 P2P 与 UDP NAT 打洞专项说明](#7-ipv6-p2p-与-udp-nat-打洞专项说明)
8. [客户端连接地址填写速查表](#8-客户端连接地址填写速查表)
9. [SSL 证书信任规范（必读）](#9-ssl-证书信任规范必读)
10. [日常运维、密钥轮换与卸载](#10-日常运维密钥轮换与卸载)

---

## 1. 前置准备与端口放行矩阵

### 服务器建议配置
- **系统**：Linux x86_64 (`amd64`) 或 ARM64 (`arm64`)，推荐 Debian 12+ / Ubuntu 22.04+ / Rocky Linux 9+
- **资源**：1 vCPU、512 MiB RAM 即可稳定运行（`signal` + `relay` 内存占用极低，CPU 主要在客户端采集与编解码端）
- **运行时二选一**：
  - **Docker 模式（推荐）**：Docker Engine 24+ 与 `docker compose` v2
  - **Systemd / 二进制模式**：无需 Docker；其中 `--runtime binary` 模式甚至**不需要 Root 权限**

### 防火墙与云主机安全组端口矩阵

| 端口 | 协议 | 服务 | 是否必需 | 说明 |
| --- | --- | --- | --- | --- |
| `18081` | TCP | `signal`（HTTP/WS 或 HTTPS/WSS） | 无前置 443 反代时必需 | 信令注册与状态检查端口；若使用 `--tls auto` 或本机 Nginx 反代，仅绑定 `127.0.0.1` 无需公网放行 |
| `18082` | TCP | `relay`（HTTP/WS 或 HTTPS/WSS） | 无前置 443 反代时必需 | 加密中继回落端口；若使用 `--tls auto` 或本机 Nginx 反代，仅绑定 `127.0.0.1` 无需公网放行 |
| `3478` | **UDP（IPv4 + IPv6）** | `signal` 内置 STUN | 推荐放行 | 用于客户端发现公网反射端口并执行 UDP NAT 打洞（可通过 `--stun-port 0` 关闭） |
| `80` / `443` | TCP | Caddy / Nginx 反代 | 仅走标准域名 HTTPS/WSS 时必需 | 80 用于 ACME/HTTP 跳转，443 用于 `wss://<域名>/ws/v1` 与 `wss://<域名>/ws/relay/v1` |

#### 一键放行防火墙参考

```bash
# Ubuntu / Debian (ufw)：按你实际使用的模式放行
sudo ufw allow 3478/udp comment "NovaDesk STUN"
# 若走 Caddy 自动 TLS 或 Nginx 443 反代：
sudo ufw allow 80/tcp
sudo ufw allow 443/tcp
# 若不使用 443 反代（直接暴露 18081/18082）：
sudo ufw allow 18081/tcp
sudo ufw allow 18082/tcp

# CentOS / RHEL / Rocky / AlmaLinux (firewalld)：
sudo firewall-cmd --permanent --add-port=3478/udp
sudo firewall-cmd --permanent --add-service=http --add-service=https
# 或直连端口方案：
# sudo firewall-cmd --permanent --add-port=18081/tcp --add-port=18082/tcp
sudo firewall-cmd --reload
```

> **云主机提醒**：阿里云、腾讯云、AWS、Azure、Oracle Cloud 等需同时在控制台「安全组 / Security Group」放行对应 **TCP** 与 **UDP `3478`** 入站规则。

---

## 2. 在线部署与离线部署能力对照表

| 模式 | 网络要求 | 权限要求 | 域名 / 自定义 SSL / STUN / IPv6 | 适用场景 |
| --- | --- | --- | --- | --- |
| **在线 Docker + 自动 TLS** | 需访问 GHCR + 公网 80/443 | Docker + Root | `--domain` + Caddy 自动 Let's Encrypt + STUN | 拥有公网域名的云主机，一条命令搞定 `wss://` 443 |
| **在线 Docker（标准/自定义证书）** | 需访问 GHCR | Docker + Root | `--domain`、`--tls custom`、`--relay-public-url`、STUN | 前置已有 Nginx/1Panel 或自带云厂商 SSL 证书 |
| **在线 Systemd 原生服务** | 需访问 GitHub Release | Root + systemd | `--domain`、`--tls custom`、`--relay-public-url`、STUN | 无 Docker 的传统 Linux 云主机 |
| **离线 Docker（`pull_policy: never`）** | **完全断网** | Docker + Root | `--domain`、`--tls custom`、`--relay-public-url`、STUN | 政企内网/隔离网容器交付 |
| **离线 Systemd 原生服务** | **完全断网** | Root + systemd | `--domain`、`--tls custom`、`--relay-public-url`、STUN | 断网物理机/虚拟机系统级托管 |
| **离线便携二进制模式** | **完全断网** | **无需 Root** | `--domain`、`--tls custom`、`--relay-public-url`、STUN | 受限普通用户账号或轻量测试环境 |

> **唯一的客观差异**：断网环境无法连接公网 Let's Encrypt CA 申请免费 ACME 证书（即在线独有 `--tls auto`）。只要传入内网/商业 SSL 证书（`--tls custom`）或挂载已有反代，**离线部署与在线部署功能 100% 对等**。

---

## 3. 场景一：公网域名 + 自动免费 SSL（Docker + Caddy，443 端口）

适合准备了一台公网 Linux VPS 和一个域名的用户，部署完成后客户端**直接填写域名（例如 `desk.example.com`）即可加密连接**。

### 第 1 步：配置域名解析
在你的 DNS 服务商（Cloudflare / 阿里云 DNS / DNSPod 等）添加解析记录指向服务器 IP：
- `A` 记录：`desk.example.com` → 服务器公网 IPv4
- `AAAA` 记录（如服务器有 IPv6，强烈建议加上）：`desk.example.com` → 服务器公网 IPv6

> 注意：如果使用 Cloudflare 代理（小黄云），确认已开启 WebSockets 且知晓免费版不会代理 UDP `3478`；若需 STUN 打洞走直连域名，建议小黄云设为“仅 DNS”或保持直接解析。

### 第 2 步：下载或克隆仓库并执行安装

```bash
# 方式 A：下载脚本后执行（建议将 --version 改为当前最新 Release 标签，如 v0.1.0-Alpha.11）
curl -fsSLO https://raw.githubusercontent.com/luoqingciya/NovaDesk/main/deploy/online/install.sh
chmod +x install.sh
sudo ./install.sh \
  --runtime docker \
  --domain desk.example.com \
  --tls auto \
  --version v0.1.0-Alpha.11 \
  --non-interactive
```

如在本地已克隆的代码仓库内执行（若需要本地构建镜像可追加 `--build-local`）：

```bash
sudo ./deploy/online/install.sh \
  --runtime docker \
  --domain desk.example.com \
  --tls auto \
  --version v0.1.0-Alpha.11 \
  --non-interactive
```

安装脚本会自动完成：
1. 生成持久化 Ed25519 凭证密钥对（`voucher_signing.key` 仅挂载到 `signal`，`voucher_verify.pub` 仅挂载到 `relay`）；
2. 渲染 [Caddyfile.template](docker/Caddyfile.template)，由 Caddy 自动申请并续期 `desk.example.com` 的 HTTPS 证书，同时反向代理 `/ws/v1` 到 `signal`、`/ws/relay/v1` 到 `relay`；
3. 将 `NOVADESK_RELAY_PUBLIC_URL` 自动设置为 `wss://desk.example.com/ws/relay/v1`，并把 `signal` / `relay` 的 HTTP 端口仅绑定到 `127.0.0.1`（不暴露裸明文端口），同时放通 UDP `3478` STUN；
4. 自动执行 `novadesk-ctl doctor` 验证服务健康与密钥指纹一致。

### 第 3 步：验证部署结果

```bash
# 检查容器状态、健康端点、STUN 与双端公钥指纹
sudo novadesk-ctl status
sudo novadesk-ctl doctor

# 验证 HTTPS 网关与路径可达
curl -fsS https://desk.example.com/healthz
```

期望在 `novadesk-ctl doctor` 输出中看到 `OK: signal & relay share voucher_key_fingerprint=...` 及 `"stun_listen_addr":":3478"`。

### 第 4 步：客户端连接
在客户端「服务器与设置」页输入框中直接输入 `desk.example.com` 并点击「保存并重新连接」（客户端会自动识别并规范化为 `wss://desk.example.com/ws/v1`）。

---

## 4. 场景二：使用自己的 SSL 证书（`--tls custom`，免额外反代）

如果你已经从阿里云、腾讯云、ZeroSSL、企业内网 CA 或 acme.sh 拿到了 PEM 证书文件，**无需安装 Caddy 或 Nginx**，NovaDesk 服务端可直接加载证书开启原生 `wss://`。

**以下操作在在线脚本 `install.sh` 与离线脚本 `install-offline.sh` 中完全通用。**

### 第 1 步：准备 PEM 证书文件
- 证书文件（例如 `fullchain.pem` / `desk.example.com.pem`）：**必须包含完整证书链（服务器证书 + 中间证书）**；如果是阿里云/腾讯云下载的 Nginx 压缩包，请用其中的 `.pem` 或 `fullchain.cer`。
- 私钥文件（例如 `privkey.pem` / `desk.example.com.key`）：PKCS#1 或 PKCS#8 无密码 PEM 私钥。

### 第 2 步：按运行时执行安装

- **方式 A：Docker 模式**

```bash
sudo ./deploy/online/install.sh \
  --runtime docker \
  --domain desk.example.com \
  --tls custom \
  --tls-cert /root/certs/fullchain.pem \
  --tls-key /root/certs/privkey.pem \
  --version v0.1.0-Alpha.11 \
  --non-interactive
```

- **方式 B：Systemd 原生服务模式（无 Docker）**

```bash
sudo ./deploy/online/install.sh \
  --runtime systemd \
  --domain desk.example.com \
  --tls custom \
  --tls-cert /root/certs/fullchain.pem \
  --tls-key /root/certs/privkey.pem \
  --version v0.1.0-Alpha.11
```

- **方式 C：离线无 Root 便携二进制模式（在解压后的离线包目录内执行）**

```bash
./install-offline.sh \
  --runtime binary \
  --install-dir ~/novadesk-srv \
  --domain desk.example.com \
  --tls custom \
  --tls-cert ~/certs/fullchain.pem \
  --tls-key ~/certs/privkey.pem
```

说明：
- `--tls custom` 会在安装目录（Docker/Binary）或 `/etc/novadesk/certs/`（Systemd）复制一份证书与 `0600` 权限私钥；
- `signal` 监听 `wss://desk.example.com:18081/ws/v1`，`relay` 自动签发 `wss://desk.example.com:18082/ws/relay/v1`；
- 请确保防火墙和云安全组放行 `18081/tcp`、`18082/tcp` 和 `3478/udp`。

### 第 3 步：客户端连接
在客户端「服务器与设置」输入：`wss://desk.example.com:18081/ws/v1`。

---

## 5. 场景三：挂载到已有 Nginx / 1Panel / OpenResty / Caddy 反代后面

适合服务器已经运行了宝塔 / 1Panel / LNMP / 共享 443 端口的 Nginx，希望复用现有网站端口和证书管理。

### 第 1 步：以纯内网监听模式部署 NovaDesk
让 NovaDesk 仅监听 `127.0.0.1`，但告诉 `signal` 下发给客户端的 Relay 公网地址为域名 `wss://desk.example.com/ws/relay/v1`：

```bash
# 在线 Docker（或替换为 ./install-offline.sh --runtime docker / systemd）
sudo ./deploy/online/install.sh \
  --runtime docker \
  --bind-ip 127.0.0.1 \
  --tls off \
  --relay-public-url wss://desk.example.com/ws/relay/v1 \
  --version v0.1.0-Alpha.11 \
  --non-interactive
```

> 若服务端走的是 **Systemd** 或 **Binary** 模式（无 `--bind-ip` 容器端口映射），也可用 `--relay-public-url wss://desk.example.com/ws/relay/v1`，并按需在防火墙屏蔽公网直接访问 `18081`/`18082`（或在 `/etc/novadesk/server.env` / service 文件将 `NOVADESK_LISTEN_ADDR` 改为 `127.0.0.1:18081` 与 `127.0.0.1:18082`）。

### 第 2 步：在 Nginx / 1Panel / OpenResty 中添加站点反代配置

```nginx
map $http_upgrade $connection_upgrade {
    default upgrade;
    ''      close;
}

server {
    listen 443 ssl http2;
    listen [::]:443 ssl http2;
    server_name desk.example.com;

    ssl_certificate     /etc/nginx/ssl/desk.example.com/fullchain.pem;
    ssl_certificate_key /etc/nginx/ssl/desk.example.com/privkey.pem;
    ssl_protocols       TLSv1.2 TLSv1.3;

    # 1. 信令 WebSocket 通道
    location /ws/v1 {
        proxy_pass http://127.0.0.1:18081;
        proxy_http_version 1.1;
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection $connection_upgrade;
        proxy_set_header Host $host;
        proxy_set_header X-Real-IP $remote_addr;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto $scheme;
        proxy_read_timeout 3600s;
        proxy_send_timeout 3600s;
        proxy_buffering off;
    }

    # 2. 加密中继 WebSocket 通道
    location /ws/relay/v1 {
        proxy_pass http://127.0.0.1:18082;
        proxy_http_version 1.1;
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection $connection_upgrade;
        proxy_set_header Host $host;
        proxy_set_header X-Real-IP $remote_addr;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto $scheme;
        proxy_read_timeout 3600s;
        proxy_send_timeout 3600s;
        proxy_buffering off;
    }

    # 3. 健康探针（可选）
    location = /healthz {
        proxy_pass http://127.0.0.1:18081/healthz;
    }
}
```

> **重要检查**：如果你在 1Panel / 宝塔面板中手工添加反向代理规则，务必确认代理配置里包含 `proxy_http_version 1.1`、`Upgrade`、`Connection` 头以及足够长的 `proxy_read_timeout`（建议 `3600s`），否则信令或长会话中继会在 60 秒空闲时被 Nginx 断开。

如果你使用自建 Caddy，对应配置为：
```caddy
desk.example.com {
    handle /ws/v1 {
        reverse_proxy 127.0.0.1:18081
    }
    handle /ws/relay/v1 {
        reverse_proxy 127.0.0.1:18082
    }
    handle /healthz {
        reverse_proxy 127.0.0.1:18081
    }
}
```

### 第 3 步：客户端连接
在客户端「服务器与设置」输入裸域名 `desk.example.com` 即可（自动规范化为 `wss://desk.example.com/ws/v1`，中继自动走 `wss://desk.example.com/ws/relay/v1`）。

---

## 6. 场景四：内网 / 断网环境空气隔离离线部署

### 第 1 步：准备离线部署包

**方法 A（最简单）**：直接从 GitHub Release 下载预打包产物：
- `NovaDesk-server-offline-<version>-linux-amd64.tar.gz`（注意：`release.yml` 默认产出的离线包包含静态二进制、Systemd 单元、Compose 清单和安装器，适用于 `--runtime systemd` 与 `--runtime binary`）。

**方法 B（含 Docker 离线镜像的完整包）**：若目标内网主机需要使用 `--runtime docker` 且完全不能拉取镜像，请在有 Docker 环境的联网机器打包：

```bash
# 可传 --arch amd64 或 --arch arm64
./scripts/deploy/build-offline-bundle.sh \
  --version v0.1.0-Alpha.11 \
  --arch amd64 \
  --with-docker-images \
  --output-dir ./dist-server
```

输出产物：
- `./dist-server/NovaDesk-server-offline-0.1.0-Alpha.11-linux-amd64.tar.gz`
- `./dist-server/NovaDesk-server-offline-0.1.0-Alpha.11-linux-amd64.tar.gz.sha256`

### 第 2 步：拷贝至离线服务器并校验解压

```bash
sha256sum -c NovaDesk-server-offline-0.1.0-Alpha.11-linux-amd64.tar.gz.sha256
tar -xzf NovaDesk-server-offline-0.1.0-Alpha.11-linux-amd64.tar.gz
cd NovaDesk-server-offline-0.1.0-Alpha.11-linux-amd64
```

### 第 3 步：选择一种离线模式一键安装

`install-offline.sh` 会自动先验证包内 `SHA256SUMS.txt`、生成独立密钥并运行 `novadesk-ctl doctor`：

- **1. 离线 Docker 模式（加载本地镜像包，`pull_policy: never`）**：

```bash
# 内网 IPv4（明文内网演示）：
sudo ./install-offline.sh --runtime docker --public-host 10.0.1.10

# 内网 IPv6 地址（脚本会自动为 URL 添加 [...] 包裹）：
sudo ./install-offline.sh --runtime docker --public-host 2001:db8::10

# 内网域名 + 自建/内网 TLS 证书：
sudo ./install-offline.sh \
  --runtime docker \
  --domain desk.corp.local \
  --tls custom \
  --tls-cert /path/to/fullchain.pem \
  --tls-key /path/to/privkey.pem
```

- **2. 离线 Systemd 原生服务模式（无需 Docker，推荐裸机/VM）**：

```bash
sudo ./install-offline.sh --runtime systemd --public-host 10.0.1.10
```

- **3. 离线便携无 Root 模式（无需 Docker、无需 `sudo`）**：

```bash
./install-offline.sh \
  --runtime binary \
  --install-dir ~/novadesk-srv \
  --public-host 10.0.1.10
```

便携二进制模式生成启停脚本位于 `~/novadesk-srv/start.sh`、`~/novadesk-srv/stop.sh`，管理命令：
```bash
~/novadesk-srv/bin/novadesk-ctl --config ~/novadesk-srv/install.conf doctor
~/novadesk-srv/bin/novadesk-ctl --config ~/novadesk-srv/install.conf logs
```

---

## 7. IPv6 P2P 与 UDP NAT 打洞专项说明

从当前版本起，客户端建立远程会话时遵循如下自动建连与降级策略：
1. **双栈 TCP + IPv6 P2P**：桌面 Host 端绑定双栈端口，自动探测本机 IPv6 Global Unicast (`2000::/3`)、ULA (`fc00::/7`) 与 IPv4 LAN 地址并写入 `CandidateOffer`。当两端均有公网 IPv6 且防火墙放行入站或完成打洞时，优先直连（链路显示 `IPv6 P2P 直连`）。
2. **UDP NAT Hole Punching（基于内置 + 公共 STUN）**：
   - `signal` 服务端默认开启内置双栈 RFC 5389 STUN 应答器（`NOVADESK_STUN_LISTEN_ADDR=:3478`），可同时响应 IPv4 与 IPv6 的 `XOR-MAPPED-ADDRESS` 探测。
   - 客户端发起连接时会自动向 `signal` 同域名/同 IP 的 `:3478` 端口（及公网环境补充的公共 STUN）探测自身公网映射端口，双方互换 `udp` 候选地址后并发发送对称打洞探针，一旦穿透 NAT 即通过带选择性确认（SACK）的可靠 `UdpFrameChannel` 传输 E2E 加密视频与输入帧（链路显示 `P2P 打洞直连`）。
3. **无感回退加密中继**：若两端处于对称 NAT（Symmetric NAT）或公司网关完全封禁 P2P 入站，客户端会在直连超时（约 2.5s）后立即通过 `RelayGrant` 凭证切换到加密中继（链路显示 `加密中继`）。

### 验证 STUN 与 IPv6 监听状态

```bash
# 查看 signal 是否正常监听 UDP 3478（STUN）与 TCP 18081
ss -tulnp | grep -E '18081|18082|3478'

# 查询 signal /info 确认 stun_listen_addr 字段
curl -fsS http://127.0.0.1:18081/info
```

如需关闭内置 STUN，只需在安装参数中传入 `--stun-port 0`（客户端仍可自动回落公共 STUN 或中继）。

---

## 8. 客户端连接地址填写速查表

在桌面或 Android 客户端的 **「服务器与设置」→「信令服务器地址 / 域名」** 中支持智能解析，你只需按服务器部署方式输入以下对应内容：

| 你的服务端部署方式 | 在客户端输入框填写 | 客户端会自动规范化为 |
| --- | --- | --- |
| 域名 + Caddy `--tls auto`（443 端口） | `desk.example.com` | `wss://desk.example.com/ws/v1` |
| 域名 + Nginx / 1Panel 反代（443 端口） | `desk.example.com` 或 `https://desk.example.com` | `wss://desk.example.com/ws/v1` |
| 域名 + `--tls custom`（自带证书直连 18081） | `wss://desk.example.com:18081/ws/v1` | `wss://desk.example.com:18081/ws/v1` |
| 域名 + `--tls off`（无 TLS，直连 18081） | `ws://desk.example.com:18081/ws/v1` | `ws://desk.example.com:18081/ws/v1` |
| 纯公网/内网 IPv4 | `10.0.1.10` | `ws://10.0.1.10:18081/ws/v1` |
| 纯 IPv6 地址 | `2001:db8::10` | `ws://[2001:db8::10]:18081/ws/v1` |
| 非标准自定义端口 HTTPS 反代（如 8443） | `desk.example.com:8443` | `wss://desk.example.com:8443/ws/v1` |

---

## 9. SSL 证书信任规范（必读）

1. **必须使用完整证书链（`fullchain.pem`）**：服务端开启 `--tls custom` 或反代时，证书文件必须按「服务器证书在前、中间 CA 证书在后」拼接。若只放单张叶子证书而缺少中间证书，客户端连接 `wss://` 时会报 TLS 证书验证失败。
2. **受信任证书来源**：客户端底层使用纯 Rust `rustls` + `webpki-roots` 公共根证书库。**Let's Encrypt、ZeroSSL、阿里云免费 DV、腾讯云免费 DV、DigiCert、GlobalSign** 等公信 CA 签发的证书均可直接通过验证。
3. **自签名 / 内网私有 CA 证书**：若你在离线局域网使用 `openssl` 自签名证书且域名无公信 CA 签发，当前客户端默认拒绝不可信证书；此类离线纯内网场景建议先使用内网 `ws://`（注意 **应用数据流本身始终经过端到端 X25519 + ChaCha20-Poly1305 AEAD 加密**，不依赖 TLS 才加密屏幕画面和键鼠操作）。

---

## 10. 日常运维、密钥轮换与卸载

### `novadesk-ctl` 常用命令

```bash
# 查看服务/容器运行状态
sudo novadesk-ctl status

# 查看实时/最近 100 行日志（支持指定 signal 或 relay）
sudo novadesk-ctl logs
sudo novadesk-ctl logs signal
sudo novadesk-ctl logs relay

# 全面体检（检查 /healthz、/readyz、/info 及双端 Ed25519 指纹是否一致）
sudo novadesk-ctl doctor

# 轮换 Ed25519 凭证密钥对（会自动备份旧密钥到 backup-<时间戳> 并重启服务）
sudo novadesk-ctl rotate-keys

# 重启服务并自动体检
sudo novadesk-ctl restart

# 停止并卸载服务（安全保留配置目录和 keys 密钥文件）
sudo novadesk-ctl uninstall
```

> 若使用便携二进制模式或自定义了 `--install-dir`，请使用 `<安装目录>/bin/novadesk-ctl --config <安装目录>/install.conf <命令>`。

更多升级回滚、SSL 替换及排障细节请参阅 [运维、升级与故障排查手册](../docs/operations.md) 与 [Docker Compose 配置说明](docker/README.md)。
