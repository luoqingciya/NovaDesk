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

## 3. 桌面双向控制与撤权防卡键 E2E（[control_e2e.rs](../../client/crates/host/tests/control_e2e.rs)）

启动真实 Go `signal` 与 `relay`，验证：

1. 控制会话下多屏负坐标偏移与 HiDPI 坐标缩放注入、按住键鼠期间切换只读立即全部释放且阻断后续输入；
2. 只读会话从建立起即完全拒绝远程输入；
3. 按住键鼠期间主控端异常断线，被控端立即释放全部按下键鼠、停止采集并清空缓存队列。

```bash
./scripts/e2e/control-e2e.sh
```

## 4. 直连协商与受限网络中继回退 E2E（[direct_e2e.rs](../../client/crates/transport/tests/direct_e2e.rs)）

启动真实 Go `signal` 与 `relay`，验证：

1. 信令 `CandidateOffer` 协商后建立直连 TCP + E2E 加密信道，绕过中继传输视频与输入包；
2. 端口不可达与 TCP 黑洞超时场景自动回退中继，并保持原有只读/控制授权范围；
3. 对端身份公钥不匹配时直接阻断会话，禁止静默回退中继；
4. 直连与中继均失败时清理会话，验证 `signal /info` 与 `relay /info` 无残留活动会话。

```bash
./scripts/e2e/direct-e2e.sh
```

## 5. Android 仅主控端与防卡键重连 E2E（[android_controller_e2e.rs](../../client/plugins/platform-android/tests/android_controller_e2e.rs)）

启动真实 Go `signal` 与 `relay` 并执行清单权限审计，验证：

1. Android 主控端分别连接 Windows 与 Linux 被控端，解码 720p 视频帧并完成横竖屏切换、缩放触控、软键盘组合键输入与切后台 `ReleaseAll` 释放；
2. 桌面端呼叫 Android 设备返回 `hosting_not_supported`；
3. 拖拽按住期间断网触发被控端全键释放与 `END_REASON_PEER_OFFLINE`，重连后新会话 cleanly 建立且无泄漏。

```bash
./scripts/e2e/android-e2e.sh
```

## 6. 持久密钥重启与客户端重新上线 E2E（[restart_e2e.rs](../../client/crates/transport/tests/restart_e2e.rs)）

使用 `signal -gen-keys` 生成持久化 Ed25519 凭证密钥并启动 Go `signal` 与 `relay`：

1. 首轮启动核对双端 `/info` 的 `voucher_key_fingerprint` 一致后运行端到端加密会话；
2. 向双端发送 `SIGTERM` 优雅关闭并基于同一组持久化密钥文件重启；
3. 重启后核对 `voucher_key_fingerprint` 无漂移，客户端重新注册并完成新一轮加密会话，结束后 `/info` 活跃租约、会话与等待对端均为 0。

```bash
./scripts/e2e/restart-e2e.sh
```
