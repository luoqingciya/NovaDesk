# NovaDesk 服务端 Docker Compose 部署

包含 `signal`（设备租约与会话撮合）和 `relay`（转发与凭证校验）两个独立容器。

## 环境变量配置

| 变量 | 作用 | 默认值 / 说明 |
| --- | --- | --- |
| `NOVADESK_VERSION` | `/info` 返回的服务版本标签 | `0.1.0-rc.1` |
| `SIGNAL_HOST_PORT` | `signal` 宿主机映射端口 | `18081` |
| `RELAY_HOST_PORT` | `relay` 宿主机映射端口 | `18082` |
| `NOVADESK_LEASE_TTL` | 设备注册租约有效期 | `60s` |
| `NOVADESK_RELAY_PUBLIC_URL` | 下发给客户端的 `RelayGrant` 地址 | `ws://127.0.0.1:18082/ws/relay/v1` |
| `NOVADESK_VOUCHER_TTL` | 单次中继凭证有效期 | `30s` |
| `NOVADESK_PAIR_WAIT_TIMEOUT` | 中继等待对端配对超时 | `15s` |
| `NOVADESK_RELAY_MAX_BYTES_PER_SEC` | 单条中继速率上限 | `20971520`（20 MiB/s） |
| `NOVADESK_VOUCHER_SIGNING_KEY_HEX` | 签名私钥种子（仅开发或单机变量注入） | 生产推荐改用 `*_FILE` |
| `NOVADESK_VOUCHER_VERIFY_KEY_HEX` | 中继验签公钥（32 字节 Hex） | 需与 `signal` 对应 |
| `NOVADESK_VOUCHER_SIGNING_KEY_FILE` | 持久化签名私钥文件路径 | 通过只读卷挂载到 `signal` |
| `NOVADESK_VOUCHER_VERIFY_KEY_FILE` | 持久化验签公钥文件路径 | 通过只读卷挂载到 `relay` |

## 生产密钥生成与持久化

切勿在生产环境继续使用 `.env.example` 中的开发样例密钥。执行以下脚本生成独立的 Ed25519 密钥对（脚本仅输出路径与公开指纹 `voucher_key_fingerprint`，不会打印私钥内容）：

```bash
./scripts/deploy/gen-keys.sh ./deploy/docker/keys
```

将 `voucher_signing.key` 只读挂载到 `signal` 容器并通过 `NOVADESK_VOUCHER_SIGNING_KEY_FILE` 引用；将 `voucher_verify.pub` 只读挂载到 `relay` 容器并通过 `NOVADESK_VOUCHER_VERIFY_KEY_FILE` 引用（可配合 Docker secrets 或只读 bind mount）。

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

- **平滑升级与指纹核验**：拉取新镜像或更新源码后重新 `up -d --build`，重启完成后再次比对 `signal` 与 `relay` `/info` 中的 `voucher_key_fingerprint`，确认重启前后指纹完全一致。在线设备租约保存在内存中，服务重启后客户端将自动或按重连周期重新发起 `RegisterRequest` 上线。
- **快速回滚**：将 Compose 版本变量或镜像标签切回上一已验收版本并执行 `docker compose up -d`，保持密钥文件或配置不变，客户端无需更换受信任密钥。
- **排障详见**：[运维、升级、回滚与故障排查手册](../../docs/operations.md)。

## 停止与清理

```bash
docker compose -f deploy/docker/compose.yaml down -v
```
