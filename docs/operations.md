# NovaDesk 运维、升级、回滚与故障排查手册

本手册面向自托管部署与跨平台客户端的日常运维（支持 `v0.1.0-Alpha.2` 及后续发布版本）。关于分场景详细安装教程，请参阅 [服务端部署完整指南](../deploy/README.md)。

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
   - `active_sessions` / `active_leases` / `active_relays` 均为健康基线状态；若开启 STUN，可检查 `stun_listen_addr`（默认 `:3478`）。
4. 客户端重新上线：由于首版服务端租约与等待配对记录保存在进程内存中，服务端重启后已断开的客户端会自动重连并重新执行 `Hello` + `RegisterRequest`（携带本地 Ed25519 密钥证明）恢复寻址能力，原有 TOFU 对端身份无需重新配对。

### 信令服务的会话历史与内存

信令服务只扫描待处理和活动会话。结束、拒绝、超时或因掉线终止的会话会立即退出扫描。内存中保留最近 1,024 条已结束会话的详细记录，以处理迟到的消息。更早的会话查询会返回找不到会话。服务进程仍保留这些会话的 ID 并拒绝重复创建，直到进程退出。

因此，完整历史记录的数量有上限，ID 集合仍会随不同会话总数增长。评估高频短连接的内存时，应同时观察累计连接数量和活动数量。单条连接的长测无法覆盖这类增长。复测可参阅[内存采样和短连接基准测试](../tests/e2e/README.md#观察内存变化)。

## 2. TLS 证书更新与续期

1. **`--tls auto`（Caddy）模式**：Caddy 自动完成 Let's Encrypt 证书续期与热加载，无需人工重启。
2. **`--tls custom` 自有证书模式**：
   - 将新证书（`fullchain.pem`）和私钥（`privkey.pem`）覆盖至安装目录下的 `certs/server.crt` 与 `certs/server.key`（Docker/Binary 默认为 `/opt/novadesk/certs/`；Systemd 为 `/etc/novadesk/certs/` 并保持 `chown novadesk:novadesk` 与私钥 `0600`）。
   - 执行 `sudo novadesk-ctl restart` 使新证书生效，并自动通过 `doctor` 检查服务可用性。
3. **前置 Nginx / 1Panel 反代模式**：在 Nginx / 面板侧更新站点证书并 `nginx -s reload` 即可，NovaDesk 服务端无需重启。

## 3. 服务端部署、升级与回滚

1. **生产环境部署**：
   - 在线环境建议使用 `deploy/online/install.sh`（支持 `--runtime docker` / `systemd`，以及 `--tls auto` / `--tls custom` / 前置反代 `--relay-public-url`）。
   - 内网断网环境建议使用 `NovaDesk-server-offline-<version>-linux-<arch>.tar.gz` 离线交付包及 `install-offline.sh`（同样支持 `--domain`、`--tls custom`、`--relay-public-url` 及 `docker` / `systemd` / 无 Root `binary`）。
   - 开发验证环境可参考 [Docker Compose 说明](../deploy/docker/README.md)。
2. **版本升级**：
   - 升级前先记录当前 `/info` 中的 `version` 与 `voucher_key_fingerprint`。
   - 切换目标发布标签或替换离线包二进制后重启服务，运行 `novadesk-ctl doctor` 确认 `/readyz` 就绪且 `voucher_key_fingerprint` 未发生漂移。
3. **版本回滚**：
   - 若升级后出现协议不兼容或连接异常，保持当前密钥文件与环境变量不变，将镜像标签或二进制回退至上一已验收版本并重启，复核 `novadesk-ctl doctor` 与客户端重连日志。

## 4. 客户端安装、校验与卸载

1. **下载校验**：正式发布及发布候选产物均附带 `SHA256SUMS.txt` 与 `release-manifest.json`。部署或分发前可执行：
   ```bash
   sha256sum -c SHA256SUMS.txt
   python3 scripts/release/verify_release.py \
     --manifest release-manifest.json \
     --checksums SHA256SUMS.txt \
     --artifacts-dir ./artifacts \
     --expected-version v0.1.0-Alpha.11
   ```
2. **桌面端（Windows / Linux）**：
   - Windows 使用 `NovaDesk-<version>-windows-x64-setup.exe`（NSIS）或 `NovaDesk-<version>-windows-x64.msi` 安装、升级与系统“应用与功能”卸载。
   - Debian/Ubuntu 使用 `sudo dpkg -i NovaDesk-<version>-linux-amd64.deb`，Fedora/RHEL 使用 `sudo rpm -Uvh NovaDesk-<version>-linux-amd64.rpm`，卸载对应使用 `dpkg -r novadesk` / `rpm -e novadesk`。
3. **移动端（Android）**：
   - 使用已签名 `NovaDesk-<version>-android-arm64.apk` 安装；仅支持作为主控端，清单仅请求 `INTERNET` 与 `ACCESS_NETWORK_STATE`，不包含任何录屏或无障碍权限。

## 5. 常见故障排查

| 现象 | 排查要点 | 处理建议 |
| --- | --- | --- |
| 域名填上后无法连接 `wss://` | 1. 证书缺少中间 CA；2. 使用了自签名证书；3. Nginx 漏配 WebSocket 升级头 | 1. 改传完整 `fullchain.pem`；2. 使用公信 CA（如 Let's Encrypt/云厂商免费 DV）；3. 为 `/ws/v1` 和 `/ws/relay/v1` 配置 `Upgrade`、`Connection` 与 `proxy_read_timeout 3600s` |
| 控制请求已同意但提示无法连接中继 | `NOVADESK_RELAY_PUBLIC_URL` 仍为内网 IP 或 `ws://`（而页面走的是 `wss://` 反代） | 若前置反代在 443，确保传入 `--relay-public-url wss://<你的域名>/ws/relay/v1`；或确认服务端 `:18082` 已对客户端可达 |
| 无法 P2P 打洞，每次都走加密中继 | 1. UDP `3478`（STUN）被防火墙/安全组拦截；2. 对端处于对称 NAT（Symmetric NAT）；3. 双方未开通 IPv6 | 确认服务器防火墙与云安全组放行 `3478/udp` 并核验 `/info` 中 `stun_listen_addr`；对称 NAT 环境下自动走加密中继属正常保护行为 |
| 中继认证报错 `invalid_voucher` | `signal` 与 `relay` `/info` 中的 `voucher_key_fingerprint` 不一致或系统时钟偏差 | 运行 `novadesk-ctl doctor` 检查双端公钥对齐情况与 NTP 时钟 |
| 呼叫返回 `hosting_not_supported` | 目标设备为 Android 仅主控端或注册能力未开启 `can_host` | 仅可从主控端发起呼叫指向 Windows/Linux 桌面端 |
| 选择低延迟后仍显示 JPEG | 两端版本、被控端硬件编码器和主控端 WebCodecs 支持情况 | 将两端更新到 Alpha.10 或更高版本。在被控端运行 `ffmpeg -hide_banner -encoders` 检查可用编码器，并确认运行 NovaDesk 的用户能访问 GPU。未安装 FFmpeg 仍可使用 JPEG |
| 实际帧率低于 60 FPS | 静态画面会跳帧，拥塞时会主动降档 | 持续拖动窗口并打开性能浮窗，比较实际和目标帧率。若传输耗时偏高，先检查直连状态和上行带宽。若编码或解码耗时偏高，尝试「流畅」 |
| 手机返回后会话仍在线 | 返回只收起远控窗口 | 点击「返回远控」，在「控制中心」中选择「结束会话」并确认 |
| Wayland 下升级或重连提示重新选屏 | 桌面环境回收恢复令牌、会话类型变更（仅查看 <-> 控制）或权限被撤销 | 按系统弹窗重新授权，或清除本地恢复令牌文件后重连 |
| 客户端重启服务端后未恢复 | 客户端未在断线后重新执行 `Hello` + `RegisterRequest` | 点击设置页「立即重连」或等待客户端自动退避重连 |
