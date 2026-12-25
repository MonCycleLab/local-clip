# LocalClip v0.5.0 测试记录

> 方案见 [plan.md](plan.md)，验收标准见 [prd.md](prd.md)。本文件按任务顺序追加，只记录实际跑过的命令和实际看到的现象。

## T0 探针

全部在 iOS 模拟器、本机和 GitHub Actions 上完成，没有用真机（M16）。探针代码在 `scripts/probes/`，是一次性的：T3（iOS 发现后端）和 T10（CI 的正式 Android 任务）落地后可以删除。

### 环境

| 项 | 值 |
|---|---|
| 本机 | macOS 27.3，arm64；Xcode 27.3（27C47）；rustc 1.100.1；xcodegen 2.49.1 |
| iOS 模拟器 | 为探针新建的 iPhone 模拟器设备，iOS 26.2 运行时；只用 `xcrun simctl boot` 启动，不打开 Simulator.app（模拟器剪贴板不和本机同步），用完 `simctl shutdown` |
| Rust iOS 目标 | `aarch64-apple-ios-sim`（`rustup target add`） |
| CI | `ubuntu-latest`，`reactivecircus/android-emulator-runner@v2`，API 34、x86_64、`google_apis` 镜像；NDK 用 runner 自带的 `ANDROID_NDK_LATEST_HOME`；Gradle 8.9、AGP 8.5.2、Kotlin 2.0.20、JDK 17 |

### ① iOS：Rust 经 `dns_sd` 注册和发现（M7）

**探针**：`scripts/probes/ios-dnssd`，独立的 Rust 小程序（不在 `core` 工作区里），手写 `dns_sd.h` 的声明，依赖 `localclip-core`（`test-support`）。流程：

1. 启动真实的核心节点（关掉核心自带的 `mdns-sd`）。
2. `DNSServiceRegister` 注册 `_localclip._tcp`，端口是节点的监听端口，TXT 和 `mdns-sd` 后端一样（`did`、`name`、`gfp`、`v`、`os`）。
3. `DNSServiceBrowse` 浏览，找到本次启动的宿主 CLI 实例后 `DNSServiceResolve` 取端口和 TXT，按 `gfp` 判断同组，再 `DNSServiceGetAddrInfo` 取 IPv4。
4. 把地址交给核心（`add_static_peer`），握手后双向各同步一条文本。

所有 `DNSServiceRef` 的 socket 用 `poll` 轮询，`DNSServiceProcessResult` 处理回调。输出只有 `PROBE` 行，不打印地址、主机名、组码和组指纹。

**命令**：

```bash
scripts/probes/run_ios_dnssd_probe.sh host          # 探针作为 macOS 进程跑（先在本机调通）
scripts/probes/run_ios_dnssd_probe.sh sim <UDID>    # 探针用 xcrun simctl spawn 跑在模拟器里
```

脚本在本机起一个 `localclip serve`（`mdns-sd`），等它看到探针上线后往它的 stdin 写一行，再检查两边是否都收到。`vtool -show-build` 确认模拟器版探针是 `platform IOSSIMULATOR`。

**结果**（模拟器，连跑 4 次全部通过；`host` 模式同样通过）：

```
PROBE node_start ok
PROBE browse_iface loopback
PROBE browse_found a _localclip._tcp instance
PROBE resolve ok txt_keys=["did", "gfp", "name", "os", "v"] v=2 os=cli same_group=true
PROBE resolve ok txt_keys=["did", "gfp", "name", "os", "v"] v=2 os=cli same_group=true
PROBE addrinfo ok ipv4
PROBE register ok
PROBE peer_online ok
PROBE send ok
PROBE receive ok
PROBE result PASS
HOST receive_from_probe ok
HOST mdns_sd_sees_probe_registration yes
RESULT PASS (sim)
```

- 模拟器里经系统 mDNSResponder 能注册、浏览、解析、取地址，拿到的是宿主机上 `mdns-sd` 广告的 CLI；反过来 CLI 的 `mdns-sd` 也看到了探针经 `dns_sd` 的注册（`discovery: peer found … ios-probe-…`）。两种实现能互相发现。
- 解析结果的 TXT 键齐全，`v=2`，同组判断正确；核心用拿到的地址握手，两个方向的文本都收到了。
- **踩到的坑**：浏览结果先从回环接口（接口号 1）报上来。解析时沿用这个接口号仍能成功，但 `DNSServiceGetAddrInfo` 沿用它会一直等不到地址（把探针改回沿用接口号后在本机复现：`resolve ok` 之后 `discover FAIL timeout`）。解析和取地址都改用接口号 0（任意接口）后通过。已写进 plan §4.6。
- **结论**：M7 成立，T3 按 `dns_sd` 后端做。
- **模拟器覆盖不到的**：模拟器用的是本机的 mDNSResponder，不受 iOS 本地网络权限约束（没有权限弹框，也不会出现 `kDNSServiceErr_PolicyDenied`），也没有真机的 Wi‑Fi 接口。权限的三种状态、`NSBonjourServices` 声明是否生效、真机之间的发现，仍按 plan §10.3 进手动测试清单。

