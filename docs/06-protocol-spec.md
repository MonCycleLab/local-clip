# 同步协议规范

> 协议版本：`v0.1.0`（草案，未冻结）

## 消息封装

所有线上消息使用 **Protobuf** 编码，外层用 QUIC stream 传输。每个 stream 一条消息（或多条事件流，由消息类型决定）。

```protobuf
syntax = "proto3";
package localclip.v1;

message Envelope {
  uint32 protocol_version = 1;
  bytes  sender_device_id = 2;   // 16B
  uint64 sequence         = 3;   // 单调递增，per-sender
  google.protobuf.Timestamp sent_at = 4;

  oneof payload {
    Hello             hello = 10;
    Welcome           welcome = 11;
    ClipboardEvent    clipboard = 12;
    ImageChunk        image_chunk = 13;
    Heartbeat         heartbeat = 14;
    KickNotice        kick = 15;
  }

  bytes signature = 99;          // Ed25519 over (payload bytes)
}
```

## 设备发现

### mDNS 服务
- 服务类型：`_localclip._tcp.local.`
- TXT 记录：
  - `v=1`（协议版本）
  - `id=<base32 device_id>`（16B → 26 字符）
  - `name=<utf8 device_name>`
  - `gid=<base32 group_id>`（8B 组 ID，由 group_psk 派生）

设备只对外宣告自己的 `group_id`；不在同组的设备直接忽略。

### 端口
QUIC 监听端口：随机分配（mDNS SRV 记录广播实际端口）

## 添加码 → 组密钥派生

```
add_code = "alpha beta gamma delta"   // 4 个 BIP39 单词

seed = HKDF-SHA256(
    salt: "localclip.v1.group",
    ikm:  utf8_bytes(add_code 标准化后)
)

group_psk = seed[0..32]      // 32B 组对称密钥
group_id  = seed[32..40]     // 8B 公开组 ID
```

添加码本身从不上网；只用本地派生。

## 握手

复用 QUIC 自带的 TLS 1.3，配合 PSK extension（RFC 8773）：

1. 客户端连接服务端的 QUIC endpoint
2. TLS 握手使用 `group_psk` 作为外部 PSK
3. 握手成功 = 双方都知道添加码
4. 应用层补一轮设备身份交换：
   - `Hello { device_id, device_name, ed25519_pubkey }`
   - `Welcome { device_id, device_name, ed25519_pubkey, accepted: bool }`
5. 任一方可以拒绝（如对端已被踢出黑名单）

握手成功后，连接长期保持；后续所有消息都在这条连接上。

## 剪贴板事件

```protobuf
message ClipboardEvent {
  enum ContentType { TEXT = 0; IMAGE = 1; URL = 2; }
  ContentType type = 1;
  uint64 content_hash = 2;       // xxHash64 of normalized content
  uint32 total_size = 3;

  oneof body {
    string text = 10;             // type=TEXT/URL
    ImageRef image = 11;          // type=IMAGE
  }
}

message ImageRef {
  string mime = 1;          // "image/png" / "image/jpeg"
  uint32 width = 2;
  uint32 height = 3;
  bytes  hash = 4;          // 完整图像内容哈希（用于 ImageChunk 索引）
  uint32 chunk_count = 5;
}

message ImageChunk {
  bytes  image_hash = 1;
  uint32 chunk_index = 2;
  bytes  data = 3;          // ≤ 64KB
  bool   last = 4;
}
```

- 文本：直接放在 `text` 字段
- 图像：先发 `ClipboardEvent` 携带 `ImageRef`（元数据），再发若干 `ImageChunk`
- 接收方可对已知 `image_hash` 直接复用（去重）

## 心跳与离线判定

- 每 5s 发一次 `Heartbeat`
- 连续 15s 收不到 → 标记 peer 为离线
- 离线 peer 保留在 UI 列表中（置灰）

## 踢出

被踢出方收到 `KickNotice` 后：
- 立即停止与该组通信
- 从本地配置中移除该组
- UI 提示"已被 XX 踢出 YY 组"

踢出操作只需组内任一台设备发起；其他设备同步更新黑名单。

## 序列号与去重

每个发送方维护单调递增 `sequence`。接收方对每个 `(sender, sequence)` 去重。

理由：QUIC 已经保证 stream 内顺序，但允许了多 stream；若同一设备从两个网络（如 WiFi 切换）发出消息可能乱序。

## 协议演化

- `protocol_version` 字段允许未来升级
- 不同版本设备相遇时：取双方最小版本作为协商版本；如最小版本不支持 `ClipboardEvent v2` 等扩展，降级
- 实战策略：每次升级保持 N-1 兼容；N-2 直接拒绝并提示用户更新

## 安全模型

| 威胁 | 防御 |
|---|---|
| 局域网内嗅探者读取剪贴板 | QUIC TLS-PSK 加密 |
| 未授权设备伪装入组 | 必须有添加码 → group_psk |
| 重放攻击 | 序列号 + 时间戳 |
| 一台设备被入侵泄露 PSK | 添加码可旋转；设备级踢出 |
| 长期监听学习添加码 | 添加码不上网；离线暴力破解需 BIP39 4词 ≈ 2048^4 ≈ 2^44，加上 HKDF 慢化设计成本高 |

未覆盖：物理拿到设备的攻击者能读 Keychain / Keystore 的存储。这超出本工具防御范围。
