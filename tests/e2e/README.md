# 跨进程端到端测试

## 1. 信令与授权 E2E（[signaling_e2e.rs](../../client/crates/transport/tests/signaling_e2e.rs)）

启动真实 Go `signal` 进程并与 Rust `novadesk-transport` 客户端建连，覆盖：

1. 正常注册（Ed25519 质询签名）、心跳、`Control` 呼叫、接受与结束；
2. 拒绝呼叫与 `Control -> ViewOnly` 降级授权；
3. 呼叫离线设备返回 `device_offline`；
4. 呼叫 Android 仅主控端返回 `hosting_not_supported`；
5. 呼叫超时触发双端 `END_REASON_TIMEOUT` 且迟到响应被拒；
6. 重复 `message_id` 返回 `duplicate_message` 且不重复投递；
7. 伪造签名（`invalid_signature`）与同 ID 换密钥（`device_id_key_mismatch`）被拒；
8. 活动会话期间异常断连触发对端 `END_REASON_PEER_OFFLINE`。

```bash
./scripts/e2e/signaling-e2e.sh
```

## 2. 强制中继只读端到端加密会话 E2E（[relay_e2e.rs](../../client/crates/transport/tests/relay_e2e.rs)）

启动真实 Go `signal`（持有签名私钥）与 `relay`（仅持有验签公钥），验证：

1. 信令 `ViewOnly` 同意后下发签名 `RelayGrant`，双端在 `/ws/relay/v1` 配对并完成 X25519 + Ed25519 端到端握手、生成一致认证短码、经中继密文传输 720p 压缩帧，撤权关闭后连接干净退出；
2. 对端身份公钥变化时阻断握手（`PeerIdentityMismatch`），未发送任何帧；
3. 篡改凭证（`invalid_voucher`）与重放已消耗凭证（`voucher_replayed`）均被拒绝；
4. 单端等待超时（`pair_timeout`）与异常断开后 `relay /info` 资源计数归零。

```bash
./scripts/e2e/relay-e2e.sh
```