### ② iOS：查剪贴板元数据弹不弹「允许粘贴」（§6.2）

**探针**：`scripts/probes/ios-pasteboard`，XcodeGen 生成的小 App（`com.localclip.probe.paste`）加 UI 测试。UI 测试的 runner 是另一个 App，它往剪贴板放一条带 `org.nspasteboard.ConcealedType` 的文本，对被测 App 来说就是「从其他 App 复制」。

- `testMetadataQueriesDoNotPrompt`：被测 App 启动后只读 `changeCount`、`types`、`hasStrings`、`hasImages`，测试在 4 秒内找「Allow Paste / Don't Allow Paste」按钮（被测 App 和 SpringBoard 里都找）。
- `testReadingStringPrompts`（对照）：被测 App 在后台线程读 `string`，应当弹框；点「Allow Paste」后应读到原文。

**命令**：`scripts/probes/run_ios_pasteboard_probe.sh <UDID>`（工程生成到临时目录，不进仓库）。

**结果**（两个用例都通过）：

```
PROBE meta_result meta changeCount=1 hasStrings=true hasImages=false concealed=true transient=false
PROBE meta_prompt none
PROBE read_prompt shown
PROBE read_after_allow read=t0-probe-text
```

- 只查 `changeCount`、`types`、`hasStrings`、`hasImages` 不弹框；读 `string` 弹框（对照成立，说明这个检测方法能看到弹框）。
- 不读内容就能从 `types` 看到 `org.nspasteboard.ConcealedType`，§6.2 的敏感判断可行。
- 模拟器的「从其他 App 粘贴」是默认的「询问」。真机上「拒绝 / 允许」两种设置、`UIPasteControl`、各系统大版本复测仍进手动测试清单。

### ③ Android：CI 模拟器经 `10.0.2.2` 直连宿主 CLI（§10.2）

**探针**：`scripts/probes/run_android_probes.sh` 的前半段。宿主机跑普通 CLI，固定监听端口；`test-support` 版 CLI 交叉编译到 `x86_64-linux-android`，`adb push` 到模拟器后用 `adb shell` 运行，`--peer 10.0.2.2:<端口>` 直连宿主（模拟器的组播出不去）。双方上线后各发一条文本。

**结果**（CI run 51694230226、51695238082 的 `android-probe` 任务）：

```
PROBE emulator_api 34
PROBE alias_peer_online ok
PROBE alias_host_to_emu ok
PROBE alias_emu_to_host ok
```

- 模拟器经 `10.0.2.2` 连宿主机回环上的节点，握手、双向收发都正常。§10.2 的测试方式可行。
- 这里跑的是 `adb shell` 下的 CLI 进程，不是 App 进程里的 `liblocalclip_jni.so`；网络路径相同（App 只多一个 `INTERNET` 权限）。App 里经 `nativeAddTestPeer` 直连在 T4 加了测试入口后，由 T6 / T10 的模拟器测试覆盖。

### ④ Android：`FileProvider` 图片写入剪贴板后被另一个 App 读出（§7.3）

**探针**：`scripts/probes/android-clip`，两个 App：

- 写入方 `com.localclip.probe.writer`：`FileProvider` 不导出、`grantUriPermissions=true`，路径 `cache-path clips/`，和 §7.3 一致。它的 instrumentation 测试把 64×48 的 PNG（左红右蓝）写到 `cacheDir/clips/`，用 `ClipData.newUri` 放进剪贴板。
- 读取方 `com.localclip.probe.reader`（另一个 UID）：先 `am force-stop` 写入方，然后读取方的测试打开一个空 Activity，等到窗口焦点后读 `primaryClip`，按 URI 打开输入流并解码，核对尺寸和两侧像素颜色。

**结果**（CI run 51695238082 的 `android-probe` 任务，`RESULT PASS`）：

```
PROBE writer_instrumentation ok
PROBE reader_instrumentation ok
PROBE writer_set_clip ok mime=image/png bytes=211
PROBE writer_description_without_focus null
PROBE reader_description mime=image/png timestamp_set=true
PROBE reader_decoded ok 64x48
```

