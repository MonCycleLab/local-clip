# LocalClip v0.5.0 技术方案：手机端（iOS + Android）文字和图片同步

> 状态：**草稿，待复核**。需求和验收标准见 [prd.md](prd.md)；本文只讲怎么做。
> 基线：`main`（含 v0.4.0：协议 v2、`instance_id`、桌面 Tauri 应用）。v0.4.0 的方案见 `docs/v0.4.0/plan.md`，本文沿用其中的决定编号（D1–D35），新决定从 M1 开始编号。

---

## 0. 目标与约束

**要做的**：iPhone 和 Android 作为组里的普通节点，和 Mac、Windows 互通文字和图片。手机不做后台同步：App 每次回到前台时，自动做一次双向同步（先取其他设备的最新一条，再看手机剪贴板有没有变，按规则决定收还是发）；App 在前台期间实时收发。

**约束**：
- 协议保持 v2，不升主版本。新能力用 `Hello.capabilities` 协商（v0.4.0 方案 §3.3）。
- Rust 核心是唯一的协议实现，手机和桌面共用。和核心的接口沿用仓库约定：手写 C ABI（`localclip-ffi`）和手写 JNI（`localclip-jni`），见 §1.2 U2。
- 组码只放系统安全存储；配置文件和日志里不出现组码，也不出现组指纹（v0.4.0 D31）。
- 不出网：不发任何外网请求，字体和图标打进包里。
- 威胁模型不变：友好的小型局域网。
- 自动化测试不占用开发机的前台、鼠标和键盘，不长时间读写开发机的真实剪贴板；涉及剪贴板的自动化测试一律用假剪贴板。只能在真机上验证的项进入手动测试清单（§10.3）。

**读过的代码和文档**：`core/localclip-core/src/{node,protocol,discovery,embed}.rs`、`core/localclip-ffi/include/localclip.h`、`core/localclip-jni/src/lib.rs`、`core/localclip-cli/src/main.rs`、`desktop/src-tauri/src/`（v0.4.0）、`mobile-android/app/`（Compose 应用、无障碍服务、前台服务、`EncryptedSharedPreferences`）、`desktop-macos/`（`LocalClipKit`、`LocalClipiOS`、`LocalClipShare`、`project.yml`）、`docs/03`–`08`、`docs/phases/phase-3-android.md`、`phase-4-ios.md`、`docs/v0.4.0/plan.md`；设计稿手机部分「自动双向同步」一节。

---

## 1. 已决定 / 未决

### 1.1 已决定

| # | 决定 | 依据 |
|---|---|---|
| M1 | 手机不做后台同步。App 回到前台时执行一次「前台同步」（§5），在前台期间实时收发；退到后台时关闭节点 | 两个系统都不允许普通 App 在后台持续读剪贴板；后台常驻网络在 iOS 上不可行 |
| M2 | 新增 `LatestRequest` / `LatestReply`，用 capability `"latest"` 协商；回复里用「多久以前进入剪贴板」（`age_ms`）代替绝对时间，不受设备时钟差影响 | v0.4.0 方案 §3.7 已定方向；§3 |
| M3 | 「收还是发」的判断写成核心里的纯函数 `sync::decide`，两个手机 App 共用，表格化单测覆盖全部组合 | 规则只写一次，两端行为一致（§4.3） |
| M4 | 手机读剪贴板的前提是「自上次同步后变过」：iPhone 看 `changeCount`，Android 看 `ClipDescription` 的时间戳。没变就不读内容 | iPhone 读内容可能弹「允许粘贴」；Android 12+ 读内容会弹系统提示 |
| M5 | 敏感内容不自动发：iPhone 看剪贴板类型里有没有 `org.nspasteboard.ConcealedType` / `TransientType`；Android 看 `ClipDescription` 的 `EXTRA_IS_SENSITIVE`（API 33+）。跳过后可以手动发送这一条 | 设计稿「已跳过敏感内容」状态；§5.4 |
| M6 | iPhone 读内容被拒（用户在系统设置里选了「拒绝」，或在弹框里拒绝）时，本次会话进入「只收不发」，并显示去系统设置的入口 | 设计稿「只收不发」状态；iOS 没有查询这项设置的接口，只能从读取结果推断（§6.3） |
| M7 | iOS 的局域网发现改用系统的 mDNSResponder（`dns_sd` C 接口），在 Rust 核心里加一个只在 iOS 上编译的发现后端；其他平台继续用 `mdns-sd` | iOS 上自己收发组播需要额外的组播权限（要向苹果申请）；走系统 Bonjour 只需要本地网络权限和 `NSBonjourServices` 声明（§4.4） |
| M8 | Android 去掉无障碍服务和前台服务，`targetSdk` 升到 35；组码改用 Android Keystore 加密后存文件，不再用 `androidx.security:security-crypto`（已停止维护） | 需求「不用无障碍权限」；§7 |
| M9 | 手机的存储格式和桌面一致：安全存储里放 `{"v":1,"code":"…","group_id":"…"}`，配置文件里只有随机 `group_id`，不存组指纹 | v0.4.0 D31 |
| M10 | 桌面升级到 v0.5.0：声明 `"latest"`、记录「当前这一条」并回答 `LatestRequest`；被防回写跳过的读回不更新「当前这一条」 | 手机能拉取的前提；§8 |
| M11 | 加入组后的**第一次**前台同步只收不发：手机加入前剪贴板里原有的内容不会发给组里 | 避免把加入前复制的私人内容意外发出（§5.3） |
| M12 | 手机推送前先等组内设备连上：已知设备全部在线，或者最多等 3 秒；然后取最新一条，最多等 1.5 秒 | 手机在线时间短、没有转发，没连上的设备收不到（v0.4.0 方案 §3.7 M3） |

