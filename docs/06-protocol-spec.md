# 同步协议规范

> 协议版本：`v2`（与代码里的 `PROTOCOL_VERSION` 和握手的 `HANDSHAKE_VERSION` 常量保持一致）。v0.4.0 起使用；v1 设备不能和 v2 设备配对，v2 一侧会提示对方升级。设计依据见 `docs/v0.4.0/plan.md` §3。

## 总览

| 层 | 选择 |
|---|---|
| 设备发现 | mDNS / DNS-SD（`mdns-sd` crate） |
| 传输 | **TCP**（`tokio::net::TcpStream`） |
| 握手 | 明文版本号 + 公开 nonce 交换 → HKDF-SHA256 派生会话密钥 |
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

gfp = SHA-256(PSK)[..8]         // 8 字节组指纹，挂在 mDNS TXT 里
```

- 派生方式在 v2 里**完全不变**。salt 里的 `-v1` 是派生标签，不随协议版本变。将来真要换派生方式（比如 Argon2），要同时换 salt，并接受那时认不出旧组的设备。
- 添加码本身**从不上网**，只在本地派生。

### 已知限制：局域网内可以离线穷举组码

PSK 和 `gfp` 都是用公开算法（HKDF 加固定 salt、SHA-256）从 6 位码算出来的，组码只有 10^6 种（约 20 bits）。所以：

- 同一局域网里任何人收到 mDNS 广播里的 `gfp`，不用建立任何连接，1 秒内就能穷举出组码；
- 抓到一次握手（两个公开 nonce 加第一帧密文）也能用同样的办法穷举。

这和本工具的威胁模型「友好的小型 LAN」一致：攻击者必须先在同一局域网里。真正要堵住这条路，得把握手换成 PAKE（比如 CPace 或 SPAKE2），让低熵的码不能被离线验证；**单纯换 Noise 解决不了**（Noise 的 PSK 模式同样能用 10^6 个候选码离线验证）。这件事和 Phase 5 的 Noise 升级、公开发布前的安全评估一起看（`docs/08-risks.md`）。

由此推出的约束：**`gfp` 只能出现在局域网广播里，不能离开局域网**。不写日志（用户会把日志贴进公开的 issue），不写配置文件（桌面端的 `state.json` 存的是和组码无关的随机 `group_id`），不进崩溃报告。Hello 里的 `group_fingerprint` 在加密通道里传，能解开它的人本来就知道组码，不构成额外泄露。其他明文字段（TXT 里的 `did`、`name`、`v`、`os`，握手的 nonce）都和组码无关。

## 设备发现

### mDNS 服务
- 服务类型：`_localclip._tcp.local.`
- TXT 记录（小写键，UTF-8 值）：
  - `v=2`（协议版本，写的是 `PROTOCOL_VERSION`；缺省按 1 处理）
  - `did=<device_id>`
  - `name=<utf8 device_name>`
  - `gfp=<hex(SHA-256(PSK)[..8])>`（组指纹，16 字符十六进制）
  - `os=<platform>`（v2 新增：`macos` / `windows` / `linux` / `android` / `ios` / `cli`，给 UI 显示平台）

浏览端在收到 `ServiceResolved` 时按 `gfp` 过滤，**非同组直接忽略**。同组但 `v` 不等于 2 的设备**不拨号**，发出 `DiscoveryEvent::Incompatible { device_id, device_name, version }`，节点转成 `NodeEvent::PeerIncompatible`（见「版本不兼容」）。

### 端口
TCP 监听端口由宿主持久化（桌面端写在 `state.json`，移动端各自的本地存储），节点启动时先绑这个端口；被占用就退回临时端口，宿主读 `listen_port()` 后重新持久化。实际端口通过 mDNS SRV 记录广播。

### 多地址处理
mDNS 通常会把设备的**每张网卡**地址都报上来（WiFi IPv4 / IPv6 全球 / IPv6 link-local / VPN tunnel / 蜂窝……），且很多不可路由。`DiscoveredPeer` 携带 `addrs: Vec<IpAddr>`，节点拨号时**逐个尝试**：

- 跳过 IPv6 link-local（`fe80::*`，没 scope id 拨不通）
- 跳过 IPv6 loopback
- IPv4 优先于 IPv6
- 每次 connect 设 3 秒超时
- 任一地址成功握手即停止

> 已知限制：节点只监听 IPv4，只有 IPv6 的局域网能发现设备但连不上（`docs/08-risks.md`）。

## 握手

握手不直接套 TLS，是个轻量自起协议；目标是双方派生出**同一把会话密钥**。攻击者就算抓到全部握手报文，没有 PSK 也派生不出会话密钥（但见上面的「离线穷举」）。

```
              <明文握手>