- 另一个 App 在写入方进程已停止的情况下也能读出并解码（系统按需拉起写入方的 provider）。MIME 是 `image/png`，描述里的时间戳有值（M4 用它判断变没变）。
- **额外发现**：写入方的 instrumentation 进程没有获得焦点的窗口，`setPrimaryClip` 之后立刻读 `primaryClipDescription` 得到 `null`（第一次运行 51694230226 里把它当断言，失败；第二次改成只记录，结果 `null`）。也就是说 Android 10+ 上**取描述也要求焦点**，不只是读内容。plan 已规定前台同步在拿到焦点后才开始，§7.3 补了一句说明。

### CI 改动

- `ci.yml` 的 push 触发加上 `0.5.0` 分支（原来只有 `0.4.0`，本分支的推送不跑 CI）。
- 新增 `android-probe` 任务（③ ④）。T10 做正式的 Android 任务时替换它。
- 私有地址检查放行 `10.0.2.2`（只放行这一个地址）：它是 Android 模拟器里宿主机的固定别名，plan §10.2 和测试脚本都要写它。不放行的话，本分支已有的 plan.md 就过不了这项检查。

## T1 核心：取最新一条、前台拉取、发送结果、dial_all

### 实现要点

- `protocol.rs`：`LatestRequest` / `LatestReply` / `LatestFetch` / `LatestContent`（字段按 plan §3.1）；`ClipUpdate` 增加可选的 `sensitive`、`source_instance`（默认值不序列化，v0.4.0 收到的还是旧格式）；Hello 声明 `["latest", "sensitive"]`。
- `latest.rs`（新）：`LatestEntry`（原始来源、实例、序号、哈希、复制时刻；16 MiB 以内留内容，超过只留元数据，桌面 `HostRead`、手机不可拉取），以及 `AppliedMeta`、`LatestCandidate`、`PullResult`、`FetchResult`、`SendReport`。
- `node.rs`：`set_latest_local` / `set_latest_applied` / `invalidate_latest` / `answer_latest_read`；`foreground_pull`（单一截止时间，对端一上线就发请求，已知设备都回复或到截止时间结束）；`fetch_latest`；`broadcast_text_v2` / `broadcast_image_v2`（等最多 2 秒，按会话统计 `written` / `queued_only` / `failed` / `skipped_no_cap`；敏感内容只发给声明了 `sensitive` 的对端，不进当前这一条）；`dial_all`；`NodeEvent::ClipReceived` 增加 `source_instance`、`sensitive`，新增 `NodeEvent::LatestReadRequested`。
- 本机复制的「当前这一条」和它的广播共用一个序号，不论宿主先记录还是先发送。
- 收发回答的配对：回答必须来自发请求的那台设备、`req_id` 匹配、类型对得上，否则丢弃；会话断开时等待它的请求立即结束。
- CLI：stdin 每行同时作为本机复制（`set_latest_local`）；新增 `@latest`、`@sensitive <文本>`。新增 `scripts/smoke_latest.sh`，CI 的 core 任务里跑。
- 其他调用方（FFI、JNI、桌面、探针）只补了 `dial_all: false` 和新事件的空分支，行为不变。

### 命令与结果（本机）

| 命令 | 结果 |
|---|---|
| `cd core && cargo test --workspace` | 60 passed（其中 T1 新增 22 个：`node` 18、`protocol` 2、`latest` 2） |
| `cd core && cargo test --test two_node -- --ignored` | 1 passed |
| `cd core && cargo build --target aarch64-apple-ios-sim -p localclip-ffi` | 通过 |
| `cd desktop/src-tauri && cargo test` | 57 passed, 6 ignored |
| `scripts/smoke_latest.sh`（mDNS 和 `LOCALCLIP_SMOKE_LOOPBACK=1` 各一次） | PASS：B 拉到 A 的内容，`age_ms` 约 2020（复制后约 2 秒拉取）；反向同样；暂停的节点回答空 |
| `scripts/smoke_two_processes.sh`、`scripts/smoke_reconnect_kick.sh` | PASS |

原有测试 `unknown_messages_do_not_break_the_session` 原来用 `LatestRequest` 当「未知消息」，现在它是已知类型，改用 `FileOffer`。

## T2 核心：`sync::decide`

