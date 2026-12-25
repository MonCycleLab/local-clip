# LocalClip v0.5.0 技术方案：手机端（iOS + Android）文字和图片同步

> 状态：**定稿**。需求和验收标准见 [prd.md](prd.md)；本文只讲怎么做。
> 基线：v0.4.0 合入后的 `main`（协议 v2、`instance_id`、桌面 Tauri 应用）。本分支已变基到含 v0.4.0 的 `main`；所有任务都以含 v0.4.0 的代码为基础。v0.4.0 的方案见 `docs/v0.4.0/plan.md`，本文沿用其中的决定编号（D1–D35），新决定从 M1 开始编号。

---

## 0. 目标与约束

**要做的**：iPhone 和 Android 作为组里的普通节点，和 Mac、Windows 互通文字和图片。手机不做后台同步：App 每次回到前台时，自动做一次双向同步（先取其他设备的最新一条，再看手机剪贴板有没有变，按规则决定收还是发）；App 在前台期间实时收发。

**约束**：
- 协议保持 v2，不升主版本。新能力用 `Hello.capabilities` 协商（v0.4.0 方案 §3.3）。
- Rust 核心是唯一的协议实现，手机和桌面共用。和核心的接口沿用仓库约定：手写 C ABI（`localclip-ffi`）和手写 JNI（`localclip-jni`），见 M13。
- 组码只放系统安全存储；配置文件和日志里不出现组码，也不出现组指纹（v0.4.0 D31）。
- 不出网：不发任何外网请求，图标打进包里；手机用系统字体（M18）。
- 威胁模型不变：友好的小型局域网。
- 自动化测试不占用开发机的前台、鼠标和键盘，不长时间读写开发机的真实剪贴板；涉及剪贴板的自动化测试一律用假剪贴板。只能在真机上验证的项进入手动测试清单（§10.3）。

**读过的代码和文档**：`core/localclip-core/src/{node,protocol,discovery,embed}.rs`、`core/localclip-ffi/include/localclip.h`、`core/localclip-jni/src/lib.rs`、`core/localclip-cli/src/main.rs`、`desktop/src-tauri/src/`（v0.4.0）、`mobile-android/app/`（Compose 应用、无障碍服务、前台服务、`EncryptedSharedPreferences`）、`desktop-macos/`（`LocalClipKit`、`LocalClipiOS`、`LocalClipShare`、`project.yml`）、`docs/03`–`08`、`docs/phases/phase-3-android.md`、`phase-4-ios.md`、`docs/v0.4.0/plan.md`；设计稿手机部分「自动双向同步」一节。

---

## 1. 已决定 / 未决

### 1.1 已决定

| # | 决定 | 依据 |
|---|---|---|
| M1 | 手机不做后台同步。App 回到前台时执行一次「前台同步」（§5），在前台期间实时收发；退到后台时关闭节点 | 两个系统都不允许普通 App 在后台持续读剪贴板；后台常驻网络在 iOS 上不可行 |
| M2 | 新增「取最新一条」：先取摘要（`LatestRequest` / `LatestReply`），选定后只向一台设备取内容（`LatestFetch` / `LatestContent`），用 capability `"latest"` 协商；摘要里用原始复制距今多久（`age_ms`）代替绝对时间 | 不受设备时钟差影响；多台设备不会同时回整张图（§3） |
| M3 | 「收还是发」的判断写成核心里的纯函数 `sync::decide`，只吃元数据，两个手机 App 共用，表格化单测覆盖全部组合；同一轮前台同步只有一个写入裁决，实时收到的内容先缓冲进同一次判断 | 规则只写一次，两端行为一致；避免实时消息覆盖还没发出的手机内容（§4.5、§5.3） |
| M4 | 手机读剪贴板的前提是「自上次同步后变过」：iPhone 看 `changeCount`，Android 看 `ClipDescription` 的时间戳。没变就不读内容 | iPhone 读内容可能弹「允许粘贴」；Android 12+ 读内容会弹系统提示 |
| M5 | 敏感内容不自动发：iPhone 看剪贴板类型里有没有 `org.nspasteboard.ConcealedType` / `TransientType`；Android 看 `ClipDescription` extras 里的 `android.content.extra.IS_SENSITIVE`（用字符串键，任何 API 级别都读）。分类失败按敏感处理。手动发送带 `sensitive` 标记，接收方不保存、不转交 | 设计稿「已跳过敏感内容」状态；§5.5 |
| M6 | iPhone 读内容被拒（用户在系统设置里选了「拒绝」，或在弹框里拒绝）时，本次会话进入「只收不发」，并显示去系统设置的入口 | 设计稿「只收不发」状态；iOS 没有查询这项设置的接口，只能从读取结果推断（§6.3） |
| M7 | iOS 的局域网发现改用系统的 mDNSResponder（`dns_sd` C 接口），在 Rust 核心里加一个只在 iOS 上编译的发现后端；其他平台继续用 `mdns-sd` | iOS 上自己收发组播需要额外的组播权限（要向苹果申请）；走系统 Bonjour 只需要本地网络权限和 `NSBonjourServices` 声明（§4.4） |
| M8 | Android 去掉无障碍服务和前台服务，`targetSdk` 升到 35；组码改用 Android Keystore 加密后存文件，不再用 `androidx.security:security-crypto`（已停止维护） | 需求「不用无障碍权限」；§7 |
| M9 | 手机的存储格式和桌面一致：安全存储里放 `{"v":1,"code":"…","group_id":"…"}`，配置文件里只有随机 `group_id`，不存组指纹 | v0.4.0 D31 |
| M10 | 桌面升级到 v0.5.0：声明 `"latest"` 和 `"sensitive"`，记录「当前这一条」（含原始来源、版本和复制时刻）并回答拉取；16 MiB 以上的图片在被拉取时现读剪贴板 | 手机能拉取的前提；§3.3、§8 |
| M11 | 入组前手机剪贴板里的内容不会发给组里：入组时记下剪贴板标记，标记没变就不发 | 避免把加入前复制的私人内容意外发出（§5.4） |
| M12 | 手机回到前台后，发现、连接、取摘要共用一个截止时间（2.5 秒）；对端一上线就请求，已知设备离线直接跳过；手机发现同组对端后总是主动拨号（`dial_all`） | 满足「3 秒内」；手机 ID 排在桌面之后时不用等桌面的重连扫描（§4.2、§4.3） |
| M13 | 和核心的接口保持手写 C ABI（`localclip-ffi`）和手写 JNI（`localclip-jni`），只按 §4.7 增加函数，C 头文件只加不改 | 仓库约定（AGENTS.md「关键技术决策」排除了 UniFFI）；现有 xcframework、jniLibs 和桌面都按手写接口工作 |
| M14 | 桌面也跳过敏感内容：macOS 认 `org.nspasteboard.ConcealedType` 和 `org.nspasteboard.TransientType`；Windows 认 `ExcludeClipboardContentFromMonitorProcessing`，以及 `CanIncludeInClipboardHistory` 值为 0 这类标记。桌面不做手动发送入口，只跳过并记 debug 日志 | 密码管理器复制的密码不应同步给全组；和手机规则一致（§8） |
| M15 | v0.5.0 不出 TestFlight 包：iPhone 用开发证书经 Xcode 安装到真机，真机部分在手动测试清单里验证。TestFlight 到公开发布时再定 | 本版本以自动化测试和真机手动测试为准 |
| M16 | 开发期间不做真机探针，真机部分全部放到最后统一测试。iOS 局域网发现的退路（§4.6）在 T3 里一并做好接口和开关，真机发现 `dns_sd` 后端有问题时可以直接切换 | 开发期间不占用测试者的时间；切换的返工风险记在 §13 |
| M17 | 手机界面做两套原生：iOS 用 SwiftUI，Android 用 Jetpack Compose；同步逻辑在 Rust 核心（M3），两端只负责界面和系统接口。不做 Compose Multiplatform | 同步规则已在核心，跨平台界面能省下的只剩界面层；手机画面少、和系统结合的地方多；能直接复用现有的 Swift 封装和 Android 工程，构建链最短（§9.1） |
| M18 | 手机两端用系统字体：iOS 用 SF，Android 用 Roboto，添加码用各自的系统等宽字体，不打包 Inter；字号、字重、行高照设计稿，只换字族 | 手机做的是原生界面，系统字体贴近各平台的习惯，也不用多带字体文件 |

### 1.2 未决

无。U1（界面技术）、U2（接口）、U3（桌面敏感内容）、U4（TestFlight）、U5（早期真机探针）已分别由 M17、M13、M14、M15、M16 关闭。

---

## 2. 改动总览

```
core/localclip-core      LatestRequest/Reply、LatestStore、sync::decide、等待设备到齐、iOS 的 dns_sd 发现后端、DiscoveryDenied 事件
core/localclip-ffi       新增函数（§4.7），C 头文件只加不改
core/localclip-jni       同上
core/localclip-cli       回答 LatestRequest；新增 @latest 命令；测试对端用
desktop/                 v0.5.0：声明 latest、记录当前这一条、显示手机设备；跳过敏感内容（M14）
mobile-android/          重写：去掉无障碍和前台服务；新存储；前台同步；界面按设计稿
desktop-macos/LocalClipiOS + LocalClipKit   重写 iOS App：前台同步、权限和网络状态、界面按设计稿
.github/workflows/       新增 Android 任务（单测、模拟器测试、出 APK）；macOS 任务加 iOS 目标编译
docs/                    见 §12
```

