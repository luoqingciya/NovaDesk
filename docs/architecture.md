# NovaDesk 目录结构与架构

## 单仓布局

下图是目标布局。按开发阶段创建目录，只有存在独立构建、平台隔离或复用需求时才拆出新包。

```text
NovaDesk/
├── client/
│   ├── Cargo.toml                  Rust workspace
│   ├── app/
│   │   ├── src/                    共用 Web UI、视图状态、交互
│   │   ├── package.json
│   │   └── src-tauri/              桌面与移动入口、命令、事件、权限配置
│   ├── crates/
│   │   ├── domain/                 设备身份、会话状态机、授权规则
│   │   ├── application/            注册、呼叫、接受、断开等用例与接口
│   │   ├── protocol/               Rust 消息绑定、校验与领域映射
│   │   ├── transport/              信令、连接选择、加密通道和重连
│   │   ├── media/                  编解码、帧队列、渲染接口
│   │   ├── platform-windows/       Windows 采集、输入、密钥存储
│   │   └── platform-linux/         X11 与 Wayland 独立后端
│   └── plugins/
│       └── platform-android/       主控端触控、软键盘与应用生命周期
├── server/
│   ├── go.mod                      单个 Go module
│   ├── cmd/
│   │   ├── signal/                 设备登记、在线状态与会话撮合入口
│   │   └── relay/                  加密数据转发入口
│   ├── internal/
│   │   ├── domain/                 设备租约、会话与中继凭证规则
│   │   ├── application/            signal、relay 用例与存储接口
│   │   ├── adapters/               网络、内存存储、限流及观测实现
│   │   └── protocol/               Go 消息绑定与映射
│   └── Dockerfile                  多阶段构建，分别输出两个镜像
├── protocol/
│   ├── novadesk/v1/                跨语言 Protobuf 定义
│   └── fixtures/                   双向编解码样例与非法消息样例
├── deploy/
│   └── docker/                     compose.yaml、.env.example、部署说明
├── tests/
│   └── e2e/                        跨进程、跨平台会话测试
├── scripts/                        生成协议、检查与打包脚本
├── .github/workflows/              持续集成和发布矩阵
├── docs/                           架构、计划与后续决策记录
├── LICENSE
└── README.md
```

## 分层与依赖

客户端与服务端各自维护领域模型，只共享线上的消息契约。两侧源码依赖均向内，入口负责组装具体实现。

| 层 | 客户端 | 服务端 | 约束 |
| --- | --- | --- | --- |
| 表现与入口 | Web UI、Tauri 命令 | Go main、配置加载 | 只做参数转换、组装和生命周期管理 |
| 应用 | 编排主控与被控用例 | 注册、撮合、配对与清理 | 依赖领域层，声明所需接口 |
| 领域 | 状态转换、查看与控制权限 | 租约、凭证有效性 | 可脱离 UI、网络、系统 API 单测 |
| 适配器 | 传输、媒体、平台插件 | 网络、存储、指标 | 实现应用接口，隔离外部依赖 |

- UI 通过有限的 Tauri 命令发起操作并订阅状态。私钥留在原生端。视频帧走独立媒体通道，原生渲染与 WebView 二进制传输在原型阶段实测选型。
- 按目标平台编译对应适配器。采集、显示、输入分别报告能力，允许只看。被控端在执行输入前再次检查本次会话授权。
- 根目录的协议文件是唯一来源。生成脚本固定工具版本，CI 检查生成结果与样例。新增字段保持兼容，移除字段保留编号，破坏性变更另开版本。媒体负载独立传输。
- 首版按单节点运行，在线租约和等待配对记录保存在各进程内存中。服务重启后客户端重新注册。服务身份与凭证签名密钥须持久化，中继只需验签公钥。

## 会话路径

借鉴 [RustDesk 客户端](https://github.com/rustdesk/rustdesk) 的平台模块划分与[服务端](https://github.com/rustdesk/rustdesk-server)的撮合和中继分工。NovaDesk 自定义协议，首版不承诺与 RustDesk 互通。

1. 两端建立受保护的信令连接，证明设备密钥所有权，注册并定期续租。设备 ID 用于寻址，不能单独授权访问。
2. 主控端请求查看或控制。信令服务仅向声明被控能力的在线设备转发呼叫。被控端显示来访身份和请求范围，由本地用户选择拒绝、仅查看或允许控制。系统权限与会话授权均满足后才能使用对应能力。
3. 先实现中继路径，后加入直连优先和超时回退。中继验证绑定会话、端点和角色的短期单次凭证，限制等待时长和带宽。信令服务不转发视频。
4. 端点使用成熟加密协议建立端到端通道，首次连接由双方核对认证短码，已保存的身份发生变化时阻断并提示。身份验证完成前不发送画面或输入。中继仅转发密文。
5. 被控端采集并编码，主控端解码显示。输入使用独立的有序通道。帧队列有上限，拥塞时优先丢弃过期原始帧。撤权或断开时停止输入、释放按键、关闭采集并清理会话，重新呼叫需再次批准。

## 平台边界

- Windows 与 Linux X11 先覆盖普通用户已登录桌面，分别验证多屏坐标与缩放。
- Android 仅作主控端。只编译发起连接、视频解码显示、触控与软键盘事件发送等主控功能。注册时不声明被控能力，拒绝入站控制请求。应用不提供本机共享入口，不申请录屏或无障碍服务权限。

### Wayland 被控端

参考 [RustDesk 主线的 Wayland 会话实现](https://github.com/rustdesk/rustdesk/blob/master/src/server/wayland.rs)，采用 Portal + PipeWire，并提供“记住屏幕选择”选项。[DRM/KMS 社区提案](https://github.com/rustdesk/rustdesk/discussions/15417)不在本项目范围内。

1. 仅查看时通过 [ScreenCast](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.ScreenCast.html) 选择屏幕，通过 PipeWire 接收画面。需要控制时通过 [RemoteDesktop](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.RemoteDesktop.html) 创建组合会话，申请键鼠和屏幕共享权限。
2. 用户选择记住且系统支持时，按本地用户、会话类型和授权范围安全保存 Portal 返回的恢复令牌。仅查看与控制分别使用对应接口恢复，每次成功后替换为新令牌。恢复屏幕选择不代表自动接受远程来访。
3. 令牌失效时按系统提示重新选择，用户取消则结束请求。若仅获准查看，禁用控制。系统撤权时立即停止对应能力。允许用户清除保存的选择。不同桌面环境可能仍会弹窗。