Dialer    →   Acceptor:   MAGIC(4)='LCLP' || version(4 LE)=2 || nonce_dialer(16)
Acceptor  →   Dialer:     MAGIC(4)='LCLP' || version(4 LE)=2 || nonce_acceptor(16)

双方：
  salt_32 = sorted(nonce_dialer, nonce_acceptor) 拼接   // 32 字节
  sessionKey = HKDF-SHA256(
      salt: salt_32,
      ikm:  PSK,
      info: "session-v1",
  ).expand(32)
```

`sorted()` 确保双方派生出**相同**的 salt 顺序，不依赖谁是 dialer。

**版本号不匹配 → 立即关闭**（这一步还没有加密）。握手版本在 v2 也升到 2，原因：如果只在 Hello 里校验，v1 不检查对方的 `protocol_version`，会把 v2 设备当成在线，被 v2 断开后每 5 秒重连一次，v1 那边就会在线和离线之间来回跳。握手就断开，v1 永远进不了在线状态。入站连接的版本不对时，v2 记一条限频日志（每个 IP 每分钟最多一条），不发事件（这时还不知道对方名字）。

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
  "protocol_version": 2,
  "device_id": "…",
  "device_name": "…",
  "group_fingerprint": "<hex>",
  "platform": "macos",
  "app_version": "0.4.0",
  "channel": "control",
  "capabilities": [],
  "instance_id": "<16 位 hex>"
}
```

| 字段 | 说明 |
|---|---|
| `protocol_version` | 必须等于 2，否则关闭连接并发出 `PeerIncompatible`（用 Hello 里的名字） |
| `group_fingerprint` | 二次校验：和本组 `gfp` 不一致 → 关闭（防 PSK 撞车时串组） |
| `device_id` | 等于自己的 `device_id` → 关闭（防自环） |
| `platform` | 同 TXT `os`，给 UI 显示 |
| `app_version` | 只用于展示和日志，**不参与兼容判断** |
| `channel` | 本版本只接受 `"control"`，否则关闭（同上，发 `PeerIncompatible`）。`"data"` 预留给文件通道：将来用同一套握手，在 Hello 里声明 `channel:"data"` 并带上传输任务 id |
| `capabilities` | 可选能力协商，本版本为空；预留 `"latest"`、`"files"`。v2 内部以后加功能不再升主版本，只加 capability |
| `instance_id` | 每次节点启动用 `OsRng` 生成，见下 |

v2 新增的字段反序列化时都有默认值（`#[serde(default)]`）。

### 重复连接和 `instance_id`

会话记下对方 Hello 里的 `instance_id`。新连接的 Hello 到达时，如果已有同一 `device_id` 的活会话：

- `instance_id` **不同** → 对方重启过（睡眠唤醒、断网恢复、手机 App 被挂起后重开），旧会话其实已经死了，只是还没等到 15 秒心跳超时。关闭旧会话，新会话接管；界面上这台设备保持在线，**不发** `PeerOffline` / `PeerOnline`，避免闪烁。
- `instance_id` **相同** → 同一对端实例的重复连接（比如第一条还在握手时又拨了一条）。两端按同一个**连接标识 `conn_id`** 留同一条：`conn_id` 是握手里两个 16 字节随机数按字节序小的在前拼成的 32 字节（也就是会话密钥的 HKDF salt），两端算出来一样。留 `conn_id` 小的那条：新连接的更小，就静默替换旧会话（同上，不发事件）；更大就关掉新连接。不管两条连接在两端谁先到，两端最后留下的是同一条。握手和 Hello 都不变。
- 另外，本机对同一 `device_id` 同时只跑一个拨号任务（从发起拨号到它建立的会话结束），桌面之间本来就不会自己拨出重复连接；上面的规则是兜底。
- 缺少 `instance_id`（空字符串）按「不同」处理。

