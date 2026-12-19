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

## 7. UDP 弱网和连续中继测试

在仓库根目录执行以下命令。UDP 测试使用本机回环代理，只影响测试进程。中继测试使用临时的 Go 信令和中继服务，占用本机 TCP 端口 18105、18106，需要 Linux、curl、Python 3 和 GNU timeout。

```bash
(cd client && cargo test -p novadesk-transport --lib udp_punch::tests)
(cd client && cargo test -p novadesk-transport --test udp_stall -- --ignored)
./scripts/e2e/relay-soak.sh 120
```

- 双向测试先丢弃 300 毫秒内的包，随后每 9 包丢弃 1 包。代理对保留的包加入 45 或 110 毫秒单程延迟，并重复发送部分包。测试逐帧校验两个方向收到的数据和顺序。
- 单向测试只返回心跳，不确认数据。正式客户端在最早未确认的分片等待 15 秒后关闭 UDP 通道。单元测试将这一阈值缩短到 400 毫秒，验证期间发生重传并最终退出。另有 udp_stall 集成测试使用正式的 15 秒阈值，在持续收到反向数据的情况下验证超时。
- 中继测试以合成画面模拟 1280×720、目标 30 帧每秒的只读连接。双方每 4 秒续租，接收端逐帧比对时间戳和像素。退出后检查两端的租约、会话、中继和等待连接数均归零。
- 需要 30 分钟连续观看测试时将参数改为 `1800`。报告的帧耗时包含合成、编解码、加密和本机中继，不含真实采集或显示延迟。常驻内存起止差值包含初始化开销，不能单独用于断定内存泄漏。

### 观察内存变化

长测会在标准错误流中每 10 秒输出一行采样数据，结束后向标准输出写入完整 JSON。测试程序在同一进程中运行主控端和被控端，使用合成画面。它的 RSS 不代表 Tauri 桌面客户端的内存占用。

```bash
./scripts/e2e/relay-soak.sh 1800 > relay-1800s.json
(cd server && go test ./internal/adapters/memory -run '^$' -bench SweepAfterChurn -count=3)
```

- `rss_samples_kib` 记录测试进程、信令服务和中继服务的常驻内存。时间从启动测试进程起算。每 10 秒采样一次，采样峰值可能漏掉瞬时峰值。
- `rss_summary_kib` 统计全程采样峰值。比较中位数时跳过首分钟，再从首尾各取最多 30 个样本。两个窗口互不重叠，任一端少于 3 个样本就不报告差值。
- `cleanup` 记录测试结束后的服务端计数。四项均为零才会输出报告。帧耗时通过固定容量直方图估算分位数，低于 1 秒的分辨率为 0.01 毫秒，其后为 1 毫秒，60 秒以上记入末档。平均值和最小值使用原始耗时。
- `BenchmarkSweepAfterChurn` 在计时前依次创建并结束 10 万次呼叫，再保留 1 条等待响应的呼叫。它只计量过期扫描，不能用于推断整条连接的延迟或吞吐量。

## 8. 桌面文件传输

```bash
(cd client && cargo test -p novadesk-app --lib engine::share)
(cd client && cargo test -p novadesk-app --lib full_size_disk_transfer -- --ignored)
(cd client/app && pnpm test -- src/components/SessionShare.test.tsx)
```

第二条命令需要可用的临时存储空间。源文件为稀疏文件，收发两份临时副本合计 1 GiB。上限测试使用本地分块协议，另有加密 TCP 回环测试验证与画面数据共用通道。自动测试不操作真实文件选择器。

跨设备验收时，在两台桌面设备建立控制会话，逐项检查下列行为。

1. 一次选择至少两个文件，第一个大于 8 MiB。对方确认前不得传输正文。收到后选择另存为，验证同名文件不会被覆盖且下一项需要另行确认。
2. 接收期间中断连接，保留接收端进程。10 分钟内重新连接并选择同一文件，确认已收字节数和「继续接收」按钮，保存后比对文件内容。再更改源文件内容并保持大小不变，确认无法继承先前的进度。
3. 清空待发送队列，确认当前文件仍可完成。撤销控制权限后确认传输面板消失，重新建立会话后检查历史已清空。
4. 与仅支持单文件的旧桌面端连接，确认上限降至 8 MiB，文本与单文件仍可发送。
