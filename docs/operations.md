# NovaDesk 运维、升级、回滚与故障排查手册

本手册面向自托管部署与跨平台客户端的日常运维（支持 `v0.1.0-Alpha.2` 及后续发布版本）。关于在线与离线安装入口的详细说明，请参阅 [服务端部署指南](../deploy/README.md)。

## 1. 服务端密钥持久化与重启稳定性

1. `signal` 持有 Ed25519 凭证签名私钥（`voucher_signing.key`，权限 `0600`），`relay` 仅持有对应验签公钥（`voucher_verify.pub`，权限 `0644`）。
2. 生成持久密钥对或使用 `novadesk-ctl rotate-keys` 轮换密钥（不输出私钥内容）：
   ```bash
   ./scripts/deploy/gen-keys.sh /etc/novadesk/keys
   # 或使用运维 CLI 自动备份轮换并重启校验：
   novadesk-ctl rotate-keys
   ```
3. 重启或轮换后通过 `novadesk-ctl doctor`（或请求 `/info`）核验：
   - `signal` 与 `relay` 的 `voucher_key_fingerprint` 必须完全一致且重启后不发生意外漂移；
   - `active_sessions` / `active_leases` / `active_relays` 均为健康基线状态。
4. 客户端重新上线：由于首版服务端租约与等待配对记录保存在进程内存中，服务端重启后已断开的客户端需重新执行 `Hello` + `RegisterRequest`（携带本地 Ed25519 密钥证明）即可恢复寻址能力，原有 TOFU 对端身份无需重新配对。

## 2. 服务端部署、升级与回滚

1. **生产环境部署**：
   - 在线环境建议使用 `deploy/online/install.sh`（基于 `deploy/docker/compose.prod.yaml` 拉取 `ghcr.io/luoqingciya/novadesk/{signal,relay}`，可选叠加 `compose.tls.yaml` 启用自动 HTTPS/WSS）。
   - 内网断网环境建议使用 `NovaDesk-server-offline-<version>-linux-<arch>.tar.gz` 离线交付包及 `install-offline.sh`（支持 `docker` / `systemd` / 无 Root `binary`）。
   - 开发验证环境可参考 [Docker Compose 说明](../deploy/docker/README.md)。
2. **版本升级**：
   - 升级前先记录当前 `/info` 中的 `version` 与 `voucher_key_fingerprint`。
   - 切换目标发布标签或替换离线包二进制后重启服务，运行 `novadesk-ctl doctor` 确认 `/readyz` 就绪且 `voucher_key_fingerprint` 未发生漂移。
3. **版本回滚**：
   - 若升级后出现协议不兼容或连接异常，保持当前密钥文件与环境变量不变，将镜像标签或二进制回退至上一已验收版本并重启，复核 `novadesk-ctl doctor` 与客户端重连日志。

## 3. 客户端安装、校验与卸载

1. **下载校验**：正式发布及发布候选产物均附带 `SHA256SUMS.txt` 与 `release-manifest.json`。部署或分发前可执行：
   ```bash
   sha256sum -c SHA256SUMS.txt
   python3 scripts/release/verify_release.py \
     --manifest release-manifest.json \
     --checksums SHA256SUMS.txt \
     --artifacts-dir ./artifacts \
     --expected-version v0.1.0-Alpha.2
   ```
2. **桌面端（Windows / Linux）**：
   - Windows 使用 `NovaDesk-<version>-windows-x64-setup.exe`（NSIS）或 `NovaDesk-<version>-windows-x64.msi` 安装、升级与系统“应用与功能”卸载。
   - Debian/Ubuntu 使用 `sudo dpkg -i NovaDesk-<version>-linux-amd64.deb`，Fedora/RHEL 使用 `sudo rpm -Uvh NovaDesk-<version>-linux-amd64.rpm`，卸载对应使用 `dpkg -r novadesk` / `rpm -e novadesk`。
3. **移动端（Android）**：
   - 使用已签名 `NovaDesk-<version>-android-arm64.apk` 安装；仅支持作为主控端，清单仅请求 `INTERNET` 与 `ACCESS_NETWORK_STATE`，不包含任何录屏或无障碍权限。

## 4. 常见故障排查

| 现象 | 排查要点 | 处理建议 |
| --- | --- | --- |
| 中继认证报错 `invalid_voucher` | `signal` 与 `relay` `/info` 中的 `voucher_key_fingerprint` 不一致或系统时钟偏差 | 运行 `novadesk-ctl doctor` 检查双端公钥对齐情况与 NTP 时钟 |
| 无法直连，每次都回退到中继 | 防火墙阻止 TCP 入站、跨 NAT 或 `CandidateOffer` 候选端口不可达 | 确认主机局域网防火墙放行或接受加密中继回退；检查 `/info` 确认中继正常 |
| 呼叫返回 `hosting_not_supported` | 目标设备为 Android 仅主控端或注册能力未开启 `can_host` | 仅可从主控端发起呼叫指向 Windows/Linux 桌面端 |
| Wayland 下升级或重连提示重新选屏 | 桌面环境回收恢复令牌、会话类型变更（仅查看 <-> 控制）或权限被撤销 | 按系统弹窗重新授权，或清除本地恢复令牌文件后重连 |
| 客户端重启服务端后未恢复 | 客户端未在断线后重新执行 `Hello` + `RegisterRequest` | 触发客户端重连流程或重启客户端进程 |