---

## 3. 协议：取最新一条（v2 内的新能力）

### 3.1 消息

分两步：先取摘要，选定一条后再取内容。这样多台设备不会同时回整张图，手机内存只多占一份内容。

```json
{ "type": "LatestRequest", "req_id": 17 }

{ "type": "LatestReply", "req_id": 17,
  "item": null | {
    "source": "<device_id>",     // 这条内容最初是哪台设备复制的
    "source_seq": 1734,          // 来源设备那次复制的序号（来源实例内递增）
    "source_instance": "<hex>",  // 来源设备复制时的 instance_id
    "content_hash": "<hex>",     // 和 ClipUpdate 一样，按 payload 字节算
    "kind": "text" | "image",
    "bytes": 12345,
    "age_ms": 4200 | null,       // 原始复制距今多少毫秒（见 3.2）；不知道时为 null
    "fetchable": true            // 能不能用 LatestFetch 取到内容
  } }

{ "type": "LatestFetch", "req_id": 18, "source": "<device_id>", "source_seq": 1734 }

{ "type": "LatestContent", "req_id": 18,
  "result": "ok" | "gone" | "too_large" | "unavailable",
  "payload": { ClipPayload } | null }
```

- 只对 `Hello.capabilities` 里有 `"latest"` 的对端发这几条消息。v0.5.0 的核心总是声明 `"latest"`。
- `req_id` 由请求方在本次会话内递增；回复不匹配就丢弃。
- `LatestFetch` 只取「摘要里那一条」：回答方当前那一条的 `source` 和 `source_seq` 已经变了，就回 `gone`，请求方不会拿到别的内容。
- 暂停中（D11）的节点对 `LatestRequest` 回 `item: null`。
- 敏感内容（§5.5）永远不会出现在回复里。

### 3.2 `age_ms` 表示原始复制的时间
各设备时钟可能相差几秒到几分钟，绝对时间不能跨设备比较（D25）。所以：
- 每台设备给「当前这一条」记一个**原始复制时刻**，用本机单调时钟表示：
  - 本机复制：检测到复制的时刻（即使当时没有任何设备在线，也要记）。
  - 实时收到的 `ClipUpdate`：收到的时刻（实时同步的延迟只有几十毫秒，可以当作原始复制时刻）。
  - 经 `LatestFetch` 拉来并写入的内容：`收到摘要时的本机时刻 − age_ms`，**不重新计时**。
- 回答时 `age_ms = 现在 − 原始复制时刻`。请求方换算：`远端复制时间（本机墙钟） ≈ 收到回复时的本机墙钟 − age_ms − 往返时间 / 2`。
- 应用启动后还没观察到任何复制时，没有「当前这一条」，回 `item: null`，不主动去读剪贴板。

### 3.3 谁能回答、回答什么
- 「当前这一条」= 本机剪贴板里由 LocalClip 观察到的最后一条：本机复制，或者写入成功的远端内容。被防回写跳过的读回（D27）、App 自己写入的组码（§5.5）不算。
- 写入远端内容的设备也能回答（它的剪贴板里确实是这条），但 `source`、`source_seq` 和原始复制时刻保持来源设备的值。这样第三台设备拉到的仍是原始那次复制，不会因为转了一手就显得更新。
- 换组、暂停、本机有新复制时，旧的「当前这一条」立即作废。
- **内容保留**：不超过 16 MiB 时，回答方把内容留在内存（`Arc`，和桌面最近列表共用一份，D19）。超过 16 MiB 时只留元数据：
  - 桌面：`fetchable: true`。收到 `LatestFetch` 时现读剪贴板，用归一化哈希（D27）确认仍是同一条后再回；macOS 剪贴板权限不是允许时回 `unavailable`。图片上限仍是 32 MiB（D5）。
  - 手机：`fetchable: false`，因为手机替别人读剪贴板可能弹「允许粘贴」。请求方选中它时显示「太大无法拉取」。

### 3.4 帧和大小
`LatestContent` 和 `ClipUpdate` 一样整帧传，图片上限 32 MiB（D5）。摘要消息只有几百字节。

### 3.5 和旧版本混用
| 组合 | 结果 |
|---|---|
| 手机 v0.5.0 + 桌面 v0.4.0 | 握手、实时收发都正常；桌面不声明 `latest`，手机不向它要最新一条，所以打开 App 时拉不到这台桌面之前复制的内容。敏感内容的手动发送不发给它（§5.5） |
| 手机 v0.5.0 + v1 设备 | 不配对，手机显示对方需要升级（同 v0.4.0 验收 13） |
| 未知消息 | v0.4.0 已保证不断连接（`Unknown` 变体） |

混合版本测试用 v0.4.0 合并提交编出来的 CLI 和桌面核心（冻结产物），不用当前分支的代码模拟。`docs/06-protocol-spec.md` 把 v0.4.0 预留的 `LatestRequest` / `LatestReply` 按本节改成正式定义，并加上 `LatestFetch` / `LatestContent`。

### 3.6 实时消息的新字段
`ClipUpdate` 增加两个可选字段（`serde(default)`，旧版忽略）：
- `"sensitive": true`：一次性手动发送的敏感内容（§5.5）。
- `"source_instance"`：配合已有的 `source` 和 `seq`，让接收方按「来源 + 实例 + 序号」去重和记录原始复制。

---

## 4. 核心改动（`core/localclip-core`）

### 4.1 LatestStore
- `Node` 持有 `LatestStore { source, source_instance, source_seq, hash, kind, bytes, payload: Option<Arc<ClipPayload>>, copied_at: Instant, fetch: Inline | HostRead | None }`。
- 宿主调用 `node.set_latest_local(payload)`（本机复制，不论有没有设备在线）或 `node.set_latest_applied(meta, payload)`（远端内容写入成功后；`meta` 是 `AppliedMeta { source, source_instance, source_seq, age_ms }`，`age_ms` 是原始复制距调用时多久：实时收到的为 0，拉取来的为「现在 − 候选的 `copied_at_ms`」）。核心自己收到 `ClipUpdate` 时不设置，以宿主写剪贴板成功为准。
- `node.invalidate_latest()`：换组、暂停时调用。
- 超过 16 MiB 时用哪种方式由平台决定：`platform` 为 `ios` / `android` 时不可拉取（`None`），其他平台为 `HostRead`。
- 桌面的 `HostRead`：核心收到 `LatestFetch` 且内容不在内存时，发出 `NodeEvent::LatestReadRequested { req_id, hash }`，宿主读剪贴板、核对归一化哈希后调用 `node.answer_latest_read(req_id, Option<payload>)`；2 秒内没答复就回 `unavailable`。

### 4.2 前台拉取（单一截止时间）
```rust
impl Node {
    /// 一次前台拉取。发现、连接、要摘要共用一个截止时间：
    /// 每个对端一上线就立即发 LatestRequest；known 里的设备都回复了、
    /// 或者到 deadline 就结束。known 为空时至少等到一个对端回复，或到 deadline。
    pub async fn foreground_pull(&self, known: &[DeviceId], deadline: Instant) -> PullResult;
    /// 只向 from 取 (source, source_seq) 那一条，最多等 timeout。
    pub async fn fetch_latest(&self, from: &DeviceId, source: &DeviceId, source_seq: u64,
                              timeout: Duration) -> FetchResult;
}
pub struct PullResult {
    pub online: Vec<PeerInfo>,              // 截止时在线的设备
    pub candidates: Vec<LatestCandidate>,   // 只有元数据，不带 payload
    pub without_latest: usize,              // 在线但不支持 latest 的设备数（v0.4.0）
    pub missing_known: Vec<DeviceId>,       // 已知但没回复的设备
}
pub struct LatestCandidate {
    pub from: DeviceId,                     // 回答的设备（向它取内容）
    pub from_name: String,
    pub summary: LatestSummary,             // JSON 里平铺
    pub copied_at_ms: Option<u64>,          // 换算到本机墙钟的原始复制时间（§3.2）；age_ms 为空时为 None
    pub rtt_ms: u64,
}
```
- 截止时间：从 App 回到前台算起 **2.5 秒**结束拉取，留出 0.5 秒给决策和读写，满足 PRD「3 秒内」。
- 历史上见过的设备离线时直接超时跳过，不阻塞结果。

### 4.3 手机主动拨号
- v0.4.0 的拨号规则是只有 `device_id` 较小的一方主动拨（`maybe_dial`）。手机 ID 排在桌面之后时，要等桌面的重连扫描（最多 5 秒）才会连上，前台同步等不起。
- v2 补一条规则：`NodeConfig.dial_all = true` 的节点（手机）发现同组对端后**总是主动拨号**，不看 ID 大小。对端照常接受入站连接；双方同时拨号造成的重复连接，沿用 v0.4.0 的去重（`instance_id` 相同留旧的，不同则新的替换旧的，D25）。
- 桌面不变。

### 4.4 发送结果
- 新增 `broadcast_text_v2` / `broadcast_image_v2`（带 `sensitive` 参数），返回 `SendReport { written: usize, queued_only: usize, failed: usize, skipped_no_cap: usize }`：`written` 是 2 秒内帧已写进 socket 的会话数，`queued_only` 是超时仍在队列里的，`failed` 是写失败的。胶囊的「已发出到 N 台」用 `written`；`written = 0` 时显示不可用并可重试，不显示「已发出」。原来的 `broadcast_text` / `broadcast_image` 不变（不等写入结果），桌面和 v1 的 C/JNI 函数照旧用。