### 1.2 未决（需要确认后才能开工的部分已标出）

| # | 问题 | 选项和建议 | 影响 |
|---|---|---|---|
| U1 | 手机界面用什么做 | **A. 两套原生界面**（iOS SwiftUI、Android Jetpack Compose），同步逻辑放 Rust 核心（M3）。**B. Compose Multiplatform 一套界面**，先花 2–3 天做 iPhone 小样，不行退回 A。**建议 A**，理由见 §9.1。选 B 时按 §9.2 做小样，通过标准写在那里 | T7、T9 的做法和估时；T1–T5 不受影响，可以先开工 |
| U2 | 和核心的接口用手写 C ABI / JNI，还是改 UniFFI | 仓库约定是手写（AGENTS.md「关键技术决策」明确排除了 UniFFI），现有 xcframework、jniLibs、桌面都按手写接口工作。**建议保持手写**，只按 §4.5 增加几个函数。改 UniFFI 要重写两端绑定，并改 AGENTS.md 的决定 | T4 |
| U3 | 桌面要不要也跳过敏感内容 | 需求只写了手机。桌面现在会把密码管理器复制的密码同步给全组。**建议桌面也做**：macOS 看 `org.nspasteboard.ConcealedType` / `TransientType`，Windows 看 `ExcludeClipboardContentFromMonitorProcessing`、`CanIncludeInClipboardHistory=0` 这几种格式，约 0.5 天；桌面不做手动发送入口，只跳过并记日志 | T5 |
| U4 | TestFlight 的前提 | 上传 TestFlight 需要付费的 Apple Developer Program 账号和发布证书，并在 App Store Connect 里建 App 记录。需要确认账号情况；没有的话 iPhone 先用开发证书装到真机 | T11 |

---

## 2. 改动总览

```
core/localclip-core      LatestRequest/Reply、LatestStore、sync::decide、等待设备到齐、iOS 的 dns_sd 发现后端、DiscoveryDenied 事件
core/localclip-ffi       新增函数（§4.5），C 头文件只加不改
core/localclip-jni       同上
core/localclip-cli       回答 LatestRequest；新增 @latest 命令；测试对端用
desktop/                 v0.5.0：声明 latest、记录当前这一条、显示手机设备；（U3）跳过敏感内容
mobile-android/          重写：去掉无障碍和前台服务；新存储；前台同步；界面按设计稿
desktop-macos/LocalClipiOS + LocalClipKit   重写 iOS App：前台同步、权限和网络状态、界面按设计稿
.github/workflows/       新增 Android 任务（单测、模拟器测试、出 APK）；macOS 任务加 iOS 目标编译
docs/                    见 §12
```

---

## 3. 协议：取最新一条（v2 内的新能力）

### 3.1 消息

```json
{ "type": "LatestRequest", "req_id": 17 }

{ "type": "LatestReply", "req_id": 17,
  "item": null | {
    "content_hash": "<hex>",          // 和 ClipUpdate 一样，按 payload 字节算
    "payload": { ClipPayload } | null, // 内容太大没留在内存里时为 null，见 3.3
    "kind": "text" | "image",
    "bytes": 12345,
    "age_ms": 4200 | null,            // 进入本机剪贴板距今多少毫秒；不知道时为 null
    "source": "<device_id>"           // 这条内容最初来自哪台设备
  } }
```

- 只对 `Hello.capabilities` 里有 `"latest"` 的对端发送 `LatestRequest`。v0.5.0 的核心总是声明 `"latest"`。
- `req_id` 由请求方在本次会话内递增；回复不匹配就丢弃。
- 收到 `LatestRequest` 由核心直接回答（读 §4.1 的 LatestStore），不经过宿主，不弹任何权限提示。
- 暂停中（D11）的节点回答 `item: null`。

### 3.2 为什么用 `age_ms`
各设备时钟可能相差几秒到几分钟，绝对时间不能跨设备比较（D25）。回答方用**本机单调时钟**算出「这一条进入本机剪贴板多久了」，请求方用自己的时钟换算：

```
远端复制时间（请求方时钟） ≈ 收到回复时的本机时间 − age_ms − 往返时间 / 2
```

误差是局域网往返的几十毫秒。

### 3.3 回答方保留什么
- 「当前这一条」= 本机最近一次检测到的本地复制，或最近一次写入本机剪贴板的远端内容。被防回写跳过的读回（D27）**不算**新的一条。
- 内容不超过 16 MiB 时保留 payload（和 v0.4.0 最近列表的预算一致，D19），超过时只保留元数据，回复里 `payload: null`。请求方遇到 `payload: null` 且这一条胜出时，胶囊显示「太大无法拉取」，并记日志。
- 应用刚启动、还不知道当前剪贴板是什么时候复制的：不主动读剪贴板，`item: null`（手机按「远端没变」处理）。

### 3.4 帧和大小
`LatestReply` 和 `ClipUpdate` 一样整帧传，图片上限 32 MiB（D5）。