### 剪贴板事件

```json
{ "type": "ClipUpdate",
  "source": "<device_id>",            // 始发设备
  "seq": 12,                          // per-source 单调递增
  "timestamp_ms": 1736812800123,      // 发送方自己的时钟，见下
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

- **`timestamp_ms` 是发送方自己的时钟**，各设备时钟可能差几秒到几分钟。只写进日志，**不拿它和本机时钟比较**。桌面最近列表的时间用本机复制成功、或本机收到并写入剪贴板那一刻的本机时间。
- 收到后节点发出 `NodeEvent::ClipReceived { from, from_name, timestamp_ms, seq, content_hash, payload }`，宿主用 `content_hash` 给最近列表去重、做稳定的 key。

### 图像传输：整帧

图像作为 **`ClipUpdate.payload` 内一个 base64 字段**发送，**不分块**。

- **原始字节硬上限**：`MAX_IMAGE_BYTES = 32 MiB`（覆盖 5K Retina 全屏截图等绝大多数场景）
- 超过 32 MiB → `broadcast_image` 返回 `BroadcastError::TooLarge { bytes, limit }`，不发送；宿主据此提示用户（桌面面板的「Image too large to sync (max 32 MB).」）
- base64 膨胀 ~33% → 帧体最大 ~43 MiB → 小于 `MAX_FRAME_BYTES = 48 MiB`
- 文本超过帧上限同样返回 `TooLarge`，不会在发送失败后悄悄断开会话
- 接收端通过 `content_hash` 去重，相同图像不重复写剪贴板

> 不分块的原因：剪贴板图像几乎都 < 10 MB，千兆 LAN 下 32 MiB 单帧 < 0.5 秒；分块带来的重组 / 乱序 / 部分失败 / 超时 / 进度上报代码成本远大于收益。文件阶段改为单独的二进制数据通道（`channel:"data"`），不走这条路径。

### 心跳

```json
{ "type": "Ping" }
```

- 每 5 秒发一次（writer 任务里和 `out_rx.recv()` 用 `tokio::select!` 并行）
- 接收端单纯丢弃，**作用是续命读循环**——`reader.recv()` 包了 `tokio::time::timeout(15s, ...)`，超时即判定 peer 死亡、关闭连接、`mark_peer_offline_if_session_matches`、reconnect sweep 接管

### 未知消息：忽略，不断连接

- `Message` 和 `ClipPayload` 都有 `#[serde(other)] Unknown` 变体。读循环收到未知的 `type` 记一条 debug 日志后忽略；收到 payload `kind` 未知的 `ClipUpdate` 整条忽略（不写剪贴板，也不记进 `LoopbackGuard`）。
- 结构体里多出来的字段 serde 默认忽略。
- 所以以后在 v2 里加消息类型，旧的 v2 节点不会断线。

### 预留（v2 里只占名字，没有实现）

| 名字 | 用途 |
|---|---|
| `LatestRequest` / `LatestReply` | 手机打开 App 时拉其他设备的最新一条（capability `latest`）。方向见 `docs/v0.4.0/plan.md` §3.7 的手机阶段待办 M1–M4 |
| `FileOffer` / `FileAccept` / `FileReject` | 文件同步的控制消息（capability `files`） |
| 数据通道二进制帧 | 文件内容，走 `channel:"data"` 的独立连接 |

## 版本不兼容

| 场景 | v2 的行为 |
|---|---|
| 发现阶段：同组（`gfp` 相同）但 TXT `v` 不是 2 | 不拨号，发 `PeerIncompatible { device_id, device_name, version }`；它的 mDNS 记录消失、或同一设备以 v2 重新出现时发 `PeerIncompatibleGone` |
| 入站连接握手版本不是 2 | 关闭，限频日志，不发事件 |
| 握手通过但 Hello 的 `protocol_version` 或 `channel` 不对 | 关闭，用 Hello 里的名字发 `PeerIncompatible` |