- 实现在 `core/localclip-core/src/sync.rs`，纯函数，输入输出都能序列化成 JSON（T4 接到 FFI / JNI）。
- 按 PM 结论加了规则 0：`online_peers = 0` 时一律 `NoPeers`，在规则 5 之前判断（PRD 验收 9）。plan §4.5 同一提交更新。
- 和原来 §4.5 写法的差别（都已写进 plan）：
  - `remote` 改成全部拉取候选 `Vec<RemoteCandidate>`，`live` 也是 `RemoteCandidate`（带 `from`、哈希和复制时间），规则 1 的「取最新」在 `decide` 里做；`ApplyRemote` / `AskUser` 带选中的候选，宿主知道向谁取。
  - `UpToDate` 带 `adopt`：两边都变且内容相同时，把远端版本记为已应用，下次不会再把同样的内容写一遍。
  - 规则 2 不再比较「本机当前内容的哈希」：手机没读内容时不知道这个哈希，配置里也不存（§6.5）。内容相同只在两边都变时由规则 8 判断。
  - 规则 9 的「标记变过」同时排除 `joined_marker`（和规则 4 一致）。
  - Android 复制时间的可信判断（≤ 现在 + 5 秒）在 `decide` 里做。

| 命令 | 结果 |
|---|---|
| `cd core && cargo test -p localclip-core --lib sync` | 3 passed：表格 38 个用例；穷举组合检查性质（超过一万种组合）；JSON 形状 |
| `cd core && cargo test --workspace` | 63 passed |
| 变异检查：去掉入组标记判断、去掉敏感跳过 | 两次都有测试失败（表格和穷举都报），恢复后全部通过 |

## T3 核心：发现后端抽象、iOS `dns_sd` 后端、外部发现退路

- `discovery.rs` 拆成 `discovery/mod.rs`（trait、TXT、共用的 `classify`）、`discovery/mdns.rs`（原实现）和 `discovery/dnssd.rs`（iOS 内置后端，macOS 上也编译以便跑单测）。细节见 plan §4.6。
- 外部发现：`NodeConfig.discovery = external` 时核心不跑发现，宿主经 `Node::external_peer_found` / `external_peer_lost` 交结果；Swift 侧 `ExternalDiscovery.swift` 默认不编译（`LOCALCLIP_EXTERNAL_DISCOVERY`）。C 入口随 T4 一起加。
- 新事件 `NodeEvent::DiscoveryDenied`（`kDNSServiceErr_PolicyDenied`），事件 JSON 为 `{"type":"discovery_denied"}`；CLI 打印，桌面忽略。

| 命令 | 结果 |
|---|---|
| `cd core && cargo test --workspace` | 71 passed（新增：`classify` 表格、TXT 往返、`dns_sd` 跟踪器三组假回调序列、TXT 字节往返、两个 `dns_sd` 后端经本机 mDNSResponder 互相发现并在停机后报 `Lost`、外部发现的筛选和拨号） |
| `cd core && cargo test --test two_node -- --ignored` | 1 passed |
| `cd desktop/src-tauri && cargo test` | 57 passed, 6 ignored |
| `cargo build --target aarch64-apple-ios-sim -p localclip-ffi`、`--target aarch64-apple-ios` | 都通过 |
| `swiftc -typecheck -D LOCALCLIP_EXTERNAL_DISCOVERY`（iOS 17 模拟器、macOS 13） | 都通过 |
| `scripts/smoke_two_processes.sh`、`smoke_reconnect_kick.sh`、`smoke_latest.sh` | 都 PASS |
| `scripts/probes/run_ios_dnssd_probe.sh core <UDID>`（新建的 iOS 27.3 模拟器；探针用核心的内置发现，即 `dns_sd` 后端，对端是宿主机上 `mdns-sd` 的 CLI） | 连跑 3 次都 PASS：自己发现并连上、双向各同步一条文本，CLI 也看到了探针的注册 |
| `scripts/probes/run_ios_dnssd_probe.sh sim <UDID>`（T0 原模式回归） | PASS |

模拟器用完已关闭并删除。真机上的本地网络权限弹窗、拒绝后的 `DiscoveryDenied`、切到外部发现，仍在 manual-test-checklist 里统一验证。

## 必修：日志不打组码和组指纹

- 问题：Android `LocalClipController.kt` 在启动完成时用 `Log.i` 把组码打进 logcat，违反 docs/06-protocol-spec.md「组码和 `gfp` 不写日志」。已删掉组码，只留设备名和 id。
- 新增检查 `scripts/check_no_secret_logs.sh`：扫描所有 Kotlin（`Log.*` / `println` / `Timber`）、Swift（`print` / `NSLog` / `os_log` / `Logger`）和 Rust `tracing` 宏，单行里出现组码、组指纹、`gfp`、PSK 类变量的插值就失败。`--self-test` 用 8 条已知违规行和 3 条正常行验证规则本身。CI 的 `no-personal-paths` job 里两步都跑，所以 Android 和 iOS 将来的 Compose / SwiftUI 重写也在检查范围内。
- 顺带把 `dnssd.rs` 里名为 `code` 的错误码日志字段改成 `err`，避免和规则冲突（它是 `dns_sd` 错误码，不是组码）。
- iOS / macOS：所有 Swift 日志调用都看过，只有 `AppState.swift` 打启动失败的错误和探针的 `PROBE` 行，都不含组码。Rust 核心、桌面没有日志带组码或指纹；`NodeConfig` 有 `Debug`，但没有地方把它打进日志。