### 3.5 和旧版本混用
| 组合 | 结果 |
|---|---|
| 手机 v0.5.0 + 桌面 v0.4.0 | 握手、实时收发都正常；桌面不声明 `latest`，手机不向它要最新一条，所以打开 App 时拉不到这台桌面之前复制的内容 |
| 手机 v0.5.0 + v1 设备 | 不配对，手机显示对方需要升级（同 v0.4.0 验收 13） |
| 未知消息 | v0.4.0 已保证不断连接（`Unknown` 变体） |

`docs/06-protocol-spec.md` 把 v0.4.0 预留的 `LatestRequest` / `LatestReply` 按本节改成正式定义。

---

## 4. 核心改动（`core/localclip-core`）

### 4.1 LatestStore
- `Node` 持有一个 `LatestStore { hash, kind, bytes, payload: Option<Arc<ClipPayload>>, observed_at: Instant, source }`。
- 宿主在两种时候调用 `node.set_latest(payload, source)`：本机复制成功广播之后；远端内容写入本机剪贴板之后。核心自己收到 `ClipUpdate` 时**不**自动设置（写入剪贴板可能失败，以宿主写成功为准）。
- `Arc` 让宿主的最近列表和 LatestStore 共用一份内容，不额外占内存。

### 4.2 取最新一条
```rust
impl Node {
    /// 向所有声明了 "latest" 的在线对端发请求，最多等 timeout，返回收到的回复。
    pub async fn request_latest(&self, timeout: Duration) -> Vec<LatestCandidate>;
    /// 等组内设备连上：known 里的设备全部在线，或者到 timeout。返回当时的在线设备。
    pub async fn wait_for_peers(&self, known: &[DeviceId], timeout: Duration) -> Vec<PeerInfo>;
    pub fn set_latest(&self, payload: Arc<ClipPayload>, source: DeviceId);
}
pub struct LatestCandidate {
    pub from: DeviceId, pub from_name: String,
    pub content_hash: String, pub kind: ClipKind, pub bytes: u64,
    pub payload: Option<ClipPayload>,
    pub copied_at_local_ms: Option<u64>, // 已按 3.2 换算成本机墙钟；age_ms 为 null 时为 None
}
```

### 4.3 `sync::decide`（纯函数）

输入：

```rust
pub struct LastSync { pub hash: String, pub at_ms: u64 }          // 本机墙钟
pub enum Local {
    Unchanged,                                                     // 没变，没读
    Unreadable,                                                    // iPhone 读被拒（M6）
    Changed { hash: String, sensitive: bool, copied_at_ms: Option<u64> }, // Android 有时间，iPhone 为 None
}
pub struct DecideInput {
    pub last: Option<LastSync>,        // None = 加入组后第一次（M11）
    pub local: Local,
    pub remotes: Vec<LatestCandidate>,
    pub now_ms: u64,
}
pub enum Decision {
    UpToDate,                          // 胶囊：已同步
    ApplyRemote { from: DeviceId },    // 写入手机剪贴板；胶囊：已收到
    SendLocal,                         // 广播；胶囊：已发出到 N 台
    SkipSensitive,                     // 不发；胶囊：已跳过敏感内容 + 发送
    AskUser { remote_from: DeviceId }, // 胶囊：二选一，并显示二选一卡片
}
```

规则（按顺序）：
1. **选远端**：在 `remotes` 里取 `copied_at_local_ms` 最大（最新）的一条；没有时间的候选排在所有有时间的候选之后，它们之间按回复先后取第一条。
2. **远端变了吗**：有候选，且它的 `content_hash` 不等于 `last.hash`，且（`last` 为 None，或者候选有时间并且晚于 `last.at_ms`）。没有时间的候选只在 `last` 为 None 时算「变了」。
3. **本机变了吗**：`Local::Changed`，且 `hash` 不等于 `last.hash`。`Unreadable` 和 `Unchanged` 都算没变。
4. `last` 为 None（加入后第一次，M11）：远端变了就 `ApplyRemote`，否则 `UpToDate`；**不发本机内容**。
5. 都没变 → `UpToDate`。
6. 只有远端变了 → `ApplyRemote`。
7. 只有本机变了 → 敏感则 `SkipSensitive`，否则 `SendLocal`。
8. 都变了：
   - 本机和远端的 `hash` 相同 → `UpToDate`（已经一致）。
   - 本机有复制时间（Android）且远端有时间：本机更晚 → 按第 7 条；远端更晚 → `ApplyRemote`。两者相差不到 1 秒时按远端处理（远端复制已经同步给了其他设备，以它为准）。
   - 否则（iPhone）→ `AskUser`。用户选「用电脑的」→ `ApplyRemote`；选「发送手机的」→ 按第 7 条（敏感仍然跳过，界面上只显示「已跳过」，不发）。

单测按「last 有无 × local 三种 × 远端 0/1/多条、有无时间、新旧」列表格全覆盖。