UI 把不兼容设备列出来并标「需要升级」，不计入在线数，也不同步。升级提示只出现在 v2 一侧：v1 是旧代码，它那边只是始终连不上。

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

宿主侧再做一道：写剪贴板**之前**先记下内容的归一化哈希（文本折叠换行，图片按尺寸 + RGBA、透明像素 RGB 置 0），监听读到相同哈希就跳过，不再广播（桌面端见 `desktop/src-tauri/src/clip.rs`）。

## 暂停

`Node::set_paused(true)`：节点保持在线、继续心跳，但不发送本机内容，收到的 `ClipUpdate` 也丢弃。用于界面上的同步开关；CLI 用 `--paused` 启动。

## 重连 / 离线判定

- **应用层心跳超时（15s）** 是认定 peer 离线的**主**机制
- mDNS `ServiceRemoved` 事件**不**触发 offline（mdns-sd 的记录缓存到期会反复触发，不可靠）
- TCP EOF → 立即 mark_offline，reconnect sweep 5 秒内尝试重连
- Reconnect sweep（每 5 秒）：对 `discovered` 里所有"无 outbox" 的 peer，按 dial 端规则（小 device_id 主拨）轮询 `dial_any`，每个地址 3 秒超时。入站连接不受这条规则限制（对方主动拨过来也接受）
- 对方重启后的新连接由 `instance_id` 立即接管，不等 15 秒（见上）

## 踢出（Kick）

设计为**本地 blocklist**，不走协议消息：

- 用户在 GUI 点「Stop syncing」→ 宿主先持久化 blocklist，再调 `block_device`：关闭与该 peer 的当前会话 + 从 `peers` map 移除 + 不再 dial 它 + 收到该 peer 的入连接也直接拒绝
- 真要硬隔离（不允许重新加入）：用户点「Start a new group」重新生成添加码、只把新码发给保留下来的设备

不引入"广播 kick 通知"消息，理由：
- 节省一种消息类型
- 被踢方知不知道无所谓——它发的内容到不了我们就行
- "全组共识踢出" 在 P2P + 添加码模型里本来就办不到（攻击者再开一个组就是了），所以追求全组一致没有意义

## 协议演化

- 主版本（握手版本 + `Hello.protocol_version` + TXT `v`）只在不兼容的改动时升，升了就和旧版互不配对，旧版设备在 UI 里标「需要升级」。
- v2 内部加功能：加 capability 或加消息类型。未知消息类型和未知 payload 会被忽略（见上），不会断开连接；结构体多出来的字段也会被忽略。
- 弃用字段：保留兼容若干版本。

## 安全模型

| 威胁 | 防御 |
|---|---|
| 局域网内嗅探者读取剪贴板 | TCP 之上 ChaCha20-Poly1305 加密；没 PSK 解不开（但同局域网的人可以从 `gfp` 或一次握手离线穷举出组码，见上） |
| 未授权设备伪装入组 | 必须有添加码 → 派生不出 PSK 就握不了手 |
| 篡改攻击 | ChaCha20-Poly1305 AEAD，篡改后认证 tag 失败 → 连接关闭 |
| 重放攻击 | 每个连接重新派生会话密钥；旧会话密文换会话不能复用；`LoopbackGuard` 兜底 |
| 一台设备被入侵泄露 PSK | 用户点「Start a new group」旋转添加码、把新码发给保留的设备 |
| 离线穷举添加码 | 6 位数字 ≈ 10^6，同局域网里拿到 `gfp` 或一次握手就能在本地穷举。攻击者**必须先在 LAN 上**，和「友好的小型 LAN」的威胁模型相符；`gfp` 不出局域网（不进日志、配置、崩溃报告）。要根治需换 PAKE，公开发布前评估 |

**未覆盖**：
- 物理拿到设备的攻击者能读 Keychain / DPAPI / EncryptedSharedPreferences 的存储。超出本工具防御范围
- 同组的恶意成员（你自愿邀请进来又翻脸的同事）。被信任的设备本来就有完整权限，靠「Start a new group」旋转码踢人，不靠加密