| 命令 | 结果 |
|---|---|
| `scripts/check_no_secret_logs.sh`（修复前） | 失败，指出 `LocalClipController.kt:109` |
| `scripts/check_no_secret_logs.sh --self-test` | 8/8 条违规行被抓到，0 误报 |
| `scripts/check_no_secret_logs.sh`（修复后） | PASS |

## T4 FFI、JNI、事件 JSON

- C ABI 按 plan §4.7 新增函数，外加外部发现的 `lc_node_external_peer_found` / `_lost` 和 `lc_node_advertisement`（§4.7 同步补上）；头文件只加不改（`git diff` 只有新增行）。逻辑在 `embed::Bridge`，C ABI 和 JNI 共用。
- `lc_node_add_test_peer` / `nativeAddTestPeer` 只在两个桥接 crate 的 `test-support` feature 下编译。
- 事件 JSON：`clip_received_*` 新增 `source_instance`、`sensitive`；`discovery_denied`、`latest_read_requested` 在 T1 / T3 已加。
- Kotlin `NativeBridge` 只加 `external` 声明，调用方留给 Android 界面任务。
- CLI `@latest` 在 T1 已有，`smoke_latest.sh` 是它的回环检查。

| 命令 | 结果 |
|---|---|
| `cd core && cargo test -p localclip-ffi --features test-support` | 4 passed：配置和输入出错的返回；`lc_sync_decide`；两个节点只用 `lc_*` 函数经回环完成拉取、取内容、按元数据应用（含转发后保留原来源）、文字和图片广播、敏感发送、清空当前内容、广告信息；外部发现经 C ABI 上线 |
| `scripts/check_ffi_exports.sh` | PASS：头文件能编译，声明和导出一一对应，发布版没有测试钩子 |
| 变异检查：头文件删掉 `lc_node_advertisement` 的声明 | 脚本报 `exported but not declared: lc_node_advertisement`，恢复后通过 |
| `cd core && cargo test --workspace` | 71 passed |
| `cd core && cargo test --test two_node -- --ignored` | 1 passed |
| `cd desktop/src-tauri && cargo test` | 57 passed, 6 ignored |
| `cargo build --target aarch64-apple-ios(-sim) -p localclip-ffi`、`cargo build -p localclip-jni --features test-support` | 都通过 |

### 预编译产物（T4 接口定下后第一次生成）

- xcframework：本机 `scripts/build_rust_apple.sh`。jniLibs：本机没有 NDK，由 CI 新增的 `android-libs` job 用 runner 自带的 NDK 跑 `scripts/build_android_libs.sh`，下载它的 `jniLibs` 产物提交（run 51707715154）。
- 两个构建脚本加了 `--remap-path-prefix`（cargo 目录 → `/cargo`，仓库目录 → `/localclip`）：之前提交的二进制里带着构建机的家目录路径（panic 位置字符串），公开仓库里不应出现。新产物里找不到 macOS 或 Linux 家目录开头的路径。
- xcframework 的两个通用切片（macOS、iOS 模拟器）各约 58 MB，GitHub 提示超过建议的 50 MB（硬上限 100 MB）。

| 检查 | 结果 |
|---|---|
| xcframework 三个切片 `nm -gU` | 都导出 25 个 `lc_*` 函数，没有 `lc_node_add_test_peer`；没有家目录路径 |
| C 程序直接链接 macOS 切片，调 `lc_sync_decide`、`lc_node_start_v2`、`lc_node_advertisement`、`lc_node_foreground_pull` | 输出正确，`C_LINK_OK` |
| `xcodebuild -scheme LocalClipiOS -destination 'generic/platform=iOS Simulator' build`、`-scheme LocalClipMac build` | 都 BUILD SUCCEEDED |
| CI `android-libs`：三个 ABI 的 `.so` 用 `llvm-nm -D` 检查 | 10 个 v0.5.0 JNI 函数都在，没有 `nativeAddTestPeer` |
| 下载的 `.so` 里的家目录路径（macOS 和 Linux 两种前缀） | 0 处 |

## T5 桌面 v0.5.0

