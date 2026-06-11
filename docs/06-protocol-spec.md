# 同步协议规范

> 协议版本：`v1`（与代码里的 `PROTOCOL_VERSION` 常量保持一致）

## 总览

| 层 | 选择 |
|---|---|
| 设备发现 | mDNS / DNS-SD（`mdns-sd` crate） |
| 传输 | **TCP**（`tokio::net::TcpStream`） |
| 握手 | 公开 nonce 交换 → HKDF-SHA256 派生会话密钥 |
| 帧加密 | **ChaCha20-Poly1305**，每帧新生成 12 字节 nonce |
| 消息编码 | **JSON**（`serde_json`），二进制负载（图像）字段用 base64 |
| 鉴权 | 组 PSK 派生自添加码；不在同组的设备解密失败 |

## 添加码 → 组 PSK 派生

```
add_code  = "427315"            // 6 位数字字符串
normalized = 去除空白/连字符，留下纯数字

PSK = HKDF-SHA256(
    salt:  "localclip-group-v1",
    ikm:   normalized.bytes,
    info:  "psk",
).expand(32)                    // 32 字节组对称密钥

gfp = SHA-256(PSK)[..8]         // 8 字节公开组指纹，可上 mDNS
```

添加码本身**从不上网**；只用本地派生。`gfp`（组指纹）是从 PSK 派生出的公开 8 字节值，挂在 mDNS TXT 记录里给同组设备做过滤，但因为是哈希后的截断，本身不暴露 PSK。

> **熵的取舍**：6 位数字 ≈ 20 bits 熵。攻击者要破解需先在同 LAN 上（mDNS 才能到达），然后暴力枚举 100 万次。本工具的威胁模型是友好的小型 LAN，这个强度合适；若未来想加固，把 HKDF 换成 Argon2 即可，单点修改不影响 UI。

## 设备发现

### mDNS 服务
- 服务类型：`_localclip._tcp.local.`
- TXT 记录（小写键，UTF-8 值）：
  - `v=1`（协议版本）
  - `did=<device_id>`（12 字符十六进制 / UUID 前缀，UTF-8 字符串）
  - `name=<utf8 device_name>`
  - `gfp=<hex(SHA-256(PSK)[..8])>`（组指纹，16 字符十六进制）

设备只对外宣告自己的 `gfp`；浏览端在收到 `ServiceResolved` 时按 `gfp` 字段过滤，**非同组直接忽略**。

### 端口
TCP 监听端口：首次启动随机分配 → 持久化（macOS UserDefaults / Windows config / Android SharedPreferences）→ 下次启动复用。
若持久化端口被占用，回退到临时端口并重新持久化。
实际端口通过 mDNS SRV 记录广播。

### 多地址处理
mDNS 通常会把设备的**每张网卡**地址都报上来（WiFi IPv4 / IPv6 全球 / IPv6 link-local / VPN tunnel / 蜂窝……），且很多不可路由。`DiscoveredPeer` 携带 `addrs: Vec<IpAddr>`，节点拨号时**逐个尝试**：

- 跳过 IPv6 link-local（`fe80::*`，没 scope id 拨不通）
- 跳过 IPv6 loopback
- IPv4 优先于 IPv6
- 每次 connect 设 3 秒超时
- 任一地址成功握手即停止

## 握手

握手不直接套 TLS，是个轻量自起协议；目标是双方派生出**同一把会话密钥**。攻击者就算抓到全部握手报文，没有 PSK 也派生不出会话密钥。

```
              <16B 帧前的明文握手>
Dialer    →   Acceptor:   MAGIC(4)='LCLP' || version(4 LE) || nonce_dialer(16)
Acceptor  →   Dialer:     MAGIC(4)='LCLP' || version(4 LE) || nonce_acceptor(16)

双方：
  salt_32 = sorted(nonce_dialer, nonce_acceptor) 拼接   // 32 字节
  sessionKey = HKDF-SHA256(
      salt: salt_32,
      ikm:  PSK,
      info: "session-v1",
  ).expand(32)
```

`sorted()` 确保双方派生出**相同**的 salt 顺序，不依赖谁是 dialer。
版本号不匹配 → 立即关闭（无加密）。

之后所有消息走加密帧。

### 加密帧格式

```
+-------------------+-------------------+-----------------+
| length (4B LE)    | nonce (12B)       | ciphertext (N B)|
+-------------------+-------------------+-----------------+
```

- `length`：`nonce + ciphertext` 总字节数（**不含**长度字段本身），最大 `MAX_FRAME_BYTES = 48 MiB`
- `nonce`：每帧随机生成 12 字节
- `ciphertext`：ChaCha20-Poly1305(key=sessionKey, nonce=nonce, plaintext=JSON 字节, aad=空)；包含 16 字节认证 tag

解密失败（认证 tag 不通过）→ 连接关闭、peer 重连扫描接管。

## 消息层

握手完成后第一条消息双方各发一个 `Hello`：

```json
{ "type": "Hello",
  "protocol_version": 1,
  "device_id": "...",
  "device_name": "...",
  "group_fingerprint": "<hex>"   // 二次校验：和 mDNS 里 gfp 应该一致
}
```

`group_fingerprint` 不一致 → 关闭（防 PSK 撞车情况下的串扰）。
对端 `device_id == 我自己的 device_id` → 关闭（防自环）。

之后剪贴板事件：

