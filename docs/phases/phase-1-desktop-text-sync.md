# Phase 1 — 协议骨架 + 桌面双端文本同步 PoC

> **状态：✅ 已完成（macOS SwiftUI + Windows Tauri 两端都已实现并通过 e2e 冒烟）**

## 目标

**两台桌面设备（任意组合：两台 Win、两台 Mac、或 Win+Mac）在同一 WiFi 下，能够通过 6 位数字添加码加入同一设备组，自动同步纯文本剪贴板内容。**

完成此 Phase 后应能实测：A 复制 → B 自动出现，反向亦然；GUI 显示组内在线设备列表。

## 范围（In Scope）

- Rust 核心库 `localclip-core` 的最小可用版本
  - mDNS 发现（`mdns-sd`）
  - 6 位数字添加码 → 组 PSK 派生（HKDF-SHA256）
  - TCP 传输 + 自起握手（公开 nonce 交换 + HKDF 出会话密钥）+ 每帧 ChaCha20-Poly1305 加密
  - 设备身份握手（Hello 互换 + group_fingerprint 二次校验）
  - 文本 ClipUpdate 收发
  - 防回写哈希环（LoopbackGuard：256 条 / 30s TTL）
  - 心跳（5s ping）+ 离线判定（15s 超时）
  - **持久化下放给宿主**——核心库不再实现持久化层（设备 id、添加码、blocklist、端口由各端原生加密存储 API 处理）
- 调试 CLI `localclip-cli`：双进程跑两个 peer
- **桌面端二选一**（实际两条路径都走了）：
  - **优先路径（per docs，实际后做）**：Windows Tauri 端 + 剪贴板监听 + 最小 GUI（同进程链接，无 FFI）
  - **备选路径（实际先做）**：macOS SwiftUI 端 + 手写 C ABI（`localclip-ffi`）

## 不在范围（Out of Scope）

- 图像同步（Phase 2）
- 富文本（暂不评估）
- Android / iOS（Phase 3/4）
- 踢出 UX 完善（Phase 2）
- 自动更新机制（Phase 5）
- 多组管理（假设单组）
- Ed25519 长期身份密钥 / 签名（已主动放弃，详见 08-risks.md）

## 任务拆解

### T1 — Rust workspace 基建
- [x] `core/Cargo.toml` workspace 配置（成员：localclip-core / -cli / -ffi / -jni）
- [x] `localclip-core` crate（`lib.rs` 模块化导出）
- [x] `localclip-cli` crate（`bin`）
- [x] 接入 `tokio`, `tracing`, `thiserror`, `anyhow`, `serde`, `serde_json`, `chacha20poly1305`, `hkdf`, `sha2`, `mdns-sd`, `hex`, `base64`
- [x] `cargo test` 跑通

### T2 — 消息编码
- [x] **JSON via `serde_json`**（不引入 Protobuf）
- [x] 消息类型用 Rust enum：`Message::Hello / ClipUpdate / Ping`
- [x] 二进制负载（Phase 2 的图像）用 base64 字段 + `#[serde(with = "b64")]`

### T3 — 加密 / 添加码
- [x] `crypto.rs`：6 位数字添加码归一化 → HKDF-SHA256 → 32 字节 PSK
- [x] 内容哈希函数：SHA-256（取 32 字节，hex 编码后传输）
- [x] 会话密钥派生：HKDF(salt=sorted(nonceA, nonceB), ikm=PSK, info="session-v1")
- [x] ChaCha20-Poly1305 加解密
- [x] 单元测试：相同添加码派生出相同 PSK；不同添加码派生出不同 PSK；篡改帧解密失败

### T4 — 发现 (mDNS)
- [x] `discovery.rs`：广播 `_localclip._tcp.local.` + TXT 记录（`v` / `did` / `name` / `gfp`）
- [x] 浏览同名服务，按 `gfp` 过滤
- [x] DiscoveredPeer 携带多地址 `addrs: Vec<IpAddr>`

### T5 — 传输 (TCP)
- [x] `transport.rs`：基于 `tokio::net::TcpListener` / `TcpStream`
- [x] 20 字节握手 = MAGIC(4) + version(4 LE) + nonce(16)
- [x] 长度前缀加密帧：`len(4 LE) || nonce(12) || ciphertext`
- [x] `EncryptedReader` / `EncryptedWriter` 可拆分（并发读写）
- [x] 重连：Node 持多地址 + 5 秒重连扫描，3 秒 connect 超时，IPv4 优先、跳过 link-local

### T6 — Node + 协议状态机
- [x] `node.rs`：高层 Node 对象（accept loop、拨号、会话管理）
- [x] `protocol.rs`：消息定义 + LoopbackGuard
- [x] Hello 互换 + group_fingerprint 二次校验
- [x] ClipUpdate 收发 + 防回写
- [x] 心跳 5s + 15s 超时
- [x] session_id 防止重复连接 cleanup 误伤新会话
- [x] blocklist（kick）支持

