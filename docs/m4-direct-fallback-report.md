# M4 直连与回退验证报告

## 实现摘要

1. **Protocol v1 候选地址协商扩展**（[signaling.proto](../protocol/novadesk/v1/signaling.proto)、[codec.go](../server/internal/protocol/codec.go)、[protocol/src/lib.rs](../client/crates/protocol/src/lib.rs)）
   - 在 `Envelope` 中新增 `CandidateOffer`（`DirectCandidate`、`CandidateKind::Host`/`Reflexive`、`direct_timeout_ms`）。
   - Rust 与 Go 两侧对候选数量上限（16）、合法 IP、端口范围（1..=65535）、传输协议（`tcp`）与类型做严格对称校验，并加入双端固定样例互通。

2. **Go 信令服务端候选转发与鉴权守卫**（[signaling.go](../server/internal/adapters/wsserver/signaling.go)、[services.go](../server/internal/application/services.go)）
   - 仅允许处于 `Active` 状态的会话参与者发送 `CandidateOffer`，核验 `sender_device_id` 与连接身份一致并做 `message_id` 去重后转发给会话对端。

3. **领域连接状态模型与直连/回退编排**（[domain/src/lib.rs](../client/crates/domain/src/lib.rs)、[direct.rs](../client/crates/transport/src/direct.rs)、[e2e_channel/mod.rs](../client/crates/transport/src/e2e_channel/mod.rs)、[connector/mod.rs](../client/crates/transport/src/connector/mod.rs)）
   - 定义 `ConnectionPath`（`Disconnected`、`NegotiatingDirect`、`Direct`、`FallbackToRelay`、`Relay`）与 `ConnectionStatus`，与 `SessionMachine` 授权范围严格正交。
   - `DirectListener` 与 `connect_direct_candidates` 按优先级并发竞速建立直连 TCP 通道；`EncryptedSessionChannel` 统一 WebSocket 中继与直连 TCP 的 `NDK1` 签名 X25519 握手与 ChaCha20-Poly1305 加密收发。
   - `SessionConnector` 先执行直连候选协商与限时直连尝试，超时或端口不可达时自动消费 `RelayGrant` 回退到中继；检测到 `PeerIdentityMismatch` 时立即中止并上报 `ProtocolError`，禁止静默回退；直连与中继均失败时主动发送 `SessionEnd(Timeout)` 清理服务端状态。

4. **Host 切换防卡键与 Tauri/React 状态展示**（[host/src/lib.rs](../client/crates/host/src/lib.rs)、[src-tauri/src/lib.rs](../client/app/src-tauri/src/lib.rs)、[App.tsx](../client/app/src/App.tsx)）
   - `HostSessionController::on_transport_path_switched` 在传输路径切换时立即释放全部按下键鼠并保留原有 `ViewOnly`/`Control` 授权。
   - 客户端 UI 展示连接路径、端点、SAS 短码、RTT 与回退原因，并提供直连/中继切换与传输失败清理测试控件。

## 自动化验证覆盖

- `scripts/protocol/check.sh` 与 `scripts/protocol/interop.sh`：验证 14 类有效样例与 9 类非法样例在 Rust 与 Go 间无漂移互通。
- `server/internal/adapters/wsserver/handler_test.go`（`TestCandidateOfferForwardingAndGuards`）：在 `-race` 下验证活跃转发、非活跃会话拦截与身份伪造拒绝。
- `novadesk-transport` 单元测试与 [direct_e2e.rs](../client/crates/transport/tests/direct_e2e.rs)（经 [direct-e2e.sh](../scripts/e2e/direct-e2e.sh) 驱动真实 Go `signal` + `relay` 进程）：
  - LAN 直连成功握手并收发密文视频与输入包；
  - 端口拒绝与无响应超时（TCP 黑洞）两种受限网络均自动回退到中继，且保持原有只读/控制授权范围；
  - 直连对端公钥不匹配（`PeerIdentityMismatch`）直接阻断且不回退中继；
  - 直连与中继双双失败后清理会话，验证 `signal /info`（`active_sessions == 0`）与 `relay /info`（`active_relays == 0`、`waiting_peers == 0`）零泄漏。

## 待真机多机实测项

- 真实跨主机局域网（Windows ↔ Linux）物理网卡直连与跨子网 NAT 阻断回退的端到端延迟与带宽实测。