### 4.5 `sync::decide`（纯函数，只吃元数据）

实现在 `core/localclip-core/src/sync.rs`。输入和输出都能序列化成 JSON，供 FFI / JNI 使用（T4）。

输入：

```rust
pub type LocalMarker = i64;                     // iPhone changeCount / Android 描述时间戳
pub struct ClipVersion { pub source: DeviceId, pub source_instance: String, pub source_seq: u64 }
pub struct SyncState {
    pub local_marker_handled: LocalMarker,      // 已处理过的本机剪贴板标记
    pub remote_applied: Option<ClipVersion>,    // 最后一次应用或发出的版本
    pub joined_marker: Option<LocalMarker>,     // 入组时的本机标记（M11），之后不变
}
pub enum Local {
    Unchanged,                                  // 标记没变，没读
    Changed { version_hint: LocalMarker, hash: String,
              sensitivity: Sensitivity,         // Sensitive / NotSensitive / Unknown
              copied_at_ms: Option<u64> },      // Android 有；iPhone 为 None
    Unreadable { marker: LocalMarker },         // iPhone：有内容但读被拒
    Unsupported { marker: LocalMarker },        // 空或格式不支持
}
pub struct RemoteCandidate {                    // 一个可应用的远端内容
    pub from: DeviceId,                         // 提供它的设备（向它取内容）
    pub version: ClipVersion,
    pub content_hash: String,
    pub copied_at_ms: Option<u64>,              // 换算到本机墙钟的原始复制时间；拉取的用 LatestCandidate.copied_at_ms，实时的用收到时间
}
pub struct DecideInput {
    pub state: SyncState,
    pub local: Local,
    pub remote: Vec<RemoteCandidate>,           // foreground_pull 的全部候选
    pub live: Vec<RemoteCandidate>,             // 本轮期间实时收到、已缓冲的 ClipUpdate（见 §5.3）
    pub online_peers: usize,                    // 拉取结束时的在线设备数
    pub now_ms: u64,
}
pub enum Decision {
    UpToDate { adopt: Option<ClipVersion> },    // adopt：远端和手机的新内容相同，只把它记为已应用，不写不发
    ApplyRemote { remote: RemoteCandidate },    // 胶囊：已收到
    SendLocal,                                  // 胶囊：已发出到 N 台
    SkipSensitive,                              // 胶囊：已跳过敏感内容 + 发送
    AskUser { remote: RemoteCandidate, local_sendable: bool }, // 二选一
    NoPeers,                                    // 胶囊：不可用（没有在线设备）；本机变化保留到下次
}
```

规则（按顺序）：
0. **没有在线对端**（`online_peers = 0`）→ `NoPeers`，不论两边变没变（PRD 验收 9：没有在线设备时显示不可用，不显示「已同步」）。
1. **候选**：`remote` 和 `live` 放在一起，按 `copied_at_ms` 取最新；没有时间的排在有时间的后面；时间相同取列表里靠后的（实时消息排在后面）。
2. **远端变了**：有候选，且它的版本（来源 + 实例 + 序号）不等于 `remote_applied`。用版本而不是「时间晚于上次同步」判断，所以一次没结果的同步不会让晚到的复制永远被跳过。内容和手机相同的情况在第 8 条处理（手机没读内容时不知道手机当前内容的哈希，配置里也不存哈希）。
3. **本机变了**：`Local::Changed`。`Unchanged` 和 `Unsupported` 算没变（`Unsupported` 也推进 `local_marker_handled`）。
4. **入组前的内容不发（M11）**：`Changed` 但本机标记等于 `joined_marker`（入组后剪贴板一直没动过）→ 当作没变。这一条只看标记，所以入组后第一次同步没有对端、或者远端没有内容，下一次也不会误发入组前的内容。
5. 都没变 → `UpToDate { adopt: None }`。`Unreadable` 但远端没变也在这里（只收不发的状态由宿主按 `Unreadable` 显示）。
6. 只有远端变了 → `ApplyRemote`（`Unreadable` 时见第 9 条）。
7. 只有本机变了 → 敏感或分类未知（`Sensitive`、`Unknown`）→ `SkipSensitive`，否则 `SendLocal`。
8. 都变了：
   - 本机和远端的 `hash` 相同 → `UpToDate { adopt: Some(远端版本) }`。
   - 本机有可信的复制时间且远端有时间，且两者相差**超过 2 秒** → 取较新的一边（本机较新按第 7 条）。
   - 其他情况（iPhone、时间缺失、相差在 2 秒以内，含正好 2 秒）→ `AskUser`。`local_sendable` 在本机敏感或分类未知时为假，界面上「发送手机的」改成「保留手机的」，选它就什么都不发。
9. **`Unreadable` 且远端变了**：如果本机标记自上次处理后变过、且不等于 `joined_marker`（手机上有一条读不到的新内容），→ `AskUser { local_sendable: false }`，不自动覆盖；否则 → `ApplyRemote`。

Android 的复制时间只有在「描述时间戳 ≤ 现在 + 5 秒」时才算可信，否则按缺失处理（`decide` 里判断）。

单测：一张表列出各规则的典型和边界情况（含 2 秒边界、未来时间、实时缓冲比拉取新或旧）；另外穷举「入组标记 × local 各种状态和敏感分类 × 远端（无、已应用、新的，有无时间、新旧和间隔）× 实时缓冲有无 × 有无在线设备」一万多种组合，逐一检查规则保证的性质（没有在线设备一律 `NoPeers`；只发入组后、可发送的手机内容；不应用已应用过的版本；选中的总是排名最新的候选；读不到的新内容不被自动覆盖）。

### 4.6 iOS 发现后端（M7）
- `discovery.rs` 抽出 `DiscoveryBackend` trait（注册、浏览、发现和移除事件、停止），现有 `mdns-sd` 实现原样搬进去。
  - 实现（T3）：`discovery/mod.rs` 放 trait、TXT 键、`LocalIdentity`（本机身份和 TXT 记录）和所有后端共用的 `classify`（同组、自身记录、版本判断）；`discovery/mdns.rs` 是原来的 `mdns-sd` 实现。`NodeConfig.discovery` 选 `builtin`（默认）或 `external`。
- 新增 `discovery/dnssd.rs`，iOS 上作为内置后端（macOS 上也编译，只为在 Mac 上跑它的单测；macOS 桌面运行时仍用 `mdns-sd`）：用系统 `dns_sd` 接口 `DNSServiceRegister`、`DNSServiceBrowse`、`DNSServiceResolve`、`DNSServiceGetAddrInfo`。每个 `DNSServiceRef` 的 socket（`DNSServiceRefSockFD`）由一个后台线程 `poll`，回调转成现有的发现事件（TXT 解析、同组筛选、不兼容判断都复用）。`shutdown()` 时先注销服务，再释放所有 `DNSServiceRef` 并 join 线程，满足 v0.4.0 §4.1 的停机保证。
  - 实现（T3）：回调只记录发生了什么，由纯逻辑的 `Tracker` 决定下一步（解析、取地址、发事件），单测用假的回调序列驱动它。同一实例从多个接口报上来时只解析一次，从所有接口都移除后才报 `Lost`。线程用一根自管道（pipe）通知退出。
- T0 探针结论（test-record.md）：iOS 模拟器上经 `dns_sd` 注册、浏览、解析、取地址都能拿到宿主机上 `mdns-sd` 广告的 CLI 对端，对端也能看到我们的注册，M7 成立。实现要点：浏览结果会先从回环接口报上来；沿用这个接口号时解析能成功，但 `DNSServiceGetAddrInfo` 一直等不到地址（T0 复现过），所以解析和取地址都用接口号 0（任意接口）。
- 权限状态分开上报：
  - 回调返回 `kDNSServiceErr_PolicyDenied` → `NodeEvent::DiscoveryDenied`（权限被拒）。
  - 首次使用时系统正在询问、还没结果 → 不报错，`foreground_pull` 照常等到截止时间。
  - 权限正常但没有同组设备 → 不可用（没有在线设备）。
- App 在前台期间 Wi‑Fi 恢复或换了网络（`NWPathMonitor` 通知）→ 重启节点，重新发现。
- 只用 `dns_sd` 的公开接口；`NSBonjourServices` 声明 `_localclip._tcp`，`NSLocalNetworkUsageDescription` 写用途说明。macOS 桌面继续用 `mdns-sd`。
- **退路（T3 里一并做好，可直接切换，M16）**：真机测试发现 `dns_sd` 后端有问题时，改为 Swift 侧用 `NWBrowser` 发现、`NWListener` 或 `NetService` 广告，再通过正式的 FFI 入口把发现和移除事件（device_id、TXT、地址）交给核心的同一套发现处理（同组筛选、版本提示、生命周期都不变）。v0.4.0 的 `add_static_peer` 是只在测试构建里存在的直连钩子，**不能**当这条退路用。
  - 为了能直接切换，T3 同时交付：FFI 入口 `lc_node_external_peer_found(LcNode*, const char *json)` / `lc_node_external_peer_lost(LcNode*, const char *device_id)` 和 `NodeConfig.discovery = "builtin" | "external"`；iOS 侧把 `NWBrowser` 封装成一个类，默认不启用，由一个编译期开关决定用哪个后端。两条路径都要过同一组发现单测（用假的发现事件驱动）。
  - 实现（T3）：核心入口是 `Node::external_peer_found(ExternalPeer)` / `external_peer_lost(device_id)`，外部结果和 `dns_sd` 的结果走同一个 `classify` 和同一条拨号路径；`external_peer_lost` 和 `mdns-sd` 的移除一样只清版本提示，在线与否仍以心跳为准。`Node::advertisement()` 给出宿主要广告的实例名、服务类型、端口和 TXT（新增）。对应的 C 函数和 `discovery` 配置字段随 T4 的 `lc_node_start_v2` 一起加（§4.7）。
  - Swift 侧是 `LocalClipKit/ExternalDiscovery.swift`，只在编译条件 `LOCALCLIP_EXTERNAL_DISCOVERY` 打开时编译：`NWBrowser` 浏览并取 TXT，`NetService` 解析地址、广告本机服务；权限被拒由它自己回调 `onDenied`（核心不知道外部发现的权限状态）。

