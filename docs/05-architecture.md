# 系统架构

## 总览图

```
┌─────────────────────────────────────────────────────────────┐
│                  localclip-core (Rust)                       │
│  ┌───────────┐ ┌──────────┐ ┌──────────┐ ┌──────────────┐  │
│  │ Discovery │ │  Crypto  │ │Transport │ │   Protocol   │  │
│  │  (mDNS)   │ │  (HKDF)  │ │  (QUIC)  │ │ State Machine│  │
│  └───────────┘ └──────────┘ └──────────┘ └──────────────┘  │
│  ┌───────────┐ ┌──────────┐ ┌──────────────────────────┐    │
│  │  Storage  │ │  FFI API │ │    Event Bus (broadcast) │    │
│  │  (redb)   │ │ (UniFFI) │ │                          │    │
│  └───────────┘ └──────────┘ └──────────────────────────┘    │
└─────────────────────────────────────────────────────────────┘
        ▲ FFI               ▲ FFI                  ▲ FFI
        │                   │                      │
┌──────┴───────┐  ┌─────────┴─────────┐   ┌─────┴────────┐
│   Windows    │  │   macOS / iOS     │   │   Android    │
│  (Tauri 2)   │  │  (SwiftUI +       │   │   (Kotlin    │
│              │  │   LocalClipKit)   │   │   Compose)   │
│ - Clipboard  │  │ - NSPasteboard /  │   │ - Accessib.  │
│   Listener   │  │   UIPasteboard    │   │   Service    │
│ - UI Shell   │  │ - UI / Menu bar   │   │ - UI Shell   │
└──────────────┘  └───────────────────┘   └──────────────┘
```

## 数据流：剪贴板复制 → 同步到另一台设备

```
[设备 A: 用户复制文本]
       │
       ▼
[A 平台原生剪贴板监听器]
       │ 拿到内容
       ▼
[A 核心: ClipboardEvent { content, hash, source=A, seq=N }]
       │
       │ 1. 检查本地"刚刚写入"哈希环（防回写）
       │ 2. 持久化 (seq, hash) 到本地最近事件表
       ▼
[A 核心: 协议状态机 broadcast 给组内所有在线 peer]
       │
       │ QUIC stream / Protobuf 帧
       ▼
[B 核心: 接收 ClipboardEvent]
       │
       │ 1. 验证签名 / PSK
       │ 2. 检查 (source, seq) 是否已处理过
       │ 3. 检查 hash 是否等于本地最近写入
       ▼
[B 核心: 通过 FFI 回调通知 B 端 UI 层]
       │
       ▼
[B 平台原生剪贴板写入]
       │
       │ 同时把这个 hash 推入"刚刚写入"哈希环（防回写）
       ▼
[完成]
```

## 模块职责

### Rust 核心 (`localclip-core`)
- **discovery**：mDNS 服务广播 + 浏览；输出 peer 地址 + 设备名
- **crypto**：HKDF 派生组 PSK；事件签名/验签；可选内容加密
- **transport**：QUIC 服务端 + 客户端；管理与每个 peer 的连接；自动重连
- **protocol**：状态机 —— 握手、Hello/Welcome、剪贴板事件、心跳、踢出
- **storage**：本地持久化 —— 设备组成员、长期身份密钥、最近 N 条事件去重表
- **event_bus**：本地事件总线，把"收到的剪贴板"通知 UI 层
- **ffi**：UniFFI `.udl` 定义 → 暴露 `LocalClipEngine` 给各端
- **防回写哈希环**：每次写入本地剪贴板前把哈希塞进环；监听器看到环里的哈希就跳过

### 各端原生层
仅做两件事：
1. **平台 I/O**：剪贴板读 / 写；UI 渲染；通知
2. **绑定核心**：通过 UniFFI 生成的接口调用核心，监听核心回调

不重复实现协议 / 加密 / 发现等逻辑。

## 线程模型

- Rust 核心内：单一 tokio runtime，多任务异步
- FFI 边界：UniFFI 的回调跨语言投递，原生层需要确保在 UI 线程 marshalling
  - iOS/macOS：`DispatchQueue.main.async`
  - Android：`Handler(Looper.getMainLooper())` 或 Compose 的 `Dispatchers.Main`
  - Windows/Tauri：Tauri 自带的事件投递

## 设备身份

- 首次启动生成 Ed25519 长期密钥对，存本地（受 Keychain / Android Keystore / DPAPI 保护）
- 设备 ID = SHA-256(公钥) 前 16 字节
- 设备名：默认主机名，可自定义

## 配对流程（握手）

```
A 显示添加码 W1 W2 W3 W4 (BIP39 4词)
B 输入相同添加码

A 和 B 各自 HKDF(W1..W4) → group_psk

[B 通过 mDNS 找到 A]

B → A:  ClientHello { B_pubkey, nonce_B }
A → B:  ServerHello { A_pubkey, nonce_A, sig(group_psk, transcript) }
B 验签 → A → B: 互换 ack

之后用 (group_psk + Ed25519) 派生会话密钥
```

加入成功后 A 把 B 的 pubkey 加入本地组成员表，反之亦然。
添加码可以一次性失效（用一次后旋转），也可以保留长期，由 UI 设置决定。

## 防回写细节

最容易的 bug：A 复制 → 同步到 B → B 写入本地剪贴板 → B 的监听器认为这是用户的新复制 → 又广播回 A → 死循环。

实现：

```rust
struct AntiLoopback {
    recent_hashes: VecDeque<(Hash, Instant)>,  // 最近 N=32 个写入的哈希 + 时间
    ttl: Duration,                              // 默认 2s
}

// 收到远端事件，写入本地剪贴板前：
anti_loopback.record(hash);
write_to_system_clipboard(content);

// 本地监听器拿到新内容时：
let hash = hash_of(content);
if anti_loopback.contains_within_ttl(hash) {
    return;  // 这是我们刚写入的，不广播
}
broadcast(content);
```

加 TTL 是为了应对"用户连续两次复制同一段内容"的边缘情况。
