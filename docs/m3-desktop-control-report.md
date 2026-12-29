# M3 桌面双向控制实现与验证报告

- 日期：2026-12-15
- 关联计划：[首发开发计划](roadmap.md)
- 架构约束：[目录结构与架构](architecture.md)
- 端到端测试说明：[tests/e2e/README.md](../tests/e2e/README.md)

## 1. M3 交付范围

1. **多屏坐标、缩放与有序输入信道**：
   - 在 [domain/src/input.rs](../client/crates/domain/src/input.rs) 实现 `MonitorGeometry`、`DisplayTopology`、`ScaleMode`（`fit` / `actual` / `stretch`）、`RemoteInputEvent`，支持负坐标偏移副屏与 HiDPI 缩放因子映射。
   - 在 [e2e_channel/mod.rs](../client/crates/transport/src/e2e_channel/mod.rs) 在 ChaCha20-Poly1305 AEAD 通道内多路复用 `Video`、`InputPacket`（单调序号）与 `ControlPacket`（`DisplayTopology`、`ScopeChanged`、`RevokeControl`）。
2. **桌面被控端宿主编排器（`novadesk-host`）与只读/防卡键保障**：
   - 新增桌面专用 crate [novadesk-host](../client/crates/host/src/lib.rs)（Android 仅主控端构建矩阵不包含此 crate）。
   - `HostSessionController` 严格校验 `granted_scope == Control && input_enabled` 及单调递增 `InputPacket.seq`；`PressedInputTracker` 追踪所有按下的键鼠状态，在切换只读（`switch_to_view_only`）、撤权或断线（`revoke_or_disconnect`）时立即生成并注入全部按键/鼠标抬起事件，同时停止采集并清空帧队列。
3. **Windows、Linux X11 与 Linux Wayland Portal 适配器**：
   - **Windows（[platform-windows](../client/crates/platform-windows/src/lib.rs)）**：新增 `WindowsInputInjector`（`SendInput` + `MOUSEEVENTF_VIRTUALDESK` 虚拟桌面绝对坐标与按键抬起）及 `enumerate_topology()`。
   - **Linux X11（[x11.rs](../client/crates/platform-linux/src/x11.rs)）**：新增 `X11DisplayBackend` 与 `X11InputBackend`，支持多屏坐标转换与无桌面安全降级。
   - **Linux Wayland（[portal.rs](../client/crates/platform-linux/src/portal.rs)）**：实现 `WaylandPortalManager` 与受限权限（`0600`）恢复令牌存储 `FileRestoreTokenStore`，覆盖仅查看（`ScreenCast`）与控制（`RemoteDesktop`）分离、按本地用户与桌面环境（GNOME / KDE）隔离保存、每次恢复后令牌轮换、失效后清除并重选、用户取消中止、仅获准查看时禁用控制、系统撤权立即释放以及清除已保存选择。
4. **Tauri 2 与前端 UI**：
   - 在 [App.tsx](../client/app/src/App.tsx) 与 [src-tauri/src/lib.rs](../client/app/src-tauri/src/lib.rs) 增加 `Fit` / `100% Actual` / `Stretch` 缩放模式切换、只读/控制状态提示及经 `ClientService::handle_remote_input` 校验的输入测试护栏。

## 2. 自动化验证结果

| 验证项 | 覆盖内容 | 结果 |
| --- | --- | --- |
| `novadesk-domain` 单测 | 负坐标副屏、HiDPI 缩放、越界裁剪与 `Fit`/`Actual`/`Stretch` 坐标换算 | 通过 |
| `novadesk-host` 单测 | 只读状态阻断输入、单调序号校验、按住键鼠中途切换只读/断线零卡键释放 | 通过 |
| `novadesk-platform-linux` 单测 | GNOME 与 KDE 首次选屏、记住选择、令牌轮换、失效重选、取消、仅看降级与撤权 | 通过 |
| `novadesk-platform-windows` 单测 | 拓扑枚举、输入注入与采集停止释放（Windows CI 还将编译并执行 `SendInput`/GDI 路径） | 通过 |
| 跨进程双向控制 E2E（`./scripts/e2e/control-e2e.sh`） | 经真实 Go `signal` + `relay` 验证双屏坐标映射、按住期间撤权释放、只读阻断与断线零残留 | 通过 |
| 前端检查（`pnpm typecheck/lint/test/build`） | 缩放切换、控制输入与撤权后按钮禁用及只读阻断状态 | 通过 |

## 3. 仍需真实双机/桌面交互环境人工验收项

- **GNOME / KDE 真实桌面 Portal 弹窗交互**：当前已在隔离单元测试中验证 GNOME 与 KDE 的 7 类状态机路径；实际桌面环境中的 `xdg-desktop-portal` 系统弹窗提示、记住勾选与系统托盘撤权按 [测试与发布流水线](ci.md) 留待受信任桌面实机验收。
- **Windows ↔ Linux 真实双机互控角色切换**：双端已在对应平台 CI 与本地单测中验证编译与逻辑闭环，真实跨主机键鼠/画面互换操作留待双机实测矩阵验收。