### 4.7 FFI 和 JNI（M13）
C 头文件只新增，不改已有函数：

```c
/* 配置 JSON：device_id、name、code、platform、app_version、paused、dial_all、blocked。 */
LcNode *lc_node_start_v2(const char *config_json);
/* 本机复制（任何时候都调，包括没有设备在线时）。 */
void  lc_node_set_latest_local_text(LcNode*, const char *text);
void  lc_node_set_latest_local_image(LcNode*, const char *format, uint32_t w, uint32_t h,
                                     const uint8_t *data, size_t len);
/* 远端内容写入成功后调用；meta_json 带 source、source_instance、source_seq、copied_at 偏移。 */
void  lc_node_set_latest_applied(LcNode*, const char *meta_json);
void  lc_node_invalidate_latest(LcNode*);
/* 阻塞：前台拉取，返回 PullResult JSON（只有元数据）。 */
char *lc_node_foreground_pull(LcNode*, const char *known_json, uint32_t deadline_ms);
/* 阻塞：取选中那一条的内容。返回 JSON：result + 内容（图片为 base64）。 */
char *lc_node_fetch_latest(LcNode*, const char *from, const char *source, uint64_t source_seq,
                           uint32_t timeout_ms);
/* 纯函数：DecideInput JSON → Decision JSON。 */
char *lc_sync_decide(const char *input_json);
/* 广播并返回 SendReport JSON；sensitive=1 表示一次性敏感发送（§5.5）。 */
char *lc_node_broadcast_text_v2(LcNode*, const char *text, int sensitive);
char *lc_node_broadcast_image_v2(LcNode*, const char *format, uint32_t w, uint32_t h,
                                 const uint8_t *data, size_t len, int sensitive);
/* 配置 JSON 另有 port、discovery（"builtin" 默认 | "external"，§4.6 退路）。 */
/* discovery = "external" 时由宿主交发现结果：json 为 {"txt":{..},"addrs":[..],"port":n}，
   返回 1 表示解析成功；lost 传 device_id。 */
int   lc_node_external_peer_found(LcNode*, const char *json);
void  lc_node_external_peer_lost(LcNode*, const char *device_id);
/* 宿主要广告的实例名、服务类型、端口和 TXT（JSON）。 */
char *lc_node_advertisement(LcNode*);
```

- JNI 对应新增 `nativeStartV2`、`nativeSetLatest*`、`nativeInvalidateLatest`、`nativeForegroundPull`、`nativeFetchLatest`、`nativeSyncDecide`、`nativeBroadcast*V2`。
- **测试入口**：`nativeAddTestPeer` / `lc_node_add_test_peer` 只在 `test-support` feature 下编译。Android 的 `androidTest` 从 instrumentation 参数读测试地址再调用它；iOS 测试构建从启动参数读。CI 用 `nm` 检查发布版的 `.so` 和 xcframework 里没有这个符号。
- 阻塞调用在宿主的后台线程上执行（iOS 用 `Task.detached`，Android 用 `Dispatchers.IO`）。
- 事件 JSON（`embed.rs`）新增 `discovery_denied`、`latest_read_requested`。
- 实现（T4）：
  - C ABI 和 JNI 只做字符串和缓冲区转换，逻辑都在 `embed::Bridge`（两边共用）。配置 JSON 是 `embed::StartConfig`，只有 `device_id`、`name`、`code` 必填。
  - `lc_node_set_latest_applied` 只传元数据：`Bridge` 记着最近收到（事件）和取到（`fetch_latest`）的两条内容，按 `source` + `source_seq` 找回；找不到或 JSON 不对只记日志。
  - `clip_received_text` / `clip_received_image` 事件 JSON 新增 `source_instance`、`sensitive`（宿主调 `set_latest_applied` 和决定是否保存要用）。
  - 结果 JSON：`foreground_pull` 是 `PullResult`，`fetch_latest` 是 `FetchResult`（`result` + `payload`，图片 `data` 为 base64），`broadcast_*_v2` 是 `SendReport` 或 `{"error":"too_large","bytes":..,"limit":..}`，`lc_sync_decide` 是 `Decision` 或 `{"error":"input",..}`。
  - JNI 没有外部发现的三个函数（只有 iOS 需要退路）。
  - 预编译产物：接口定下后（T4）重新生成并提交一次 `desktop-macos/vendor/LocalClipCore.xcframework` 和 `mobile-android/.../jniLibs`，T12 按最终核心再生成一次；中间改了核心时，本机 iOS 测试用本地生成的 xcframework，不提交。
  - `scripts/check_ffi_exports.sh`（CI 的 macOS core job）检查头文件能编译、头文件声明和导出符号一一对应、发布版库里没有 `lc_node_add_test_peer` / `nativeAddTestPeer`。

### 4.8 CLI
- 声明 `latest`；stdin 每输入一行文本就当作一次本机复制（`set_latest_local`），所以能当手机测试的对端。
- 新增 `@latest` 命令：前台拉取并打印选中的一条（用于在 CI 里验证回答方）；`@sensitive <文本>` 发一条敏感消息。
- `--features test-support` 下的 `--peer` 继续可用。

---

## 5. 前台同步流程（两端共用）

### 5.1 节点生命周期
- App 进入前台：启动节点（`dial_all = true`，每次新的 `instance_id`，桌面会立即替换旧会话，D25），然后执行一次前台同步。
- App 在前台：实时收到的 `ClipUpdate` 在前台同步进行中时先缓冲（§5.3），不在进行中时直接写入剪贴板、`set_latest_applied`、更新「最近收到」和 `remote_applied`。
- App 退到后台：关闭节点（iOS 用 `beginBackgroundTask` 争取时间做 `shutdown` 和服务注销；Android 在 `onStop` 里做）。后台不联网。
- 点胶囊：再执行一次前台同步（节点已在线时跳过启动）。

### 5.2 一次前台同步
```
1. 胶囊 → 同步中
2. 网络和权限检查：不在 Wi‑Fi → 不可用（不在 Wi‑Fi）；DiscoveryDenied → 不可用（本地网络关闭）
3. foreground_pull(已知设备, 截止 = 回到前台后 2.5 秒)
4. 看本机剪贴板标记（§6.2、§7.3）：没变 → Unchanged；变了 → 读内容（Android 必须此刻仍有窗口焦点），得到 hash、敏感分类、复制时间；读被拒 → Unreadable；空或格式不支持 → Unsupported
5. sync::decide(...)（只用元数据）
6. 执行前复核：仍在前台、仍是同一个组、本机标记和第 4 步一致。任一项变了 → 放弃本轮，重新开始一次
7. 执行：
   ApplyRemote → fetch_latest 取内容（候选来自实时缓冲时内容已在手里）→ 写剪贴板 → set_latest_applied
   SendLocal → broadcast_*_v2 → set_latest_local（不论发出几台都要设）
   SkipSensitive → 内容只留在内存，等用户点「发送」
   AskUser → 显示二选一卡片；用户选择后回到第 6 步复核再执行
   NoPeers → 不可用（没有在线设备），可重试；本机变化的标记不推进，留到下次
   UpToDate { adopt } → 不写不发；adopt 有值时把它记为 remote_applied
8. 只推进实际完成的部分：读过的本机标记 → local_marker_handled；应用或发出的版本 → remote_applied。
   没有对端、拉取失败、写入失败、用户还没选时，对应的那一项不推进
```
- 整个流程在一把锁里串行；进行中再点胶囊会被忽略。
- 已知设备 = 本组里曾经在线过的设备 id，存在配置文件里，换组时清空。
- `fetch_latest` 的结果：`gone`（对方的内容已经换了）→ 重新开始一次；`too_large` / `unavailable` / 超时 → 胶囊显示对应的不可用文案（太大无法拉取、对方暂时无法提供），不写剪贴板，`remote_applied` 不推进。
- 在线设备全是 v0.4.0（`without_latest > 0` 且没有候选）→ 按「远端没变」处理，本机有变化照常发出。

### 5.3 同一轮只有一个写入裁决
前台同步进行中，实时收到的 `ClipUpdate` 不直接写剪贴板，先放进本轮缓冲，作为第 5 步的候选一起判断。原因：如果实时消息先写进手机剪贴板，本来要发出去的手机内容就被覆盖丢了。本轮结束后缓冲清空；缓冲里没被选中的消息照常记入「最近收到」，但不写剪贴板。

