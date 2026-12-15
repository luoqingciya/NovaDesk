# M2 强制中继只读会话实现与实测报告

- 日期：2026-12-15
- 关联计划：[首发开发计划](roadmap.md)
- 关联契约：[signaling.proto](../protocol/novadesk/v1/signaling.proto)
- 端到端测试说明：[tests/e2e/README.md](../tests/e2e/README.md)

## 1. M2 交付范围

1. **非对称签名中继凭证与盲转发中心**：
   - `signal` 服务端在 `CallResponse` 同意后签发两条绑定 `(token_id, session_id, device_id, role, expires_at_ms)` 的 Ed25519 单次凭证（`RelayGrant`）。
   - `relay` 服务端仅持有验签公钥（[compose.yaml](../deploy/docker/compose.yaml) 与 [relay/main.go](../server/cmd/relay/main.go)），在 `/ws/relay/v1` 校验签名与单次消费记录，按 `session_id` 配对 `controller` 与 `host` 并对密文帧实施按会话令牌桶限速与断线即刻清理。
2. **端到端身份校验与密文媒体通道（`novadesk-transport` + `novadesk-media`）**：
   - **身份钉扎与防篡改**：`PeerIdentityStore` 在首次连接时钉扎对端 Ed25519 公钥，若同一 `device_id` 公钥发生变化则立即返回 `PeerIdentityMismatch` 并阻断帧传输。
   - **E2E 握手与认证短码**：双端通过中继交换经 Ed25519 签名的临时 X25519 公钥，经 HKDF-SHA256 派生双向 `ChaCha20-Poly1305` 密钥及一致的 8 位认证短码（如 `693C-F16E`），帧序号单调递增并校验 AAD，拒绝重放与篡改密文。
   - **只读与媒体封装**：`VideoFramePacket` 使用纯 Rust `flate2`（`rust_backend`）压缩传输 `RawFrame`；新增 [platform-windows](../client/crates/platform-windows/src/lib.rs) 提供 Windows GDI 采集与无桌面回退实现。

## 2. 本地强制中继 15 秒压测实测数据

通过 `novadesk-relay-soak --signal-ws ws://127.0.0.1:18096/ws/v1 --duration-secs 15 --width 1280 --height 720 --target-fps 30` 连接本地真实 Go `signal` 与 `relay` 进程（Linux `x86_64` Fedora 45，`--release` 构建）实测：

| 指标 | 实测值 |
| --- | --- |
| 分辨率 / 目标帧率 | `1280x720` @ `30 fps` |
| 持续时长 | `15.00 s` |
| 发送 / 接收帧数 | `450` / `450`（丢帧 0） |
| 实际达成帧率 | `29.997 fps` |
| 端到端帧延迟（采集→编码→加密→中继→解密→解码） | `min 11.04 ms`，`avg 15.04 ms`，`p50 16.14 ms`，`p95 21.18 ms`，`p99 23.93 ms` |
| 密文总字节 / 带宽 | `223,119,273 B`（`118.98 Mbps`，全帧无帧间压缩测试图） |
| 进程内存变化（双端同进程压测） | 起始 `3,960 KB` → 结束 `14,584 KB`（增量 `+10,624 KB`） |

说明：当前 M2 采用无损帧内压缩（`zlib fast`）验证端到端加密中继通道与时延预算；由于未做帧间编码，全画面渐变测试图带宽约 `119 Mbps`，后续在 M3+ 引入 H.264/VP8 帧间编码后可降至广域网目标码率区间。

## 3. 安全与异常路径验证结果

- **跨进程 Rust ↔ Go 强制中继 E2E（`./scripts/e2e/relay-e2e.sh`）**：
  - `e2e_forced_relay_readonly_e2e_encrypted_frames_and_revoke`：通过（720p 密文帧往返校验一致，撤权关闭后接收端立即感知连接关闭）。
  - `e2e_peer_identity_mismatch_blocks_session_before_frames`：通过（公钥变化时阻断握手，未发送任何帧）。
  - `e2e_voucher_replay_and_tampered_voucher_rejected`：通过（篡改凭证返回 `invalid_voucher`，重放已消费凭证返回 `voucher_replayed`）。
  - `e2e_relay_pair_timeout_when_peer_absent`：通过（单方超时返回 `pair_timeout`，结束后 `/info` 中 `active_relays == 0`、`waiting_peers == 0`）。
- **Go 服务端并发与竞态检查（`go test -race ./...`）**：`domain`（含 `TestSignedRelayVoucherLifecycle`）、`relayws`（含 `TestRelayHubPairingForwardingReplayAndTimeout`）、`wsserver`、`application`、`protocol` 全部通过。

## 4. 待目标环境 / 定时长测项

- **30 分钟无人值守连续观看长测**：本地完成 15 秒自动化压测与断线/重放回归，30 分钟长测按 [测试与发布流水线](ci.md) 由独立长测或定时任务执行。
- **Windows 实机采集到 Linux 实机窗口渲染联调**：`novadesk-platform-windows` 的 GDI 采集与无桌面回退已实现，将在 Windows + Linux 双机实测矩阵中完成跨端视觉联调。