### 4.4 iOS 发现后端（M7）
- `discovery.rs` 抽出 `DiscoveryBackend` trait（register、browse、停止），现有 `mdns-sd` 实现原样搬进去。
- 新增 `discovery/dnssd.rs`，只在 `target_os = "ios"` 编译：用系统 `dns_sd` 接口 `DNSServiceRegister`、`DNSServiceBrowse`、`DNSServiceResolve`、`DNSServiceGetAddrInfo`。每个 `DNSServiceRef` 的 socket（`DNSServiceRefSockFD`）由一个后台线程 `poll`，回调里把结果转成现有的发现事件（TXT 解析、组过滤、不兼容判断都复用）。`shutdown()` 时释放所有 `DNSServiceRef` 并 join 线程，满足 v0.4.0 §4.1 的停机保证。
- 回调返回 `kDNSServiceErr_PolicyDenied`（本地网络权限被拒）时，发出新事件 `NodeEvent::DiscoveryDenied`，宿主显示「本地网络权限已关闭」。权限恢复后，App 回到前台会重启节点，自然恢复。
- 只用 `dns_sd` 的公开接口；`NSBonjourServices` 声明 `_localclip._tcp`，`NSLocalNetworkUsageDescription` 写用途说明。
- macOS 桌面继续用 `mdns-sd`，不变。
- 退路：如果 T0 发现 `dns_sd` 在 Rust 里接入困难，改为 Swift 侧用 `NWBrowser` 发现、用现有的 `add_static_peer` 把地址交给核心（只加一个正式的 FFI 入口），广告用 `NetService`。

### 4.5 FFI 和 JNI（U2 按「保持手写」写）
C 头文件只新增，不改已有函数：

```c
/* 宿主写剪贴板成功或本机复制广播后调用。source 为 NULL 表示本机。 */
void  lc_node_set_latest_text(LcNode*, const char *text, const char *source);
void  lc_node_set_latest_image(LcNode*, const char *format, uint32_t w, uint32_t h,
                               const uint8_t *data, size_t len, const char *source);
/* 阻塞：等设备到齐（known_json 为已知 device_id 数组），再取最新一条。返回 JSON，调用方 lc_string_free。 */
char *lc_node_foreground_pull(LcNode*, const char *known_json, uint32_t wait_ms, uint32_t latest_ms);
/* 纯函数：输入 DecideInput 的 JSON，返回 Decision 的 JSON。 */
char *lc_sync_decide(const char *input_json);
/* 广播并返回发出的设备数；超限返回 -1。 */
int32_t lc_node_broadcast_text_n(LcNode*, const char *text);
int32_t lc_node_broadcast_image_n(LcNode*, const char *format, uint32_t w, uint32_t h,
                                  const uint8_t *data, size_t len);
```

- `lc_node_start` 的参数不变；平台、版本、暂停等新配置用一个新的 `lc_node_start_v2(const char *config_json)` 提供，旧函数保留。
- JNI 对应新增 `nativeSetLatest*`、`nativeForegroundPull`、`nativeSyncDecide`、`nativeBroadcast*N`、`nativeStartV2`。
- 阻塞调用在宿主的后台线程上执行（iOS 用 `Task.detached`，Android 用 `Dispatchers.IO`）。
- 事件 JSON（`embed.rs`）新增 `discovery_denied`。

### 4.6 CLI
- 声明 `latest`；stdin 每输入一行文本都会 `set_latest`，所以能当手机测试的对端。
- 新增 `@latest` 命令：打印从其他设备取到的最新一条（用于在 CI 里验证回答方）。
- `--features test-support` 下的 `--peer` 继续可用（模拟器测试用）。

---

## 5. 前台同步流程（两端共用）

### 5.1 节点生命周期
- App 进入前台：启动节点（每次新的 `instance_id`，桌面会立即替换旧会话，D25），然后执行一次前台同步。
- App 在前台：收到 `ClipReceived` 就写入剪贴板、`set_latest`、更新「最近收到」和 `LastSync`。
- App 退到后台：关闭节点（iOS 用 `beginBackgroundTask` 争取几秒做 `shutdown`；Android 在 `onStop` 里做）。后台不联网。
- 点胶囊：再执行一次前台同步（节点已在线时跳过启动）。

### 5.2 一次前台同步
```
1. 胶囊 → 同步中（显示 已完成/总数，按在线设备数）
2. 网络和权限检查：不在 Wi‑Fi → 不可用（不在 Wi‑Fi）；收到 DiscoveryDenied → 不可用（本地网络关闭）
3. lc_node_foreground_pull(已知设备, 3000 ms, 1500 ms) → 候选列表
   一台设备都没连上 → 不可用（没有在线设备），结束本次同步：不读本机剪贴板，不更新 LastSync
4. 看本机剪贴板（§6.2、§7.3）：没变 → Unchanged；变了 → 读内容，得到 hash、敏感标记、复制时间；读被拒 → Unreadable
5. lc_sync_decide(...) → Decision
6. 执行：ApplyRemote 写剪贴板并 set_latest；SendLocal 广播并 set_latest；SkipSensitive 把内容留在内存，等用户点「发送」；AskUser 显示二选一卡片
7. 更新 LastSync = { 当前剪贴板内容的 hash, 现在 }，iPhone 另存当前 changeCount（写剪贴板之后再取）
```
- 整个流程在一把锁里串行；进行中再点胶囊会被忽略。
- 已知设备 = 本组里曾经在线过的设备 id，存在配置文件里，换组时清空。
- 第 3 步没有任何设备在线时直接结束，本机的变化留到下次有设备在线时再判断。