### 5.4 入组前的内容（M11）
加入组或新建组时，记下当时的本机剪贴板标记（`joined_marker`），不读内容。之后只要标记还是这个值，就不发送（§4.5 规则 4）。手机上第一次有新复制，标记变了，才会发出。

### 5.5 敏感内容（M5）
- **分类**：每次读内容时同时得到 `Sensitive` / `NotSensitive` / `Unknown`。只承诺识别 §6.2、§7.3 列出的已知标记；读标记出错时为 `Unknown`，按敏感处理。
- 敏感内容不进 LatestStore、不进「最近发出」、不写日志正文、不进配置文件；`local_marker_handled` 只记标记，不记它的哈希。
- 胶囊显示「已跳过敏感内容」和「发送」。点「发送」前复核：仍是同一个组、本机标记没变（还是那一条）。复核通过才发送，发送时带 `"sensitive": true`，**只发给声明了 `"sensitive"` 能力的对端**（v0.5.0 起都声明）；旧版对端不发，胶囊写实际发出的台数。离开 App 后内存里的这条内容丢弃。
- **接收方**收到 `sensitive: true`：写入剪贴板，但不进 LatestStore、不进最近列表、不写日志正文。桌面写入时同时加上本平台的敏感标记（macOS `org.nspasteboard.ConcealedType`；Windows `ExcludeClipboardContentFromMonitorProcessing`），让剪贴板历史工具也跳过它。
- **App 自己复制的组码**：和桌面一样走防回写（D27），不广播、不进 LatestStore，并且写入时带敏感标记。

### 5.6 胶囊状态映射（按设计稿）
| 状态 | 条件 | 之后 |
|---|---|---|
| 已同步 + 相对时间 | `UpToDate` | 常驻 |
| 同步中 + 进度 | 流程进行中；进度 = 已回复 / 在线设备数 | — |
| 已发出到 N 台 | `SendLocal` 且 `written ≥ 1`，N = `written` | 几秒后回到已同步 |
| 已收到（来自 设备名） | `ApplyRemote` 写入成功 | 几秒后回到已同步 |
| 二选一 | `AskUser`，胶囊上方显示二选一卡片（用某设备的 / 发送手机的或保留手机的，各带一行预览；读不到的手机内容只显示「手机上的新内容」） | 用户选择后按结果显示 |
| 已跳过敏感内容 + 发送 | `SkipSensitive` | 点发送后变成已发出 |
| 不可用 | 没有在线设备、不在 Wi‑Fi、本地网络关闭、发送 0 台、太大无法拉取、对方暂时无法提供。不在 Wi‑Fi 和本地网络关闭时主界面另有提示条和按钮 | 点胶囊重试 |
| 只收不发 | iPhone `Unreadable`；胶囊上方一行「只收不发 · 允许粘贴」 | 本次会话保持；下次打开重新判断 |

设计稿没有画的文案（太大无法拉取、对方暂时无法提供、保留手机的、手机上的新内容）按「不可用」和二选一卡片的现有样式出，本版不补设计稿，放进手动测试清单核对（§10.3）。

主界面另有「最近收到」和「最近发出」两张卡片（内容预览、来源设备、相对时间、复制按钮、已在剪贴板 / 已发出到 N 台），只保存在内存里，退出 App 即清空（同 v0.4.0 D10）。

---

## 6. iOS

### 6.1 工程
- 沿用 `desktop-macos/` 下的 XcodeGen 工程：`LocalClipiOS` target 重写界面和控制器，`LocalClipKit` 里与核心交互的 `LocalClipCore.swift`、`Keychain.swift` 保留并按新接口更新。目录名 `desktop-macos` 在 v0.4.0 删除 Mac SwiftUI 版后已经名不副实，本版本不改名（会牵动 AGENTS.md 的结构说明），记为以后的整理项。
- 最低 iOS 17（`changeCount`、`detectPatterns`、`UIPasteboard` 类型检查和 `NWPathMonitor` 都可用）。`LocalClipShare` 分享扩展不加新功能，只保证还能编译。
- `Info.plist`：`NSLocalNetworkUsageDescription`、`NSBonjourServices`（`_localclip._tcp`）。

### 6.2 剪贴板
- **判断变没变**：`UIPasteboard.general.changeCount` 和 `LastSync` 里存的值比较。这个调用不会弹「允许粘贴」。
- **敏感**：`UIPasteboard.general.types` 包含 `org.nspasteboard.ConcealedType` 或 `org.nspasteboard.TransientType` → 敏感。只看类型不读内容。（T0 已在模拟器上确认查 `types`、`changeCount`、`hasStrings`、`hasImages` 不弹框，读 `string` 会弹框，见 test-record.md；真机确认进手动清单。）
- **读**：先看 `hasStrings` / `hasImages`（不弹框）。两者都为假 → `Unsupported`（空或格式不支持），推进标记但不发。文本读 `string`；图片优先读 `public.png` 数据，没有再读 `image` 转 PNG。
- **写**：文本 `setItems([[UTType.plainText: text]])`；图片 `setItems([[UTType.png: data]])`。写完立刻记下新的 `changeCount`，作为 `LastSync` 的一部分，避免下次把自己写进去的内容当成「本机变了」。
- 图片超过 32 MiB：不发，Toast 提示（同桌面文案）。

### 6.3 「允许粘贴」和只收不发（M6）
- iOS 没有接口查询「从其他 App 粘贴」这项设置。做法：`hasStrings` 或 `hasImages` 为真，但读出来是空的 → 判定读被拒，本次会话 `Unreadable`。空剪贴板和不支持的格式（`hasStrings`、`hasImages` 都为假）不算被拒。
- `Unreadable` 时不自动用远端覆盖手机上读不到的新内容（§4.5 规则 9），让用户在二选一卡片里明确选择。
- 设置为「询问」时，每次读都会弹系统框。所以加入组后显示首次引导页（设计稿「允许从其他 App 粘贴」）：说明不允许就只能收；主按钮打开本 App 的系统设置页（`UIApplication.openSettingsURLString`），次按钮「以后再说」。引导只出现一次。
- 系统粘贴控件兜底：首次引导页和「只收不发」状态里放一个 `UIPasteControl`（系统的「粘贴」按钮）。用户点它时系统直接把内容交给 App，不弹「允许粘贴」，即使设置是拒绝也能手动发这一次。读到的内容走正常的敏感判断和发送流程。真机上验证拒绝后用它发送、以及改回允许后恢复自动发送。
- 写入剪贴板不受这项设置影响，所以只收不发时照样能收。

### 6.4 网络和权限状态
- 不在 Wi‑Fi：`NWPathMonitor(requiredInterfaceType: .wifi)` 不满足 → 不可用（不在 Wi‑Fi），主界面显示提示和按钮（按设计稿）。
- 本地网络权限被拒：核心发出 `DiscoveryDenied`（§4.6）→ 主界面顶部显示权限提示条，按钮打开本 App 的系统设置页。

### 6.5 存储
- 钥匙串：`{"v":1,"code":"…","group_id":"…"}`，`kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly`，不进 iCloud 钥匙串。
- 配置（Application Support 下的 JSON，原子写入）：`device_id`（随机）、`device_name`、`group_id`、`known_devices`、`sync_state`（`joined_marker`、`local_marker_handled`、`remote_applied`，§4.5）、`onboarding_done`、`blocked`。没有组码，没有组指纹，没有剪贴板内容或敏感内容的哈希。
- 读不出组码时回到加入组界面并提示，绝不自动生成新码（同 v0.4.0 §5.4）。

### 6.6 实现（T8）
- 代码在 `LocalClipKit/Sources/LocalClipKit/Mobile/`：`CoreAPI`（核心调用的协议和 C ABI 实现 `NodeCore`）、`Wire`（桥接 JSON 的编解码）、`PasteboardPort`（剪贴板协议和读取规则）、`Stores`（`KeychainSecretStore`、`StateFile`）、`SyncEngine`（前台同步编排和胶囊状态 `SyncCapsule`，避开和 SwiftUI 的 `Capsule` 重名）、`PhoneController`（生命周期、节点、事件、`NWPathMonitor`）；`SystemPasteboard`（`UIPasteboard`）只在 iOS 编译。测试替换核心、剪贴板和宿主协议。和 Android 同一套编排（§7.5）：本机来源的候选在 `decide` 之前去掉、发出后只推进本机标记、同一轮最多重来 3 轮。
- 只收不发：`hasStrings` / `hasImages` 为真但读出空 → `Unreadable`，本次会话保持只收不发（`receiveOnly`），下次进前台重新判断。
- 生命周期：进前台起节点（`dial_all`、平台 `ios`），截止时间从进前台算起 2.5 秒；退后台在 `beginBackgroundTask` 里释放节点，Bonjour 服务随之注销。释放前等正在进行的拉取、取内容或发送结束（Android 同样处理），避免释放后还在用节点。
- 敏感内容写入时加 `org.nspasteboard.ConcealedType`，并用 `.localOnly` 不进通用剪贴板。
- 工程：`LocalClipKit` 的 iOS 最低版本和 `LocalClipiOS`、`LocalClipShare` 的 `deploymentTarget` 都是 17.0；两个 iOS target 版本号 0.5.0（Mac target 不动）。旧的 `iOSClipboardProvider.swift` 删除，界面在 T9 之前是占位页。
- 测试：`LocalClipKit` 包内的单元测试（`scripts/run_ios_tests.sh`，`xcodebuild test -scheme LocalClipKit`，跑完关掉自己启动的模拟器）。和对端互通用同进程两个真实节点，`discovery: "external"` 互相告知地址（T3 的外部发现入口），不经 `dns_sd` 找 CLI：`dns_sd` 发现 CLI 已在 T0 / T3 验证过，单元测试里再走组播会受本机网络影响。没有宿主 App 的测试包在模拟器上拿不到钥匙串，钥匙串测试在模拟器上跳过，在 macOS 上跑；真机钥匙串进手动清单。GitHub 的 macOS runner 没有 iOS 17 模拟器运行时，iOS 17 上的验证进手动清单。

