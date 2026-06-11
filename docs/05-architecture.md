# 系统架构

## 总览图

```
┌─────────────────────────────────────────────────────────────┐
│                  localclip-core (Rust)                       │
│  ┌───────────┐ ┌──────────┐ ┌──────────┐ ┌──────────────┐  │
│  │ Discovery │ │  Crypto  │ │Transport │ │   Node /     │  │
│  │  (mDNS)   │ │  (HKDF + │ │   (TCP   │ │   Protocol   │  │
│  │           │ │  ChaCha) │ │  + AEAD) │ │ State Machine│  │
│  └───────────┘ └──────────┘ └──────────┘ └──────────────┘  │
│  ┌──────────────────────────────┐ ┌────────────────────┐    │
│  │     Embed (JSON encoders     │ │  Event Channel     │    │
│  │     shared by FFI/JNI hosts) │ │  (mpsc::Unbounded) │    │
│  └──────────────────────────────┘ └────────────────────┘    │
└─────────────────────────────────────────────────────────────┘
        ▲ C ABI            ▲ C ABI               ▲ JNI
        │ (localclip-ffi)  │ (localclip-ffi)     │ (localclip-jni)
┌──────┴───────┐  ┌─────────┴─────────┐   ┌─────┴────────┐
│   Windows    │  │   macOS / iOS     │   │   Android    │
│  (Tauri 2)   │  │  (SwiftUI +       │   │   (Kotlin    │
│   in-proc    │  │   LocalClipKit)   │   │   Compose)   │
│ - Clipboard  │  │ - NSPasteboard /  │   │ - Accessib.  │
│   Listener   │  │   UIPasteboard    │   │   Service    │
│ - UI Shell   │  │ - UI / Menu bar   │   │ - UI Shell   │
│ - DPAPI      │  │ - Keychain        │   │ - Encrypted  │
│              │  │                   │   │   SharedPrefs│
└──────────────┘  └───────────────────┘   └──────────────┘
```

Windows 端是 Tauri 2，Rust 后端直接链 `localclip-core`，**不走 FFI**；macOS / iOS / Android 通过手写的 C ABI 或 JNI 桥访问核心。

## 数据流：剪贴板复制 → 同步到另一台设备

```
[设备 A: 用户复制文本]
       │
       ▼
[A 平台原生剪贴板监听器]
       │ 拿到内容
       ▼
[A 核心: broadcast_text(text)]
       │
       │ 1. 检查 LoopbackGuard（最近 30s / 256 条内容哈希）
       │    命中 → 静默丢弃
       │ 2. 把 hash 推入 LoopbackGuard
       │ 3. 构造 ClipUpdate { source=A, seq=N, ts, hash, payload }
       ▼
[A 核心: send_to_all(...) 给所有在线 peer]
       │
       │ TCP + ChaCha20-Poly1305 加密帧 / JSON 序列化
       ▼
[B 核心: 反序列化 ClipUpdate]
       │
       │ 1. AEAD 自带认证（解密失败 → 丢弃）
       │ 2. 检查 LoopbackGuard：hash 已见过 → 丢弃
       │ 3. 把 hash 推入 LoopbackGuard
       ▼
[B 核心: 通过事件通道发 NodeEvent::ClipReceived 给宿主]
       │
       ▼
[B 宿主: 通过 C ABI / JNI 收到事件 → 写本地剪贴板]
       │
       ▼
[B 平台原生剪贴板写入]
       │
       │ 写入前打"suppress next change"标志
       │ 监听器看到自己写入的变化 → 不再广播
       ▼
[完成]
```

## 模块职责

### Rust 核心 (`localclip-core`)
- **discovery**：`mdns-sd` 广播 + 浏览 `_localclip._tcp.local.`；TXT 记录里带 `gfp`（组指纹 = SHA-256(PSK)[..8]）+ 设备 ID + 设备名 + 协议版本；浏览时按 `gfp` 过滤，只输出**同组** peer
- **crypto**：6 位数字添加码归一化 → HKDF-SHA256 → 32 字节组 PSK；ChaCha20-Poly1305 帧加解密；会话密钥派生（HKDF over PSK + sorted nonces）；内容哈希（SHA-256）
- **transport**：TCP 监听 + 拨号；20 字节握手（magic + version + 16 字节随机 nonce）→ 双方 HKDF 出会话密钥；加密帧 = `len(4) || nonce(12) || ciphertext`；可拆分成 `EncryptedReader` / `EncryptedWriter` 给并发读写用
- **node**：高层 Node 对象 —— accept loop / 主动拨号 / 多地址尝试 / 5 秒重连扫描 / 会话级 5 秒心跳 + 15 秒超时 / `session_id` 防止"重复连接 cleanup 误伤新会话"的竞态 / blocklist（kick）
- **protocol**：消息类型（`Hello` / `ClipUpdate` / `Ping`）+ `ClipPayload`（`Text` / `Image`）+ `LoopbackGuard`（hash 环 + TTL）
- **embed**：`event_to_json` / `peers_to_json` —— 共享给 FFI / JNI 用，保证两端事件 JSON 格式一致