### 5.3 第一次同步（M11）
加入组或新建组后，`LastSync` 为空。这时只接收远端最新一条，不发送手机剪贴板里原有的内容；然后记下 `LastSync`。之后手机上的新复制才会发出。

### 5.4 敏感内容（M5）
- 判断在读内容之前或同时完成（iPhone 看类型；Android 看 `ClipDescription` 的 extras），敏感内容**不进 LatestStore、不进最近发出**。
- 胶囊显示「已跳过敏感内容」和「发送」。点「发送」后才广播这一条；离开 App 后内存里的这条内容丢弃。

### 5.5 胶囊状态映射（按设计稿）
| 状态 | 条件 | 之后 |
|---|---|---|
| 已同步 + 相对时间 | `UpToDate` | 常驻 |
| 同步中 + 进度 | 流程进行中 | — |
| 已发出到 N 台 | `SendLocal` 成功，N = 实际发出的设备数 | 几秒后回到已同步 |
| 已收到（来自 设备名） | `ApplyRemote` 成功 | 几秒后回到已同步 |
| 二选一 | `AskUser`，胶囊上方显示二选一卡片（用电脑的 / 发送手机的，各带一行预览） | 用户选择后按结果显示 |
| 已跳过敏感内容 + 发送 | `SkipSensitive` | 点发送后变成已发出 |
| 不可用（没有在线设备 / 不在 Wi‑Fi / 本地网络关闭） | 见 5.2 第 2、3 步；不在 Wi‑Fi 和本地网络关闭时主界面另有提示条和按钮 | 点胶囊重试 |
| 只收不发 | iPhone `Unreadable`；胶囊上方一行「只收不发 · 允许粘贴」，点击打开本 App 的系统设置页 | 本次会话保持；下次打开重新判断 |

主界面另有「最近收到」和「最近发出」两张卡片（内容预览、来源设备、相对时间、复制按钮、已在剪贴板 / 已发出到 N 台），只保存在内存里，退出 App 即清空（同 v0.4.0 D10）。

---

## 6. iOS

### 6.1 工程
- 沿用 `desktop-macos/` 下的 XcodeGen 工程：`LocalClipiOS` target 重写界面和控制器，`LocalClipKit` 里与核心交互的 `LocalClipCore.swift`、`Keychain.swift` 保留并按新接口更新。目录名 `desktop-macos` 在 v0.4.0 删除 Mac SwiftUI 版后已经名不副实，本版本不改名（会牵动 AGENTS.md 的结构说明），记为以后的整理项。
- 最低 iOS 17（`changeCount`、`detectPatterns`、`UIPasteboard` 类型检查和 `NWPathMonitor` 都可用）。`LocalClipShare` 分享扩展不加新功能，只保证还能编译。
- `Info.plist`：`NSLocalNetworkUsageDescription`、`NSBonjourServices`（`_localclip._tcp`）。

### 6.2 剪贴板
- **判断变没变**：`UIPasteboard.general.changeCount` 和 `LastSync` 里存的值比较。这个调用不会弹「允许粘贴」。
- **敏感**：`UIPasteboard.general.types` 包含 `org.nspasteboard.ConcealedType` 或 `org.nspasteboard.TransientType` → 敏感。只看类型不读内容。（T0 在模拟器上确认查类型不弹框；真机确认进手动清单。）
- **读**：先看 `hasStrings` / `hasImages`（不弹框）。文本读 `string`；图片优先读 `public.png` 数据，没有再读 `image` 转 PNG。
- **写**：文本 `setItems([[UTType.plainText: text]])`；图片 `setItems([[UTType.png: data]])`。写完立刻记下新的 `changeCount`，作为 `LastSync` 的一部分，避免下次把自己写进去的内容当成「本机变了」。
- 图片超过 32 MiB：不发，Toast 提示（同桌面文案）。

### 6.3 「允许粘贴」和只收不发（M6）
- iOS 没有接口查询「从其他 App 粘贴」这项设置。做法：`hasStrings` 或 `hasImages` 为真，但读出来是空的 → 判定读被拒，本次会话 `Unreadable`。
- 设置为「询问」时，每次读都会弹系统框。所以加入组后显示首次引导页（设计稿「允许从其他 App 粘贴」）：说明不允许就只能收；主按钮打开本 App 的系统设置页（`UIApplication.openSettingsURLString`），次按钮「以后再说」。引导只出现一次。
- 写入剪贴板不受这项设置影响，所以只收不发时照样能收。

### 6.4 网络和权限状态
- 不在 Wi‑Fi：`NWPathMonitor(requiredInterfaceType: .wifi)` 不满足 → 不可用（不在 Wi‑Fi），主界面显示提示和按钮（按设计稿）。
- 本地网络权限被拒：核心发出 `DiscoveryDenied`（§4.4）→ 主界面顶部显示权限提示条，按钮打开本 App 的系统设置页。

### 6.5 存储
- 钥匙串：`{"v":1,"code":"…","group_id":"…"}`，`kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly`，不进 iCloud 钥匙串。
- 配置（Application Support 下的 JSON，原子写入）：`device_id`（随机）、`device_name`、`group_id`、`known_devices`、`last_sync`（hash、时间、changeCount）、`onboarding_done`、`blocked`。没有组码，没有组指纹。
- 读不出组码时回到加入组界面并提示，绝不自动生成新码（同 v0.4.0 §5.4）。

---

## 7. Android