---

## 7. Android

### 7.1 清理（M8）
- 删除 `ClipboardAccessibilityService.kt`、`AccessibilityUtil.kt`、`SyncForegroundService.kt`，清单里去掉对应的 service、`BIND_ACCESSIBILITY_SERVICE`、前台服务权限和无障碍配置 XML。
- `compileSdk` / `targetSdk` 升到 35，`minSdk` 保持 26。Compose BOM 升到当前稳定版。
- 去掉 `androidx.security:security-crypto`。

### 7.2 存储
- 组码：用 Android Keystore 生成 AES-GCM 密钥（不可导出），加密 `{"v":1,"code":"…","group_id":"…"}` 后写到 `filesDir/secret.bin`。
- 配置：`filesDir/state.json`，字段同 iOS（标记是描述时间戳），原子写入。
- 第一次启动没有旧数据迁移（v1 不兼容，同 v0.4.0 D2）。

### 7.3 剪贴板
- Android 10 起只有输入法或**当前有焦点**的 App 能读剪贴板。所以前台同步在 Activity 拿到窗口焦点后（`onWindowFocusChanged(true)`）才开始，不在 `onResume` 里读；第 4 步真正读内容前再确认一次仍有焦点，失去焦点就放弃本轮，下次拿到焦点再来。
- **判断变没变**：`clipboardManager.primaryClipDescription?.timestamp`（API 26+，复制时的墙钟时间）和 `LastSync` 里存的值比较。只取描述不触发 Android 12+ 的「已从剪贴板粘贴」提示，但取描述同样要求有焦点（T0：没有焦点的进程拿到的描述是 `null`），所以也只在拿到焦点后取；读内容（`primaryClip`）会触发，所以只在变了时才读。
- **复制时间**：同一个 `timestamp`，作为 `Local::Changed.copied_at_ms`，所以 Android 两边都变时能按时间取新的。
- **敏感**：`description.extras?.getBoolean("android.content.extra.IS_SENSITIVE")`。用字符串键而不是 API 33 的常量，这样低版本系统上来源 App 设置了这个标记也能识别；读 extras 出错按 `Unknown`（当作敏感）。
- **读图片**：剪贴板项带 `content://` URI 且 MIME 是 `image/*` 时，用 `ContentResolver.openInputStream` 读，转 PNG。
- **写图片**：PNG 存到 `cacheDir/clips/<hash>.png`，经 `FileProvider`（不导出，`grantUriPermissions=true`）生成 URI，用 `ClipData.newUri` 写入；目录里只保留最近 3 个文件。T0 已在模拟器上确认另一个 App（另一个 UID，写入方进程已停止）能读出并解码，见 test-record.md。
- 写入后记下新的描述时间戳作为 `LastSync` 的一部分。

### 7.4 网络
- `WifiManager.MulticastLock` 只在节点运行期间持有（前台），退到后台时释放。
- 不在 Wi‑Fi：`ConnectivityManager` 的网络回调里没有 `TRANSPORT_WIFI`（或 `TRANSPORT_ETHERNET`）→ 不可用（不在 Wi‑Fi）。
- 发现继续用 `mdns-sd`。

### 7.5 实现（T6）
- 结构：`core/`（`CoreApi` 接口和 JNI 实现、桥接 JSON 的解析）、`clip/`（`ClipboardPort` 接口和 `AndroidClipboard`）、`store/`（`KeystoreSecretStore`、`StateStore`）、`sync/`（`SyncEngine`、胶囊状态）、`AppController`（生命周期、节点、事件）。测试替换 `CoreApi`、`ClipboardPort` 和宿主接口。
- 生命周期：`onStart` 起节点（`dial_all`，同时拿 MulticastLock），`onWindowFocusChanged(true)` 时每次前台只自动同步一次，截止时间从 `onStart` 算起 2.5 秒；`onStop` 丢掉内存里的敏感内容、二选一和缓冲，释放节点和 MulticastLock。
- **本机来源的候选不参与判断**：拉取和实时缓冲里 `source` 等于本机 id 的候选在 `decide` 之前去掉。手机发出后拿不到自己这条的 `source_seq`，没法记进 `remote_applied`；而本机来源的内容对手机永远不是新内容（§5.2 第 8 步的「发出的版本 → remote_applied」在 Android 上因此不记，只推进本机标记）。
- 写入后读不回描述时间戳（没有焦点）时，记下写入内容的哈希；下次读到同样的内容就当作自己写的，只推进标记，不发回去。
- 读本应用 `FileProvider` 的图片时原样取字节（和写入的 PNG 同一个哈希），其他来源的图片解码后重新编成 PNG。
- 同一轮里本机标记连续变化，最多重来 3 轮，之后胶囊回到空闲，点一下再试。
- 依赖版本：AGP 8.7.3、Kotlin 2.0.20、Compose BOM 2024.12.01，配合 compileSdk 35 和 CI 的 Gradle 8.9；`kotlinx-serialization` 解析 JSON。

---

## 8. 桌面配合（v0.5.0）

- 版本号 0.5.0；核心升级后自动声明 `latest` 和 `sensitive`。
- 「当前这一条」（§3.3）：本机复制检测到后调用 `set_latest_local`（不论有没有设备在线）；收到的内容写入剪贴板成功后调用 `set_latest_applied`，保留来源设备的版本和复制时刻。被归一化哈希防回写跳过的读回、App 自己写入的组码都不调用（D27）。换组、暂停时 `invalidate_latest`。
- 16 MiB 以上的图片：处理 `LatestReadRequested`，现读剪贴板，归一化哈希一致才交给核心；macOS 剪贴板权限不是允许时直接回「无法提供」。
- 设备列表、最近列表和组卡片的平台头像增加 iOS 和 Android（按设计系统）。
- 敏感内容（M14）：读到剪贴板变化后先看敏感类型，敏感就不广播、不进最近列表、不进「当前这一条」，只记一条不含内容的 debug 日志。
- 收到 `sensitive: true` 的内容（§5.5）：写入剪贴板时加上本平台的敏感标记，不进最近列表、不进「当前这一条」、日志不写正文。
- 回答 `LatestRequest` 只读内存，不需要读剪贴板，所以 macOS 的剪贴板权限状态不影响摘要。
- 实现（T5）：
  - `desktop/src-tauri/src/current.rs` 记录「当前这一条」：本机复制调 `set_latest_local`（有没有设备在线都调），收到的内容写入成功后调 `set_latest_applied`（`age_ms = 0`，保留来源和版本），同时记下核心的哈希和桌面的归一化哈希，供大图读取时比对。暂停在 `RealOps::set_paused` 里 `invalidate_latest`；换组是新节点，存储本来就是空的。
  - 剪贴板变化先只读类型列表看敏感标记（macOS 的 Concealed / Transient；Windows 的 `ExcludeClipboardContentFromMonitorProcessing`、`CanIncludeInClipboardHistory = 0`），有标记或读标记出错就不读内容（`clip::classify_local`）。读类型不读内容，不会触发 macOS 的粘贴提示。
  - 收到 `sensitive: true` 时用 arboard 的 `exclude_from_history`（macOS 写 `ConcealedType`）/ `exclude_from_monitoring`（Windows）写入。
  - 大图读取：现读剪贴板，归一化哈希一致时用快速压缩重新编成 PNG 交给核心（要在核心的 2 秒内答完）；有敏感标记、macOS 权限不是允许、或内容已变都回「无法提供」。
  - 归一化图片哈希改成按 64 KiB 块喂给 SHA-256（结果和逐像素相同，有单测对照），省掉逐像素调用的开销；桌面的 dev / test 构建对图片和 SHA-256 相关的依赖开最高优化，端到端测试在 debug 构建里也能在 2 秒内答完大图读取。

---

## 9. 界面实现

### 9.1 技术选择（M17）

两套原生界面：
- iOS：SwiftUI，放在现有 `LocalClipiOS` target 里，经 `LocalClipKit` 的 Swift 封装调用 C ABI；剪贴板、`NWPathMonitor`、系统设置跳转直接用系统接口（§6）。
- Android：Jetpack Compose，沿用现有 Gradle 工程，经 JNI 调用核心；剪贴板、Keystore、`FileProvider` 直接用系统接口（§7）。
- 两端共享的只有 Rust 核心（同步规则 `sync::decide`、LatestStore、协议），界面和平台代码各写一套，不引入 Kotlin/Native 或 Compose Multiplatform。
- 构建和测试各自独立：iOS 在本机 xcodebuild 加模拟器，Android 在 CI（§10.2）。