- 版本号 0.5.0（`package.json`、`package-lock.json`、`tauri.conf.json`、`Cargo.toml`）。README 里带版本号的产物名留到 T12 文档同步时改。
- 「当前这一条」、敏感跳过、敏感写入、大图读取的实现见 plan §8「实现（T5）」。平台头像新增 iOS（手机外形，用设计系统里已有的 `--platform-ios` 颜色）。
- 没有在本机启动桌面 App 和 CLI 对测：这台开发机上已有桌面 App 的组和钥匙串条目，调试启动会改写它们。改为进程内端到端测试（真实的核心节点，由桌面的 `Current` 驱动；另一个节点扮演手机，经回环直连），覆盖小文本内联取回和超过 16 MiB 的图片经剪贴板读取取回。真机上 CLI / 手机对桌面的拉取放进手动测试清单。
- 大图读取最初在 debug 构建里要 2.6 秒，超过核心的 2 秒上限被判「无法提供」：重新编码改用快速压缩、归一化哈希改成分块计算、dev / test 构建对图片和 SHA-256 依赖开最高优化后降到约 0.5 秒。

| 命令 | 结果 |
|---|---|
| `cd desktop/src-tauri && cargo test` | 64 passed, 7 ignored（新增：`current` 的记录、敏感不记录、读取只答同一条、重置；`classify_local` 的读回、敏感不读；分块哈希和逐像素一致；手机拉取桌面的端到端测试） |
| `cargo test -- --ignored clipboard_sensitive --test-threads=1`（本机真实剪贴板，短时，结束后恢复原内容） | 1 passed：带敏感标记写入后被识别为敏感、不读内容；普通写入不算敏感 |
| `cd desktop && npm run check && npm test` | 0 errors（1 条已有的 tsconfig 警告）；8 passed |
| `cargo build --release` | 通过；`cargo tree -e features,no-dev` 里没有 `test-support`（带 dev 依赖时有 1 处，检查有效） |
| Windows 敏感标记代码：同样依赖的独立 crate 对 `x86_64-pc-windows-msvc` 做 `cargo check` | 通过；Windows 上的编译和真实剪贴板测试由 CI 的 desktop (windows-latest) 跑 |

## T6 Android：清理、存储、生命周期、剪贴板、前台同步

- 实现见 plan §7.5。删掉无障碍服务、前台服务、`security-crypto` 和对应的清单项；清单只剩网络和组播权限、`MainActivity`、`FileProvider`。界面是能用的最小版本，按设计稿的界面在 T7。
- 本机没有 Android 工具链，编译和全部测试在 CI 的 `android` job 上跑（Gradle 8.9、JDK 17、x86_64 API 34 模拟器）。
- 单元测试（JVM，`testDebugUnitTest`）：`SyncEngine` 的各个分支（收、发、发出 0 台不推进、敏感跳过和点发送、复核失败重来、`gone` 重来、太大和无法提供、二选一两种选法、拉取中的实时消息作候选和未选中只记录、空闲时的实时消息、自己写入不回发、不在 Wi‑Fi、失去焦点放弃、本机来源候选去掉）；`StateStore` 的往返、原子写入和字段；桥接 JSON 的解析。
- 模拟器测试：App 的测试构建带 CI 现编的 `test-support` 版 JNI 库。`ForegroundSyncTest` 用真实核心，对端是同进程里的第二个节点，经 `nativeAddTestPeer` 直连；剪贴板用假实现。覆盖：收、发且对端能拉到手机这条、敏感跳过和发送（对端不能当最新拉到）、入组前内容不发、不回发、两边都变按时间、2 秒内让用户选、空闲时的实时消息。手机 id 排在对端之后，靠 `dial_all` 在截止时间内连上。`CliPeerTest` 经 `10.0.2.2` 连宿主机 CLI：拉到 CLI 当前的内容，再发一条，脚本检查 CLI 收到。`SecretStoreTest` 用真实 Keystore：往返、密文里没有组码、改坏后读为「读不出」、删除。
- v1 CLI 不配对由 core job 的 `smoke_v1_incompatible.sh` 覆盖；拉取进行中收到实时消息由单元测试覆盖（模拟器上很难稳定地卡在拉取中途）。
- 发布构建检查：发布 APK 里的 `.so`（提交的 jniLibs）用 `llvm-nm -D` 确认没有 `nativeAddTestPeer`。debug 和发布 APK 作为 artifact `android-apks` 保留 14 天。
- 第一次 CI：编译和单元测试通过，模拟器 9 个测试里 8 个通过，CLI 检查通过。失败的是「手机更新」那一半：测试把手机的复制时间设在未来，核心按设计不信任未来的时间而让用户选。测试改成让对端那条变旧。

## 必修：日志不打剪贴板内容