### 7.1 清理（M8）
- 删除 `ClipboardAccessibilityService.kt`、`AccessibilityUtil.kt`、`SyncForegroundService.kt`，清单里去掉对应的 service、`BIND_ACCESSIBILITY_SERVICE`、前台服务权限和无障碍配置 XML。
- `compileSdk` / `targetSdk` 升到 35，`minSdk` 保持 26。Compose BOM 升到当前稳定版。
- 去掉 `androidx.security:security-crypto`。

### 7.2 存储
- 组码：用 Android Keystore 生成 AES-GCM 密钥（不可导出），加密 `{"v":1,"code":"…","group_id":"…"}` 后写到 `filesDir/secret.bin`。
- 配置：`filesDir/state.json`，字段同 iOS（没有 changeCount，改存 `last_clip_timestamp`），原子写入。
- 第一次启动没有旧数据迁移（v1 不兼容，同 v0.4.0 D2）。

### 7.3 剪贴板
- Android 10 起只有输入法或**当前有焦点**的 App 能读剪贴板。所以前台同步在 Activity 拿到窗口焦点后（`onWindowFocusChanged(true)`）才开始，不在 `onResume` 里读。
- **判断变没变**：`clipboardManager.primaryClipDescription?.timestamp`（API 26+，复制时的墙钟时间）和 `LastSync` 里存的值比较。只取描述不触发 Android 12+ 的「已从剪贴板粘贴」提示；读内容（`primaryClip`）会触发，所以只在变了时才读。
- **复制时间**：同一个 `timestamp`，作为 `Local::Changed.copied_at_ms`，所以 Android 两边都变时能按时间取新的。
- **敏感**：`description.extras?.getBoolean(ClipDescription.EXTRA_IS_SENSITIVE)`（API 33+；更早的版本没有标记，按不敏感处理）。
- **读图片**：剪贴板项带 `content://` URI 且 MIME 是 `image/*` 时，用 `ContentResolver.openInputStream` 读，转 PNG。
- **写图片**：PNG 存到 `cacheDir/clips/<hash>.png`，经 `FileProvider`（不导出，`grantUriPermissions=true`）生成 URI，用 `ClipData.newUri` 写入；目录里只保留最近 3 个文件。T0 在模拟器上确认其他 App 能粘贴出来。
- 写入后记下新的描述时间戳作为 `LastSync` 的一部分。

### 7.4 网络
- `WifiManager.MulticastLock` 只在节点运行期间持有（前台），退到后台时释放。
- 不在 Wi‑Fi：`ConnectivityManager` 的网络回调里没有 `TRANSPORT_WIFI`（或 `TRANSPORT_ETHERNET`）→ 不可用（不在 Wi‑Fi）。
- 发现继续用 `mdns-sd`。

---

## 8. 桌面配合（v0.5.0）

- 版本号 0.5.0；核心升级后自动声明 `latest`。
- `set_latest` 的调用点：本机复制广播成功后；收到的内容写入剪贴板成功后。被归一化哈希防回写跳过的读回不调用（D27）。
- 设备列表、最近列表和组卡片的平台头像增加 iOS 和 Android（按设计系统）。
- （U3 选是时）读到剪贴板变化后先看敏感类型，敏感就不广播、不进最近列表，只记 debug 日志。
- 回答 `LatestRequest` 不需要读剪贴板，所以 macOS 的剪贴板权限状态不影响回答。

---

## 9. 界面实现

### 9.1 技术选择（U1）

| | A. 两套原生（建议） | B. Compose Multiplatform |
|---|---|---|
| 界面代码 | SwiftUI 和 Compose 各写一套；画面不多（主界面、胶囊、二选一卡片、加入组、组与设备、设置、引导） | 一套 |
| 同步逻辑 | 放 Rust（M3），两端只是调用 | 同样放 Rust；Kotlin 侧也可以共享编排代码 |
| 和系统的结合 | 直接用 `UIPasteboard`、`NWPathMonitor`、系统设置跳转、Keystore | iOS 部分要写 `expect/actual` 或 Swift 互操作 |
| 现有基础 | `LocalClipKit` 已经有 Swift 侧的核心封装和钥匙串；Android 已是 Compose | iOS 侧要新建 Kotlin/Native 工程，经 cinterop 调 C 头文件 |
| 构建和测试 | Xcode 工程和 Gradle 各自独立，iOS 在本机 xcodebuild、Android 在 CI | iOS 构建要经 Gradle 出 framework 再进 Xcode，本机构建链更长 |
| 估时 | 两端界面合计约 5 天 | 小样 2–3 天 + 界面约 3.5 天 + 集成风险 |

建议 A。理由：同步规则已经下沉到 Rust 核心，B 能省下的只剩界面这一层，而手机界面画面少、和系统结合的地方多；A 能直接复用现有的 Swift 封装和 Android 工程，构建链最短，风险最低。

### 9.2 如果选 B：小样的通过标准
2–3 天内，在 iPhone 模拟器上做到：① 经 cinterop 调用 `lc_node_start_v2` 并和 CLI 对端收发文本；② 主界面和胶囊按设计稿画出来，滚动和点击无明显卡顿；③ 读写 `UIPasteboard`（经 `expect/actual`）；④ `xcodebuild test` 能在本机跑通一个界面测试。任一项做不到就退回 A，已经写好的 Rust 和 Android 部分不受影响。