### 9.2 画面清单（按设计稿手机部分）
- 主界面：顶部（Logo、组与设备、设置）、连接状态（平台头像 + 「N devices connected」，或不在 Wi‑Fi 提示和按钮）、本地网络权限提示条、最近收到卡片、最近发出卡片、底部同步胶囊（§5.6 全部状态）、二选一卡片。
- 首次引导（只在 iPhone）：允许从其他 App 粘贴。
- 加入组 / 新建组、组与设备（组码、复制、设备列表、新建组、加入另一个组）、设置（设备名、关于和版本、源码链接）：按设计稿手机部分对应画面。设计稿里文件相关的卡片和状态（收到文件、大文件）不在本版本实现。
- 文案用英文，与设计稿一致；跟随系统深浅色。
- 设计稿旧版本里「手动同步按钮」方案和「替换确认」弹框已作废，不实现。

### 9.3 Android 实现（T7）
- `ui/theme`（设计系统的浅色和深色两套颜色、文字样式）、`ui/Components.kt`（Logo、平台头像、最近卡片、同步胶囊、二选一卡片、权限提示条、二级页顶栏、设置行、按钮、添加码输入）、`ui/AppScreen.kt`（页面和页面之间的切换）。页面：首次启动（加入或新建）、主界面、组与设备（含「停止与某设备同步」和「新建组」两个确认面板、加入另一个组）、设置（设备名、版本、源码链接）。系统返回手势回上一级。图标是设计稿导出的矢量图；字体用系统字体 Roboto（M18），添加码用系统等宽字体。
- 页面只依赖状态（`AppUi`、`SyncUi`）和一组操作接口（`AppActions`），界面测试用固定状态和记录操作的假实现。
- 胶囊：已发出 / 已收到 3 秒后显示已同步；进前台第一次同步之前（空闲）显示「Tap to sync」。同步中不显示「几台中的第几台」：前台拉取是一次调用，拿不到中途进度。
- 主界面：不在 Wi‑Fi 时（网络回调实时更新）连接状态换成提示和「Wi‑Fi settings」按钮；没有在线设备时不显示连接状态。Android 没有本地网络权限，不显示权限提示条；「剪贴板访问被拒」和 iPhone 的「允许粘贴」引导也只属于 iPhone。最近收到的一条比最近发出的新时显示「On clipboard」。
- 复制按钮（最近卡片、组码）经同步引擎写入，记作本 App 自己写入：下次同步不当作本机新复制发出去。组码写入时带敏感标记，不会被发出（同 D27）。
- 设置页只做本版本的项：设计稿里的同步开关、自动接收文件大小、快捷入口不在本版本。

### 9.4 iOS 实现（T9）
- `LocalClipiOS/Theme.swift`（设计系统的浅色和深色两套颜色、文字样式）、`Components.swift`（Logo、平台头像、最近卡片、连接状态、同步胶囊、只收不发提示、二选一卡片、权限提示条、按钮、步骤点、添加码输入）、`PhoneRootView.swift`（页面和页面之间的切换）。页面：本地网络说明、首次启动（加入或新建）、允许粘贴引导、主界面、组与设备、加入另一个组、设置。
- 页面只依赖状态（`PhoneUI`、`SyncUI`）和一组操作接口（`PhoneActions`），和 Android 同样的做法（§9.3）。
- 原生控件和导航：`NavigationStack` 加系统返回，二级页用系统的行内标题；「停止与某设备同步」和「新建组」用系统确认框（`confirmationDialog`），不画设计稿的底部面板；分享添加码用系统分享面板（`ShareLink`）；改设备名用带输入框的系统对话框；设置页用系统分组列表。
- 图标用 SF Symbols；Logo 和单色 Logo 用设计稿的矢量图（asset catalog 保留矢量）。App 图标是 Logo 符号铺满的正方形，系统负责圆角。字体用 SF（M18），添加码用系统等宽字体。
- 首次引导：本地网络说明页（「Find your devices on Wi‑Fi」）在入组前显示，点继续后进入加入或新建，只记在内存里，下次启动还没入组时再显示；入组后显示「允许粘贴」引导页，点「Open Settings」或「Not now」都算完成引导（`onboardingDone`）。步骤点 3 个（说明、加入、允许粘贴），设计稿里画的是 4 个。组码丢失（钥匙串读不出）时不显示说明页，直接显示首次启动并说明原因。
- 系统粘贴控件（`PasteButton`，即 `UIPasteControl`，§6.3）放在两处：允许粘贴引导页和主界面的只收不发提示里；点它得到的内容发一次（`sendPasted`）。
- 「Fix」（本地网络关闭）、「Wi‑Fi settings」（不在 Wi‑Fi）和设置页的「Paste from other apps」都打开本 App 的系统设置页：iOS 不让 App 直接打开 Wi‑Fi 设置。
- 胶囊和主界面的规则同 Android（§9.3）：已发出 / 已收到 3 秒后显示已同步、空闲显示「Tap to sync」、不显示同步进度、复制按钮和组码复制经同步引擎写入（`copyAgain`，组码带敏感标记）。改设备名去掉首尾空格、最长 64 个字符，改后重启节点让其他设备看到新名字。设置页只做本版本的项。
- 界面测试：`LocalClipiOSUITests`（XCUITest）用启动参数 `-uiTestScenario <名字>` 让 App 显示固定状态，操作记进一个隐藏的文本，测试读它判断点了什么；不起节点，不碰剪贴板。这套固定状态只在 Debug 构建里编译（`#if DEBUG`），`scripts/run_ios_tests.sh` 最后编一次 Release，确认里面没有它。

---

## 10. 测试

### 10.1 自动化（每个任务都要跑）
- Rust：`cargo test`（新增 `sync::decide` 表格测试、`LatestRequest/Reply` 往返、LatestStore 的 16 MiB 规则、`wait_for_peers` 超时、暂停时回答空）；`cargo build --target aarch64-apple-ios-sim -p localclip-ffi`（在 macOS runner 上确认 iOS 目标能编译，含 `dnssd` 后端）。
- CLI 回环：两个 CLI，一个设置内容，另一个 `@latest` 取到同样内容和合理的 `age_ms`。
- 桌面：v0.4.0 的全部检查照跑；新增 `set_latest` 调用点和「读回不更新」的单测。

### 10.2 手机自动化
**Android（GitHub Actions，`ubuntu-latest`）**：
- 单元测试（`./gradlew testDebugUnitTest`）：控制器、存储（Keystore 用 Robolectric 或替身）、胶囊状态映射。
- 模拟器测试（`reactivecircus/android-emulator-runner`，x86_64、API 34）：App 的测试构建带 `test-support` 版的 `liblocalclip_jni.so`（CI 现编，不提交）。`androidTest` 从 instrumentation 参数读宿主机 CLI 对端的地址（`10.0.2.2:<port>`，模拟器的组播出不去），调用只在测试构建里存在的 `nativeAddTestPeer` 直连。剪贴板用注入的假实现。覆盖：加入组、前台同步的各个分支（收、发、敏感跳过、两边都变按时间、2 秒内让用户选）、拉取中途收到实时消息不覆盖、入组前内容不发、不回发、v1 CLI 不配对、手机 ID 排在对端之后仍能在截止时间内连上。
- 发布构建检查：`nm -D` 确认发布 APK 里的 `.so` 没有 `nativeAddTestPeer` 等测试符号。
- 出 APK 作为 artifact（14 天）。

**iOS（本机 xcodebuild + 模拟器）**：
- `xcodebuild test -scheme LocalClipiOS -destination 'platform=iOS Simulator,name=<机型>'`：单元测试（控制器、存储、胶囊映射、只收不发推断）和少量界面测试。剪贴板一律用注入的假实现（通过启动参数切换），不碰模拟器的真实剪贴板。
- 不打开 Simulator.app（避免它和开发机同步剪贴板、避免占用前台）；测试跑完执行 `xcrun simctl shutdown <udid>`。
- 和 CLI 对端互通：模拟器使用开发机的网络栈，CLI 在本机回环上监听，测试通过 `dns_sd` 发现它；如果不稳定，再给 iOS 测试构建加 `test-support` 版的 xcframework（只在本机生成，不提交），从启动参数读地址后调用 `lc_node_add_test_peer` 直连。提交的发布版 xcframework 用 `nm` 确认没有这个符号。
- 混合版本：用 v0.4.0 合并提交编出来的 CLI（冻结产物，CI 缓存）对 v0.5.0 的手机和桌面核心，验证 §3.5 的表格。
- 不在 CI 上跑 iOS 模拟器测试，只在 CI 上编译 iOS 目标（§10.1）。

### 10.3 手动测试清单（真机，最后统一做）
T12 时整理成勾选表，每项写清操作和通过标准：
- 设计稿里没有的四条文案（太大无法拉取、对方暂时无法提供、保留手机的、手机上的新内容）的样式和措辞。
- iPhone：用开发证书经 Xcode 安装；本地网络权限下的 Bonjour 注册、发现、连接，权限未决定 / 拒绝 / 恢复三种状态，退后台后服务注销，前台期间 Wi‑Fi 恢复后重新发现；系统粘贴控件在「拒绝」设置下能手动发送一次；首次本地网络权限弹框、拒绝后的提示和恢复；「允许粘贴」询问 / 拒绝 / 允许三种设置下的行为；`changeCount` 没变时不弹框；查剪贴板类型不弹框；用密码管理器复制后显示已跳过敏感内容；两边都变时的二选一；不在 Wi‑Fi 时的提示；重启手机后回到原组。
- Android：APK 安装；不申请无障碍权限、没有常驻通知；Android 12+ 读剪贴板时的系统提示只在剪贴板变了时出现；密码管理器复制后跳过；图片写入后能在其他 App 里粘贴；两边都变按时间取新；退到后台后不再联网；重启手机后回到原组。
- 四个平台一起：Mac、Windows、iPhone、Android 在同一 Wi‑Fi 加入同一组，文字和图片两两互传；手机打开 App 能拉到电脑刚复制的内容；手机上复制后打开 App，电脑能直接粘贴；设计稿截图对比（手机各状态）。

