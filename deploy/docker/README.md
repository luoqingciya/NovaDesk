# NovaDesk 服务端 Docker Compose 部署

包含 `signal`（设备租约、会话撮合与内置 STUN）和 `relay`（转发与凭证校验）两个独立容器。

> 如需包含**防火墙放行、自定义 SSL 证书、Nginx/1Panel 反代、离线包制作与客户端配置**的完整分步教程，请参阅 [服务端部署完整指南](../README.md)。

## Compose 清单说明

| 文件 | 适用场景 | 镜像来源 | 密钥与 TLS 方式 |
| --- | --- | --- | --- |
| [compose.yaml](compose.yaml) | 本地源码构建与 CI 冒烟验证（`compose-smoke.sh`） | 本地 `Dockerfile` 构建 | 支持 Hex 环境变量或文件挂载 |
| [compose.prod.yaml](compose.prod.yaml) | 在线生产环境 | `ghcr.io/luoqingciya/novadesk/{signal,relay}` | 只读挂载 `keys/voucher_*`，暴露 `:18081`、`:18082` 与 `:3478/udp` |
| [compose.tls.yaml](compose.tls.yaml) | 与 `compose.prod.yaml` 叠加启用 Caddy 自动 HTTPS/WSS | `caddy:2-alpine` | 自动签发 Let's Encrypt 证书并反代 `/ws/v1`、`/ws/relay/v1` |
| [compose.tls-custom.yaml](compose.tls-custom.yaml) | 与 `compose.prod.yaml` 或 `compose.offline.yaml` 叠加挂载自有证书 | 复用上述服务容器 | 只读挂载 `server.crt` 与 `server.key` 开启原生 `wss://` |
| [compose.offline.yaml](compose.offline.yaml) | 离线环境容器部署（`pull_policy: never`） | 本地 `docker load` 导入 | 只读挂载 `keys/voucher_*`，暴露 `:18081`、`:18082` 与 `:3478/udp` |

## 环境变量配置

| 变量 | 作用 | 默认值 / 说明 |
| --- | --- | --- |
| `NOVADESK_VERSION` | `/info` 返回的服务版本标签 | `0.1.0-Alpha.11` |
| `SIGNAL_HOST_PORT` | `signal` 宿主机映射端口 | `18081` |
| `RELAY_HOST_PORT` | `relay` 宿主机映射端口 | `18082` |
| `STUN_HOST_PORT` | `signal` 内置 STUN 宿主机 UDP 端口 | `3478` |
| `NOVADESK_STUN_LISTEN_ADDR` | `signal` 容器内 STUN UDP 监听地址（设空关闭） | `:3478` |
| `NOVADESK_LEASE_TTL` | 设备注册租约有效期 | `60s` |
| `NOVADESK_RELAY_PUBLIC_URL` | 下发给客户端的 `RelayGrant` 地址 | `ws://127.0.0.1:18082/ws/relay/v1` |
| `NOVADESK_VOUCHER_TTL` | 单次中继凭证有效期 | `30s` |
| `NOVADESK_PAIR_WAIT_TIMEOUT` | 中继等待对端配对超时 | `15s` |
| `NOVADESK_RELAY_MAX_BYTES_PER_SEC` | 单条中继速率上限 | `20971520`（20 MiB/s） |
| `NOVADESK_TLS_CERT_FILE` / `NOVADESK_TLS_KEY_FILE` | 原生 HTTPS/WSS PEM 证书与私钥路径（需配合 [compose.tls-custom.yaml](compose.tls-custom.yaml)） | 默认为空（不启用原生 TLS） |
| `NOVADESK_VOUCHER_SIGNING_KEY_HEX` | 签名私钥种子（仅开发或单机变量注入） | 生产推荐改用 `*_FILE` |
| `NOVADESK_VOUCHER_VERIFY_KEY_HEX` | 中继验签公钥（32 字节 Hex） | 需与 `signal` 对应 |
| `NOVADESK_VOUCHER_SIGNING_KEY_FILE` | 持久化签名私钥文件路径 | 通过只读卷挂载到 `signal` |
| `NOVADESK_VOUCHER_VERIFY_KEY_FILE` | 持久化验签公钥文件路径 | 通过只读卷挂载到 `relay` |

## 生产密钥生成与持久化

切勿在生产环境继续使用 `.env.example` 中的开发样例密钥。执行以下脚本生成独立的 Ed25519 密钥对（脚本仅输出路径与公开指纹 `voucher_key_fingerprint`，不会打印私钥内容）：

```bash
./scripts/deploy/gen-keys.sh ./deploy/docker/keys
```

使用生产 Compose（`compose.prod.yaml` 或 `compose.offline.yaml`）时，仅将 `voucher_signing.key` 只读挂载至 `signal`，仅将 `voucher_verify.pub` 只读挂载至 `relay`。

## 启动与健康校验

```bash
cp deploy/docker/.env.example deploy/docker/.env
docker compose -f deploy/docker/compose.yaml --env-file deploy/docker/.env up -d --build
docker compose -f deploy/docker/compose.yaml ps
```

检查两个服务的健康状态与凭证密钥指纹一致性：

```bash
curl -s http://127.0.0.1:18081/info
curl -s http://127.0.0.1:18082/info
```

两侧 `/info` 返回的 `voucher_key_fingerprint` 必须一致且在容器重启后保持不变。

## 升级、回滚与排障

- **平滑升级与指纹核验**：拉取新镜像或更新源码后重新启动，完成后再次核验 `/info` 中的 `voucher_key_fingerprint`，也可使用 `novadesk-ctl doctor` 一键检查。
- **快速回滚**：将镜像标签切回上一已验收版本并重启，保持密钥文件不变。
- **排障详见**：[运维、升级与故障排查手册](../../docs/operations.md) 与 [部署完整指南](../README.md)。

## 停止与清理

```bash
docker compose -f deploy/docker/compose.yaml down -v
```
