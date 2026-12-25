# LocalClip v0.4.0 测试记录

> 方案见 [plan.md](plan.md)，验收标准见 [prd.md](prd.md)。本文件按任务顺序追加，只记录实际跑过的命令和实际看到的现象。

## T0 探针（2026-12-24）

### 环境

| 项 | 值 |
|---|---|
| 测试 Mac | macOS 27.3（Build 26C62），arm64 |
| Xcode | 27.3（27C47） |
| Rust | rustc 1.100.1（20ddd0171 2026-11-25）、cargo 1.100.1、rustup 1.29.4；targets：aarch64-apple-darwin、x86_64-apple-darwin（用 rustup `--no-modify-path` 安装） |
| Node | 22.24.0 |
| Tauri | tauri 2.13.1（探针 Cargo.lock）；`@tauri-apps/cli` 2.x |
| 签名证书 | 只有 1 个：Apple Development（Team `DZ885P79H2`）。**没有 Developer ID Application 证书** |
| CI | GitHub Actions `windows-latest`、`macos-latest`，rustc 1.100.1 |

探针代码在 `probes/t0-tray/`、`probes/t0-netdev/`（一次性探针，T4/T7 落地后删除），CI 在 `.github/workflows/ci.yml`。U1 的 Swift 探针不进仓库（见下文源码要点）。

### ② U1：macOS 剪贴板权限（plan §6.3）

**探针**：Swift AppKit 小程序，`LSUIElement=true` + `NSApplication.ActivationPolicy.accessory`（和桌面 App 同形态），Apple Development 证书签名 + hardened runtime，bundle id `com.localclip.desktop.probe`（**故意不用** `com.localclip.desktop`，免得给正式 id 留下系统状态；TCC 按 bundle id 记录，行为不依赖 id 字符串）。

- 每 300 ms 读一次 `NSPasteboard.general.changeCount` 和 `accessBehavior`，有变化就写日志；
- 通过一个控制文件触发：`types`（读 `types`）、`read`（`string(forType: .string)`）、`readimg`、`write`；
- 用 `pbcopy` 模拟「其他 App 复制」。

**步骤与现象**：

| # | 步骤（plan §6.3） | 现象 |
|---|---|---|
| 1 | 首次启动时 `accessBehavior` 的值；系统设置「隐私与安全性 → 从其他 App 粘贴」里有没有它 | **`alwaysAllow`（2）**，不是 Apple 头文件里说的新 App 应有的 `default`（0）。设置页列表**为空**，只显示「Applications that have requested access … will appear here.」，页面上**没有全局开关**。换成 ad-hoc 签名、另一个 bundle id（`com.localclip.probe.adhoc`）重试，同样是 `alwaysAllow` |
| 2 | 只轮询 `changeCount` 会不会弹提示 | **不弹**。5 次 `pbcopy`（间隔约 1 s）全部在 300 ms 内被检测到（234→238），无漏计；本 App 自己 `setString` 后计数同样 +1 |
| 3 | 触发一次读取：弹不弹；允许/拒绝后状态；是否进入设置列表 | App 在后台（Accessory，从未成为前台）`types` 和 `string(forType:)` 都**直接返回内容、无任何弹窗**，耗时 < 10 ms；读后 `accessBehavior` 仍为 `alwaysAllow`；设置列表**仍为空** |
| 4 | 运行中撤权 | **在默认状态下无法执行**：App 不在设置列表里，没有地方把它改成拒绝或询问 |
| 5 | 改回允许后恢复 | 同上，无法执行 |

其他检查：没有设置 `EnablePasteboardPrivacyDeveloperPreview`（`defaults read -g` 无此键）；测试机未接入 MDM（`profiles status`：DEP No / MDM No）；`com.apple.pasteboard` 偏好域不存在。

**结论（按此交付）**：
- macOS 27.3 正式版默认**不拦截**后台读剪贴板：新装 App 直接报 `alwaysAllow`，轮询 `changeCount` 和读内容都不弹窗，App 也不会出现在「从其他 App 粘贴」列表里。
- 因此 `default` / `ask` / `alwaysDeny` 三个分支在默认系统状态下走不到，§6.3 第 3–5 步（真实弹窗、撤权、恢复）无法在测试机上实测。**不**打开开发者预览开关、不改全局偏好；§6.2 的「Allow access / Open System Settings」界面和流程按设计稿照做，只在 `accessBehavior` 不是 `alwaysAllow` 时出现，这几个状态用单元测试或模拟状态覆盖。苹果以后收紧时的真实弹窗行为记为后续风险。
- 系统设置的深链接 `x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_Pasteboard` 在 27.3 上能直接打开「Paste from Other Apps」页（供 `open_clipboard_privacy_settings` 用）。
- PRD 验收 10（拒绝后显示提示、允许后不重启恢复）在 27.3 默认状态下无法按原文执行，需要方案或验收口径调整（见疑问清单）。

### ① 托盘 + 按需建窗（plan §5.2、§5.3、D9）

**探针**：`probes/t0-tray`，Tauri 2.13.1，`app.windows=[]`、`ActivationPolicy::Accessory`、`TrayIconBuilder`（左键切换面板，右键菜单 Open / Quit）、面板 360×664、无边框、`transparent(true)`（需 `macOSPrivateApi: true` 和 `macos-private-api` feature）、`always_on_top`、`skip_taskbar`。`RunEvent::ExitRequested { code: None }` 时 `prevent_exit()`，只有 Quit 放行。`PROBE_AUTOCYCLE=N` 自动开关 N 次；`PROBE_HIDE=1` 改为隐藏复用（对照组）。

**测试 Mac**（Tauri 打包 `.app` 后用 Apple Development 证书重签，bundle id `com.localclip.desktop.t0probe`）：

| 项 | 结果 |
|---|---|
| 反复开关后托盘仍在 | 20 次 create → destroy 后进程和托盘仍在。**每次销毁最后一个窗口都会收到 `ExitRequested(code=None)`**，被 `prevent_exit` 拦下（证明 §5.2 的拦截是必须的）。Quit 时 `ExitRequested code=Some(0)` 放行，进程正常退出 |
| 打开耗时（建窗到 `PageLoadEvent::Finished`） | 首次 359 ms（另一次冷启动 148 ms），之后 68–84 ms（20 次中位约 75 ms）。隐藏复用模式下 `show()` 0–1 ms |
| 空闲内存（phys_footprint，与活动监视器「内存」列同口径），开关 10 次后空闲 30 分钟 | 见下表 |

| 模式 | 进程 | 0 min | 5–25 min | 30 min |
|---|---|---|---|---|
| **销毁（D9）** | 主进程 | 43 MB | 43 MB | 43 MB |
| | WebKit.GPU | 销毁后数秒内退出 | — | — |
| | WebKit.WebContent | 销毁后退出 | — | — |
| | WebKit.Networking | 6.5 MB（不退出） | 6.5 MB | 6.5 MB |
| | **合计** | **49.5 MB** | **49.5 MB** | **49.5 MB** |
| 隐藏复用（对照） | 主进程 | 44 MB | 44 MB | 44 MB |
| | WebKit.GPU | 216 MB（Malloc Large 202 MB，多数已压缩，RSS 约 26 MB，但 footprint 照算） | 216 MB | 32 MB |
| | WebKit.WebContent | 15 MB | 15 MB | 15 MB |
| | WebKit.Networking | 6.4 MB | 6.4 MB | 6.4 MB |
| | **合计** | **281.4 MB** | **281.4 MB** | **97.4 MB** |

采样：`footprint <pid>` 每 5 分钟一次，共 7 次（08:13–08:43）。两个实例同时运行，WebKit 子进程按启动前后的进程列表差集归属。

结论：macOS 上 D9（收起即销毁）成立，空闲 30 分钟稳定在约 50 MB，在 80 MB 预算内；一直隐藏复用不达标（前 25 分钟约 281 MB，30 分钟时 GPU 进程回收后仍有约 97 MB），D9 不改。§5.3「先隐藏 60 秒再销毁」期间内存会短暂处在隐藏复用的水平，不影响空闲验收。注：探针页面极简，正式 UI 会让主进程略大，T10 再按验收 12 复测。

**Windows（CI `windows-latest`）**：

| 项 | 结果 |
|---|---|
| 编译 + 打 MSI | 通过，MSI 作为 artifact 上传（`t0-tray-probe-windows-latest`） |
| 启动后 10 秒内不崩 | 通过：10 s 时进程存活；`PROBE_EXIT_AFTER_SECS` 到时走 Quit，退出码 0 |
| `ExitRequested` 拦截 | 销毁最后一个窗口后收到 `ExitRequested(code=None)` 并被拦下，Windows 上同样需要 |
| 建窗 | runner 是无交互会话：3 次 `run_on_main_thread` 投递的建窗/销毁到 8.6 s 才集中执行，页面没有触发加载完成事件。**CI 上测不了建窗耗时和 WebView2 行为**，进手动测试清单（plan §10.3） |

