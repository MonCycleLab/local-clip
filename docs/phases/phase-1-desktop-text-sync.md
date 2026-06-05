# Phase 1 — 协议骨架 + 桌面双端文本同步 PoC

## 目标

**两台桌面设备（macOS 或两台 Windows）在同一 WiFi 下，能够通过添加码加入同一设备组，自动同步纯文本剪贴板内容。**

完成此 Phase 后应能实测：A 复制 → B 自动出现，反向亦然；GUI 显示组内设备 + 在线状态。

## 范围（In Scope）

- Rust 核心库 `localclip-core` 的最小可用版本
  - mDNS 发现
  - 添加码 → group_psk 派生
  - QUIC 传输 + TLS-PSK 握手
  - 设备身份握手（Hello/Welcome）
  - 文本 ClipboardEvent 收发
  - 防回写哈希环
  - 单调序列号去重
  - 心跳与离线判定
  - redb 本地持久化（设备组、长期密钥）
- 调试 CLI `localclip-cli`：双进程跑两个 peer
- **二选一**：
  - **优先路径**：Windows Tauri 端 + 剪贴板监听 + 最小 GUI（同进程链接，无 FFI）
  - **次选**：macOS SwiftUI 端 + UniFFI（需要先解决 xcframework + UniFFI 集成）

> 推荐先做 Windows 路径，因为同语言无 FFI，能更快验证协议。等协议跑通再做 macOS 时只需调通 FFI。

## 不在范围（Out of Scope）

- 图像同步（Phase 2）
- 富文本（Phase 2 评估）
- Android / iOS（Phase 3/4）
- 邀请二维码、踢出 UX 完善（Phase 2）
- 自动更新机制
- 多组管理（Phase 1 假设单组）

## 任务拆解

### T1 — Rust workspace 基建
- [ ] `core/Cargo.toml` workspace 配置
- [ ] `rust-toolchain.toml` 锁 stable
- [ ] `localclip-core` crate (`lib` + `cdylib` + `staticlib`)
- [ ] `localclip-cli` crate (`bin`)
- [ ] 接入 `tokio`, `tracing`, `thiserror`, `serde`, `prost`
- [ ] 基础 `cargo test` & `cargo run -p localclip-cli` 跑通

### T2 — Protobuf 定义
- [ ] `proto/localclip/v1/messages.proto` 写好 Envelope / Hello / Welcome / ClipboardEvent / Heartbeat
- [ ] `build.rs` 用 `prost-build` 编译
- [ ] Rust 端 `proto.rs` 导出生成类型

### T3 — 加密 / 添加码
- [ ] `crypto.rs`：BIP39 4 词 → HKDF → group_psk + group_id
- [ ] Ed25519 长期密钥对生成 + 序列化
- [ ] 内容哈希函数（xxHash64）
- [ ] 单元测试：相同添加码派生出相同 PSK

### T4 — 发现 (mDNS)
- [ ] `discovery.rs`：广播 `_localclip._tcp.local.` + TXT 记录
- [ ] 浏览同名服务，过滤 group_id 匹配的 peer
- [ ] 集成测试：两个进程互相发现（仍同机器，绑不同端口）

### T5 — 传输 (QUIC)
- [ ] `transport.rs`：基于 `quinn`，服务端 + 客户端
- [ ] 自签证书 + TLS-PSK external PSK
- [ ] 多 stream：控制 stream + 事件 stream
- [ ] 重连逻辑

### T6 — 协议状态机
- [ ] `protocol/handshake.rs`：Hello/Welcome 交换
- [ ] `protocol/events.rs`：ClipboardEvent 收发
- [ ] `protocol/anti_loopback.rs`：哈希环 + TTL
- [ ] Heartbeat & 离线判定（15s 阈值）
- [ ] 序列号管理 + 去重表

### T7 — 持久化
- [ ] `storage.rs` 用 `redb`：
  - 表 `device_identity`：本机长期密钥
  - 表 `groups`：当前所在组的 group_psk + 成员设备 ID 列表
  - 表 `recent_events`：(sender, seq) 去重，TTL 1h
- [ ] 启动时加载；变更时写入

### T8 — Engine 顶层 API
- [ ] `engine.rs`：`LocalClipEngine`
  - `new(config_path) -> Self`
  - `start() -> Result<()>`
  - `stop()`
  - `get_add_code() -> String`（本机当前组的添加码）
  - `join_group(code: &str) -> Result<()>`
  - `leave_group()`
  - `list_peers() -> Vec<PeerInfo>`
  - `kick(device_id) -> Result<()>`
  - 事件回调：`on_clipboard_received(handler)`、`on_peers_changed(handler)`
- [ ] **本地剪贴板抽象**：Engine 不直接读写剪贴板，而是暴露：
  - `submit_local_clipboard(content)` — 各端原生层监听到变化后调
  - `on_clipboard_received(cb)` — Engine 把远端事件回调给原生层去写入

### T9 — CLI 工具 `localclip-cli`
- [ ] 子命令：
  - `cli new-group` → 输出添加码
  - `cli join <code>`
  - `cli list-peers`
  - `cli send <text>` 模拟本地剪贴板变化
  - `cli watch` 打印收到的远端事件
- [ ] **双进程脚本**：`scripts/dev-two-peers.sh` 同机器跑两个实例，自动加入同组，互发文本

### T10 — Windows Tauri 端
- [ ] `desktop-windows/src-tauri/Cargo.toml` 依赖本地 path 的 `localclip-core`
- [ ] `clipboard_win.rs`：注册 `AddClipboardFormatListener`，事件转 `Engine.submit_local_clipboard`
- [ ] `Engine.on_clipboard_received` → Win32 `SetClipboardData`
- [ ] 前端最小 GUI：
  - 上半屏：设备名 + 添加码（带"复制"按钮）
  - 下半屏：未入组 → 输入框 + "加入"按钮；已入组 → peer 列表（设备名 + 状态点）
- [ ] 任务栏托盘 + "退出"菜单项

## 验收

- [ ] **A**: 两台 Win 电脑同 WiFi，分别启动，A 显示添加码 → B 输入加入 → 双方在 peer 列表互相显示
- [ ] **B**: A 复制文本 "Hello" → B 系统剪贴板出现 "Hello" 可粘贴；反向亦然
- [ ] **C**: 连续复制 "A1" "A2" "A3" → B 端按顺序收到
- [ ] **D**: 同一文本连续复制两次 → 不会回环死循环
- [ ] **E**: 拔掉 A 的网线 → B 端 15s 内 peer 列表显示 A 为离线（置灰）
- [ ] **F**: A 重新连网 → B 端自动恢复在线状态
- [ ] **G**: 第三台 PC 用错误的添加码尝试加入 → 握手失败，A/B 不显示这台设备
- [ ] **H**: Wireshark 抓包确认负载已加密（看不到明文 "Hello"）

## 风险点

- TLS-PSK + QUIC 的 quinn 集成不算主流路径，可能踩坑；备选方案：QUIC 上裸跑 Noise NK 握手
- mDNS 在某些 WiFi 路由器上不稳；CLI 阶段加 "--manual-peer ip:port" 应急

## 完成定义

提交一个能在两台 Windows 上 1 行命令安装、双击启动后立即能用的 MSI。