- `scripts/check_no_secret_logs.sh` 扩到剪贴板内容：Kotlin、Swift、Rust 的日志调用里插值了名为 text、data、png、bytes（Rust 里 `bytes` 通常是字节数，不算）、rgba、item、payload、clip、content、json、image 等变量就失败；`.length`、`.size`、`.len()`、`.count` 这类长度和计数可以打。字段名本身（`bytes = data.len()`）不算，看它的值。`--self-test` 新增 10 条违规行和 7 条正常行。
- Android：旧 `LocalClipController.kt` 的两处（打出事件 JSON 的 `bad event json`、打出剪贴板项的 `item=`）随 T6 重写删除。用新规则扫旧文件能抓到这两行。新代码只打异常类名和状态。
- Rust 核心和桌面：新规则扫描通过；多行的日志调用另外逐个看过（核心只有 `node starting` 一处，不含内容）；没有日志用 `{:?}` / `?` 打事件、消息或内容。桌面打的是字节数和耗时。
- iOS / macOS：Swift 里只有 `AppState.swift` 打启动失败的错误，以及探针的 `PROBE` 行（探针自己写入的固定测试字符串），都不含用户的剪贴板内容。
- 调试 CLI `localclip` 把收到的内容打到标准输出（`[clip from …] …`），这是它作为调试工具的用途，不是日志，不在规则范围内。

| 命令 | 结果 |
|---|---|
| `scripts/check_no_secret_logs.sh --self-test` | 组码 8/8 抓到、0 误报；剪贴板内容 10/10 抓到、0 误报 |
| 新规则扫 T5 提交里的 `LocalClipController.kt` | 抓到第 271、320 行 |
| `scripts/check_no_secret_logs.sh` | PASS |

## T5 补充：Windows 上的端到端测试

- CI 的 desktop (windows-latest) 上 `phone_pulls_and_fetches_the_desktop_clip` 失败：桌面 0.84 秒就答了读取，但手机端 10 秒内没取到 17 MiB 的帧（debug 构建里帧加解密和 JSON 太慢）。dev / test 构建对 `chacha20poly1305`、`chacha20`、`poly1305`、`base64`、`serde_json` 也开最高优化，测试的取回时限放到 30 秒（只是测试；核心的 2 秒读取上限不变）。本机 `cargo test --lib`：64 passed, 7 ignored。

## T7 Android 界面

- 实现见 plan §9.3。本机没有 Android 工具链，编译和测试在 CI 的 `android` job 上跑。
- 模拟器界面测试 `AppScreenTest`（13 个）：页面用固定的 `AppUi` / `SyncUi` 和记录操作的假 `AppActions` 驱动，不起节点、不碰剪贴板。覆盖：首次启动输完第 6 位就加入、新建组、组码读不出的提示；主界面的连接状态、最近卡片（来源、On clipboard、发出台数、相对时间）、点胶囊再同步、复制按钮；已收到 3 秒后变已同步；胶囊各状态的文案（含设计稿没有的几条）；不在 Wi‑Fi 时换掉连接状态；二选一卡片两种选法和「手机上的新内容」；已跳过敏感内容不显示内容、点发送；组页显示组码、复制组码、停止与某设备同步的确认面板、新建组的确认面板、加入另一个组；设置页的设备名、版本和改名。
- JVM 单测新增：相对时间、组码分组、预览文字的格式；复制按钮记作本 App 自己写入（组码带敏感标记写入，下次同步本机状态为「没变」，不发出）。
- 第一次 CI：主代码和单测通过，测试包编译失败（`ui-test` 没有 `hasClickLabel`），改成直接匹配点击动作的标签。
- 文档提交的 CI 上 `CliPeerTest` 失败一次（`Synced` 而不是 `Sent(1)`）：测试在写入收到的内容后紧接着在假剪贴板上复制，两者落在同一毫秒时复制时刻（标记）和已处理的标记相同，被当作「没变」。测试改成复制时刻严格晚于写入；同步代码不改（真机上用户不会在 App 写入的同一毫秒复制）。
- 截图对比不在自动化里做，进手动清单（plan §10.3）。

| CI（`android` job） | 结果 |
|---|---|
| `testDebugUnitTest` | 通过 |
| 发布和 debug APK（提交的 JNI 库，无测试入口） | 通过 |
| 模拟器测试（x86_64 API 34，含 CLI 对端） | `OK (22 tests)`，`CHECK cli_received_phone_clip ok` |

## T8 iOS：存储、生命周期、剪贴板、只收不发、前台同步

