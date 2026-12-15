# M6 发布候选验收报告（`v0.1.0-rc.1`）

## 1. 阶段交付总览

本阶段围绕首发候选版 `v0.1.0-rc.1` 完成服务端持久身份校验、重启与客户端重上线验证、构建产物校验与清单体系、定时长测与发布流水线，以及运维/升级/回滚文档：

- **服务端身份持久化与指纹观测**：[config.go](../server/internal/adapters/config/config.go)、[signal/main.go](../server/cmd/signal/main.go)、[relay/main.go](../server/cmd/relay/main.go) 新增 `KeyFingerprint`、`WriteKeypairFiles`、`-gen-keys` 参数及 `/info` 字段 `voucher_key_fingerprint`（不输出私钥内容）。
- **Compose 重启稳定与跨进程重启 E2E**：[compose-smoke.sh](../scripts/deploy/compose-smoke.sh) 验证构建、健康检查与容器 `restart` 前后指纹完全一致；[restart_e2e.rs](../client/crates/transport/tests/restart_e2e.rs) 与 [restart-e2e.sh](../scripts/e2e/restart-e2e.sh) 验证服务端使用持久化密钥文件重启后指纹不变，且客户端成功重新注册并完成 E2E 加密会话，残留会话归零。
- **发布校验与清单生成工具**：[build_manifest.py](../scripts/release/build_manifest.py)、[verify_release.py](../scripts/release/verify_release.py) 与单测 [test_release_manifest.py](../scripts/ci/test_release_manifest.py) 自动生成并校验 `SHA256SUMS.txt` 与 `release-manifest.json`。
- **完整 CI/CD 发布链**：
  - [nightly.yml](../.github/workflows/nightly.yml)：每日北京时间 03:00 执行全量构建、6 组跨进程 E2E、`compose-smoke`、`novadesk-media-bench` 与 `novadesk-relay-soak`。
  - [release-candidate.yml](../.github/workflows/release-candidate.yml)：仅允许 `main` 祖先提交构建 Linux（deb/rpm）、Windows（nsis/msi）、Android 校验与容器镜像并产出清单。
  - [release.yml](../.github/workflows/release.yml)：监听受保护 `v*.*.*` 标签，按版本串行构建、校验摘要并在任何缺失或篡改时立即阻断，校验通过后创建 GitHub Release。
- **部署与运维手册**：[operations.md](operations.md) 与 [deploy/docker/README.md](../deploy/docker/README.md)。

## 2. 自动化实测验证结论

| 验证项 | 验证范围与结论 |
| --- | --- |
| CI 调度器、Manifest 审计与发布清单单测 | `scripts/ci` 全部 12 项 unittest 通过（涵盖篡改/缺失产物、版本/提交不匹配与镜像摘要校验） |
| 协议漂移与双向互通 | 14 类有效样例、9 类非法样例及 Rust ↔ Go 实时编解码全通过 |
| Go 服务端并发竞态检查 | `gofmt`、`go vet`、`go test -race ./...` 全通过（含密钥持久化轮转测试） |
| 前端与 Rust 工作区 | `pnpm typecheck`/`lint`/`test`(4/4)/`build`、`cargo fmt --check`、`cargo clippy -D warnings`、`cargo test --workspace` 全通过 |
| 6 组跨进程 E2E | `signaling-e2e`、`relay-e2e`、`control-e2e`、`direct-e2e`、`android-e2e`、`restart-e2e` 全通过，结束后 `/info` 均无残留会话与中继 |
| Compose 部署与重启冒烟 | `compose-smoke.sh` 容器健康检查、`restart` 恢复及重启前后 `voucher_key_fingerprint` 一致性通过 |

## 3. 平台矩阵与待物理机签署项

| 目标平台 | 已通过的自动化 / 本地验证 | 需在目标物理环境签署的项 |
| --- | --- | --- |
| Windows（主控 & 被控） | 跨平台单测、`SendInput` 与虚拟桌面拓扑适配编译/测试、`pr-review` `test-windows`、NSIS/MSI 打包配置 | 干净 Windows 系统安装、升级、卸载及 Windows ↔ Linux 真机互控 |
| Linux X11（主控 & 被控） | 工作区全量测试、`X11InputBackend`、跨进程 E2E、DEB/RPM 打包配置 | Debian 系（`.deb`）与 Fedora 系（`.rpm`）干净主机安装、升级、卸载 |
| Linux Wayland（被控） | `WaylandPortalManager` 7 场景单测、恢复令牌存储轮换与失败重选状态机 | GNOME / KDE 真实会话弹窗授权、记住选择、撤权与重连 |
| Android（仅主控） | `novadesk-platform-android` 单测、`android_controller_e2e`、`AndroidManifest.xml` 权限零越界审计、UI 测试 | 物理真机 APK 安装、IME 软键盘、传感器横竖屏切换与触控控制真机桌面 |
| Go 服务端（Compose） | `-race` 并发测试、`compose-smoke.sh` 构建/健康检查/重启指纹稳定性、`restart-e2e.sh` | 干净公网/内网生产主机首次部署、TLS 反向代理与长时间实际流量观测 |

## 4. 已知限制（`v0.1.0-rc.1`）

1. 首版采用单节点内存态保存设备在线租约与中继配对记录；服务端重启后需由客户端重新发起注册。
2. 不包含 macOS 客户端构建、文件传输、远程音频、剪贴板同步与无人值守访问（按规划列于后续候选版本）。
3. 局域网直连仅实现 TCP 候选传输，尚不包含 NAT STUN/TURN 打洞穿透；无法直连时统一自动回退到签名凭证中继路径。
4. Android 发布产物在未配置受保护发布签名密钥前仅执行目标编译与清单权限审计；正式签名 APK 需维护者在受保护发布环境中签署并上传校验。