### FFI 暴露
- **`localclip-ffi`**：C ABI，编译成 staticlib + cdylib。给 SwiftUI 端用（macOS / iOS），头文件手写在 `core/localclip-ffi/include/localclip.h`
- **`localclip-jni`**：JNI，编译成 cdylib。给 Kotlin 端用，符号名 `Java_com_localclip_android_NativeBridge_*`

两个 crate 都把核心包成一个 opaque pointer（`LcNode` 或 `jlong`），通过 `lc_node_poll_event` / `nativePollEvent` 拉取事件 JSON。

### 各端原生层职责

仅做三件事：
1. **平台 I/O**：剪贴板读 / 写；UI 渲染；通知
2. **加密存储添加码**（Keychain / DPAPI / EncryptedSharedPreferences）
3. **桥接核心**：通过 C ABI / JNI 调用核心、定时轮询事件队列、按事件类型更新 UI 或写剪贴板

不重复实现协议 / 加密 / 发现等逻辑。

## 线程模型

- Rust 核心内：单一 tokio 多线程 runtime（FFI 持久化全局），所有异步任务（accept loop、discovery、重连扫描、每个 peer 的 reader/writer 任务）都跑在这上面
- 事件队列：`mpsc::UnboundedChannel<NodeEvent>` —— 核心异步任务写入，宿主同步 poll
- 宿主拉取事件 → 投递到 UI 线程：
  - iOS/macOS：`DispatchQueue.main.async` / SwiftUI `@MainActor`
  - Android：Compose `Dispatchers.Main` / 主 Looper
  - Windows/Tauri：Tauri 的 `app.emit("localclip://state", ...)` 投递到 Webview 主线程

## 设备身份

- **device_id**：首次启动随机生成（12 字符十六进制 / UUID 前缀），持久化在本地原生加密存储里
- **device_name**：默认主机名，用户可在设置里改
- **没有长期非对称密钥**：身份只靠 device_id 字符串本身；防伪造由"必须在同 LAN 上 + 必须知道添加码"两道门兜底
- **真要硬隔离已知设备**：用户点 "New group" 重新生成 6 位添加码、只把新码发给保留下来的设备

## 配对流程

```
A 显示添加码 427315
B 输入相同添加码

A 和 B 各自:
  PSK   = HKDF-SHA256(salt="localclip-group-v1", ikm="427315",  info="psk")
  gfp   = SHA-256(PSK)[..8]      // 公开组指纹，可上 mDNS
  A 和 B 推导出相同 PSK 和 gfp

[mDNS 阶段]
  A 在 _localclip._tcp.local. 上广播 TXT 里包含 gfp
  B 浏览到 A，过滤 gfp 匹配 → 拿到 A 的 IP + 端口

[握手阶段]  (device_id 字典序小的一方拨号)
  Dialer  → Acceptor:  MAGIC(4) || version(4 LE) || nonce_a(16)
  Acceptor → Dialer:   MAGIC(4) || version(4 LE) || nonce_b(16)
  双方:
    sessionKey = HKDF-SHA256(salt=sorted(nonceA,nonceB), ikm=PSK, info="session-v1")

[Hello 交换]
  双方在已加密通道里各发一条 Hello { device_id, device_name, gfp_hex }
  对端 gfp 不匹配 → 立即关闭

[正式同步]
  之后任一方剪贴板变化 → ClipUpdate；
  每 5 秒互发一次 Ping 保活；
  连续 15 秒收不到任何消息 → 标记掉线、关闭连接、重连扫描接管
```

## 防回写细节

最容易的 bug：A 复制 → 同步到 B → B 写入本地剪贴板 → B 的监听器认为这是用户的新复制 → 又广播回 A → 死循环。

实现（在 `protocol::LoopbackGuard`）：

```rust
pub struct LoopbackGuard {
    seen: VecDeque<(Instant, [u8; 32])>,   // 最近 N=256 个内容哈希 + 时间
    ttl: Duration,                          // 默认 30s
}

// 收到远端事件，写入本地剪贴板前：
loopback.remember(hash);
write_to_system_clipboard(content);

// 本地监听器拿到新内容时：
let hash = content_hash(content);
if loopback.was_recent(&hash) { return; }    // 这是我们刚写入的，不广播
loopback.remember(hash);
broadcast(content);
```

宿主侧（macOS/Windows/Android）**还有一道**辅助开关：写完剪贴板后置 `suppressNextClip = true`，监听回调时若标志为真则消费掉。两道防御加在一起，防回写在四端实测都没有死循环。

加 TTL 是为了应对"用户连续两次复制同一段内容"的边缘情况——30s 之内同样内容只广播一次。