### 9.3 画面清单（按设计稿手机部分）
- 主界面：顶部（Logo、组与设备、设置）、连接状态（平台头像 + 「N devices connected」，或不在 Wi‑Fi 提示和按钮）、本地网络权限提示条、最近收到卡片、最近发出卡片、底部同步胶囊（§5.5 全部状态）、二选一卡片。
- 首次引导（只在 iPhone）：允许从其他 App 粘贴。
- 加入组 / 新建组、组与设备（组码、复制、设备列表、新建组、加入另一个组）、设置（设备名、关于和版本、源码链接）：按设计稿手机部分对应画面。设计稿里文件相关的卡片和状态（收到文件、大文件）不在本版本实现。
- 文案用英文，与设计稿一致；跟随系统深浅色。
- 设计稿旧版本里「手动同步按钮」方案和「替换确认」弹框已作废，不实现。

---

## 10. 测试

### 10.1 自动化（每个任务都要跑）
- Rust：`cargo test`（新增 `sync::decide` 表格测试、`LatestRequest/Reply` 往返、LatestStore 的 16 MiB 规则、`wait_for_peers` 超时、暂停时回答空）；`cargo build --target aarch64-apple-ios-sim -p localclip-ffi`（在 macOS runner 上确认 iOS 目标能编译，含 `dnssd` 后端）。
- CLI 回环：两个 CLI，一个设置内容，另一个 `@latest` 取到同样内容和合理的 `age_ms`。
- 桌面：v0.4.0 的全部检查照跑；新增 `set_latest` 调用点和「读回不更新」的单测。

### 10.2 手机自动化
**Android（GitHub Actions，`ubuntu-latest`）**：
- 单元测试（`./gradlew testDebugUnitTest`）：控制器、存储（Keystore 用 Robolectric 或替身）、胶囊状态映射。
- 模拟器测试（`reactivecircus/android-emulator-runner`，x86_64、API 34）：App 的测试构建带 `test-support` 版的 `liblocalclip_jni.so`（CI 现编，不提交），通过 `--peer 10.0.2.2:<port>` 直连宿主机上的 CLI 对端（模拟器的组播出不去）。剪贴板用注入的假实现。覆盖：加入组、前台同步的各个分支（收、发、敏感跳过、两边都变按时间）、不回发、v1 CLI 不配对。
- 出 APK 作为 artifact（14 天）。

**iOS（本机 xcodebuild + 模拟器）**：
- `xcodebuild test -scheme LocalClipiOS -destination 'platform=iOS Simulator,name=<机型>'`：单元测试（控制器、存储、胶囊映射、只收不发推断）和少量界面测试。剪贴板一律用注入的假实现（通过启动参数切换），不碰模拟器的真实剪贴板。
- 不打开 Simulator.app（避免它和开发机同步剪贴板、避免占用前台）；测试跑完执行 `xcrun simctl shutdown <udid>`。
- 和 CLI 对端互通：模拟器使用开发机的网络栈，CLI 在本机回环上监听，测试通过 `dns_sd` 发现它；如果不稳定，再给 iOS 测试构建加 `test-support` 版的 xcframework（只在本机生成，不提交）用直连。
- 不在 CI 上跑 iOS 模拟器测试，只在 CI 上编译 iOS 目标（§10.1）。

### 10.3 手动测试清单（真机，最后统一做）
T12 时整理成勾选表，每项写清操作和通过标准：
- iPhone：TestFlight（或开发证书）安装；首次本地网络权限弹框、拒绝后的提示和恢复；「允许粘贴」询问 / 拒绝 / 允许三种设置下的行为；`changeCount` 没变时不弹框；查剪贴板类型不弹框；用密码管理器复制后显示已跳过敏感内容；两边都变时的二选一；不在 Wi‑Fi 时的提示；重启手机后回到原组。
- Android：APK 安装；不申请无障碍权限、没有常驻通知；Android 12+ 读剪贴板时的系统提示只在剪贴板变了时出现；密码管理器复制后跳过；图片写入后能在其他 App 里粘贴；两边都变按时间取新；退到后台后不再联网；重启手机后回到原组。
- 四个平台一起：Mac、Windows、iPhone、Android 在同一 Wi‑Fi 加入同一组，文字和图片两两互传；手机打开 App 能拉到电脑刚复制的内容；手机上复制后打开 App，电脑能直接粘贴；设计稿截图对比（手机各状态）。

---

## 11. 分步任务

每一步做完都要能单独验证。估时按一个开发者连续开发的天数。