---

## 11. 分步任务

每一步做完都要能单独验证。估时按一个开发者连续开发的天数。

| # | 任务 | 验证 | 估时 |
|---|---|---|---|
| T0 | 探针：① Rust 经 `dns_sd` 在 iOS 模拟器上注册和发现，拿到 CLI 对端；② 模拟器上查 `UIPasteboard.types` 和 `changeCount` 不弹框；③ Android CI 模拟器 + 宿主 CLI 经 `10.0.2.2` 直连跑通；④ Android 模拟器上 `FileProvider` 图片写入剪贴板后能被读出；全部在模拟器、CI 和本机完成，不用真机（M16） | 结果写进 `docs/v0.5.0/test-record.md`；影响 M7 的结论回写本文 | 1.5 |
| T1 | 核心：摘要和取内容四条消息、capability、LatestStore（原始来源和复制时刻、作废、16 MiB 规则、宿主现读）、`foreground_pull`（单一截止时间）、`fetch_latest`、`dial_all`、`SendReport`、`sensitive` 字段 | §10.1 的 Rust 测试；CLI 回环 | 2.5 |
| T2 | 核心：`sync::decide` 和表格单测 | 全部组合覆盖 | 1.5 |
| T3 | 核心：`DiscoveryBackend` 抽象、iOS `dnssd` 后端、权限状态上报；可切换的外部发现入口和 iOS `NWBrowser` 封装（M16） | 其他平台行为不变（两节点 e2e 照过）；iOS 目标编译；两条发现路径都过同一组单测；T0 的模拟器验证复跑 | 2.5 |
| T4 | FFI、JNI、embed JSON、CLI（§4.5、§4.6） | 头文件只加不改；CLI `@latest` 回环 | 1 |
| T5 | 桌面 v0.5.0（§8），含敏感跳过（M14） | 桌面全部测试；CLI 对桌面 `@latest` | 1 |
| T6 | Android：清理、存储、生命周期、剪贴板实现、前台同步编排 | 单元测试；模拟器测试 | 2 |
| T7 | Android 界面（按设计稿） | 模拟器界面测试；截图进手动清单 | 2.5 |
| T8 | iOS：存储、生命周期、剪贴板实现、只收不发推断、网络和权限状态、前台同步编排 | 本机模拟器单元测试 | 2 |
| T9 | iOS 界面和首次引导（按设计稿） | 本机模拟器界面测试 | 2.5 |
| T10 | CI：Android 任务（单测、模拟器、APK）、macOS 任务加 iOS 目标编译；本机 iOS 测试脚本（含 `simctl shutdown`） | CI 全绿；脚本跑完没有留下运行中的模拟器 | 1 |
| T11 | 打包：APK；iPhone 用开发证书构建，写清经 Xcode 安装到真机的步骤（M15） | APK artifact；能装到真机的开发构建 | 0.5 |
| T12 | 文档同步（§12）；重新生成 xcframework 和 jniLibs 并提交（T4 接口定下后已生成并提交过一次，落实 v0.4.0 D15「挪到手机版本的第一步」；T12 按最终核心再生成一次）；整理手动测试清单 | 文档和代码一致；清单交付 | 1 |

合计约 **21.5 天**。T1–T5 只涉及 Rust 和桌面；T6–T9 是手机两端，按 M17 各写一套原生界面，可以在 T4 的接口定下后两端并行。

---

## 12. 文档同步（本分支内完成，T12）

| 文件 | 改什么 |
|---|---|
| `03-platform-constraints.md` | Android：10+ 只有输入法或焦点 App 能读剪贴板，12+ 读内容有系统提示，13+ 的敏感标记；去掉「无障碍服务能后台读剪贴板」的说法。iOS：「允许粘贴」的三种设置、`changeCount` 和类型检查不弹框、本地网络权限、组播权限和为什么走 `dns_sd` |
| `04-tech-stack.md` | 手机端：iOS SwiftUI、Android Jetpack Compose（M17），不用 Compose Multiplatform；去掉 `security-crypto`；iOS 发现走 `dns_sd` |
| `05-architecture.md` | 前台同步流程、LatestStore、`sync::decide`、发现后端抽象 |
| `06-protocol-spec.md` | `LatestRequest` / `LatestReply` 正式定义（§3） |
| `07-directory-structure.md` | Android 删掉的文件；`discovery/` 拆分 |
| `08-risks.md` | 见 §13 |
| `phases/phase-3-android.md`、`phase-4-ios.md` | 文件开头说明已被 v0.5.0 取代；Android 的无障碍和前台服务技术债已随 v0.5.0 解决 |
| `README.md` | 平台表、手机的安装方式 |

**AGENTS.md 里和本方案冲突的地方**（项目规则文件，本方案不改，列出来等确认后再处理）：
- 「各端技术框架」表：Android 行的剪贴板入口写的是 AccessibilityService、加密存储写的是 EncryptedSharedPreferences；iOS 行的剪贴板入口。
- 「进度概览」里关于 Android 前台服务的技术债说明（v0.5.0 解决）。

---

## 13. 风险

| 风险 | 影响 | 缓解 |
|---|---|---|
| iOS 的「允许粘贴」设成「询问」时，每次手机剪贴板变了都弹框 | 体验差 | 首次引导说明并提供设置入口（§6.3）；只在 `changeCount` 变了时才读 |
| iOS 没有查询粘贴权限的接口，只能从读结果推断 | 误判只收不发 | 推断只在「有内容但读出空」时成立；每次会话重新判断 |
| 苹果以后把 `types` 查询也纳入弹框 | 敏感判断会触发弹框 | 敏感判断和读内容放在同一时刻执行（变了才查），最多多一次弹框；真机清单里每个系统大版本复测 |
| `dns_sd` 在 Rust 里接入的工作量超出预期 | T3 延期 | T0 在模拟器上先做探针；退路见 §4.6 |
| iOS 局域网发现和本地网络权限只能在最后的真机测试里验证（M16） | 真机上 `dns_sd` 后端有问题时，要切到 `NWBrowser` 退路，返工约 1.5 天 | 退路在 T3 里已做好接口和开关，切换只需改开关和补真机测试；已接受这项风险 |
| 手机没有转发，推送时没连上的设备收不到 | 有设备漏收 | 等设备到齐（M12）；胶囊显示实际发出的设备数 |
| Android 后续版本加入本地网络权限 | 发现失败 | targetSdk 35 不受影响；升级 targetSdk 时跟进 |
| Android 12+ 读剪贴板的系统提示 | 每次本机有新复制、打开 App 时出现一次 | 只在描述时间戳变了时才读；在 03 文档里说明这是系统行为 |
| 混用 v0.4.0 桌面 | 拉不到那台桌面之前的内容；敏感内容不发给它 | §3.5；桌面一起升级到 v0.5.0 |
| 2.5 秒内设备没到齐 | 漏掉没连上的设备的最新一条 | 对端一上线就请求；手机总是主动拨号；超时后点胶囊重试 |
| 手机之间拉取 16 MiB 以上的图片 | 拉不到，显示「太大无法拉取」 | 手机不替别人读剪贴板（会弹框）；桌面可以现读，所以电脑上的大图不受影响 |

---

## 14. 复核记录

单轮复核（基于初稿）提出 7 项必改，都已处理：

| # | 问题 | 处理位置 |
|---|---|---|
| 1 | 3 秒内完成前台同步需要改调度；手机 ID 较大时要等桌面拨号 | §4.2 单一截止时间、对端上线即请求；§4.3 `dial_all` |
| 2 | 同一轮同步可能有两个写入方；入组标记和「已处理」进度要分开记录 | §4.5 `SyncState`、规则 4 和 9；§5.2 执行前复核、只推进完成的部分；§5.3 实时消息缓冲；§6.3 空和被拒分开、系统粘贴控件兜底 |
| 3 | `age_ms` 要对应原始复制，转手后不能重新计时；去重要按版本 | §3.2、§3.3、§4.1；§4.5 规则 2 按版本判断；Android 时间 2 秒以内让用户选 |
| 4 | 拉取上限和内存预算要一起定；发送台数要按实际 | §3.1 摘要 + 取内容两步；§3.3 16 MiB 以上桌面现读；§4.4 `SendReport` |
| 5 | 敏感内容的手动发送要约束接收方；Android 低版本标记；组码 | §5.5；§7.3 用字符串键；§8 |
| 6 | 发现和权限要在真机上提前验证；退路不能用测试钩子 | 真机验证统一放到最后（M16），退路在 T3 做成可直接切换；§4.6 权限状态分开、正式 FFI 退路；§13 记录返工风险 |
| 7 | 代码任务要基于含 v0.4.0 的代码；测试入口和混合版本测试要说清 | 文首基线说明、§11；§4.7 测试入口和符号检查；§10.2 |