### T7 — 持久化策略
- [x] **不在核心做**——核心 NodeConfig 接收 `device_id` / `device_name` / `group_code` / `listen_port` / `blocked_device_ids`，由各宿主从平台原生加密存储读取
- [x] 各端把"已绑定端口"持久化下来，下次启动复用（地址稳定，便于重连）

### T8 — Node 顶层 API
- [x] `Node::start(NodeConfig) -> (Arc<Node>, mpsc::UnboundedReceiver<NodeEvent>)`
- [x] `broadcast_text(text)` / `broadcast_image(format, w, h, bytes)`
- [x] `block_device(id)` / `unblock_device(id)` / `peers()`
- [x] `listen_port()` 给宿主查实际端口
- [x] 事件类型：`PeerOnline` / `PeerOffline` / `ClipReceived`

### T9 — FFI 暴露
- [x] `localclip-ffi`（C ABI）：staticlib + cdylib；含手写头文件 `localclip.h`
- [x] 函数：`lc_node_start` / `lc_node_free` / `lc_node_broadcast_text` / `lc_node_broadcast_image` / `lc_node_poll_event` / `lc_node_peers_json` / `lc_node_block_device` / `lc_node_unblock_device` / `lc_node_listen_port` / `lc_string_free` / `lc_init_logging` / `lc_generate_group_code`
- [x] 事件作为 JSON 字符串经 `pollEvent` 拉取（宿主定时器轮询）

### T10 — CLI 工具 `localclip-cli`
- [x] 子命令：`serve --name N [--code C] [--port P] [--id ID]`、`gen-code`
- [x] stdin 互动协议：纯文本 = 广播文本；`@img <path>` = 广播图像文件；`@kick <id>` / `@unkick <id>` = 黑名单控制
- [x] **冒烟脚本**：`scripts/smoke_two_processes.sh` 同机器跑两个 CLI 实例，自动加入同组，文本互发

### T11 — Windows Tauri 端
- [x] `desktop-windows/src-tauri/Cargo.toml` 依赖本地 path 的 `localclip-core`
- [x] 剪贴板监听：`clipboard-master` crate（Windows 下底层是 `AddClipboardFormatListener`，macOS dev 预览下是 NSPasteboard 观察）
- [x] 剪贴板读写：`arboard` crate（跨平台）
- [x] Tauri commands：`get_state` / `join_group` / `new_group` / `rename_device` / `kick`
- [x] Tauri 事件：`localclip://state`（推 UiState 给前端）
- [x] Svelte UI：两栏布局（上：设备名 + 添加码 + 复制按钮；下：成员列表 + 踢出按钮 + Add / Join dialog）

### T12 — macOS SwiftUI 端
- [x] SPM 包（`desktop-macos/LocalClipMac/Package.swift`），通过 `linkerSettings.unsafeFlags` 把 `liblocalclip_ffi.a` 静态链入
- [x] CLocalClip 系统库 target + module.modulemap + 复制的头文件
- [x] LocalClipCore.swift 包装 OpaquePointer + nativePollEvent 循环
- [x] PasteboardMonitor.swift：NSPasteboard.changeCount 轮询（~400ms）+ 抑制下次自写变化
- [x] AppState.swift：MainActor 状态机；事件轮询；持久化（UserDefaults + Keychain）
- [x] ContentView.swift：SwiftUI 两栏布局
- [x] `scripts/build_macos_app.sh`：SPM build → 组装 .app → ad-hoc 签名

## 验收

- [x] **A**: 两台桌面机同 WiFi，分别启动，A 显示添加码 → B 输入加入 → 双方在 peer 列表互相显示
- [x] **B**: A 复制文本 "Hello" → B 系统剪贴板出现 "Hello" 可粘贴；反向亦然
- [x] **C**: 连续复制 "A1" "A2" "A3" → B 端按顺序收到
- [x] **D**: 同一文本连续复制两次 → 不会回环死循环
- [x] **E**: 拔掉 A 的网线 → B 端 15s 内 peer 列表把 A 移除
- [x] **F**: A 重新连网 → B 端自动恢复显示 A
- [x] **G**: 第三台机用错误的添加码尝试加入 → 握手失败（解密 tag 不通过），A/B 不显示这台设备
- [x] **H**: Wireshark 抓包确认负载已加密（看不到明文）

冒烟脚本：
- `scripts/smoke_two_processes.sh`（CLI ↔ CLI）
- `scripts/smoke_macos_gui.sh`（macOS GUI ↔ CLI；v0.4.0 已删除）
- `scripts/smoke_reconnect_kick.sh`（重连 + 踢出）

## 风险点

- mDNS 多地址 + IPv6 link-local 噪音 → 节点持多地址、IPv4 优先、跳过 link-local（详见 08-risks.md R5）
- mDNS 在某些企业 WiFi 路由器上不稳；CLI 阶段可加 `--manual-peer ip:port` 应急（Phase 5）

## 完成定义

提交一个能在 macOS / Windows 上 1 行命令构建并双击启动的 .app / .msi，且两台机器同 WiFi 下立即能互发文本剪贴板。