| # | 任务 | 验证 | 估时 |
|---|---|---|---|
| T0 | 探针：① Rust 经 `dns_sd` 在 iOS 模拟器上注册和发现，拿到 CLI 对端；② 模拟器上查 `UIPasteboard.types` 和 `changeCount` 不弹框；③ Android CI 模拟器 + 宿主 CLI 经 `10.0.2.2` 直连跑通；④ Android 模拟器上 `FileProvider` 图片写入剪贴板后能被读出 | 结果写进 `docs/v0.5.0/test-record.md`；影响 M7 的结论回写本文 | 1.5 |
| T1 | 核心：`LatestRequest/Reply`、capability、LatestStore、`request_latest`、`wait_for_peers`、暂停时回答空 | §10.1 的 Rust 测试；CLI 回环 | 1.5 |
| T2 | 核心：`sync::decide` 和表格单测 | 全部组合覆盖 | 1 |
| T3 | 核心：`DiscoveryBackend` 抽象、iOS `dnssd` 后端、`DiscoveryDenied` | 其他平台行为不变（两节点 e2e 照过）；iOS 目标编译；T0 的模拟器验证复跑 | 1.5 |
| T4 | FFI、JNI、embed JSON、CLI（§4.5、§4.6） | 头文件只加不改；CLI `@latest` 回环 | 1 |
| T5 | 桌面 v0.5.0（§8）；U3 选是时加敏感跳过 | 桌面全部测试；CLI 对桌面 `@latest` | 1 |
| T6 | Android：清理、存储、生命周期、剪贴板实现、前台同步编排 | 单元测试；模拟器测试 | 2 |
| T7 | Android 界面（按设计稿） | 模拟器界面测试；截图进手动清单 | 2.5 |
| T8 | iOS：存储、生命周期、剪贴板实现、只收不发推断、网络和权限状态、前台同步编排 | 本机模拟器单元测试 | 2 |
| T9 | iOS 界面和首次引导（按设计稿） | 本机模拟器界面测试 | 2.5 |
| T10 | CI：Android 任务（单测、模拟器、APK）、macOS 任务加 iOS 目标编译；本机 iOS 测试脚本（含 `simctl shutdown`） | CI 全绿；脚本跑完没有留下运行中的模拟器 | 1 |
| T11 | 打包：APK；iPhone 归档上传 TestFlight（U4） | APK artifact；TestFlight 构建（或开发证书包） | 1 |
| T12 | 文档同步（§12）；重新生成 xcframework 和 jniLibs 并提交；整理手动测试清单 | 文档和代码一致；清单交付 | 1 |

合计约 **19.5 天**（按 U1 选 A）。T1–T5 只涉及 Rust 和桌面，不依赖 U1，可以先开工；T6–T9 等 U1 定了再开始。

---

## 12. 文档同步（本分支内完成，T12）

| 文件 | 改什么 |
|---|---|
| `03-platform-constraints.md` | Android：10+ 只有输入法或焦点 App 能读剪贴板，12+ 读内容有系统提示，13+ 的敏感标记；去掉「无障碍服务能后台读剪贴板」的说法。iOS：「允许粘贴」的三种设置、`changeCount` 和类型检查不弹框、本地网络权限、组播权限和为什么走 `dns_sd` |
| `04-tech-stack.md` | 手机端：iOS SwiftUI、Android Compose（按 U1 结果写）；去掉 `security-crypto`；iOS 发现走 `dns_sd` |
| `05-architecture.md` | 前台同步流程、LatestStore、`sync::decide`、发现后端抽象 |
| `06-protocol-spec.md` | `LatestRequest` / `LatestReply` 正式定义（§3） |
| `07-directory-structure.md` | Android 删掉的文件；`discovery/` 拆分 |
| `08-risks.md` | 见 §13 |
| `phases/phase-3-android.md`、`phase-4-ios.md` | 文件开头说明已被 v0.5.0 取代；Android 的无障碍和前台服务技术债已随 v0.5.0 解决 |
| `README.md` | 平台表、手机的安装方式 |

**AGENTS.md 里和本方案冲突的地方**（项目规则文件，本方案不改，列出来等确认后再处理）：
- 「各端技术框架」表：Android 行的剪贴板入口写的是 AccessibilityService、加密存储写的是 EncryptedSharedPreferences；iOS 行的剪贴板入口。
- 「进度概览」里关于 Android 前台服务的技术债说明（v0.5.0 解决）。
- 如果 U2 改用 UniFFI，「关键技术决策」里 FFI 一行。

---

## 13. 风险

| 风险 | 影响 | 缓解 |
|---|---|---|
| iOS 的「允许粘贴」设成「询问」时，每次手机剪贴板变了都弹框 | 体验差 | 首次引导说明并提供设置入口（§6.3）；只在 `changeCount` 变了时才读 |
| iOS 没有查询粘贴权限的接口，只能从读结果推断 | 误判只收不发 | 推断只在「有内容但读出空」时成立；每次会话重新判断 |
| 苹果以后把 `types` 查询也纳入弹框 | 敏感判断会触发弹框 | 敏感判断和读内容放在同一时刻执行（变了才查），最多多一次弹框；真机清单里每个系统大版本复测 |
| `dns_sd` 在 Rust 里接入的工作量超出预期 | T3 延期 | T0 先做探针；退路见 §4.4 |
| 手机没有转发，推送时没连上的设备收不到 | 有设备漏收 | 等设备到齐（M12）；胶囊显示实际发出的设备数 |
| Android 后续版本加入本地网络权限 | 发现失败 | targetSdk 35 不受影响；升级 targetSdk 时跟进 |
| Android 12+ 读剪贴板的系统提示 | 每次本机有新复制、打开 App 时出现一次 | 只在描述时间戳变了时才读；在 03 文档里说明这是系统行为 |
| TestFlight 账号条件不满足（U4） | iPhone 发布方式变化 | 先用开发证书装真机 |
| 混用 v0.4.0 桌面 | 拉不到那台桌面之前的内容 | §3.5；桌面一起升级到 v0.5.0 |

---

## 14. 复核记录

（复核后填写。）