```json
{ "type": "ClipUpdate",
  "source": "<device_id>",            // 始发设备
  "seq": 12,                          // per-source 单调递增
  "timestamp_ms": 1736812800123,
  "content_hash": "<hex sha-256>",    // payload.raw_bytes() 的 SHA-256
  "payload": { ... }                  // 见下
}
```

`payload` 是个 tagged union：

```json
// 文本
{ "kind": "text", "text": "..." }

// 图像
{ "kind": "image",
  "format": "png",
  "width": 1920,
  "height": 1080,
  "data": "<base64 of PNG bytes>"
}
```

### 图像传输：整帧

图像作为 **`ClipUpdate.payload` 内一个 base64 字段**发送，**不分块**。

- **原始字节硬上限**：`MAX_IMAGE_BYTES = 32 MiB`（覆盖 5K Retina 全屏截图等绝大多数场景）
- 超过 32 MiB → 发送端写 WARN 日志、丢弃这次广播，不影响后续
- base64 膨胀 ~33% → 帧体最大 ~43 MiB → 小于 `MAX_FRAME_BYTES = 48 MiB`
- 接收端通过 `content_hash` 去重，相同图像不重复写剪贴板

> 不分块的原因：剪贴板图像几乎都 < 10 MB，千兆 LAN 下 32 MiB 单帧 < 0.5 秒；分块带来的重组 / 乱序 / 部分失败 / 超时 / 进度上报代码成本远大于收益。**真到需要超大文件分块的场景**（Phase 5 的文件同步），单独引入新消息类型，不污染剪贴板路径。

### 心跳

```json
{ "type": "Ping" }
```

- 每 5 秒发一次（writer 任务里和 `out_rx.recv()` 用 `tokio::select!` 并行）
- 接收端单纯丢弃，**作用是续命读循环**——`reader.recv()` 包了 `tokio::time::timeout(15s, ...)`，超时即判定 peer 死亡、关闭连接、`mark_peer_offline_if_session_matches`、reconnect sweep 接管

## 防回写 + 去重

`LoopbackGuard`（`core/localclip-core/src/protocol.rs`）：

```rust
pub struct LoopbackGuard {
    seen: VecDeque<(Instant, [u8; 32])>,
    ttl: Duration,        // 默认 30 秒
    capacity: usize,      // 默认 256
}
```

`broadcast_text` / `broadcast_image` 进入时：

1. 算 `content_hash`
2. `was_recent(&hash)` → 是 → 丢弃（这是刚收到或刚广播过的）
3. `remember(hash)` 后才发出

`run_peer_session` 收到 `ClipUpdate` 时：

1. 解 hex 出 `content_hash`
2. `was_recent` → 是 → 丢弃
3. `remember(hash)` 后投递 `NodeEvent::ClipReceived`

宿主侧（macOS/Windows/Android）写剪贴板前会再置 `suppressNextClip` 标志做辅助防御。两道闸足够。

## 重连 / 离线判定

- **应用层心跳超时（15s）** 是认定 peer 离线的**主**机制
- mDNS `ServiceRemoved` 事件**不**触发 offline（mdns-sd 的记录缓存到期会反复触发，不可靠）
- TCP EOF → 立即 mark_offline，reconnect sweep 5 秒内尝试重连
- Reconnect sweep（每 5 秒）：对 `discovered` 里所有"无 outbox" 的 peer，按 dial 端规则（小 device_id 主拨）轮询 `dial_any`，每个地址 3 秒超时

## 踢出（Kick）

设计为**本地 blocklist**，不走协议消息：

- 用户在 GUI 点踢出 → 本机加入 blocklist（持久化）+ 关闭与该 peer 的当前会话 + 从 `peers` map 移除 + 不再 dial 它 + 收到该 peer 的入连接也直接拒绝
- 真要硬隔离（不允许重新加入）：用户点 "New group" 重新生成添加码、只把新码发给保留下来的设备

不引入"广播 kick 通知"消息，理由：
- 节省一种消息类型
- 被踢方知不知道无所谓——它发的内容到不了我们就行
- "全组共识踢出" 在 P2P + 添加码模型里本来就办不到（攻击者再开一个组就是了），所以追求全组一致没有意义

## 协议演化

- `Hello.protocol_version` 字段让未来升级有路径
- 新增消息类型 = 加新 enum variant + serde 自动反序列化未知字段不报错（旧版客户端忽略）
- 弃用字段 = 保留兼容若干版本

## 安全模型

| 威胁 | 防御 |
|---|---|
| 局域网内嗅探者读取剪贴板 | TCP 之上 ChaCha20-Poly1305 加密；没 PSK 解不开 |
| 未授权设备伪装入组 | 必须有添加码 → 派生不出 PSK 就握不了手 |
| 篡改攻击 | ChaCha20-Poly1305 AEAD，篡改后认证 tag 失败 → 连接关闭 |
| 重放攻击 | session_id 每连接新生成；旧会话密文换会话不能复用；`LoopbackGuard` 兜底 |
| 一台设备被入侵泄露 PSK | 用户点 "New group" 旋转添加码、把新码发给保留的设备 |
| 长期监听学习添加码 | 添加码不上网；离线暴力破解需 6 位数字 ≈ 10^6，但攻击者**必须先在 LAN 上**才能利用——同 LAN 已经能 ARP / port-scan，威胁模型相符 |

**未覆盖**：
- 物理拿到设备的攻击者能读 Keychain / DPAPI / EncryptedSharedPreferences 的存储。超出本工具防御范围
- 同组的恶意成员（你自愿邀请进来又翻脸的同事）。被信任的设备本来就有完整权限，靠 "New group" 旋转码踢人，不靠加密