- 实现见 plan §6.6。测试都在 `LocalClipKit` 包内（`Tests/LocalClipKitTests`），核心、剪贴板和宿主用替身（`Fakes.swift`），不碰模拟器的真实剪贴板。
- `SyncEngineTests`（21 个）：收、发、发出 0 台不推进、敏感类型跳过和点发送（发送前复核标记）、读被拒 → 只收不发、空剪贴板算不支持而不是被拒、系统粘贴控件拿到的内容发一次、没有设备不推进、不在 Wi‑Fi 和本地网络关闭时不拉取、本机来源候选去掉、标记没变不读、拉取中的实时消息作候选和未选中只记录、空闲时的实时消息写入、敏感的实时消息带标记写入且不保留、执行前标记变了重来、`gone` 重来和失败显示原因、二选一两种选法、退后台丢掉待发的敏感内容。另有状态文件往返和字段、`GroupSecret` 的描述不含组码、桥接 JSON 解析、钥匙串往返和删除。
- `CoreIntegrationTests`（7 个）：同进程两个真实节点（`desk-a`、`zz-phone`，手机 id 排在后面），`discovery: "external"` 互相告知 `127.0.0.1` 和端口。覆盖：收到桌面的内容且不回发、手机复制发出后桌面能当最新拉到、敏感内容点发送前不发、入组前的内容不发、两边都变（手机不带复制时间）让用户选、只收不发时照样能收、空闲时的实时消息写入。没有经 `dns_sd` 找 CLI（plan §6.6）。
- 释放节点前等引擎空闲：审查时发现退后台时如果拉取或发送还在进行，释放节点后核心调用会用到已释放的句柄。iOS 和 Android 的 `stopNode` 都改成先等 `isBusy` 变假。
- 构建中的问题：`Capsule` 和 SwiftUI 的 `Capsule` 重名，改名 `SyncCapsule`；钥匙串测试在模拟器上的无宿主测试包里读出「读不出」（没有钥匙串权限），改成这种情况下跳过。
- GitHub 的 macOS runner（macos-15 / macos-26）只有 iOS 18.x、26.x 模拟器运行时，没有 iOS 17，所以 CI 不加 iOS 17 冒烟，进手动清单；本机也不装 iOS 17 运行时。

| 命令 | 结果 |
|---|---|
| `swift build`（`desktop-macos/LocalClipKit`，macOS） | 成功 |
| `swift test`（macOS） | 32 个测试，0 失败（钥匙串测试在 macOS 上实际运行） |
| `scripts/run_ios_tests.sh`（iOS 模拟器，脚本自己启动并关闭） | 32 个测试，1 跳过（钥匙串），0 失败 |
| `xcodebuild -scheme LocalClipiOS -destination 'generic/platform=iOS Simulator' build` | 成功 |
| `xcodebuild -scheme LocalClipMac build` | 成功（包的 iOS 最低版本改动不影响 Mac） |
| `scripts/check_no_secret_logs.sh` | PASS |

## T9 iOS 界面

- 实现见 plan §9.4。`SyncEngineTests` 新增 1 个：复制按钮写回的内容记作本 App 自己写入，下次同步不当作本机新复制（`copyAgain`）。包内测试共 33 个。
- 界面测试 `LocalClipiOSUITests`（14 个），App 用 `-uiTestScenario` 显示固定状态，不起节点、不碰剪贴板：说明页 → 首次启动 → 输满第 6 位自动加入 → 允许粘贴引导；首次启动新建组；组码丢失时跳过说明页并说明原因；主界面两张卡片、连接状态和胶囊；已收到 3 秒后回到已同步；胶囊 9 种文案（每种一个固定状态）；二选一卡片两种选法；已跳过敏感内容的发送按钮；本地网络关闭的提示条和不在 Wi‑Fi；只收不发提示；组页复制组码和停止同步；组页新建组；加入另一个组；改设备名。
- 调试中的问题：SwiftUI 给元素选的无障碍类型和预想的不同（连接状态是文本、胶囊是按钮），测试改成按标识符查任意类型；二选一按钮的标签带了预览文字，改成按前缀查；确认框的按钮有出现动画，等可点再点，记录的操作也等它更新后再比较；胶囊文案原来靠一个隐藏按钮切换，太小点不中，改成每种文案一个固定状态。固定状态原来把输入的组码记进操作记录，CI 的日志检查查了出来（本机跑检查时文件还没进 git，没扫到）；改成只记「join」，组码到组页上核对。
- Release 构建不带固定状态：`run_ios_tests.sh` 最后编 Release，在整个 `.app` 里找不到 `uiTestScenario`、`FixtureModel`；同样的检查在 Debug 构建里能找到（对照）。

| 命令 | 结果 |
|---|---|
| `swift test`（`desktop-macos/LocalClipKit`，macOS） | 33 个测试，0 失败 |
| `scripts/run_ios_tests.sh`（iOS 模拟器，脚本自己启动并关闭） | 包内 33 个测试，1 跳过（钥匙串），0 失败；界面测试 14 个，0 失败；Release 不带固定状态 |
| `xcodebuild -scheme LocalClipMac build` | 成功 |
| `scripts/check_no_secret_logs.sh` | PASS |
