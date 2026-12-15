# 跨进程端到端信令测试

[signaling_e2e.rs](../../client/crates/transport/tests/signaling_e2e.rs) 通过真实进程启动 Go `signal` 服务并与 Rust `novadesk-transport` 客户端建连，覆盖：

1. 正常注册（Ed25519 质询签名）、心跳、`Control` 呼叫、接受与结束；
2. 拒绝呼叫与 `Control -> ViewOnly` 降级授权；
3. 呼叫离线设备返回 `device_offline`；
4. 呼叫 Android 仅主控端返回 `hosting_not_supported`；
5. 呼叫超时触发双端 `END_REASON_TIMEOUT` 且迟到响应被拒；
6. 重复 `message_id` 返回 `duplicate_message` 且不重复投递；
7. 伪造签名（`invalid_signature`）与同 ID 换密钥（`device_id_key_mismatch`）被拒；
8. 活动会话期间异常断连触发对端 `END_REASON_PEER_OFFLINE`。

## 运行方式

```bash
./scripts/e2e/signaling-e2e.sh
```