### ③ 网络接口：`netdev`（plan §7.4）

**探针**：`probes/t0-netdev`，`netdev 0.48.1`，打印每个接口的 `if_type`、`oper_state`、`is_up/is_running`、friendly name、description、地址，以及按 §7.4 规则算出的「可用 LAN」。规则：类型是 Ethernet 或 Wireless80211，`oper_state == Up`，有非 link-local 的 IPv4 或 IPv6，并且名字/描述不含虚拟网卡关键字（utun、bridge、awdl、llw、anpi、ap1、vEthernet、Hyper-V、Virtual、VPN 等）。

**测试 Mac**（`get_interfaces` 12 ms）：
- 类型可靠：Wi‑Fi 报 Wireless80211（friendly「Wi-Fi」），以太网和 Thunderbolt 口报 Ethernet，`bridge*`=Bridge，`utun*`=Tunnel，`awdl0`=PeerToPeerWireless，`lo0`=Loopback。friendly name 来自 SystemConfiguration，可用来识别硬件端口。
- **`oper_state` 在 macOS 上不反映链路**：没插线的以太网口和 `anpi*` 都报 `oper=Up`、`running=true`，而 `ifconfig` 显示 `status: inactive`。netdev 在 macOS 上的 `oper_state` 只是照 `IFF_UP|IFF_RUNNING` 推出来的，而 macOS 对没插线的以太网口也置 `IFF_RUNNING`。所以 plan §7.4 里「macOS 用 `getifaddrs` 的 `IFF_RUNNING`」这条兜底**也不可靠**。
- 当前规则下的结果仍然正确：可用 LAN 只有 Wi‑Fi 那块网卡，因为没插线的口没有 IPv4。真正决定结果的是「有没有非 link-local 地址」加类型和虚拟网卡过滤，而不是 `oper_state`。
- 没有实测动态切换：测试机唯一的上网接口就是 Wi‑Fi，关 Wi‑Fi 会切断开发会话的网络，T0 不做；`--watch` 模式已写好，留给 T7/T10 录屏时用。

**Windows（CI `windows-latest`）**（3 个接口，5 ms）：
- `Ethernet 3`：type=Ethernet、oper=Up，description「Microsoft Hyper-V Network Adapter #3」（这是 runner 虚机自己的网卡，default=true）。
- `vEthernet (nat)`：type=Ethernet、oper=Up，description「Hyper-V Virtual Ethernet Adapter」。
- Loopback：type=Loopback。
- 结论：Hyper-V 虚拟网卡在 Windows 上的 `if_type` 也是 **Ethernet**，只看类型排除不了，**必须靠 description/friendly name**（「Hyper-V」「Virtual」「vEthernet」）排除；netdev 能拿到这两个字段。runner 上可用 LAN 为空，这是 runner 只有虚拟网卡的结果，符合预期。Windows 上的 `oper_state` 来自 `GetAdaptersAddresses.OperStatus`，是否反映插拔要在真机上看（手动测试清单）。

### TC（最小版）

