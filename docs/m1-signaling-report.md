# M1 信令与授权实现报告

- 日期：2026-12-15
- 关联计划：[首发开发计划](roadmap.md)
- 关联契约：[signaling.proto](../protocol/novadesk/v1/signaling.proto)
- 跨进程测试说明：[tests/e2e/README.md](../tests/e2e/README.md)

## 1. M1 交付范围

1. **v1 信令契约后向兼容扩展**：
   - `HelloAck` 新增 `challenge_nonce`；`RegisterRequest` 新增 `proof_signature`；`CallRequest` 新增 `caller_public_key`；`Envelope` 新增 `ErrorNotice`。
   - 保持字段编号向后兼容，新增 10 个合法样例与 7 个非法样例，Rust (`prost`) 与 Go (`google.golang.org/protobuf`) 双向实时编解码互通通过。
2. **Go `signal` 服务端鉴权与会话撮合（`/ws/v1`）**：
   - **设备身份证明与公钥绑定**：`Hello` 发放随机 `challenge_nonce`，客户端使用 Ed25519 对 `"novadesk-register-v1:<device_id>:<nonce>"` 签名注册；活跃租约期同 `device_id` 更换公钥将被拒绝（`device_id_key_mismatch`）。
   - **呼叫撮合与防越权**：校验主叫与被叫在线状态及被叫托管能力（Android `can_host = false` 拒绝入站控制），转发时附加经服务端校验的 `caller_public_key`，响应时验证应答方身份与授权范围不越界。
   - **去重、超时清扫与断线清理**：按设备维度维护有界消息去重窗口（`duplicate_message`）；后台清扫器（`NOVADESK_CALL_SWEEP_INTERVAL`）在呼叫过期时向双端下发 `END_REASON_TIMEOUT` 并拒绝迟到响应；连接断开立即注销租约并向相关会话对端发送 `END_REASON_PEER_OFFLINE`。
3. **Rust 客户端传输层（`novadesk-transport`）**：
   - 提供 `DeviceKeypair`（Ed25519 密钥生成、指纹展示与注册签名）与异步 WebSocket 客户端 `SignalingClient`，并在 Tauri 2 应用与前端界面中展示设备公钥指纹。

## 2. 自动化测试覆盖

| 验证项 | 命令 | 覆盖内容与结果 |
| --- | --- | --- |
| 协议漂移与双向样例 | `./scripts/protocol/check.sh` | 10 合法 + 7 非法 `.pb` 样例，Rust/Go 均通过 |
| Rust ↔ Go 实时互通 | `./scripts/protocol/interop.sh` | 10 类 `Envelope` 双向标准输入输出编解码通过 |
| Go 服务端单元测试与竞态 | `cd server && go test -race ./...` | `domain`、`application`、`wsserver`、`httpserver`、`protocol` 全部通过（含 WebSocket 竞态测试） |
| Rust 工作区静态检查与单测 | `cd client && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace` | 6 个 crate 共 22 项单元测试通过，0 警告 |
| 跨进程端到端信令测试 | `./scripts/e2e/signaling-e2e.sh` | 启动真实 Go `signal` 进程与双 Rust 客户端，8 项 E2E 用例全部通过 |
| 容器构建与健康检查 | `./scripts/deploy/compose-smoke.sh` | `signal` 与 `relay` 镜像构建与健康检查通过 |
| 前端检查与组件测试 | `cd client/app && pnpm typecheck && pnpm lint && pnpm test && pnpm build` | 类型检查、ESLint、Vitest（2 项）与生产构建通过 |