- `.github/workflows/ci.yml`：推送 `0.4.0` 或向 `main` 提 PR 时触发；矩阵 `macos-latest`、`windows-latest`；跑 netdev 探针、打托盘探针包（Windows MSI / macOS .app）、启动探针看 10 秒存活和正常退出、上传 artifact（14 天）。
- 首次运行 [51471321323](https://github.com/MonCycleLab/local-clip/actions/runs/51471321323)：windows-latest 通过（5 分 59 秒）；macos-latest 因 GitHub 托管 macOS arm64 runner 容量不足、15 分钟没分到机器被取消（「The job was not acquired by Runner of type hosted」），已重跑，macos-latest 通过（4 分 39 秒）。两个 runner 都是绿的。
- 重跑后 macos-latest 上的探针输出：netdev 报 11 个接口，`en0`（Ethernet，虚机网卡）判为可用 LAN，`utun*` 和 `anpi0` 被排除；托盘探针 3 次开关，每次销毁后都收到 `ExitRequested(code=None)` 并被拦下，10 s 时存活，Quit 后退出码 0；runner 上建窗耗时 469–1493 ms（无 GPU 的虚机，不代表真机）。

## T1–T3 核心协议、关闭流程、CLI（2026-12-24）

提交：T1 `5d0962b`、T2 `8335024`、T3 `c3f1a3b`。CI：[51477664372](https://github.com/MonCycleLab/local-clip/actions/runs/51477664372)、[51480964390](https://github.com/MonCycleLab/local-clip/actions/runs/51480964390)、[51484086279](https://github.com/MonCycleLab/local-clip/actions/runs/51484086279)，都是绿的。

### 结果
- 测试 Mac：核心 33 个单测并行连跑 10 次全过；`two_node` e2e 通过；`smoke_two_processes.sh`、`smoke_reconnect_kick.sh`、`smoke_v1_incompatible.sh` 通过（v1 CLI 在线 65 秒提示一直在、两边都不上线，v1 退出后提示约 15 秒内消失）。
- windows-latest：单测、`two_node`、三个冒烟全过（冒烟用 Git Bash 跑）。
- macos-latest：单测通过；`two_node` 和三个冒烟在 runner 上 15 秒内发现不了对端（组播不通），当时只观察不卡关。之后按 §9 TC 加了 `test-support` 回环，见下一节。
- 日志和 CI 输出里没有组码：冒烟脚本用 `gen-code` 取码存变量，不打印，CLI 收到 `--code` 时也不打印码。

### 偏离方案的地方（已接受）
1. **v1 不兼容设备每 15 秒 verify**：v1 退出时不发 mDNS goodbye，它的记录要等 TTL 过期才会被清掉，「需升级」提示会一直挂着。现在节点每 15 秒（每 3 轮重连扫描）对不兼容设备调用一次 mdns-sd 的 `verify`（RFC 6762 §10.4），对方 10 秒内不应答就清掉记录，提示随之消失。设备在线时它会应答，所以提示不会闪。
2. **单测默认跳过 mDNS**：几十个节点在同一进程里同时跑 mDNS 会互相刷组播，带计时的单测并行时会偶发失败。`NodeConfig` 多了一个只在 `cfg(test)` 下存在的 `test_no_mdns`，用假对端的单测默认打开；关闭/重启这类生命周期测试仍然走真实 mDNS（`test_cfg_mdns`），会检查注销回执。
3. 其他小项：
   - 旧 `desktop-windows` 跟着新 API 修了编译（`paused`、`Result`、新事件），并去掉了它日志里的组码。它会在 T4 改名为 `desktop`。
   - 会话的写端并入会话任务（不再单独 spawn），所以软踢和关闭能截断正在发送的大图。
   - 读对方 Hello 加了超时（`PEER_TIMEOUT`）。
   - FFI 和 JNI 的 `app_version` 暂时传空字符串，等手机阶段再填。
   - 单测里每个用例的设备 id 都不同（`NODE_ID-<code>`），防止并行用例互相干扰。

## TC：macOS runner 的回环模式（2026-12-24）

- 核心加了 `test-support` feature，只在测试构建里开：`Node::add_static_peer(addr)` 直接拨回环地址，并在每轮重连扫描里重拨；`node::test_support_disable_mdns()` 让之后启动的节点完全不用 mDNS，保证每对节点只有一条连接。CLI 的同名 feature 加了 `serve --peer <addr>`：给了 `--peer` 时，这个节点不用 mDNS。
- 正式构建不含这些：CI 的「Release builds exclude test-support」步骤先用 `cargo tree` 检查 `localclip-cli`、`localclip-ffi`、`localclip-jni` 没有拉进这个 feature，再确认 release 版 CLI 的 `serve --help` 里没有 `--peer`。
- macos-latest 上设 `LOCALCLIP_TEST_LOOPBACK=1` 和 `LOCALCLIP_SMOKE_LOOPBACK=1`：`two_node` 带 `--features localclip-core/test-support` 跑，A 直接拨 B；冒烟用 test-support 版 CLI，拨号的一方带 `--peer 127.0.0.1:<端口>`。v1 冒烟在回环模式下只能验证握手版本拦截和两边都不上线（发现阶段的旧版提示要靠 mDNS，由 Windows runner 和真机覆盖）。windows-latest 和测试 Mac 仍然走真实 mDNS。这些步骤在两个 runner 上都卡关。
- 测试 Mac：mDNS 和回环两种模式下，三个冒烟和 `two_node` 都通过；回环版重连/踢出冒烟连跑 6 次全过。
- CI [51486554656](https://github.com/MonCycleLab/local-clip/actions/runs/51486554656)（`edc151b`）：core job 两个 runner 都通过；macos-latest 上 `two_node`（回环）和三个冒烟（回环）都 PASS，windows-latest 上走 mDNS 全 PASS，「Release builds exclude test-support」两边都通过。

## T4 桌面骨架（2026-12-24）

- `desktop-windows` → `desktop`（`git mv`）；crate 改名 `localclip-desktop`，`identifier = com.localclip.desktop`，版本 0.4.0；`app.windows` 为空；CSP 只放行 `self` 和 `asset:`，另加 `img-src data:`（最近列表缩略图是 data URL，§5.6）和 `style-src 'unsafe-inline'`（Svelte 的 style 属性）。
- 托盘（macOS Template 图标，左键开关面板，右键 Open / Quit）、按需建窗、失焦先隐藏 60 秒后销毁、单实例、自启插件（`--autostart` 启动时不弹面板）、Quit 先 `node.shutdown()` 再退出、拦截 `ExitRequested(code=None)`。
- 窗口外形（D29）：`tauri.conf.json` 没有 `macOSPrivateApi`，不开 `transparent`；macOS 用 `TitleBarStyle::Overlay` + `hidden_title`，用公开 API `standardWindowButton(...).setHidden(true)` 藏红黄绿按钮；**默认就调用 `setMovable(false)`**（公开 API），让原标题栏那条约 28 px 的区域不会被当成拖动区（能在不改外观的前提下提前去掉风险，就默认做）。Windows 用 `decorations(false)` + `shadow(true)`。窗口先不可见，设好主题背景色再显示，避免闪白。
- 测试 Mac 实测（release .app）：
  - 启动后托盘出现、面板出现在右上角（第一次点托盘之前定位插件还不知道托盘位置，退到 `TopRight`），面板内容正常渲染，红黄绿按钮已隐藏（截图核对）。
  - 第二次启动立即退出（exit 0），已有实例重新显示面板。
  - 空闲 RSS（面板打开、WebView 存在）约 109 MB；面板销毁后的空闲内存在 T0 测过（约 49.5 MB），T10 再按验收口径测一次。
- 注意：直接 `cargo build` 出来的二进制没有 `custom-protocol` feature，会去加载 devUrl，面板一片空白；要用 `npx tauri build`（或 `tauri dev`）。
- 前端：原页面的 `state` 变量和 `$state` rune 撞名，`svelte-check` 报 9 个错误（原来就有），改名为 `ui` 后 0 错误；15 个 a11y 警告属于旧页面，T8 换掉。顶部加了一条 40 px 的栏，放隐藏（–）和退出（⏻）按钮，用来验证顶部按钮可点。
- CI：`t0-probes` job 换成 `desktop` job（svelte-check、`cargo test`、打包 MSI / .app + dmg、启动 10 秒存活、第二次启动交给已有实例后退出），artifact 保留 14 天；`probes/` 已删除。

## 前台验收清单（并入手动测试清单）

下面这些都要真实的鼠标点击或前台窗口才能验证。开发期间不做前台点击、不占用开发机的鼠标键盘，F1–F8 并入手动测试清单的 Mac 部分。

| # | 项目 | 怎么测 | 通过标准 | 来源 |
|---|---|---|---|---|
| F1 | 面板顶部按钮可点 | 点托盘打开面板，点顶部栏的「–」和「⏻」（以及 T8 之后顶部的真实按钮） | 「–」收起面板，「⏻」退出；按住顶部区域拖动时窗口不动（`setMovable(false)`） | §5.3、T4 |
| F2 | 托盘左键开关 | 连续点托盘图标 5 次 | 面板在托盘正下方交替出现和收起，托盘图标一直在 | §5.2 |
| F3 | 失焦收起、60 秒后销毁 | 打开面板后点桌面其他地方，等 70 秒，再点托盘 | 失焦即收起；70 秒后 `ps` 里 WebContent 进程已退出、LocalClip 进程还在；再点托盘能重新打开 | §5.3、D9 |
| F4 | 托盘菜单 | 右键托盘，点「Open LocalClip」，再右键点「Quit LocalClip」 | Open 打开面板；Quit 后进程消失（`pgrep -f localclip-desktop` 为空），对端 CLI 立即看到本机离线 | §5.2 |
| F5 | 面板底栏电源按钮退出 | T8 之后，点面板里的退出按钮 | 同 F4 | §5.2 |
| F6 | 开机自启 | 设置里打开自启，注销再登录 | 托盘出现、面板不弹出 | §5.2 |
| F7 | 关开 Wi‑Fi、插拔网线（**待做**，T7 移来） | 用 `RUST_LOG=netmon=debug` 启动，关 Wi‑Fi 30 秒再打开；有网线时拔插一次；录屏 | 断开后 3 秒内 `no_network`、设备列表只剩本机；恢复后签名变化、2 秒防抖后重启节点，15 秒内对端重新上线；拔线后地址确实被撤掉（否则按 §7.4 加 `IFM_ACTIVE` 判断） | §7.4、T7 |
| F8 | 面板界面（T8） | 真实面板里依次看 Joined / Empty / 设置页；点设备「…」→ Stop syncing、设置里 Start a new group / Join another group；在 Empty 和加入弹框里粘贴 6 位码；改本机名称；开关 Launch at login | 面板高度随内容变化、不留空白也不截断；弹框和菜单位置正确；粘贴后自动提交；改名后设备列表立即更新；自启开关和系统登录项一致；字体是 Inter / Geist Mono | T8 |

## T5 存储和切换（2026-12-24）

- `store.rs`：`state.json` 新 schema（§5.4），不含组码，也不再有 `group_code` / `group_code_enc` 字段；`device_id` 用 `OsRng` 生成 12 位 hex；写入一律先写临时文件再 `rename`；先写盘成功才更新内存。旧版（其他 schema）或坏掉的文件不迁移，从头开始（D2）。
- `secret.rs`：macOS 用 `keyring`（Keychain，service `com.localclip.desktop`，account `group-code`）；Windows 沿用 DPAPI，密文单独存 `secret.bin`（原子写入）。读不到就报错，绝不生成新码。
- `group.rs`：启动流程和 §5.7 串行切换（新建组、加入组、Start a new group），以及改名重启、`retry_start`、软踢（先持久化 blocklist 再 `block_device`）。一把切换锁，切换中其他命令返回 `busy`。启动时核对密钥记录里的 `group_id` 和 `state.group_id`，不一致以密钥为准并清空 blocklist；blocklist 带 `group_id`，换组即失效（D31，原为 group_fp）。
- 剪贴板监听改为启动时只建一次，交给当前节点（原来每次重启节点都会多建一个监听）。节点事件带启动代数，已停掉的节点的迟到事件被忽略。
- 日志不含组码，也不含组指纹的任何部分（组码只有 100 万种，组指纹由公开算法从组码算出，哪怕前 4 位也能大幅缩小范围）；核心库 `node starting` 那行原来打印完整组指纹，改成打印与组码无关的随机 `instance`（每次启动节点随机生成的 instance_id）。全仓 grep 过日志语句，没有别处输出组码或组指纹（CLI 在没给 `--code` 时把新生成的码打印到 stdout，这是 CLI 的用途，不是日志）。
- 单测（`desktop/src-tauri`，18 个，全过）：`store` 4 个（新建并重读、写失败时内存和磁盘都不变、旧 schema 或乱码从头开始且不留码、其他组的 blocklist 无效）；`group` 14 个，用假的节点层和带故障开关的内存密钥层、可注入失败的写盘函数，覆盖：首次启动 Empty 且不生成码；新建组后码只在密钥层、`state.json` 里没有码；重启后读密钥重新入组；密钥缺失或读取出错 → Empty + 错误横幅、不生成码；指纹不一致以密钥为准；码校验和 `already_in_group`；第 1 步停旧节点失败 → 一切不变；第 2 步写密钥失败 → 重启旧组、state 不变；第 3 步写 state 失败 → 密钥恢复成旧码并重启旧组（从 Empty 出发时删掉密钥、保持 Empty）；第 4 步新节点启动失败 → 保留新组、`status=error` + 横幅，`retry_start` 恢复；切换中再发命令返回 `busy`；改名先持久化再重启；软踢先持久化再生效并在重启后保留。
- 真实密钥层：Windows 的 DPAPI 加解密测试（`dpapi_round_trip_and_file_is_not_plaintext`，含密文里没有明文、篡改后报错）在 CI 的 windows-latest 上跑；Keychain 真实测试标 `#[ignore]`，用单独的 service `com.localclip.desktop.test`，在测试 Mac 上跑通过。
- 测试 Mac 实测（debug .app）：
  1. 干净环境（没有 `state.json`、没有钥匙串条目）启动，用 debug 专用的 `LOCALCLIP_DEBUG_CREATE_GROUP=1` 自动新建组（release 构建不含这段代码，避免点界面）：钥匙串出现条目；`state.json` 只有 schema 字段和 `group_id`（D31 前为 `group_fp`），用界面上显示的组码 grep `state.json` 和日志都是 0 次。
  2. 不带环境变量重启：从钥匙串读出码，回到同一个组（同一指纹、同一端口），没有弹框。
  3. `security delete-generic-password` 删掉钥匙串条目后重启：进入 Empty，顶部红色横幅「Couldn't read your saved group. Enter the code again.」，日志一条 error（不含码），钥匙串里没有生成新条目（截图核对）。
- 已知：用 ad-hoc 签名的构建每次重新编译后，读旧构建写入的钥匙串条目可能弹「允许访问」框；正式用 Apple Development 证书签名后同一证书不会再弹（§5.4 风险，D28）。

## D31：组指纹不落盘、不进日志

- `state.json` 不再存 `group_fp`，改存随机 `group_id`（OsRng 16 位十六进制，每次新建或加入组重新生成，和组码无关）。钥匙串 / DPAPI 条目改为 JSON `{v:1, code, group_id}`；旧格式（纯组码）、缺 `group_id`、码不合法都当损坏处理：显示横幅，让用户重新输入，不会自动新建组。启动按 `group_id` 核对一致性，blocklist 也按 `group_id` 区分。
- 日志：核心、桌面、CLI 都不打组码和组指纹。区分组时写 `group_id` 前 4 位。`mdns_sd` 默认压到 warn（它在 debug 级会打 TXT 记录，而 TXT 里有组指纹），除非 `RUST_LOG` 明确写了 `mdns_sd`。组指纹只出现在 mDNS 广播里。
- 验收 9 新增的检查：
  - `group::tests::create_group_stores_code_only_in_secret`：`state.json` 里没有组码，没有 `group_code` / `group_fp` / `gfp` 字段，也没有组指纹的任何 6 字符片段。
  - `log_tests::logs_never_contain_code_or_fingerprint`：用真实节点在 trace 级（mdns_sd 保持默认）跑完新建组、改名重启、软踢、关闭，捕获全部日志，断言其中没有组码，也没有组指纹的任何 6 字符片段。
  - `missing_unreadable_or_malformed_secret_shows_banner_never_new_code`、`group_id_mismatch_follows_secret_and_drops_blocklist`。
- 全仓 grep 日志宏（`info!/warn!/error!/debug!/trace!`）不含 code / fp 参数。CLI `gen` 子命令和 `serve` 不带 `--code` 时把组码打印到 stdout：这是 CLI 给用户看的输出（相当于界面上显示组码），不是日志，保留不动。

## T6 剪贴板（2026-12-24）

- 模块：`clip.rs`（读写、归一化哈希、宿主防回写 `WriteGuard`）、`perm.rs`（macOS 权限状态机，纯函数）、`watch.rs`（监听：macOS 每 300 ms 轮询 `changeCount`，Windows `clipboard-master`）、`recent.rs`（最近 3 条）。方案 §5.1 写的是 `clipboard/{mod,macos,windows}.rs` 和 `permission_macos.rs`，这里用了更短的文件名，职责一致。`clipboard-master` 改成只在 Windows 上依赖。
- 防回写（D27）：文本按 UTF-8、`\r\n` 折成 `\n` 后算 SHA-256；图片按 `宽 + 高 + RGBA8`，alpha=0 的像素 RGB 置 0。写剪贴板**之前**先记下哈希（避免监听线程在写完、记下之前读到）；读到相同哈希就跳过，直到读到不同内容才解除（一次写入可能触发多次变化通知）。图片另有 1.5 秒同尺寸兜底。写入失败不会吞掉用户下一次复制（单测覆盖 v0.3 的这个缺陷）。
- 暂停（D11）：`set_sync_enabled` → `Group::set_paused`，走切换锁（切换中返回 `busy`），先持久化再调 `node.set_paused`；暂停时监听只看变化不读内容；写剪贴板前再查一次「未暂停、来源不在 blocklist」。
- 最近 3 条：按归一化哈希去重；本机广播成功后、收到并写入成功后才加；「重新复制」共用 16 MiB 预算，单条超限或总量超限（从最旧丢原文）时 `recopy_available=false`，预览和长边 96 px 缩略图保留；换组（新节点的组码和列表所属的组不同）时清空，同组重启（改名）保留。`recopy` 只写本机剪贴板并设防回写，不广播。
- 权限（§6.2）：每 2 秒、每次读内容前、面板 `get_state` 时查 `accessBehavior`；`default` 连续两次读后仍是 `default` 就转 `needs_allow`。比方案多了：
  - 命令 `allow_clipboard_access`（「Allow access」按钮：主动读一次触发系统弹框，读到的内容不发送，然后按查到的值走状态表；仍不是 ok 时按钮变「Open System Settings」）；
  - `UiState.clipboard_action`：`"allow"` / `"open_settings"` / `null`，告诉前端提示块的主按钮是哪个。
  - debug 构建专用：环境变量 `LOCALCLIP_FAKE_ACCESS_BEHAVIOR` 和命令 `debug_set_access_behavior`（release 不编译）；`LOCALCLIP_DEBUG_JOIN_CODE=<码>`（和 T5 的 `LOCALCLIP_DEBUG_CREATE_GROUP` 一样，只为不点界面就能和 CLI 配对）。
- 单测（`desktop/src-tauri` 共 40 个，另有 3 个 `#[ignore]` 的真实剪贴板和钥匙串测试，全过）：`recent` 7 个（最多 3 条、去重移到最前、200 字符预览、单条超预算、总量超预算从最旧丢、缩略图尺寸、清空）；`perm` 7 个（四种 `accessBehavior` 各自的状态、`default` 防反复弹框、计数要求连续、撤权和恢复不重启、Allow access 的各种结果、非 macOS 不变、名称解析）；`clip` 5 个（CRLF、透明像素和 PNG 编码不影响哈希、防回写的解除时机、写入失败不吞复制、图片兜底的窗口和尺寸）；`group` 新增 2 个（暂停先持久化再生效、跨切换保持；切换中拿不到节点、暂停返回 busy）。
- 真实剪贴板测试（`cargo test -- --ignored clipboard_`，测试 Mac 通过）：
  - `clipboard_round_trip_keeps_normalized_hash`：不透明截图样的图、带半透明和全透明像素的图（都经过 PNG 编解码）写入再读回，归一化哈希不变；CRLF 文本同理。
  - `clipboard_received_image_is_not_rebroadcast`：两个宿主实例共用系统剪贴板，A 读到用户复制的图并编成 PNG，B 写入后自己的监听读回时跳过（不透明和半透明各一张）；B 之后复制的文本照常发出。
  - CI 两个 runner 上各跑一次，尽力而为（runner 可能没有可用剪贴板）：拿不到剪贴板时测试以 `CLIPBOARD_UNAVAILABLE: <原因>` 失败，CI 步骤据此标成 **SKIPPED**（日志和 Job summary 写明原因，带 warning 注解，不显示成通过）；其他失败照常让 CI 变红（`6e24b35`）。结果见下。
- 测试 Mac 实测（debug 二进制 + release CLI，脚本在仓库外）：CLI→Mac 文本、Mac→CLI 文本、CLI→Mac 图片（128×128 PNG）、Mac→CLI 图片（32×32 PNG）全部到达；CLI 只收到 Mac 发的 2 条，没有回声；应用日志里两次「skipped our own clipboard write (SameHash)」。`LOCALCLIP_FAKE_ACCESS_BEHAVIOR=ask` 时 Mac 上的复制不读也不发（CLI 收到 0 条），CLI 发来的文本照常写入。

## T7 网络监控、不兼容设备、提示、组管理（2026-12-24）

- `netmon.rs`：每 2 秒用 `netdev` 采样一次，按 §7.4 的四条规则判断可用 LAN（macOS 看名称前缀、不看 `oper_state`；Windows 看 description / friendly name 关键字，并要求 `oper_state == Up`）。关键字放在 `MAC_VIRTUAL_PREFIXES` / `WIN_VIRTUAL_HINTS` 两个常量里。决策部分（`Monitor::step`）是纯函数：没有可用 LAN 立即 `Down`（停节点、`status=no_network`、设备列表只剩本机）；恢复或签名变化后要保持 2 秒才 `Restart`（§5.7 第 1、4 步）；采样失败（一个接口都没拿到）保持原状态并记日志。`RUST_LOG=netmon=debug` 打出签名变化。
- **和方案的偏离**：签名里，有 IPv4 的接口只取 IPv4 地址集合，只有 IPv6 的接口才取 IPv6 地址。原因：Mac 的 Wi‑Fi 网卡上常常同时挂着好几个全局 IPv6 地址，大多是 macOS 会自动轮换的临时（隐私）地址，全放进签名会让节点每次轮换都无故重启一次。
- 断网期间的切换：`Group` 记一个 `no_network` 标志，这时新建组、加入组、改名、重试都照常提交配置，但不启动节点（`Run::NoNetwork`），等网络恢复的 `Restart` 再启动。
- 单测（`netmon` 7 个）：按真实接口形状构造的数据（地址换成文档专用网段；Mac：只有 Wi‑Fi 的 `en1` 可用，没插线的以太网口和 `utun`/`bridge`/`awdl`/`llw`/`anpi`/`ap` 都排除；macos-latest：`en0` 可用；windows-latest：两块 Hyper-V 网卡都排除、可用 LAN 为空）；Windows 规则（OperStatus down、只有 link-local、只有全局 IPv6、各类虚拟网卡关键字、friendly name 也算）；签名对地址和接口变化敏感，对 link-local 和 IPv6 隐私地址轮换不敏感；`Monitor` 的断网立即生效、恢复要防抖、采样失败不变、2 秒内回到原状态不重启、启动时就没网。`group` 新增 2 个（断网停节点、断网中切换只提交不启动、恢复后启动；Empty 状态下网络变化什么都不启动）。本机接口打印：`cargo test -- --ignored print_interfaces --nocapture`（本机结果：只有 `en1` 可用，VPN 类虚拟网卡 `utun0`、`utun3` 都被排除）。
- 不兼容设备（§7.3）：按 `PeerIncompatible` / `PeerIncompatibleGone` 维护列表，设备列表里带 `needs_update=true`（v1 设备不报平台，`platform` 为空），`syncing_count` 不算它；`incompatible_notice` 一台时写「{name} is running an older LocalClip. Update it to sync.」，多台合并成「N devices are running an older LocalClip. Update them to sync.」（单测）。同一设备以 v2 上线时从列表移除；节点重启或断网时清空。
- 提示（§7.2）：图片超过 32 MiB → Warning「Image too large to sync (max 32 MB).」；写剪贴板失败（含解码失败）→ Error「Couldn't paste content from {device}」。**和方案的偏离**：§5.6 的 UiState 没有 Toast 字段，这里加了 `toast: {id, kind, message} | null`，保留到前端调用新命令 `dismiss_toast(id)` 或满 5 分钟，所以面板之后再打开也能看到。
- 组管理（§7.6）：`stop_syncing` 和 `start_new_group` 在 T5 已实现，T7 做端到端验证（下面）。
- 调试钩子（只在 debug 构建里）：`LOCALCLIP_DEBUG_STDIN=1` 时从 stdin 读命令（`kick <id>`、`new-group`、`pause`、`resume`、`access <值>`、`state`），`state` 打印的 UiState 里组码置空。用途和 `LOCALCLIP_DEBUG_CREATE_GROUP` 一样：不点界面就能验证。CI 的「Release build excludes debug hooks」检查同样覆盖它。
- 测试 Mac 实测（debug 二进制 + v2 CLI + `ca7e24e` 的 v1 CLI，同一组码）：
  - 三方在线时 UiState：`status=syncing`、`syncing_count=2`（本机 + v2 CLI），设备列表有 old-cli 且 `needs_update=true`，Notice「old-cli is running an older LocalClip. Update it to sync.」。
  - 复制一张 3100×3100 的噪点 PNG（38 MB）：日志「image not sent … limit 33554432」，UiState 出现上面的 Warning Toast。
  - `kick kick-cli-1`：之后 CLI 发的文本没有写进本机剪贴板，本机复制的内容 CLI 也没收到；CLI 看到本机离线，设备列表里不再有它。
  - `new-group`：节点换新码重启，`status=waiting_for_devices`、设备列表只剩本机、不兼容提示和最近列表都清空；旧组的 CLI 发的文本没有写入，本机复制的内容它也没收到，它没再看到本机上线。
  - **移到手动测试清单**：关 Wi‑Fi 和插拔网线的实测（F7）。开发机只有 Wi‑Fi、断网会打断开发，所以不在开发期间做；这部分目前靠 `netmon` 单测覆盖。
- CI：T6 的真实剪贴板两项测试在 windows-latest 上也通过了（`clipboard_received_image_is_not_rebroadcast`、`clipboard_round_trip_keeps_normalized_hash`，run 51520985020），所以 §6.1 的 Windows 那一半不用进手动测试清单。

## T8 界面（2026-12-24）

- 先补 CI（`6e24b35`）：「Release build excludes debug hooks」逐个检查 `LOCALCLIP_DEBUG_CREATE_GROUP`、`LOCALCLIP_DEBUG_JOIN_CODE`、`LOCALCLIP_DEBUG_STDIN`、前缀 `LOCALCLIP_DEBUG_`、`LOCALCLIP_FAKE_ACCESS_BEHAVIOR`、`debug_set_access_behavior`，任一出现在 release 可执行文件里就失败，并逐个打印 `absent: …`；在测试 Mac 上核对 debug 构建里这些字符串都能 grep 到（反向对照，说明检查有效）。剪贴板步骤的跳过规则见 T6。
- Tokens（`desktop/src/lib/tokens.css`）：设计系统的 Light 颜色、间距、圆角、阴影变量和文字样式（Title / Headline / Body / Caption / Section / Code）。字体 Inter 400/500/600 和 Geist Mono 600（latin 子集 woff2，OFL 许可文件同目录）放在 `static/fonts/`，本地加载，不走 CDN。
- 组件（`desktop/src/lib/components/`）：Logo、Dot、StatusPill、Switch、PlatformAvatar、Button、IconButton、DeviceRow（悬停「…」菜单，只有 Stop syncing）、ClipItem、CodeInput（6 格、粘贴、满 6 位自动提交、错误态）、Notice、SettingsRow、Dialog、Toast。图标是设计稿导出的 SVG 原件（`src/lib/icons/`）。纯逻辑放 `src/lib/ui.ts`（相对时间、组码分组、状态文案、设备副标题、最近条目说明、加入错误文案），vitest 8 个测试；CI 前端步骤加了 `npm test`。
- 页面：一个路由里切主面板和设置页。主面板 Joined（含 Waiting for devices、Paused、Error、No network、不兼容提示、Toast、超大图片不能再复制）、Empty（New group + 6 位码加入）；设置页最简版：剪贴板权限块（macOS）、本机名称（行内改名）、组（Start a new group / Join another group，弹框确认）、General（Launch at login、Sync）、About（版本、GitHub 源码链接）、Quit LocalClip。Stop syncing / Start a new group 的弹框文案按设计稿和 §7.6。Esc 收起面板，设置页里 Esc 返回。
- 面板高度：前端用 ResizeObserver 量内容高度，调新命令 `set_panel_height`（200–900 px，变化不到 1 px 不调；Windows 改高后重新贴到托盘旁边）。
- 和设计稿并排对比：用无头 Chrome 加一个假的 Tauri 桥（脚本在仓库外，不进仓库）渲染 360 px 宽的面板，逐个状态和设计稿截图对比：Joined、Empty、No network、Waiting、旧版本设备、超大条目、设置页、Stop syncing 弹框、加入弹框、设备菜单、Toast。结构、间距、文字、颜色一致。
- **和方案的偏离**：
  1. **Dark 模式未做（T10 交付前必补）**：当时只取到设计系统的 Light 值，拿不到 Dark 值。深色模式在 v0.4.0 范围内，不自行反色或猜颜色；拿到设计系统的 Dark 变量再做（只改 `tokens.css` 和几个写死颜色的图标）。在那之前固定 `color-scheme: light`。 **T10 已补（`7c01290`），见 T10 一节。**
  2. 设置页没有单独的 `routes/settings/`（§5.1 写的是单独路由），做成同一页面里的视图切换：面板窗口只有一个，切换时不用重新加载、不丢状态。
  3. 新增 3 个命令：`set_panel_height`（见上）、`set_autostart(enabled)`（`tauri-plugin-autostart` 开关并写进 `state.json`，失败返回 `autostart_failed`）、`open_source_page`（用默认浏览器打开 GitHub 仓库）。
  4. 状态点和开关用 CSS 画，不用设计稿导出的 SVG（要按状态变色）；错误横幅的警告图标用同一个 SVG 做蒙版染成红色。
  5. 设计稿里没有、开发时补的文案（英文原文；设计稿和方案里已有的文案不列）：

     | 界面 | 什么时候出现 | 文案 |
     |---|---|---|
     | 主面板，组卡片下方黄色提示 | macOS 剪贴板权限为 `needs_allow` 或 `denied` | 「LocalClip can't read what you copy on this Mac.」后接链接「Set up access」（点了进 LocalClip 自己的设置页）。句子取自 §7.5 设置页提示。**已定**：链接原为「Open Settings」，因为进的不是系统设置而改，T10 `7c01290` |
     | 主面板，组卡片下方说明文字 | macOS，`status=waiting_for_devices` | 「Not seeing your other computer? Allow LocalClip in System Settings → Privacy & Security → Local Network.」，在「Allow LocalClip in」前换行，字号不变。**已定**：原为「No devices yet? Check System Settings → …」，T10 `7c01290` |
     | 主面板，组卡片状态行 | `status=paused`（Sync 关） | 「Sync paused」 |
     | 主面板，组卡片状态行 | `status=error`（节点启动失败） | 「Not syncing」 |
     | 主面板，组卡片状态行 | `status=starting` | 「Starting…」 |
     | 主面板，顶部状态标签 | `status=starting` / `status=error` | 「Starting」/「Error」（Syncing、Paused、No network、Waiting for devices 来自设计稿和方案） |
     | Empty 的 6 位码输入框下方、Join another group 弹框里输入框下方 | 加入失败，`invalid_code`（不是 6 位数字） | 「Enter the 6-digit code.」 |
     | 同上 | 加入失败，`busy`（正在切换组） | 「Still switching. Try again in a moment.」 |
     | 同上 | 加入失败，其他错误（写密钥、写配置失败等） | 「Couldn't join. Try again.」 |
     | 主面板 Recent 列表，图片条目的标题 | 最近条目是图片 | 「Image W × H」，例如「Image 1920 × 1080」（说明行里的「1,920 × 1,080」格式来自设计稿） |

     `already_in_group` 的「You're already in this group.」、「Copied」、「Couldn't start sync. Retry」来自方案 §7.6.3、§7.7、§5.7；设置页「LocalClip needs access to read what you copy on this Mac.」来自设计稿。

     审过：其余几条（Sync paused、Not syncing、Starting…、Starting / Error 标签、三条加入错误、Image W × H）通过。
- 测试：`npm run check` 0 错误（1 个 tsconfig 找不到 `node` 类型定义的警告，之前就有）；`npm test` 8 个通过；`cargo test`（`desktop/src-tauri`）50 个通过、4 个 ignored。T6–T7 期间有一次跑出 `49 passed; 1 failed`，没记下是哪个测试，之后连跑 70 次没再出现，暂记为偶发；怀疑是用真实 mDNS 的 `log_tests::logs_never_contain_code_or_fingerprint`，再出现时抓名字。
- 前台验收新增 F8（并入手动测试清单）：真实窗口里看面板高度随内容变化、弹框和菜单、CodeInput 焦点和粘贴、字体加载（见上面的清单）。

## T9 打包（2026-12-24）

- **MSI 防火墙规则（D30，首选方案成功，不用退到 `netsh`）**：`desktop/src-tauri/wix/firewall.wxs` 用 `WixFirewallExtension` 的 `FirewallException`，挂在打包器主程序文件 `Id="Path"` 上（`Program="[#Path]"`），`Profile="private"`、`Scope="any"`，TCP 一条（不限端口）、UDP 5353 一条；组件 `LocalClipFirewall` 用 `tauri.conf.json` 的 `bundle.windows.wix.fragmentPaths` / `componentRefs` 引入。打包器按 fragment 里的 `fire:` 命名空间自动加载 `WixFirewallExtension.dll`（读过 tauri-bundler 2.11.1 源码确认）。`bundle.targets` 改为 `msi`、`app`、`dmg`，不出 NSIS。
- **CI 安装冒烟**（windows-latest，「MSI install smoke (firewall rules)」）：`msiexec /i … /qn` → `netsh advfirewall firewall show rule` 打印规则，再用 `Get-NetFirewallRule` 逐条断言：正好 2 条，入站、允许、启用，配置文件只有 Private，程序都是 `C:\Program Files\LocalClip\localclip-desktop.exe`，TCP 一条、UDP 5353 一条 → 启动已安装的 exe，10 秒后仍在运行 → `msiexec /x … /qn` → 规则为 0 条、exe 已删除。run 51569961080（`fb1b2d7`）全部通过。
  - 第一次（`a67d421`）失败：已安装的 exe 启动后立即以 0 退出。原因是前一步 Launch check 用 bash `kill` 停 release exe，在 Windows 上没停掉，单实例插件让新启动的 exe 交给旧实例后退出。冒烟步骤现在启动前先列出并停掉残留的 `localclip-desktop` 进程（日志里会打印路径），`fb1b2d7`。
  - 规则带「Edge traversal: Yes」，这是 WiX 3 `FirewallException` 的默认值，WiX 3 没有属性能关掉（WiX 4 才有 `EdgeTraversal`）。只在 Private 配置文件下生效，局域网场景影响很小。这一版接受，和组码 PAKE 一起列为公开发布前要评估的项（已记进方案 §12 风险）；真机上看到时不用当作异常。
- **Mac**：
  - `desktop/src-tauri/Info.plist`（打包器合并进 `LocalClip.app`）：`NSLocalNetworkUsageDescription`「LocalClip finds your other devices on this network to sync the clipboard.」、`NSBonjourServices` = `_localclip._tcp`（§7.4）。
  - `scripts/build_macos_app.sh` 重写（原来是 Phase 4 之前的 SPM 脚本）：`npm ci` → `npx tauri build --bundles app,dmg`，`APPLE_SIGNING_IDENTITY` 默认取钥匙串里第一个「Apple Development」身份，清掉公证相关环境变量（不公证，D28），最后 `codesign --verify --deep --strict` 并打印签名信息。
  - 测试 Mac 上跑通：`LocalClip.app` 由 Apple Development 证书签名，开了 hardened runtime，`codesign --verify --deep --strict` 通过；没有公证票据（`stapler validate`：没有 ticket），`spctl -a` 判 rejected，这是不公证的预期结果，第一次打开要在「系统设置 → 隐私与安全性」里点「仍要打开」（进手动测试清单）。`LocalClip_0.4.0_aarch64.dmg`（约 5 MB，`hdiutil verify` 校验和有效；dmg 本身不签名）。release 二进制里搜不到任何调试钩子字符串。只出 arm64（构建机是 Apple 芯片，D35，已接受）；**公开发布前要改出 universal（arm64 + x86_64）包**（已记进方案 §12 风险）。
  - dmg 不进仓库，也不放 CI（证书不进 CI，D28）。CI 的 macOS job 照旧出未签名的 `.app` 和 dmg，只用来确认能打包。
- **Windows 构建脚本** `scripts/build_windows_app.bat`：`npm ci`，`npx tauri build --bundles msi`（只出 MSI，不签名，D23）。
- 产物位置：Mac dmg 在 `desktop/src-tauri/target/release/bundle/dmg/LocalClip_0.4.0_aarch64.dmg`（T10 交付时重新打一次）；Windows MSI 在 CI artifact `localclip-desktop-windows-latest`（保留 14 天）。
- CI 偶发：`a67d421` 的 core (windows-latest) 里 `two_node` e2e（真实 mDNS）失败一次（「A should receive the clip within 10s」），`fb1b2d7` 上通过；这次提交没改 `core/`。和 T6–T7 那次桌面单测的偶发不是同一个测试，记下来，再出现就报告。

## T10 验收（2026-12-24）

自动化部分只做不占前台、不动鼠标键盘的检查（下面）；需要点界面、看界面或看手感的项整理在 **`docs/v0.4.0/manual-test-checklist.md`**（Mac 清单 M1–M18 + F1–F8，Windows 清单 W1–W16，每项写了怎么操作、什么算通过）。

### 深色模式（D34，`7c01290`）

- 读设计系统的变量集合：`LocalClip / Color` 有 Light、Dark 两个 mode（36 个颜色变量都有 Dark 值），`LocalClip / Dimension` 只有一个 mode。阴影是效果样式，没有 mode，深浅色共用。
- `tokens.css`：`color-scheme: light dark`；Light 值留在 `:root`，Dark 值逐个 token 写进 `@media (prefers-color-scheme: dark)`，全部照设计系统的 Dark 值，没有自己定的颜色。
- 图标（设计稿导出的 SVG，颜色写死成 Light 值）：先在设计稿里核对了每个图标实例绑定的颜色变量（主组件绑 `text/primary`，实例覆盖成 `text/secondary`、`text/tertiary`、`status/*`、`platform/*`、`content/*`、`bg/brand-subtle` 等；白色在不同位置分别是 `text/on-brand`、`text/on-inverse`、`bg/surface`），每个 SVG 里加一段 `@media (prefers-color-scheme: dark)` 的样式，把它用到的 Light 值换成同一个 token 的 Dark 值。Logo 是品牌图形（设计稿里是原始颜色、没有绑定变量），深浅色不变。
- 两处原来写死的颜色改用 token：开关的圆钮（设计稿里 `Switch/Knob` 绑的是 `bg/surface`）、组码复制按钮的底色（`text/on-inverse` 12%，悬停 20%）。
- 无头浏览器按深色渲染（Chrome `--force-dark-mode`）逐个状态看过：Joined、Empty、Waiting、设置页（含权限提示）、Toast、Stop syncing 弹框、设备菜单、错误横幅。深色下组卡片是浅底深字，因为它用的是 `bg/inverse`（Dark 值 `#f4f6f8`）和 `text/on-inverse`（Dark 值 `#0e1a24`），按设计系统变量就是这样。真窗口里的样子进手动测试清单 M17。

### 文案（`7c01290`）

- 主面板权限提示的链接改为「Set up access」；`waiting_for_devices` 的说明改为「Not seeing your other computer? Allow LocalClip in System Settings → Privacy & Security → Local Network.」，在「Allow LocalClip in」前换行，字号不变。T8 一节的文案表已标成已定。

### 自动化（§10.1，测试 Mac）

| 项 | 结果 |
|---|---|
| `core` `cargo test` | 33 个通过 |
| `core` `cargo test --test two_node -- --ignored` | 1 个通过 |
| `desktop/src-tauri` `cargo test` | 50 个通过，4 个 ignored |
| `npm run check` / `npm test` | 0 错误（1 个旧的 tsconfig 警告）/ 8 个通过 |
| `smoke_two_processes.sh` / `smoke_reconnect_kick.sh` / `smoke_v1_incompatible.sh` | 全部 PASS |

### 自动化验收项（§10.2「Mac 部分」）

方法：用带调试钩子的 release 构建（`CARGO_PROFILE_RELEASE_DEBUG_ASSERTIONS=true cargo build --release`，单独的 target 目录，不进安装包），从终端直接启动二进制（不打开面板、不点托盘），用 `LOCALCLIP_DEBUG_JOIN_CODE` 加入 CLI 的组，用 `LOCALCLIP_DEBUG_STDIN` 的 `state` 读 UiState。剪贴板用 `pbcopy` / `pbpaste` / `osascript`，开始前保存了剪贴板文本、结束后恢复。开始前删掉了钥匙串条目和 `~/Library/Application Support/com.localclip.desktop`。脚本在仓库外，21 项全部通过：

| 验收 | 结果 |
|---|---|
| 入组 | 调试钩子加入后 1.6 秒 CLI 看到本机上线；UiState `status=syncing`、`syncing_count=2` |
| 2 文本 | Mac→CLI 5 次：127、69、95、96、76 ms（从 `pbcopy` 到 CLI 打印出来，含最多 300 ms 的 `changeCount` 轮询）；CLI→Mac 5 次：32、32、29、23、23 ms（从 CLI 收到输入到 `pbpaste` 读到）。时间用脚本外部计时（每 20 ms 查一次），比看日志时间戳更严。都远低于 2 秒 |
| 3 图片 | 1920×1080 截图样 PNG Mac→CLI 327 ms；1800×1800 噪点 PNG（13.0 MB）Mac→CLI 290 ms；1700×1700（11.6 MB）CLI→Mac 240 ms 写进剪贴板；3100×3100（38.5 MB）不发送，日志「image not sent」，UiState 出现 Warning Toast「Image too large to sync (max 32 MB).」，CLI 没收到 |
| 4 不回弹 | Mac 复制了 7 次（5 文本 + 2 图），CLI 正好收到 7 条，没有回声；应用日志 6 次「skipped our own clipboard write」（收到的内容写入后自己的监听跳过）；最近列表 3 条、无重复，来源分别是 CLI 和本机（较早的两张图和最新那张加起来超出 16 MiB 的重新复制预算，按 T6 的规则从最旧丢原文，`recopy_available=false`） |
| 5 常驻 | 上面全部在面板从未打开的情况下完成（Rust 侧一直在同步，D9） |
| 8 隔离 | 另一组码的 CLI 发的文本没写进 Mac 剪贴板；Mac 复制的内容它没收到；它始终没看到本机或本组 CLI 上线 |
| 13 版本不兼容 | `ca7e24e` 的 v1 CLI 用同一组码启动：UiState 里它 `needs_update=true`，`incompatible_notice`「old-cli is running an older LocalClip. Update it to sync.」，`syncing_count` 不算它；v1 那边始终没有上线，Mac 复制的内容也没收到 |
| 9 重启保持 | 退出后不带加入钩子重启，0.2 秒后 CLI 看到本机重新上线，同步正常；`state.json` 的字段只有 `autostart, blocked, device_id, device_name, group_id, has_group, paused, port, schema`，没有组码、没有 `gfp` 字段、也没有组指纹的任何 6 字符片段；两次运行的应用日志里没有组码，也没有组指纹的 6 字符片段（组指纹从 CLI 的 mDNS TXT 记录读出，`dns-sd -L`） |
| 10 ① | 权限状态机单测（`perm` 7 个）在上面的 `cargo test` 里通过 |
| 12 内存 | 见下「内存（验收 12）」 |

### 内存（验收 12，自动化部分）

方法：同上的带钩子 release 构建，从终端启动、面板从未打开（D9，没有 WebView 进程），空闲后用 `footprint -p` 读整个进程的 footprint。

- **场景 ①（刚启动后空闲 30 分钟）：43 MB**（启动时 41 MB）。通过（≤ 80 MB）。
- **场景 ②（先收一张 31.0 MiB 的 PNG 和约 200 KB 文本，再空闲 30 分钟）：修复前 121 MB，不通过**（收完时 263 MB）。
  - 诊断：连续收 3 张约 31 MiB 的图，每张之后等 90 秒，footprint 41 → 129 → 201 → 274 MB，每张涨约 72 MB 且不回落（`Malloc Large` 每张 +41 MB、`Foundation` 每张 +31 MB），是泄漏，不是一次性占用。原因：macOS 上写剪贴板（tokio 工作线程）和读回自检（轮询线程）都在没有 autorelease pool 的长寿命线程上调 arboard，它为图片生成的 `NSImage` / TIFF 数据是 autorelease 的，永远不释放。
  - 修复（`clip.rs`）：新增 `clip::pooled`，macOS 上用 `objc2::rc::autoreleasepool` 包住每次剪贴板读写（`Host::write_text`、`Host::write_png`、`Host::take_local`、Allow access 的那次读取），其他平台原样执行。修复后同样收 3 张：41 → 103 → 72 → 73 MB，不再增长（稳定在约 72 MB：`Foundation` 31 MB，和当前剪贴板里这张图的大小一致；`Malloc Large` 22 MB）。`cargo test` 和真实剪贴板测试都通过。
  - **修复后的 30 分钟空闲数字进手动测试清单**（M18 ②，通过标准 ≤ 80 MB）：长时间测试会读写真实剪贴板，要在没人用的机器上测。修复前的 30 分钟数字和修复后的 90 秒数字都在上面。
- 开关过面板之后的内存（含 WebContent）：手动测试清单 M18 / W12。

### 安装包

- Mac：用 `scripts/build_macos_app.sh` 重新打包（含深色模式、新文案和上面的内存修复）：`desktop/src-tauri/target/release/bundle/dmg/LocalClip_0.4.0_aarch64.dmg`，5,107,805 字节，SHA-256 `121d06da3457f15c385a6f8165d2111f310b7fb186e6fc70dd6973714b3f3c72`；Apple Development 签名、hardened runtime，`codesign --verify --deep --strict` 通过，release 二进制里没有调试钩子字符串，`hdiutil verify` 通过。dmg 不进仓库。
- Windows：CI run 51575873945（`df64657`，四个 job 全绿，含 MSI 安装冒烟和真实剪贴板测试 PASSED）的 artifact `localclip-desktop-windows-latest`（`LocalClip_0.4.0_x64_en-US.msi`，2027-01-07 过期）：https://github.com/MonCycleLab/local-clip/actions/runs/51575873945 。内存修复只改 macOS 路径；这次提交的 CI 出的 MSI 也可以用，见报告。

## T11 收尾（2026-12-24）

- ① 退役 SwiftUI Mac 版（§8）：**暂不做**。`desktop-macos/LocalClipMac/` 保留。
- ② docs 同步（§11.1）：`b9aef73`（06 协议 v2，删 `smoke_macos_gui.sh` / `smoke_macos_image.sh`，CI 启动检查在 Windows 上改用 taskkill）、`a9f0aff`（04）、`a943373`（02 / 03 / 05 / 07 / 08、phase 说明、README、`desktop/README.md`）。
- ③ 根目录 `AGENTS.md` §11.3：本分支只改了 §6（`106c503`）。
- ④ 重新生成 xcframework 和 jniLibs：**挪到手机版本**。v0.4.0 不动 `desktop-macos/vendor/` 和 `mobile-android/.../jniLibs/` 下的二进制，它们仍是 v1 时的构建（`ca7e24e`），和 v0.4.0 桌面端不兼容。下一阶段手机版本重新定方案时，第一步就是重新生成它们。
- core `two_node` e2e：`b9aef73` 的 Windows CI 上偶发失败（job 159534820666：A 10 s 内没收到剪贴板内容，其余单测全过）。只改测试：保留 Windows 上的真实 mDNS（macOS 仍是回环），发现和接收的等待各放宽到 30 s，日志打出实际的发现耗时和收到耗时。各平台实际耗时见下。
  - Windows（真实 mDNS）：run 51617799312 发现 791 ms、收到 3.2 ms；run 51618421115 发现 859 ms、收到 2.9 ms。
  - macOS（回环）：run 51618421115 发现 1.6 ms、收到 1.8 ms。测试 Mac 回环：发现 1.4 ms、收到 1.3 ms。
  - 结论：正常情况下发现不到 1 s、收到只要几毫秒。`b9aef73` 那次失败时 A 已经看到 B 在线，卡在"收到"这一步，10 s 都没收到，更像是这条内容丢了，而不是慢了；放宽到 30 s 不一定能消除它。现在等待期间 A 收到的其他事件（比如掉线、重连）都会打进日志，再出现时可以据此定位。

## T12 同一实例的重复连接（2026-12-25）

- 原因确认：失败的 run 51622150845 里用的是真实 mDNS（windows-latest），只有 `device_id` 小的一方（alpha）会拨号，`test-support` 的静态对端没开，所以两条连接都是 A→B 同方向，是 `maybe_dial` 在第一条还没完成 Hello 时又拨了一条，不是交叉互拨。
- 实现（D36）：
  - ① `Inner::dialing` 记正在拨号的 `device_id`；`maybe_dial` 在原有检查之后登记，已登记就返回；`DialGuard` 随拨号任务一起被 drop（拨号和它建立的会话结束、失败、取消、shutdown 中 abort），把 `device_id` 移除。
  - ② `crypto::conn_id` 取两个握手随机数按字节序小的在前拼成的 32 字节，`derive_session_key` 改用它做 salt（值不变）；`EncryptedStream::conn_id()`，`PeerSlot` 记下。握手和 Hello 不变。
  - ③ `instance_id` 相同：新连接的 `conn_id` 更小就静默替换（和 D25 同一条路径，不发事件），否则关新连接；`instance_id` 不同或为空照 D25。
- 单测（核心 36 个全过）：
  - `transport::both_ends_compute_the_same_conn_id`：两端 `conn_id` 相等。
  - `same_instance_duplicate_smaller_first_keeps_first` / `same_instance_duplicate_smaller_second_replaces_first`（替换原来的 `same_instance_duplicate_is_dropped`）：用固定的握手随机数决定哪条 `conn_id` 小，两种到达顺序都只留小的那条、只有一次 `PeerOnline`、没有 `PeerOffline`、之后的广播走留下的那条。
  - `maybe_dial_runs_one_dial_per_peer`：第一条拨号还在等 Hello 时再调两次 `maybe_dial`，不会发起第二条连接；第一条结束后能再拨。
  - D25 的 `new_instance_replaces_stale_session_without_flapping` 照旧通过。
  - 修复前（把 ①③ 临时撤回）跑同一组测试：`same_instance_duplicate_smaller_second_replaces_first` 和 `maybe_dial_runs_one_dial_per_peer` 失败，`smaller_first` 通过（旧行为在这个顺序下本来就对）。
- `two_node`：等待收内容期间 A 一旦看到 B 离线就判失败（「上线后马上离线」）；CI 里两个 runner 各连跑 20 次。
- 本地：核心测试、桌面 `cargo test`（50 过 4 忽略）、回环 `two_node` 5 次、回环模式的 `smoke_two_processes.sh` 和 `smoke_reconnect_kick.sh` 都通过。
- 范围：xcframework 和 jniLibs 不重新生成（`vendor/` 和 `jniLibs/` 不动，挪到手机版本）；dmg 和 MSI 不单独打包交付，用 CI 产物，手动测试清单已写明。


## 整版细查后的修复（2026-12-25）

- **握手超时**：`dial()` 和 `handle_inbound()` 里的 `transport::handshake` 包 5 秒超时（`HANDSHAKE_TIMEOUT`），超时按拨号失败处理，拨号集合里的这个设备随之清掉，下一轮重连扫描会再拨。单测 `silent_handshake_times_out_and_frees_dial_slot`：对端 accept 后一直不发握手，4 秒时还在拨号，5 秒后被清掉，之后 `maybe_dial` 会再拨。
- **D25 替换时名字或平台变了**：静默替换会话时，如果新会话的设备名或平台和旧的不同，补发一次 `PeerOnline`（仍不发 `PeerOffline`）。单测 `new_instance_with_new_name_emits_peer_online_once`。
  - 修复前（把这两处临时撤回）这两个新单测都失败。
- **Windows 公用网络**：防火墙规则只放行专用网络，不放开公用网络。Windows 上 `waiting_for_devices` 时，组卡片下方显示「Not seeing your other computer? Set this network to Private in Windows Settings.」，位置和样式同 Mac 的本地网络提示。README 的 Windows 段和手动测试清单写明网络须设为专用；清单加 W17（公用网络）。
- **Windows 托盘点击**：面板开着时点托盘，系统先让面板失焦收起，再送来这次点击，原来会马上又打开。先做成「失焦收起后 300 ms 内的托盘点击不打开」，复审后改为：左键按下时记下面板是否可见，松开时按这个值决定（按下时开着就关、已被失焦收起就不动；按下时关着就开；没收到按下就按当前状态切换），不再依赖时间窗口（`panel::tray_click`，单测覆盖全部组合）。清单加 W18。
- **日志测试的片段长度**：保持查 6 位片段，不改成 4 位。试过 4 位：带时间戳的 trace 日志 5 次里有 2 次误中（命中的是微秒数）；去掉时间戳再跑 15 次没有误中，但日志里每次约有 66 个不同的 4 位十六进制片段（随机 id、端口等），按 13 个窗口算每次约 1.3% 误报，CI 上会偶发失败。6 位时同样的估算约为百万分之一以下。

## T13 剪贴板权限 `default` 的慢读保护（D37，2026-12-25）

- `perm.rs` 仍是纯函数：`after_read` 和 `after_user_read` 多一个参数「这次是不是慢读」；计数改名 `slow_reads`，只有读完仍是 `default` 且是慢读才加 1，快读或查到别的值清零；连续 `SLOW_READS_LIMIT`（2）次转 `needs_allow`。
- 慢读判断 `perm::is_slow_read(elapsed, bytes)`：耗时 ≥ `PROMPT_READ_MS`（1000 ms）且数据 ≤ `SLOW_READ_MAX_BYTES`（1 MiB）。计时在 `clip::read_timed`：从第一次取内容的调用开始到读完；数据量是读到的 UTF-8 文本字节数或 RGBA 字节数，没读到为 0。后台读取和 Allow access 那次读取都走它。
- Allow access 之后：`alwaysAllow`，或仍是 `default` 但不是慢读 → `ok`、恢复后台读取；仍是 `default` 且是慢读 → 保持 `needs_allow`，按钮变 Open System Settings；其他值按状态表。`needs_allow` 里每 2 秒查到 `default` 不自动恢复，查到 `alwaysAllow` 恢复。
- 复审补充：Open System Settings 状态下（点过 Allow access 后仍是 `needs_allow`）多一个次要按钮「Try again」，点了再做一次和 Allow access 相同的读取，再走一次 `after_user_read`；系统没弹框、这次读得快就回到 `ok`，不用重启（`PermState::can_retry`、`UiState.clipboard_retry`，单测 `try_again_after_open_settings`）。`alwaysDeny` 时不显示。
- 调试钩子：debug 构建读 `LOCALCLIP_FAKE_READ_DELAY_MS`，在 `read_timed` 的计时范围内先睡这么久。`LOCALCLIP_DEBUG_STDIN` 加两个命令：`read-delay <ms>` 运行中改延迟，`allow` 等于点 Allow access。CI「Release build excludes debug hooks」加了 `LOCALCLIP_FAKE_READ_DELAY_MS`。
- 单测（`perm.rs`）：`default` 下连续 20 次快读一直是 `ok`；2 次慢读后 `needs_allow`；慢、快、慢交替不触发；> 1 MiB 的读得慢也不计；从慢读保护点 Allow access 的快读、慢读、`alwaysAllow`、`alwaysDeny`；`needs_allow` 里每 2 秒查到 `default` 不恢复、`alwaysAllow` 恢复；`ask`、`alwaysDeny` 不看读取快慢；`is_slow_read` 的边界（999 / 1000 ms，1 MiB / 1 MiB + 1）。
- **模拟**：会读写剪贴板，不在测试 Mac 上跑。改成 CI 上的真实剪贴板测试 `clip::tests::clipboard_default_guard_simulation`（`#[ignore]`，由「Clipboard round trip」一步在两个 runner 上跑）：模拟 `default`，延迟 0 时连复制 20 次都被读到；延迟 1500 ms 时第 2 次之后不再读；延迟改回 0 后走 Allow access 的读取，回到 `ok`，之后的复制又能读到。和方案的区别：只走读取和状态机，不起 App、不接 CLI 对端，「发出去」以「被读到」代替（读到之后的发送路径和其他复制相同）。
- **CI 采数**：新 job `clipboard-probe` 在 `macos-15`、`macos-26` 上各跑一次只读探针（`perm::tests::access_probe_prints_behavior_and_read_time`），打印系统版本、`accessBehavior`、读一次文本的耗时和字节数（不打内容），写进 job summary；不卡关，没有剪贴板时记 SKIPPED。读之前先打印 `PROBE read_start`，先读一次原内容、写一段短文本再计时读，读完把原内容写回；探针这一步限时 3 分钟（被系统拦住等弹框时不会挂住）。**探针跑的是 `cargo test` 编出的未打包测试二进制**，不是签名的 `.app`，系统对它的权限判断可能和正式 App 不同，结果只作参考。
- 真机：手动测试清单加 M19（15.x / 26.x 默认状态下连复制 10 次）。
