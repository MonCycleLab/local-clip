# LocalClip v0.4.0 技术方案：桌面统一 + 协议 v2

> 状态：**定稿**（已按单轮复核修订，见 §13）　日期：2026-12-23，2026-12-24 更新
> 2026-12-24 按 T0 结果和开发中的 11 条疑问修订（D26–D30），U1 已关闭，v0.4.0 没有未决项。正式发布前的签名和公证是发布前待决（§1.3），不在 v0.4.0 范围。
> 2026-12-24 按 T6–T7 的实现同步（偏离已接受，D32–D33，§5.1、§5.5、§5.6、§6.2、§7.2、§7.4、§9、§10）。
> 2026-12-24 按 T8–T9 的实现同步（偏离已接受，D30 结果、D34–D35，§5.1、§5.3、§5.5、§7.4、§7.7、§8、§9、§10.3、§11.3）。深色模式是 T10 交付前必补项（D34）。
> 2026-12-24 深色模式已在 T10 做完（`7c01290`，D34、§5.1、§7.7、§9、§10.3）。
> 2026-12-25 剪贴板权限 `default` 的防反复弹框保护改为看读取有没有被系统拦下来（D37，§6.2、§9 T13、§10.2 验收 10、§12）。
> 2026-12-25 整版粗查后补记：T11 的 SwiftUI Mac 版退役暂不做（D14、§8）、AGENTS.md 只改了 §6（§11.3），T1–T4 实现时的补充（§4.5、§4.6、§5.2）。
> 2026-12-25 同一实例的重复连接改为两端按同一个 `conn_id` 留同一条（D36，替代 D25 的「相同时留旧的」，§3.3、§9 T12、§12）。
> 需求和验收标准见 [prd.md](prd.md)。本文只讲「怎么做」，不改需求。
> 基线：`origin/main` @ `ca7e24e`，分支 `0.4.0`。

---

## 0. 目标复述与约束

**要做的**：macOS 和 Windows 跑同一个 Tauri 2 + Svelte 应用，常驻菜单栏或托盘，按设计稿的桌面主面板实现弹出面板；同组设备之间后台自动同步文本和图片；协议升到 v2，进入在线状态前先校验版本，遇到旧版设备不配对并提示升级，同时为「拉取最新一条」和文件通道预留扩展点（本阶段不实现）。

**约束**：
- 项目 `AGENTS.md`：本分支**只改 §11.3 列出的几处过时内容**，放在 T11 做（D21）。其他内容不改；其他层级的 `AGENTS.md` 和任何 `CLAUDE.md` 都不动。
- `docs/` 是真相源。本方案推翻的旧决定，都要在本分支同步改 docs（清单见 §11）。
- 威胁模型不变：友好的小型 LAN。6 位码、HKDF、ChaCha20-Poly1305、TCP、无长期身份密钥，这些都保留。
- 不出网：N4.2 规定不发任何外网请求，所以字体、图标全部打进包里，不用 CDN。
- 能在开发机上先验证的先在开发机上验证（Mac + CLI 对端）。Windows 在开发阶段不用实机，全部在 GitHub Actions 上验证（D22）；需要真机的项进手动测试清单（§10.3）。

**本方案读过的代码**：`core/localclip-core/src/{node,discovery,transport,protocol}.rs`、`core/localclip-ffi/include/localclip.h`、`core/localclip-cli/src/main.rs`、`desktop-windows/src-tauri/{Cargo.toml,tauri.conf.json,src/lib.rs,src/store.rs}`、`desktop-windows/src/routes/+page.svelte`、`desktop-windows/package.json`；设计稿（03 Desktop Main）的结构和截图。

---

## 1. 已决定 / 未决

### 1.1 已决定

| # | 决定 | 依据 |
|---|---|---|
| D1 | Mac 和 Windows 统一用 `desktop-windows` 现有的 Tauri 2 + Svelte 5 工程。目录改名为 `desktop/` | PRD；现有工程已经能在 macOS 上编译 |
| D2 | 协议直接升 v2，**不兼容 v1**，也不迁移旧配置 | 产品决定 |
| D3 | PSK 派生的 salt 保持 `"localclip-group-v1"` 不变（它只是派生标签，不代表协议版本）。这样 v2 节点才能凭组指纹认出同组的 v1 设备并提示升级 | §3.2 |
| D4 | 握手版本 `HANDSHAKE_VERSION` 和应用协议版本 `PROTOCOL_VERSION` 都升到 2 | §3.1 |
| D5 | 图片在 v0.4.0 继续整帧内联传输（base64，单张上限 32 MiB），超限要明确提示。图片改走二进制通道放到文件阶段 | PRD 暂缓文件；控制在本阶段的改动量 |
| D6 | 桌面应用统一用 bundle id `com.localclip.desktop`（替换 `com.localclip.win`），版本号 `0.4.0` | 新 id 意味着 macOS 权限和钥匙串都从干净状态开始，和退役中的 SwiftUI 版（`com.localclip.mac`）互不干扰 |
| D7 | 添加码：macOS 存钥匙串，Windows 沿用现有 DPAPI 代码；配置文件里只记「有没有组」，不存码；读写失败不再悄悄生成新码，而是报错 | PRD 5；复核必改 1 |
| D8 | 首次启动没有组时进入 Empty 状态，不再自动生成组码 | PRD 验收 1 |
| D9 | 面板窗口**按需创建，收起即销毁**：空闲时不保留任何 WebView，UI 状态全部放在 Rust 里 | PRD 验收 12：内存 ≤ 80 MB，含 WebView 子进程（§5.3） |
| D10 | 「最近 3 条」只保存在内存里，不落盘；按内容哈希去重；点击「重新复制」只写本机剪贴板，不再广播 | PRD 2、4；避免剪贴板内容明文落盘 |
| D11 | 同步开关关闭 = 暂停：节点仍然在线，其他设备仍能看到本机，但本机不读剪贴板、不发送，收到的内容直接丢弃。这个状态要持久化 | PRD 6 |
| D12 | macOS 剪贴板监听不用 `clipboard-master`，改为自己用 objc2 轮询 `changeCount`（300 ms 一次），以便配合权限状态机；Windows 继续用 `clipboard-master`（`AddClipboardFormatListener`） | §6 |
| D13 | 网络变化（网卡或地址集合变了）时**干净地重启节点**，而不是在节点内部打补丁 | PRD 7；§4.3 |
| D14 | SwiftUI Mac 版的退役方式是**删除**，不是标废弃（git 历史里可以找回）。删除时机：v0.4.0 验收通过后，作为本分支的最后一个任务（T11）。**T11 时暂不删**：手动测试清单的验收还没做，`desktop-macos/LocalClipMac/` 先保留，验收通过后再按 §8 删除（见 test-record.md T11） | PRD 8 |
| D16 | **移出设备 = 软踢**（文案「Stop syncing」），只影响本机：本机拒绝和它连接、不再拨号，也不和它同步；组里其他设备不受影响。要彻底移出，就新建组。| §7.6；全组生效版本的代价见 §7.6.4 |
| D17 | **新建组 = 本机离开当前组并换新码**：其他设备不会跟着换，要在它们上面输入新码才能加入。新建组或加入别的组时，清空本机的 blocklist 和最近列表 | §7.6 |
| D18 | 桌面版的组操作和剪贴板权限提示按设计稿实现：设备行悬停出现「…」菜单，里面只有 Stop syncing；设置面板里新增 Group 分组（Start a new group、Join another group）；剪贴板权限不是允许时，设置面板顶部显示黄色提示。「Join another group」桌面和手机都要加 | §7.5、§7.6 |
| D19 | 「重新复制」的预算：文本和图片共用 16 MiB，超出的条目照常显示，但标「Too large to copy again」，不能重新复制 | §7.1 |
| D20 | v0.4.0 的补充状态按设计稿第二排「v0.4.0 补充状态」实现：剪贴板权限的 Allow access 态和 Open System Settings 态、Waiting for devices、对方是旧版、图片过大 Toast、最近列表里超过 16 MB 的条目 | §6.2、§5.6、§7.1–7.3 |
| D21 | 0.4.0 分支只改根目录 `AGENTS.md` 里 §11.3 列出的过时处，**只改这些处**，放在 T11 做。其他层级的 `AGENTS.md` 不动 | §11.3、T11 |
| D22 | Windows 开发阶段**不用实机**，用 GitHub Actions 验证（仓库公开，标准 runner 免费）：`windows-latest` 和 `macos-latest` 上跑 Rust 核心测试、前端测试、Tauri 打包，以及同一台 runner 上两个实例走本机回环的同步测试。CI 测不到的项进手动测试清单 | §9 TC、§10.3 |
| D23 | v0.4.0 的 Windows 包**不签名**，测试时手动放行 SmartScreen。正式发布怎么签不在 v0.4.0 范围 | §1.3 |
| D24 | 开发和审查分开：每批改动先粗查是否符合本方案，再细查代码。自动化测试和两轮审查都通过就合并 `main`，不逐版做人工验收；需要真机或前台才能验证的项攒进手动测试清单（§10.3），最后统一做 | §9 |
| D25 | Hello 增加 `instance_id`（每次 `Node::start` 随机生成），重复连接按它判断新旧：对方的 `instance_id` 变了，说明对方重启过，旧会话是死连接，用新连接**替换**旧会话；`instance_id` 相同才是同一实例的重复连接，~~保留旧的~~ 改为两端留同一条，见 D36。另外，所有「多久以前」的显示都用本机收到或本机复制时的本机时间，不拿对方的 `timestamp_ms` 和本机时钟比较 | §3.3、§3.5；理由见 §3.3（睡眠唤醒后的重连，以及手机阶段打开 App 即同步） |
| D26 | **U1 关闭**：macOS 27.3 实测新装 App 直接报 `alwaysAllow`，轮询和读取都不弹框，App 也不出现在「从其他 App 粘贴」列表里（test-record T0 ②）。`accessBehavior = default` 映射成 `ok`：照常后台读，真遇到收紧时由系统在第一次读时自己弹框，用户不用先点 Allow。为防止反复弹框加一道保护，见 §6.2 | §6.2、§6.3 |
| D27 | **宿主的防回写和最近列表去重改用「归一化内容哈希」**：文本按 UTF-8、换行统一成 `\n`；图片按宽、高和 RGBA8 像素算，不按 PNG 字节算。图片再加一道「刚写入后 1.5 秒内、同尺寸图片」的兜底跳过。T6 加两端「图片来回一趟后哈希一致」的测试 | §6.1 |
| D28 | **Mac 包 v0.4.0 用 Apple Development 证书签名、不公证**，只用于自己的设备和测试。Developer ID 签名和公证放到正式公开发布前（§1.3 R2） | T9、§10.2 |
| D29 | **面板窗口不用 macOS 私有 API**（不开 `macOSPrivateApi`、不做透明窗口），保留以后上 Mac App Store 的可能。改用系统原生窗口的圆角和阴影、不透明背景，和设计稿的差别写在 §5.3 | §5.3 |
| D30 | MSI 防火墙规则用 WiX fragment 实现：先用 `WixFirewallExtension` 的 `FirewallException`，不行就用 `WixUtilExtension` 的静默自定义动作调 `netsh`。T9 开头先做最小样例在 CI 上验证。**T9 结果：首选方案成功，不用 `netsh`**，见 §7.4 | §7.4、T9 |
| D31 | **组指纹不出局域网**：`gfp` 是用公开算法从 6 位码算出来的，拿到它就能在 1 秒内穷举出组码。所以：`state.json` 不再存 `group_fp`，改存和组码无关的随机 `group_id`；任何日志（核心、桌面、CLI）都不打组指纹，哪怕只打前几位。mDNS TXT 里的 `gfp` 保留，局域网内能穷举是已知限制，写进 06 和 08 | §3.2、§5.4、§5.7 |
| D32 | **网络签名有 IPv4 就只看 IPv4**：一个接口有可路由的 IPv4 时，签名里只放它的 IPv4 地址；只有 IPv6 的接口才放 IPv6 地址。macOS 会在同一接口上挂多个自动轮换的临时（隐私）IPv6 地址，全放进签名会让节点每次轮换都无故重启。只有 IPv6 的网络在 v0.4.0 不支持同步，见 §7.4 | §7.4 |
| D33 | **只在 debug 构建里存在的调试钩子**：`LOCALCLIP_DEBUG_CREATE_GROUP`、`LOCALCLIP_DEBUG_JOIN_CODE`、`LOCALCLIP_DEBUG_STDIN`、`LOCALCLIP_FAKE_ACCESS_BEHAVIOR`、`LOCALCLIP_FAKE_READ_DELAY_MS`（D37）和命令 `debug_set_access_behavior`，以及 `LOCALCLIP_DEBUG_STDIN` 下的 `read-delay`、`allow` 命令（T13），全部放在 `#[cfg(debug_assertions)]` 里，release 构建不得包含。用途只有一个：不点界面、不占开发机的鼠标也能和 CLI 对端做端到端验证。CI 检查 release 二进制里没有这些钩子，见 §9 TC | §6.2、§9 TC |
| D34 | **深色模式在 v0.4.0 范围内，T10 交付前必须补上**：T8 只拿到了设计系统的 Light 变量。不自行反色、不猜颜色：拿到设计系统的 Dark 变量再做，只改 `tokens.css` 和几个写死颜色的图标；设计系统里没有 Dark 值就先不做。补上之前固定 `color-scheme: light`。**已完成（T10，`7c01290`）**：`tokens.css` 改为 `color-scheme: light dark`，Dark 值逐个 token 照设计稿写进 `prefers-color-scheme: dark`；图标把用到的 Light 值换成同一 token 的 Dark 值，Logo 不变；开关圆钮和组码复制按钮的写死颜色改用 token。细节见 test-record.md「深色模式」 | §7.7、T8、T10 |
| D35 | **v0.4.0 的 Mac 包只出 arm64**（`LocalClip_0.4.0_aarch64.dmg`）：构建机是 Apple 芯片，包只用于自己的设备（D28）。要在 Intel Mac 上用，另出 x86_64 或 universal 包（rustup 已装 `x86_64-apple-darwin`）；正式发布出不出 universal 放到 §1.3 R2 一起定 | T9、§1.3 |
| D36 | **同一实例的重复连接，两端按同一个连接标识留同一条**（替代 D25 里「`instance_id` 相同时留旧的」；「`instance_id` 不同时新连接替换旧会话」不变）：① 本机对同一 `device_id` 同时只跑一个拨号任务；② 每条连接有一个两端算出来相同的 `conn_id`（握手两个随机数排序后拼接，不改协议）；③ `instance_id` 相同的重复连接留 `conn_id` 小的那条，新连接的更小就静默替换旧会话。原因：「留先到的」在两端可能选中不同的两条，结果两条都被关，刚连上就掉线约 5 秒并丢内容（CI run 51622150845 的 `two_node` 偶发失败）。dmg 和 MSI 不单独重打，用 CI 产物 | §3.3、T12、§12 |
| D37 | **`default` 的防反复弹框保护改为看「读取有没有被系统拦下来等用户」**：`default` 下读一段 ≤ 1 MiB 的内容耗时 ≥ 1 秒算一次慢读，连续 2 次慢读后仍是 `default` 才转 `needs_allow`；点 Allow access 后那次读取不慢且仍是 `default`，就回到 `ok`。不按系统版本区分，也不设最低系统版本：哪个版本开始默认弹框没有可靠数据，15.4 起还有开发者预览开关。这样 15.4–26.x 上系统不弹框时照常后台读，真弹框的系统上最多弹 2 次就停。替代 §6.2 原来的「连续两次读完仍是 `default` 就停」（那样在报 `default` 但不弹框的系统上，复制两次就不再发送，用户也恢复不了） | §6.2、T13、§10.2 验收 10、§12 |
| D15 | 核心改动必须保证 `localclip-ffi` 和 `localclip-jni` 仍能编译，C 头文件 ABI 不变。重新生成 xcframework 和 jniLibs **挪到手机版本的第一步**，v0.4.0 不动 `desktop-macos/vendor/` 和 `mobile-android/.../jniLibs/` 下的二进制（它们仍是 v1 时 `ca7e24e` 的构建，和 v0.4.0 桌面端不兼容；见 test-record.md T11）。v0.5.0 落实：T4 接口定下后重新生成并提交一次，T12 再生成一次（docs/v0.5.0/plan.md） | AGENTS.md §8 |

### 1.2 未决（不写成既成事实，需要谁定写在后面）

| # | 问题 | 我的建议 | 谁定 |
|---|---|---|---|
| — | 目前没有未决项。U1 已由 D26 关闭 | — | — |

U2（Windows 签名）已由 D23 关闭，正式发布的签名方式移到 §1.3；U6（Windows 实机）已由 D22 关闭。

### 1.3 发布前待决（不在 v0.4.0 范围）

| # | 问题 | 候选 | 谁定 |
|---|---|---|---|
| R2 | Mac 正式公开发布：申请 Developer ID Application 证书、配置公证凭据，出能公证的 dmg（v0.4.0 只用 Apple Development 签名、不公证，D28）；同时定要不要出 universal 包（v0.4.0 只出 arm64，D35）。如果走 Mac App Store，还要另做沙盒和 App Store 签名，届时单独评估 | 发布前 |
| R1 | Windows 正式发布时怎么签名 | **A. 微软商店个人开发者账号**（免费）：商店会给 MSIX 包重新签名，所以我们自己不需要证书。注意：商店也收 MSI/EXE，但那条路要求安装包本身已经用受信任的证书签好，商店不代签，所以想要免费签名就得出 MSIX 包。<br>**B. SignPath Foundation**：给开源项目免费签名，需要申请（条件以 SignPath 官网为准，一般要求开源许可证、在 CI 上从源码构建）。签名在 GitHub Actions 里通过它的 Action 完成，产物仍是现在的 MSI。接入约 0.5–1 天，主要是申请和审批的等待 | 发布前 |

**如果选 A，Tauri 2 出 MSIX 要多做什么**（Tauri 2 的打包器目前只出 MSI 和 NSIS，不出 MSIX；Tauri 官方的商店指南走的是 MSI/EXE 路线）：
- 用微软的 `winapp` CLI（或 Windows SDK 的 `makeappx`）把 `tauri build` 出来的 exe 和资源打成 MSIX：写 `Package.appxmanifest`（Identity 和 Publisher 用 Partner Center 分配的值），准备几种尺寸的磁贴和商店图标。
- 打包应用里有几处行为和 MSI 不一样，要改：
  - 开机自启改用清单里的 `StartupTask` 扩展，不再写注册表 Run 项（autostart 插件的做法在打包应用里不可靠）。
  - 防火墙规则写在清单的 `FirewallRules` 扩展里，代替 MSI 安装时写入的规则（§7.4）。
  - 核对 `app_config_dir` 在打包后的实际路径（MSIX 会把 AppData 重定向到包目录），DPAPI 不受影响。
- CI 里加一个出 MSIX 的 job，并在 runner 上用 `Add-AppxPackage` 装一次做冒烟（商店提交的包不用自己签，本地冒烟可以用自签测试证书）。
- 首次在 Partner Center 填写商店页面、隐私说明、年龄分级，并过审核。
- 工作量估计：开发和 CI 约 **2–3 天**，另加商店审核的等待时间。这是估计，选定后要先做一次最小样例再确认。

---

## 2. 改动总览

```
core/localclip-core      协议 v2、版本校验、生命周期（shutdown / pause）、新事件
core/localclip-cli       跟进 v2；新增 --paused、打印不兼容事件；用于分组隔离和旧版测试
core/localclip-ffi|jni   内部跟进（lc_node_free 调用 shutdown）；C 头文件不变
desktop-windows/ → desktop/   统一桌面应用（Tauri 2 + Svelte 5）
desktop-macos/LocalClipMac    T11 删除（LocalClipKit 和 iOS target 保留给移动阶段）
docs/                    见 §11
scripts/                 更新冒烟脚本（Mac 和 Windows 的 bash 都能跑），删除 SwiftUI Mac 相关脚本，新增桌面构建脚本
.github/workflows/ci.yml 新增：macOS 和 Windows 两个 runner 上的测试和打包（§9 TC）
AGENTS.md                T11 只改 §11.3 列出的几处（D21）
```

---

## 3. 协议 v2（`docs/06-protocol-spec.md` 要按本节重写）

### 3.1 版本号与发现

| 位置 | v1 | v2 |
|---|---|---|
| 握手明文 `version(4 LE)` | 1 | **2**。不匹配就关闭连接，这一步还没有加密 |
| mDNS TXT `v` | 写死 `"1"` | 写成 `PROTOCOL_VERSION`，即 `"2"` |
| mDNS TXT 新增 `os` | — | `macos` / `windows` / `linux` / `android` / `ios` / `cli`，给 UI 显示平台 |
| `Hello.protocol_version` | 发了，但对方不检查 | 必须等于 2，否则关闭连接并发出 `PeerIncompatible` |

**为什么握手版本也要升**：如果只在 Hello 里校验，v1 不检查对方的 `protocol_version`，会把 v2 设备当成在线，然后被 v2 断开，再每 5 秒重连一次，v1 那边的界面就会在线和离线之间来回跳。握手版本升到 2 以后，v1 在握手阶段就会断开，永远进不了在线状态（验收 13）。

**v2 怎么认出旧版并提示**：
1. 发现阶段：TXT 里 `gfp` 等于本组、但 `v` 不等于 `"2"`（缺省按 1 处理），就发出 `DiscoveryEvent::Incompatible { device_id, device_name, version }`，节点**不去拨号**。
2. 入站连接：握手时发现对方版本不是 2，记一条限频日志（每个 IP 每分钟最多一条），不发事件（这时还不知道对方名字）。
3. 握手通过但 Hello 不合格（版本或 `channel` 不对）：关闭连接，用 Hello 里的名字发出 `PeerIncompatible`。

UI 把不兼容设备单独列出来，并提示「需升级」；不计入在线数，也不同步（§7.3）。

### 3.2 PSK 与组指纹
- 派生方式完全不变：salt 仍是 `localclip-group-v1`，info 仍是 `psk`，`gfp = SHA-256(PSK)[..8]`（见 D3）。
- 在 06 里补一句说明：`-v1` 是派生标签，不随协议版本变。将来真要换派生方式（比如 Argon2），要同时换 salt，并接受那时认不出旧组设备。
- **已知限制：局域网内可以离线穷举组码（D31）**。PSK 和 `gfp` 都是用公开算法（HKDF 加固定 salt、SHA-256）从 6 位码算出来的，组码只有 10^6 种。所以：
  - 同一局域网里任何人收到 mDNS 广播里的 `gfp`，不用等任何连接，1 秒内就能穷举出组码；
  - 抓到一次握手（两个公开 nonce 加第一帧密文）也能用同样的办法穷举。
  这和现有威胁模型「友好的小型 LAN」一致（06 原来的安全表已经写了「离线暴力破解约 10^6，但攻击者必须先在 LAN 上」），v0.4.0 不改协议。06 原文「因为是哈希后的截断，本身不暴露 PSK」这句**不对**，要改掉，改成上面的说法；08 风险表加一行。
  - 真正要堵住这条路，得把握手换成 PAKE（比如 CPace 或 SPAKE2），让低熵的码不能被离线验证。**单纯换 Noise 解决不了**：Noise 的 PSK 模式同样能用 10^6 个候选码离线验证。这件事和 Phase 5 的 Noise 升级一起评估。
  - 由此推出的约束：`gfp` 只能出现在局域网广播里，**不能离开局域网**：不写日志（用户会把日志贴进公开的 issue），不写配置文件，不进崩溃报告。见 §5.4。
- Hello 里的 `group_fingerprint` 在加密通道里传，能解开它的人本来就知道组码，不构成额外泄露。其他明文字段（TXT 里的 `id`、`name`、`v`、`os`，握手的 nonce）都和组码无关。

### 3.3 Hello（v2）

```json
{ "type": "Hello",
  "protocol_version": 2,
  "device_id": "…",
  "device_name": "…",
  "group_fingerprint": "<hex>",
  "platform": "macos",          // 新：同 TXT os
  "app_version": "0.4.0",       // 新：只用于展示和日志，不参与兼容判断
  "channel": "control",         // 新：本阶段只接受 "control"；"data" 预留给文件通道
  "capabilities": [],           // 新：本阶段为空；预留 "latest"、"files"
  "instance_id": "<16 位 hex>"   // 新：每次 Node::start 用 OsRng 生成，见下文（D25）
}
```

- 新字段在反序列化时都加 `#[serde(default)]`。
- `channel` 不是 `"control"` 时关闭连接。将来文件通道用同一套握手，再在 Hello 里声明 `channel:"data"` 并带上传输任务 id，这正是 复核必改项 4 要求的「明确区分控制和文件用途」。
- `capabilities` 用来协商可选能力。v2 内部以后加功能不再升主版本，只加 capability。
- **`instance_id` 和重复连接的处理**（D25）：
  - 现状：Hello 之后如果已经有同一 `device_id` 的活会话，就丢掉新连接，保留旧的。问题是，对方睡眠、断 Wi‑Fi 或者手机 App 被挂起时不会发 FIN，本机这边的旧会话要等 15 秒心跳超时才会断。这 15 秒里对方重连过来的新连接全被丢掉。Mac 睡眠唤醒、网络恢复后重启节点（§7.4）都会碰上，可能吃掉验收 7 的 15 秒预算；手机阶段「打开 App 即同步」更是每次都会碰上。
  - v2：会话记下对方 Hello 里的 `instance_id`。新连接的 Hello 到达时，如果已有同一 `device_id` 的活会话：
    - `instance_id` **不同** → 对方重启过，旧会话已死。关闭旧会话，新会话接管（复用现有的 `session_id` 判断，旧会话收尾时不能把新会话标成离线）。界面上这台设备保持在线，**不发** `PeerOffline` / `PeerOnline`，避免闪烁。
    - `instance_id` **相同** → 同一对端实例的重复连接，按 D36 留 `conn_id` 小的那条（见下一条）。
  - 缺少 `instance_id`（`serde(default)` 为空字符串）按「不同」处理。
- **同一实例的重复连接**（D36，T12）：
  - 问题：原来的做法是两端各自「留先到的那条，关后到的」。两条连接在两端完成 Hello 的先后可能相反：A 留了第 1 条、B 留了第 2 条，各自关掉另一条，结果两条都断了。A 上线约 2 ms 就收到 `PeerOffline`，要等下一轮重连扫描（5 秒）才恢复，这期间对方发的内容丢失。
  - 代码里会产生重复连接的路径：只有 `device_id` 小的一方拨号，但 mDNS 对同一设备会多次发 `Found`，加上每 5 秒一次的重连扫描，都会调 `maybe_dial`；`maybe_dial` 只在已有活会话时才不拨，第一条连接还在握手或等 Hello 时会再拨一条。另外 `test-support` 的静态对端两边会互拨，手机阶段任一方都可以主动拨入（§3.7），这两种也会产生重复连接。
  - ① **同一对端只跑一个拨号任务**：`Node` 维护一个「正在拨号」的 `device_id` 集合。`maybe_dial` 在原有检查之后、spawn 之前登记，已登记就直接返回。`dial_any` 的整个生命期都占着（包括它建立的会话，直到会话结束），用 drop guard 移除，所以成功、失败、取消、shutdown 中途 abort 都会移除。这样桌面之间不会再自己拨出重复连接。会话活着时本来就不需要再拨；对端静默消失时要等 15 秒心跳超时才能重拨，和原来「已有活会话就不拨」一样。`test-support` 的静态对端是按地址拨的，Hello 之前不知道对方的 `device_id`，所以不进这个集合，仍用原有的按地址 busy 标记；它两边互拨产生的重复连接由 ② ③ 处理。
  - ② **连接标识 `conn_id`**：握手时两端各发一个 16 字节随机数，`derive_session_key` 已经把两个随机数按字节序小的在前拼成 32 字节当 salt。`conn_id` 就取这 32 字节，两端算出来完全一样，不改握手、不改 Hello、不升版本。`EncryptedStream` 加一个 `conn_id()`，`run_peer_session` 把它记进 `PeerSlot`。这两个随机数本来就在线上明文传，暴露它不影响密钥安全。
  - ③ **Hello 到达、已有同一 `device_id` 的活会话时**：
    - `instance_id` 不同或为空：照 D25，新连接替换旧会话，不发 `PeerOffline` / `PeerOnline`。
    - `instance_id` 相同：按字节序比较 `conn_id`。新连接的更小，就走和 D25 一样的静默替换（cancel 旧会话、新会话写进槽位、不发事件）；新连接的更大，关掉新连接（原来的行为）。不管两条连接在两端谁先到，两端最后留下的都是 `conn_id` 小的那条。
    - 旧会话收尾照旧走 `mark_peer_offline_if_session_matches`，被替换的会话不会把新会话标成离线。
  - 剩下的代价：被关掉的那条连接上已经发出或排队的内容会丢；如果对端先在被关的那条上登记了会话，它会看到一次毫秒级的 `PeerOffline` 再 `PeerOnline`。有了 ① 之后桌面之间不会出现这种情况，只有 ② ③ 兜底的那几种来源会碰到，而且只在刚连上的一瞬间。

### 3.4 前向兼容：未知消息不能断连接

现状的问题：`EncryptedReader::recv` 用 serde 解析 JSON，遇到未知的 `type` 就返回错误，会话的读循环直接退出。也就是说，以后哪一端加了新消息，旧的 v2 节点就会断线。

v2 的做法：
- `Message` 加一个 `#[serde(other)] Unknown` 单元变体（内部标签枚举支持这种写法），读循环遇到它就记一条 debug 日志然后忽略。
- `ClipPayload` 同样加 `Unknown`。收到未知 payload 的 `ClipUpdate` 时整条忽略，不写剪贴板，也不记进 LoopbackGuard。
- 结构体多出来的字段 serde 默认就会忽略，保持现状即可。
- 预留的消息名先写进 06，代码里不实现：`LatestRequest`、`LatestReply`（拉取最新一条，方向见 §3.7）、`FileOffer`、`FileAccept`、`FileReject`（文件），以及数据通道的二进制帧。

### 3.5 ClipUpdate
- 字段不变。`ClipReceived` 事件里新增 `content_hash` 和 `seq`，宿主用它们给最近列表去重、做稳定的 key。
- **`timestamp_ms` 是发送方自己的时钟**，各设备时钟可能差几秒到几分钟。v0.4.0 只把它写进日志，**不拿它和本机时钟比较**：最近列表的时间（`RecentItem.at_ms`）用本机复制成功或本机收到并写入剪贴板的那一刻的本机时间（D25）。06 里要写明这一点。手机阶段怎么比较「谁更新」见 §3.7。
- 图片：`MAX_IMAGE_BYTES` 仍为 32 MiB，`MAX_FRAME_BYTES` 仍为 48 MiB。`broadcast_image` 改为返回 `Result<(), BroadcastError>`，超限时返回 `TooLarge { bytes, limit }`，宿主据此提示用户（验收 3）。
- 文本：上限保持现状（受帧上限约束）。超过帧上限的文本也返回 `TooLarge`，不再在发送失败后悄悄断开会话。

### 3.6 06 里要删掉或改写的旧表述
- 「协议版本 v1」→ v2；握手、TXT、Hello 按 3.1–3.3 改写。
- 「新增消息类型 … serde 自动反序列化未知字段不报错（旧版客户端忽略）」：这句话对未知**字段**成立，对未知**消息类型**在 v1 实现里并不成立。改成 3.4 的描述。

### 3.7 手机阶段「打开 App 即双向同步」：v2 已经够用的、要补的

手机流程：打开 App 时，先拉其他设备最新一条，再看手机剪贴板有没有变；两边都变了，按复制时间取新的；iPhone 分不清先后时让用户二选一。对照 v2：

| 需要 | v0.4.0 的 v2 | 结论 |
|---|---|---|
| 手机一打开就能连上桌面 | 入站连接不受「device_id 小的一方拨号」限制，桌面会接受手机主动拨过来的连接；手机上次被挂起留下的死会话由 `instance_id` 替换（D25），不用等 15 秒 | **v0.4.0 已支持**（D25 是这次补进 v0.4.0 的） |
| 手机发上来的内容成为各设备的最新一条 | 桌面收到 `ClipUpdate` 就写入剪贴板，和桌面之间同步完全一样；来源平台显示 `ios` / `android` | **v0.4.0 已支持**。限制：没有转发，只有当时和手机连着的设备能收到（见下方待办 M3） |
| 每条内容带复制时间，并且不受设备时钟不一致影响 | `ClipUpdate.timestamp_ms` 是发送方的时钟，不能跨设备比较 | **手机阶段补**（M1、M2）。v0.4.0 先保证自己不拿对方时钟做比较（D25） |
| 拉最新一条 | `LatestRequest` / `LatestReply` 只预留了名字，没有实现 | **手机阶段补**（M2），用 capability `latest` 协商，不升主版本；桌面要随手机阶段一起升级 |

**手机阶段待办**（方向已定，细节到手机阶段的方案里定稿，这里不写成既成事实）：
- **M1 用「多久以前」代替绝对时间**：每台设备记住自己「当前这一条」是什么时候进入本机剪贴板的（本机复制时检测到，或者收到别人的内容写入时），用本机的单调时钟记。回复时不发绝对时间，而是发 `age_ms`（距今多少毫秒）。手机用自己的时钟换算：复制时间 ≈ 手机当前时间 − `age_ms`。这样各设备时钟差多少都不影响比较，误差只有局域网往返的几十毫秒。桌面重启后不知道当前剪贴板是什么时候复制的，就回「时间未知」，手机按「比上次同步更早」处理。
- **M2 `LatestRequest` / `LatestReply`**：手机连上后，对声明了 `latest` 的设备各发一次 `LatestRequest`；对方回 `LatestReply { item: ClipPayload | null, content_hash, age_ms | null }`。手机取 `age_ms` 最小的一条。大图沿用 32 MiB 上限；桌面最近列表里没留原文时，回复前现读一次剪贴板（macOS 受 §6.2 的权限状态约束，读不了就回 `null`）。
- **手机这边的「有没有变、什么时候变的」**：
  - Android：`ClipDescription.getTimestamp()`（API 26+）给出复制时间，和远端换算后的时间直接比较。
  - iPhone：系统只给 `changeCount`，没有时间。做法：记住上次同步时的 `changeCount` 和时间点。远端那条在上次同步之后才复制，手机的 `changeCount` 也变了，就是「两边都变了、分不清先后」，让用户二选一。只有一边变了就直接用那一边。
  - 手机只在自己的剪贴板确实变了（`changeCount` 或内容哈希和上次同步时不同）时才往外推，避免把旧内容推回去。
- **M3 推送前等设备到齐**：手机在线时间很短，又没有转发，推送时没连上的桌面就收不到。手机打开后先等已知的组内设备连上（比如最多 3 秒）再推送；超时的设备在手机界面上标出来。是否让桌面帮忙转发，到手机阶段再评估（要防转发环路）。
- **M4 桌面跟着升级**：桌面实现 `latest` 的应答和 M1 的时间记录，版本号随手机阶段走（协议仍是 v2）。

---

## 4. 核心库改动（`core/localclip-core`）

### 4.1 节点生命周期：`Node::shutdown()`（修复现有缺陷）

现状：`restart_node` 只是把 `Arc<Node>` 置空。但 accept 循环、重连扫描和各个会话任务都还各自持有 `Arc<Node>`；mDNS daemon 被 `Box::leak` 掉了。结果是旧节点不会真正停下来：它继续用**旧组**广播、继续占着端口；每次换组还会多起一个剪贴板监听线程，导致重复广播。新建组、加入组、暂停、网络恢复都依赖重启节点，所以这一项必须先修。

设计：
- `Node` 持有一个 `CancellationToken`（来自 `tokio-util`）。accept 循环、发现事件循环、重连扫描、每个会话的读写任务都用 `select!` 监听取消信号。
- mDNS：不再 leak daemon，由 `Node` 持有；`shutdown()` 时先 `unregister` 自己的服务，再 `daemon.shutdown()`，并 join 浏览线程（浏览线程在 `recv` 返回错误后退出）。
- 所有后台任务（accept 循环、发现事件循环、重连扫描、每次拨号、每个会话的读写任务）都登记在 `Node` 持有的 `JoinSet` 或 `TaskTracker` 里，不再随手 `tokio::spawn`。
- `pub async fn shutdown(&self) -> Result<(), ShutdownError>`，顺序是：
  1. 触发取消；
  2. 关闭监听 socket；
  3. mDNS `unregister` 并等待注销回执；
  4. `daemon.shutdown()` 并等待退出回执；
  5. join 浏览线程；
  6. 等所有任务结束；
  7. 关闭事件通道。

  第 3–6 步合计最多等 3 秒，超时就对剩下的任务执行 `abort` 并再等它们结束。仍然无法确认全部停下时返回 `ShutdownError`，由宿主报错，并**放弃这次切换**（§5.7）。成功返回时必须保证：端口已释放（下一次 `start` 能绑回原端口）、旧组的 mDNS 已注销、不会再有旧节点的事件。
- `start` 中途失败（比如 mDNS 起不来）时走同一条清理路径，不留下半启动的任务。
- `Drop`：如果还没调用 `shutdown`，就同步触发取消并 `abort` 所有任务（兜底），但不等待。正常路径必须显式调用 `shutdown`。
- FFI 的 `lc_node_free` 在全局 runtime 上用 `block_on(node.shutdown())` 后再释放；JNI 同理。C 头文件不变。

### 4.2 暂停：`Node::set_paused(bool)`，以及软踢时清掉在途内容
- 暂停时：`broadcast_*` 直接返回 `Ok(())`，不发送；会话收到 `ClipUpdate` 后**不进 LoopbackGuard、不发事件**，直接丢掉；心跳和在线状态照常。
- **已经排队的内容也要拦住**：写任务在发出每条 `ClipUpdate` 之前检查暂停标志，暂停中就丢弃（`Ping` 照发）；设为暂停时顺带清空各个 outbox 里待发的 `ClipUpdate`。
- 宿主在**实际写本机剪贴板前**再检查一次「未暂停，并且来源设备不在 blocklist」，防止事件泵里早先排队的 `ClipReceived` 漏过去。
- 软踢（`block_device`）：要等目标会话的读写任务真正结束、outbox 丢弃之后才返回。返回之后，本机不会再向它发送任何内容，也不会应用它发来的内容。
- 宿主在暂停时也停止读剪贴板（§6），所以暂停期间连本机剪贴板都不碰。
- 恢复时不补发暂停期间的变化（符合「不做补传」）。

### 4.3 网络变化
- 核心本身不监控网络，由宿主监控（§7.4）后调用 `restart`（shutdown + start）。理由：mdns-sd 0.13 对网卡变化的处理不透明，重启节点是最可预期的做法，而且和换组共用同一条代码路径。
- 现有心跳（5 秒发一次，15 秒超时）保证断网后 15 秒内对端被判离线。

### 4.4 事件和接口变化

```rust
pub struct NodeConfig {
    // 现有字段 …
    pub platform: Option<String>, // None = 按 target_os 自动取；CLI 传 Some("cli")
    pub app_version: String,
    pub paused: bool,
}

pub enum NodeEvent {
    PeerOnline(PeerInfo),                 // PeerInfo 新增 platform
    PeerOffline { device_id },
    PeerIncompatible { device_id: Option<String>, device_name: Option<String>, version: u32 },
    PeerIncompatibleGone { device_id: String },
    ClipReceived { from, from_name, timestamp_ms, seq, content_hash, payload },
}

impl Node {
    pub async fn broadcast_text(&self, text: String) -> Result<(), BroadcastError>;
    pub async fn broadcast_image(&self, format, w, h, data) -> Result<(), BroadcastError>;
    pub fn set_paused(&self, paused: bool);
    pub async fn shutdown(&self) -> Result<(), ShutdownError>;
}
```

- 不兼容设备按**发现记录**跟踪，不靠定时过期（mdns-sd 不保证会周期性地重新上报）。发现层对同组的旧版设备发出 `Incompatible`；以下任一情况发生时，从列表移除并发出 `PeerIncompatibleGone { device_id }`：该服务被移除（`ServiceRemoved`）、同一 `device_id` 以 v2 重新被发现、节点重启（换组或断网）。核心维护这份集合，宿主只负责展示。
- 注意：mdns-sd 会因为缓存到期误报 `ServiceRemoved`，所以在线判断不看它（现状如此，不改）。但升级提示用它来移除。如果 T3 发现提示会闪烁，就改成「移除后 10 秒内没重新解析才真正移除」。
- `embed.rs` 的事件 JSON 同步加上新字段，保证 FFI 和 JNI 输出一致（移动阶段会用到）。

### 4.5 不改的部分
crypto、帧格式、心跳和重连参数、拨号规则（device_id 字典序小的一方主动拨）、多地址尝试、blocklist、LoopbackGuard（30 秒 / 256 条）全部不动。例外：同一对端同时只跑一个拨号任务，同一实例的重复连接按 `conn_id` 选（D36，§3.3）；`derive_session_key` 的 salt 改由 `crypto::conn_id` 给出，值不变。

### 4.6 实现时的补充（T1–T3，偏离已接受，见 test-record.md）
- 不兼容设备每 15 秒（每 3 轮重连扫描）用 mdns-sd 的 `verify` 确认一次：v1 退出时不发 goodbye，不确认的话「需升级」提示要等 TTL 过期才消失。对方 10 秒内不应答就清掉记录，在线时会应答，提示不闪。
- 读对方 Hello 加超时（`PEER_TIMEOUT`）。会话的写端并入会话任务，软踢和关闭能截断正在发送的大图。
- 单测用假对端时默认不开 mDNS（只在 `cfg(test)` 下有的 `test_no_mdns`），生命周期测试仍走真实 mDNS；`test-support` feature 的静态对端和关 mDNS 开关见 §9 TC，正式构建不含它们（CI 检查）。
- FFI 和 JNI 的 `app_version` 暂传空字符串，手机阶段再填。

---

## 5. 桌面应用架构（`desktop/`）

### 5.1 进程与模块

```
desktop/src-tauri/src/
  main.rs                 入口
  lib.rs                  插件注册、Tauri 命令（§5.5）、Controller（持有当前节点、最近列表、提示；唯一的真相源）、UiState（§5.6）
  panel.rs                托盘和按需建窗的面板（§5.2、§5.3）
  group.rs                入组状态和节点生命周期：启动、§5.7 串行切换、改名重启、重试、软踢、暂停、断网
  store.rs                state.json（§5.4）
  secret.rs               组码：macOS Keychain、Windows DPAPI（§5.4）
  clip.rs                 剪贴板读写、归一化哈希、宿主防回写（§6.1、D27）
  watch.rs                剪贴板监听：macOS 轮询 changeCount、Windows clipboard-master（§6.1、D12）
  perm.rs                 macOS accessBehavior 状态机，纯函数（§6.2）
  netmon.rs               网络监控（§7.4）
  recent.rs               最近 3 条（纯逻辑，可单测）
desktop/src/              Svelte 5 + SvelteKit（adapter-static）
  lib/tokens.css          由设计系统变量导出（Light 和 Dark，跟随系统，D34）
  lib/components/         按设计系统组件一一对应（Logo、Dot、StatusPill、Switch、PlatformAvatar、Button、IconButton、DeviceRow、ClipItem、CodeInput、Notice、SettingsRow、Dialog、Toast）
  lib/icons/              设计稿导出的 SVG 原件
  lib/ui.ts               纯逻辑（相对时间、组码分组、状态文案、设备副标题、最近条目说明、加入错误文案），vitest 覆盖
  routes/+page.svelte     唯一的路由：主面板（Joined / Empty，No network 作为状态叠加）和设置页是同一页面里的两个视图
  static/fonts/           Inter、Geist Mono（OFL 许可，打进包里）
```

设置页不单独建 `routes/settings/`：面板窗口只有一个，视图切换不用重新加载页面，也不丢输入中的状态。Esc 收起面板，在设置页里 Esc 返回主面板。

T6–T7 按实际实现改了文件名（原来写的是 `controller.rs`、`secret/{macos,windows}.rs`、`clipboard/{mod,macos,windows}.rs`、`permission_macos.rs`、`ui_state.rs`），职责没变。`clipboard-master` 只在 Windows 上依赖。

### 5.2 常驻形态
- **托盘**：用 Tauri 2 的 `TrayIconBuilder`。macOS 用单色 Template 图标（tauri 2.13 起用 `icon_templated(image)`，`icon_as_template` 已废弃），Windows 用 ICO；图标都从设计稿的 `Logo/Symbol Mono` 导出。左键点击切换面板显示或隐藏；右键菜单只有「Open LocalClip」和「Quit LocalClip」。
- **macOS**：`ActivationPolicy::Accessory`，不显示 Dock 图标。
- **单实例**：`tauri-plugin-single-instance`，重复启动时只唤出已有的面板。
- **开机自启**：`tauri-plugin-autostart`。macOS 用 `MacosLauncher::LaunchAgent`，启动时带 `--autostart` 参数；Windows 写注册表 Run 项。自启时不弹面板。
- **退出**：只有「Quit」（面板底栏的电源按钮和托盘菜单）会真正退出：先 `node.shutdown()`、停止剪贴板监听，再 `app.exit(0)`。关闭或失焦只是收起面板。
- **防止误退出**：Tauri 在最后一个窗口销毁后会触发 `RunEvent::ExitRequested`，所以面板销毁后进程可能被结束。在 `run` 的事件回调里，对 `ExitRequested { code: None, .. }`（不是我们自己调 `app.exit` 引起的）调用 `api.prevent_exit()`；只有 Quit 路径设置了「正在退出」标志并完成清理后，才放行退出。T0 在 Mac 和 Windows 上都要验证：反复开关面板后托盘仍在。
- 改 `tauri.conf.json`：`app.windows` 置空（启动时不建窗口），`identifier = com.localclip.desktop`，`version = 0.4.0`，`productName = LocalClip`，配好 CSP（只允许 `self` 和 `asset:`，不允许外网；另加 `img-src data:` 给最近列表的缩略图，`style-src 'unsafe-inline'` 给 Svelte 的 style 属性，T4）。

### 5.3 面板窗口：按需创建、收起即销毁（D9）
- 点托盘时创建 `WebviewWindow`（label `panel`）：宽 360，高度跟随内容（Joined 约 664，Empty 约 509）；`always_on_top`、`skip_taskbar`、不可缩放。
  - 高度怎么跟随（T8）：前端用 `ResizeObserver` 量内容高度，调 `set_panel_height`（§5.5）。Rust 侧把高度限制在 200–900 px，变化不到 1 px 就不改；Windows 改高后重新贴到托盘旁边。
- **窗口外形不用私有 API（D29）**：不开 `app.macOSPrivateApi`，不开 `transparent`，背景不透明。
  - macOS：用带标题栏样式的原生窗口拿到系统圆角和系统阴影，再把标题栏藏起来：`title_bar_style(TitleBarStyle::Overlay)`、`hidden_title(true)`，用 AppKit 公开 API（`standardWindowButton` 设为 hidden）隐藏红黄绿三个按钮。这些都是公开接口，不影响以后上 Mac App Store。
  - Windows：`decorations(false)` 加 `shadow(true)`，Windows 11 会给无边框窗口加系统圆角和阴影。
  - WebView 背景色设成主题的面板底色（跟随深浅色），避免打开时先闪一下白底。
  - T4 要确认：macOS 上面板顶部约 28 px（原标题栏的位置）里的按钮能正常点击、不会被当成拖动区域；如果被拦，就关掉窗口拖动（`setMovable:NO`，同样是公开 API）。
  - **和设计稿的差别**：圆角半径和阴影用系统的，不是设计稿里画的值（macOS 的窗口圆角由系统决定，可能比设计稿大或小；阴影的范围和深浅也不同）；面板外不会有设计稿截图里那圈透明留白和自绘阴影；Windows 10 上没有圆角（直角加系统阴影）。面板内部的布局、颜色、文字都照 设计稿。
  - 估计工作量在半天以内。T4 里如果发现做不到（比如顶部区域点不动且无法修），回来改方案。
- 定位：用 `tauri-plugin-positioner`。macOS 放在托盘图标正下方（`TrayCenter`），Windows 放在托盘上方靠右（`TrayBottomRight`）。多显示器以托盘所在屏幕为准。
- 收起：失焦或再次点击托盘时，**先隐藏**；隐藏满 60 秒还没被再次打开，才**销毁**窗口（`window.destroy()`）。这样用户在输组码、确认框打开时，或者点了「Open System Settings」去系统设置后，60 秒内切回来，面板还停在原来的操作上。超过 60 秒才丢弃未完成的输入，这时窗口已经销毁，空闲内存验收不受影响。
- 前端挂载时调用 `get_state` 拿快照，之后监听 `localclip://state` 事件。状态全在 Rust 侧，所以销毁窗口不丢任何状态。
- 理由：WebView2 和 WKWebView 的常驻进程很可能单独就超过 80 MB 预算；销毁后空闲状态只剩 Rust 进程。代价是隔一段时间后再打开，要 150–300 ms 创建窗口。**T0 实测结果（Mac）**：销毁模式空闲 30 分钟合计约 49.5 MB（主进程 43 MB，WebKit Networking 6.5 MB 不退出，GPU 和 WebContent 进程销毁后退出）；隐藏复用模式 97–281 MB，不达标。所以 D9 不改。打开耗时首次 150–360 ms，之后约 75 ms。Windows 上 WebView2 的耗时和内存在 CI 上测不了，留给手动测试（§10.3）。

### 5.4 存储（D7）

`state.json`（放在 `app_config_dir`）：

```json
{ "schema": 1,
  "device_id": "12 位 hex，OsRng 生成",
  "device_name": "…",
  "has_group": true,
  "port": 51234,
  "paused": false,
  "autostart": false,
  "group_id": "16 位 hex，每次新建或加入组时用 OsRng 新生成，和组码无关（D31）",
  "blocked": { "group_id": "…", "ids": [] } }
```

- **添加码不写进这个文件**，也不再保留 `group_code` 和 `group_code_enc` 字段。
  - macOS：`keyring` crate（`apple-native`），service 为 `com.localclip.desktop`，account 为 `group-code`。
  - Windows：沿用现有 DPAPI 代码，密文单独存到 `secret.bin`（用户域 DPAPI）。
  - 两端存的内容都是一段 JSON：`{"v":1,"code":"<6 位码>","group_id":"<和 state.json 相同的 group_id>"}`。读出来解析失败、缺字段、码不是 6 位数字，都按「读不出码」处理（下一条）。
- **为什么不存 `group_fp`（D31）**：`group_fp` 可以离线穷举出组码（§3.2），而 `state.json` 是明文，本用户的任何进程都能读，备份和同步盘也会带走它。组码我们特意只放钥匙串和 DPAPI，配置文件里就不能有能反推出它的东西。随机的 `group_id` 只用来做下面的一致性核对和给 blocklist 分组，泄露了也推不出码。不用「钥匙串里放随机 salt 做 HMAC」的做法，因为它也要读钥匙串，效果和直接把 `group_id` 放在密钥 JSON 里一样，却多一层计算。
- 启动时 `has_group = true` 但读不出码（钥匙串被拒、被删或 DPAPI 解密失败）：进入 Empty，显示错误横幅「Couldn't read your saved group. Enter the code again.」，同时写一条 error 日志。**绝不自动生成新码。**
- 所有换组操作都走 §5.7 的串行切换流程。v0.4.0 没有单独的「离开组」功能（设计里没有）。
- `state.json` 写入一律先写临时文件再 `rename`，保证原子性。
- **启动时核对一致性**：读出密钥 JSON 里的 `group_id`，和 `state.group_id` 比对。
  - 一致：正常启动。
  - 不一致：说明上次切换在「写了密钥、还没写 state」时中断了。以密钥为准（它是后写入的），把 `state.group_id` 改成密钥里的值，并清空 blocklist。
  - `blocked.group_id` 和当前组不同时，整份 blocklist 视为失效，不会把旧组的屏蔽名单带进新组。
- **日志里既不能出现组码，也不能出现组指纹（D31）**。基线的 `start_node` 会把码写进 info 日志，要删掉；核心 `node` 启动日志里的组指纹（哪怕只有前 4 位）也删掉，4 位十六进制就能把 10^6 个候选码缩到十几个。范围是核心、桌面和 CLI 的全部日志。`mdns_sd` crate 自己的日志默认压到 `warn`，防止它在 debug 级别打印 TXT 记录。需要区分是哪个组时，日志里写 `group_id` 的前 4 位。验收时用 grep 检查日志里没有组码，也没有当前组 `gfp` 的片段（§10.2）；自动单测查 6 位片段（原因见 test-record）。
- `device_id` 改用 `OsRng` 生成（现在是用纳秒时间异或 pid）。
- 风险：macOS 钥匙串条目和代码签名绑定，换签名证书后可能弹「允许访问钥匙串」。开发和验收都用同一张 Apple Development 证书（D28），以后换成 Developer ID 时，用户要在弹框里允许一次。

### 5.5 Tauri 命令（前端 → Rust）

| 命令 | 说明 | 错误 |
|---|---|---|
| `get_state() -> UiState` | 快照 | — |
| `create_group()` | Empty 状态下新建组，走 §5.7 | `secret_store_failed`、`node_start_failed` |
| `join_group(code)` | 校验 6 位数字，然后走 §5.7。和当前码相同时返回 `already_in_group`。Empty 状态和「Join another group」都用它 | `invalid_code`、`already_in_group`、`secret_store_failed`、`node_stop_failed`、`node_start_failed` |
| `stop_syncing(device_id)` | 软踢（D16）：先持久化 blocklist（失败就报错，不生效），再 `node.block_device` 并等它返回（§4.2）；成功后才从界面上移除这台设备 | `persist_failed` |
| `start_new_group()` | 已入组时新建组（D17），走 §5.7 | 同 `join_group` |
| `retry_start()` | 节点启动失败后重试 | `node_start_failed` |
| `copy_group_code()` | **由 Rust 写剪贴板并设置防回写**（不能用 `navigator.clipboard`，否则组码会被当成新复制同步给所有设备） | — |
| `set_sync_enabled(bool)` | 暂停或恢复（D11）：先持久化，成功后才调 `set_paused`；持久化失败就报错，开关回到原位 | `persist_failed` |
| `recopy(item_id)` | 把最近列表里的一条写回本机剪贴板，打防回写标记，不广播（D10） | `item_unavailable` |
| `rename_device(name)` | 持久化后重启节点 | `invalid_name` |
| `set_autostart(enabled)` | 先调 `tauri-plugin-autostart` 开或关，成功后写进 `state.json` | `autostart_failed` |
| `set_panel_height(height)` | T8 新增：前端量出的内容高度，Rust 改窗口高度（§5.3） | — |
| `open_source_page()` | 用系统浏览器打开 GitHub 仓库页（App 自己不发请求） | — |
| `open_clipboard_privacy_settings()` | macOS：打开 隐私与安全性 → 从其他 App 粘贴 | — |
| `allow_clipboard_access()` | 提示块的「Allow access」按钮（§6.2 首次授权）：主动读一次剪贴板，触发系统弹框，并让系统把 LocalClip 登记进设置列表；**读到的内容不发送，也不进最近列表**，只处理之后的复制。读完重新查 `accessBehavior`，按状态表更新；仍不是 `ok` 时，`clipboard_action` 变成 `open_settings` | — |
| `dismiss_toast(id)` | 前端显示完一条 Toast 后调用，清掉这一条（§7.2）。`id` 和当前的不一致就忽略，免得把刚出现的新 Toast 清掉 | — |
| `quit_app()` | 见 5.2 | — |

debug 构建另有 `debug_set_access_behavior(value)`（D33，release 不编译）。

### 5.6 `localclip://state`（Rust → 前端）

```ts
type UiState = {
  phase: "empty" | "joined";
  status: "starting" | "waiting_for_devices" | "syncing" | "paused" | "no_network" | "error";
  app_version: string;
  device: { id: string; name: string; platform: Platform };
  group_code: string | null;            // 只在 joined 时给，用于展示
  devices: Device[];                    // 本机排第一，带 is_self；不兼容的设备也在列表里，带 needs_update=true
  syncing_count: number;                // 本机 + 在线且兼容的设备；组卡片显示「N devices syncing」
  incompatible_notice: string | null;   // 有不兼容设备时的面板内提示文案
  recent: RecentItem[];                 // 最多 3 条，最新在前
  clipboard_permission: "ok" | "needs_allow" | "denied" | "not_applicable";
  clipboard_action: "allow" | "open_settings" | null;  // 权限提示块的主按钮（§6.2）；没有提示块时为 null
  autostart: boolean;
  banner: { kind: "error" | "warning" | "info"; code: string; message: string } | null;
  toast: Toast | null;                  // 临时提示（§7.2）；一次只有一条，新的替换旧的
};
type Toast = {
  id: number;                           // 递增，dismiss_toast 用它
  kind: "warning" | "error";
  message: string;
};
type RecentItem = {
  id: string;                           // content_hash
  kind: "text" | "image";
  text_preview?: string;                // 最多 200 个字符
  thumb_data_url?: string;              // Rust 侧缩成长边 96 px 的 PNG
  width?: number; height?: number; bytes?: number;
  source: { name: string; platform: Platform; is_self: boolean };
  at_ms: number;                        // 本机时间：本机复制成功或收到并写入的时刻（不用对方的 timestamp_ms，D25）；相对时间（Just now / 4 min）由前端计算
  recopy_available: boolean;
};
```

- 状态变化时推送整份快照（数据量很小，不做增量）。只有面板窗口存在时才推送。
- 「Syncing」标签对应 `status=syncing`（至少有一台同组设备在线）；暂停显示「Paused」，无网络显示「No network」，组卡片里显示「Waiting for Wi‑Fi」（按设计稿）。
- 刚新建或加入组、还没有任何同组设备在线时，`status=waiting_for_devices`（设计稿）：组卡片写「Waiting for devices in this group」，状态点是空心的；设备列表只有本机；最近列表隐藏。**不能显示成已连接**，这样输错了一个格式合法的码时，用户能看出没有配对成功。
- `status=error`：节点启动失败或停不下来，横幅给出原因和「Retry」。

### 5.7 换组的串行切换流程（新建组、加入组、Join another group）

controller 里只有一把切换锁，以下操作全部串行：换组、改设备名触发的重启、网络变化触发的重启、暂停切换。切换期间界面显示 `starting`，其他相关命令返回 `busy`。

1. **停旧节点**：先停掉旧节点的事件泵，再 `shutdown()`。失败（`ShutdownError`）时，放弃切换，旧节点保持原样，报 `node_stop_failed`。
2. **写新密钥**：失败时用原来的码重启旧组，报 `secret_store_failed`。
3. **原子写 `state.json`**：`has_group=true`、新的 `group_id`（第 2 步写进密钥 JSON 的同一个值）、清空 blocklist。失败时把密钥恢复成旧码，重启旧组，报 `persist_failed`。
4. **清空最近列表**，然后**用新码启动新节点**。失败时**保留新组**（这是用户的选择，配置已经提交），`status=error`，横幅「Couldn't start sync. Retry」，由 `retry_start` 重试。
5. 成功后，状态变为 `waiting_for_devices`，直到第一台同组设备上线。

- 剪贴板监听在应用启动时**只建立一次**，不随节点重启重建。它把内容交给「当前节点」，没有节点或正在切换时就丢弃。
- 网络变化触发的重启也走第 1 步和第 4 步（不碰密钥和配置）。

---

## 6. 剪贴板（读、写、防回写、权限）

### 6.1 读和写
- **Windows**：沿用 `clipboard-master` 加 `arboard`。
- **macOS**：在独立线程里每 300 ms 读一次 `NSPasteboard.generalPasteboard.changeCount`；计数变了，并且权限状态允许（6.2），再用 `arboard` 读内容。
- 读取优先级保持 v0.3 的行为：先文本后图片。图片统一重新编码为 PNG 再广播。
- **防回写**：保持两道闸。核心的 LoopbackGuard 照旧；宿主侧的 `suppress_next` 改为「**记住刚写入内容的哈希**」，下一次读到的内容哈希相同才跳过。现在的写法是无条件跳过下一次变化：写入失败或者用户在写入后立刻复制别的内容时，会把用户自己的那次复制吞掉。
- **宿主用归一化内容哈希（D27）**：收到的图片要先从 PNG 解码成 RGBA 写进剪贴板，监听器再读出来重新编成 PNG。剪贴板来回一趟不保证字节一致（PNG 编码参数、Windows DIB 的 alpha 处理），按 PNG 字节算的哈希会对不上，两道闸都拦不住，图片会被发回去（违反验收 4）。所以宿主侧的哈希一律按归一化内容算：
  - 文本：UTF-8 字节，换行统一成 `\n` 后再算（Windows 上 `\r\n` 来回一趟可能变化）。
  - 图片：`宽(u32 LE) + 高(u32 LE) + RGBA8 像素` 的 SHA-256。完全透明的像素（alpha = 0）把 RGB 置 0 再算，因为来回一趟后这些像素的 RGB 值常常会变。
  - 写剪贴板前算一次，记下；监听器读到新内容后用同样的方法算，相同就跳过。最近列表的去重（§7.1）也用这个哈希，`RecentItem.id` 随之改成归一化哈希。
  - **兜底**：如果某个平台来回一趟连像素都不完全一致（比如半透明像素被预乘 alpha），归一化哈希仍会对不上。所以对图片再加一条：宿主写入一张图片后 1.5 秒内，监听器读到的下一张**同宽同高**的图片当作自己的回写，跳过不广播，并记一条 debug 日志。代价是用户恰好在 1.5 秒内复制了另一张同尺寸的图片时，这一次不会同步（再复制一次即可），可以接受。
  - 核心协议里的 `content_hash`（按 PNG 字节）和 LoopbackGuard 不变。
  - **测试（T6）**：两端各做「图片来回一趟后哈希一致」：用 arboard 写入一张不透明截图和一张带半透明像素的 PNG，再读回来，比较归一化哈希；再用两个宿主实例（或宿主加 CLI）模拟 A 发图 → B 写入 → B 读回，确认 B 不会再广播。这两项是 `#[ignore]` 的真实剪贴板测试（`cargo test -- --ignored clipboard_`）。
  - **以本机结果为准**：Mac 在本机跑，结果记进 test-record.md。
  - **CI 上尽力而为**（`6e24b35` 起）：runner 是无交互会话，剪贴板可能用不了。用不了时测试以 `CLIPBOARD_UNAVAILABLE` 结束，CI 把这一步记成 SKIPPED（一条 warning，加一行 step summary 写明原因），job 不变红，但这**不算通过**；其他失败（哈希对不上、图片被发回去）照常让 job 失败。所以 CI 全绿时，还要看这一步是 PASSED 还是 SKIPPED。T6 时 windows-latest 上两项都通过了（run 51520985020），Windows 这一半暂时不进手动测试清单。T10 交付前再看一次最新一次 CI：仍是 PASSED，就不进清单；是 SKIPPED，就把它加进 §10.3。
- **暂停**：监听线程继续跑但不读内容（macOS 只看 `changeCount`，Windows 只收到通知不读），这样恢复时不会把暂停期间的内容补发出去。
- 写入收到的图片：PNG 解码成 RGBA 后用 `arboard::set_image` 写入（同现状）。

### 6.2 macOS 剪贴板权限状态机（PRD 6、验收 10、复核必改 1）

只在 macOS 15.4 及以上调用 `NSPasteboard.accessBehavior`。版本判断用 `NSProcessInfo.isOperatingSystemAtLeastVersion`。低于 15.4 时状态固定为 `ok`。

| `accessBehavior` | `clipboard_permission` | 是否读内容 | 面板表现 |
|---|---|---|---|
| alwaysAllow | `ok` | 读 | 正常 |
| default | `ok`（D26） | 读 | 正常。真遇到收紧时，系统会在第一次读时自己弹框；保护规则见表下 |
| ask | `needs_allow` | **不在后台读**（避免每次复制都弹框） | 提示块，主按钮是「Allow access」（设计稿），由用户点击触发一次读取（见下文「首次授权」） |
| alwaysDeny | `denied` | 不读 | 横幅同上，文案改成「已被拒绝」 |

- **`default` 的防反复弹框保护**（D37，替代原来的「连续两次读完仍是 `default` 就停」）：
  - 问题：原规则只看读完后的值。系统不弹框、但 `accessBehavior` 报 `default` 时（15.4–26.x 很可能就是这样，没有实机数据），用户复制两次后就停止后台读取，不再往外发；点 Allow access 读一次后仍是 `default`，按钮变成 Open System Settings，而设置列表里又没有 LocalClip，用户恢复不了。
  - 不按系统版本区分：现在只有 27.3 的实测数据，哪个版本开始默认弹框没有可靠来源，写一个版本号就是猜测；而且 15.4 起开发者可以用预览开关提前打开弹框，同一版本两种行为都可能有。所以改成**按「这次读取有没有真的被系统拦下来等用户」来判断**，和版本无关。
  - **慢读**：在 `default` 状态下读内容时，计时从第一次取内容的调用开始，到读完为止。系统弹框时，读取调用要等用户点完才返回，所以会很慢。同时满足以下两条才算一次慢读：耗时 ≥ `PROMPT_READ_MS`（1000 ms）；读到的数据不超过 1 MiB，也就是文本，或者 ≤ 1 MiB 的图片。大图本身可能就读得慢（有的 App 是复制时只登记、读时才生成数据），不计入。
  - 读完立刻再查一次 `accessBehavior`。仍是 `default` 时，慢读计数加 1；不是慢读就把计数清零。查到别的值就按状态表走，计数清零。**连续 2 次**慢读后仍是 `default`，转成 `needs_allow`，停止后台读取，显示「Allow access」提示块。不弹框的系统上读取都是毫秒级，所以永远不会触发。
  - **点 Allow access 之后**（`allow_clipboard_access` 那一次读取同样计时）：读完是 `alwaysAllow`，回到 `ok`。读完仍是 `default` 但不是慢读，说明系统没有拦，回到 `ok`，计数清零，恢复后台读取。读完仍是 `default` 且是慢读，说明系统每次都问（比如用户点的是只允许一次），保持 `needs_allow`，按钮换成 Open System Settings；这时系统已经弹过框，设置列表里有 LocalClip。其他值按状态表走。
  - 在 `needs_allow` 里，每 2 秒的查询查到 `alwaysAllow` 时照旧回到 `ok`。仍是 `default` 时不自动恢复：后台读取可能再弹框，要等用户点按钮。
  - Open System Settings 状态下另有一个次要按钮「Try again」：再读一次，同样计时，结果再走一遍上面「点 Allow access 之后」的判断（`after_user_read`）。用户在设置里改完或者系统改了主意时，不用等 2 秒查询，也不用重启。这次读取是用户点的，弹框也是用户自己触发的。
  - 状态机仍是纯函数：`after_read` 和 `after_user_read` 多一个输入「这次是不是慢读」，由调用方按上面的计时和大小算好传进来。计时和大小判断放在读取代码里，不放进状态机。
- T0 实测（macOS 27.3）：新装 App 直接是 `alwaysAllow`，`default`、`ask`、`alwaysDeny` 三种状态在默认系统设置下都走不到，所以这三个分支和下面的界面靠单元测试和模拟状态覆盖（§10.2 验收 10）。
- **模拟开关**：只在 debug 构建里读环境变量 `LOCALCLIP_FAKE_ACCESS_BEHAVIOR`（`default` / `ask` / `alwaysDeny` / `alwaysAllow`），设置后状态机用这个值代替系统返回值，运行中可以通过调试命令 `debug_set_access_behavior` 改值，用来测不重启恢复。release 构建里没有这段代码（D33）。状态机本身写成纯函数（输入：查到的值、上一状态、最近几次读后的值；输出：新状态和是否读内容），方便单测。
- **首次授权**：Apple 的说明是，App 在第一次请求读剪贴板之前，可能还不会出现在系统设置的列表里。所以只给一个「Open System Settings」按钮，干净安装时用户可能在设置里找不到 LocalClip。处理办法：
  - 在 `needs_allow` 状态下，提示块的主按钮是「Allow access」。用户点击后调用 `allow_clipboard_access`（§5.5）：App 主动读一次剪贴板，触发系统的授权弹窗，同时也让系统把 App 登记到设置列表里。这次读到的内容不发送。
  - 主按钮是哪个由 Rust 决定，前端只看 `UiState.clipboard_action`：`needs_allow` 且还没点过 Allow access → `"allow"`；点过之后仍是 `needs_allow`，或者是 `denied` → `"open_settings"`；其他状态 → `null`（不显示提示块）。
  - 用户在弹窗里选了允许以后会变成什么状态，27.3 上测不到（见上），实现上不假设结果：读完重新查一次 `accessBehavior`，按查到的值走状态表。
  - 如果读完后状态仍然不是 `ok`（比如选了只允许一次，或者拒绝了），或者状态是 `denied`，就把主按钮换成「Open System Settings」（设计稿），这时系统列表里已经有 LocalClip 了。
- **不重启就恢复，也能及时发现被撤权**：
  - 无论当前是什么状态，每 2 秒查一次 `accessBehavior`；每次准备读内容前也先查一次。面板打开时立即查一次。
  - 从 `ok` 变成拒绝时，立即停止读取，并显示提示块（主面板顶部和设置页都显示）。
  - 从拒绝变回允许时，立即恢复读取，**不补读**当前剪贴板，只处理之后的复制。
- `objc2-app-kit 0.3` 如果没有生成 `accessBehavior` 绑定，就用 `msg_send!` 直接调用，同时用 `respondsToSelector:` 做保护。
- **写入**不受这个权限影响：即使不能读，也照常接收并写入剪贴板。
- 按 Apple 的指引，横幅不在系统弹窗里直接链接设置页，而是在我们自己的面板里引导。

### 6.3 T0 实测结果（macOS 27.3，详见 test-record.md T0 ②）
- 新装 App（Apple Development 签名和 ad-hoc 签名都试过）首次启动 `accessBehavior` 就是 `alwaysAllow`，不是 Apple 头文件里说的 `default`。
- 只轮询 `changeCount` 不弹框；App 在后台读 `types` 和文本都直接返回、不弹框；读完状态不变。
- App 不会出现在「隐私与安全性 → 从其他 App 粘贴」列表里，所以撤权和恢复这两步在默认状态下没法做。不打开开发者预览开关、不改全局偏好。
- 深链接 `x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_Pasteboard` 能直接打开这一页，`open_clipboard_privacy_settings` 用它。
- 结论：D26。T11 按这些结果改 03 文档的 macOS 小节。苹果以后收紧后的真实弹框行为记为风险（§12）。

---

## 7. 功能细节

### 7.1 最近 3 条（`recent.rs`）
- 本机复制成功广播后加一条，来源为本机；收到 `ClipReceived` 并写入剪贴板后加一条，来源为对方。
- **按 `content_hash` 去重**：已存在就移到最前面并更新时间和来源，不新增条目（验收 4）。
- 文本和图片共用一个**字节预算**（16 MiB，D19），用于保存可重新复制的原始内容（文本全文、图片 PNG）。单条超过预算的内容不保存原文；总量超出时，从最旧的一条开始丢弃原文。条目本身保留，`recopy_available=false`，界面上的表现按设计稿：副标题写「Too large to copy again」，复制按钮置灰。缩略图（图片）和 200 个字符的预览（文本）始终保留。
- 只放内存，不落盘。换组（新建或加入别的组）或退出时清空。
- 「重新复制」只写本机剪贴板（D10）。理由：内容本来就已经同步过；再广播的话，对端会重复写入，30 秒后 LoopbackGuard 过期还会让对端最近列表的时间跳动。

### 7.2 超限和错误提示
- 图片超过 32 MiB：不发送，弹 Warning Toast「Image too large to sync (max 32 MB).」（设计稿），几秒后消失。面板没开时，等下次打开面板再显示这条 Toast（只在 5 分钟内有效），同时记日志。
- 写剪贴板失败、解码失败：记日志，并弹 Error Toast「Couldn't paste content from {device}」。
- **实现方式**（T7 加的，原方案的 UiState 里没有 Toast 字段）：Toast 放在 Rust 侧的 `UiState.toast`（§5.6），一次只保留一条，新的替换旧的。它一直留着，直到前端调 `dismiss_toast(id)` 或者满 5 分钟。前端（T8）拿到 Toast 后显示几秒，然后调 `dismiss_toast(id)`；面板没开时没人调，所以下次打开面板（5 分钟内）还能看到。

### 7.3 不兼容设备（验收 13）
- 按设计稿：
  - 面板里有一条常驻 Notice「{name} is running an older LocalClip. Update it to sync.」，一直显示到对方升级（或被移除，见下一条）。
  - 这台设备出现在设备列表里，副标题写「{平台} · Needs update」，状态点是黄色。
  - 设备列表标题的数量包含它，但组卡片的「N devices syncing」不包含它。
  - 有多台旧版设备时，Notice 合并成一条（例如「2 devices are running an older LocalClip…」）。
- 什么时候移除见 §4.4：服务移除、同一台设备升级后重新被发现、换组或断网时。

### 7.4 网络监控（`netmon.rs`，验收 7）
- **数据来源用 `netdev` crate**（T0 验证过 0.48.1）。T0 发现：macOS 上 `netdev` 的 `oper_state` 和 `getifaddrs` 的 `IFF_RUNNING` 都**不反映有没有插线**（没插线的以太网口也报 up）；Windows 上 Hyper-V 虚拟网卡的类型也是 Ethernet，只看类型排除不掉。所以判断规则改成：
- **可用 LAN** = 至少有一个接口同时满足：
  1. 类型是 Wireless80211 或 Ethernet；
  2. 有非 link-local 的 IPv4（不是 169.254.x.x），或者有非 link-local 的 IPv6；
  3. 名称、friendly name 和 description 都不含虚拟网卡关键字：macOS 看名称前缀 `utun`、`bridge`、`awdl`、`llw`、`anpi`、`ap`、`gif`、`stf`、`vmenet`；Windows 看 description 和 friendly name 里的 `Hyper-V`、`Virtual`、`vEthernet`、`VPN`、`TAP`、`WireGuard`、`Tailscale`、`ZeroTier`、`VMware`、`VirtualBox`、`Bluetooth`、`Wi-Fi Direct`（不区分大小写）。关键字列表放在一个常量里，单测覆盖 T0 记录的真实接口数据。
  4. Windows 再加一条：`oper_state == Up`（来自 `GetAdaptersAddresses.OperStatus`，是否反映插拔在真机上确认）。macOS 不看 `oper_state`。
- 为什么 macOS 不看链路状态也够用：拔线或关 Wi‑Fi 时系统会撤掉这个接口的地址，第 2 条就不满足了。这一点要实测（关 Wi‑Fi、插拔网线各一次，用 `RUST_LOG=netmon=debug` 看签名变化）。**实测移到手动测试清单**（F7）：开发机只有 Wi‑Fi，断网会打断开发，所以不在开发期间做。在那之前靠 `netmon` 单测覆盖。如果遇到拔线后地址还留着的情况（比如手动配置的静态 IP），再给 macOS 的以太网接口加 `SIOCGIFMEDIA` 的 `IFM_ACTIVE` 判断；`NWPathMonitor` 不用。
- 每 2 秒采样一次（Windows 也可以用 `NotifyIpInterfaceChange` 的变化通知触发）。签名 = 可用接口的（名称和索引、类型、地址集合），地址集合的取法见下一条。
- **签名里的地址（D32）**：接口有可路由的 IPv4 时，只放它的 IPv4 地址；只有 IPv6 的接口才放 IPv6 地址（都不含 link-local）。原因：T7 在本机看到 `en1` 上同时挂着 6 个全局 IPv6 地址，大部分是 macOS 自动轮换的临时（隐私）地址，全放进去的话，每次轮换都会让节点无故重启一次。所以 IPv6 地址变了、IPv4 没变时，不重启。
- **只有 IPv6 的网络**：v0.4.0 **不支持在这种网络上同步**，这是已有的限制，不是 T7 引入的：核心只在 `0.0.0.0`（IPv4）上监听 TCP（`node.rs`），对方拨过来的 IPv6 连接会失败。现在的表现是：
  - 第 2 条规则只要求有非 link-local 的 IPv6，所以这种网络仍然算「可用 LAN」，状态停在 `waiting_for_devices`，不会显示 No network。
  - 签名用 IPv6 地址，所以临时地址轮换时节点会重启一次（macOS 临时地址默认大约一天轮换一次），不影响使用。
  - 家庭和办公室的局域网几乎都有 IPv4，v0.4.0 不为这种网络加专门的处理。要支持的话，核心要改成双栈监听（同时监听 `[::]`），并重新考虑签名取法，放到以后单独评估。T11 把这条限制写进 `08-risks.md`。
- 没有可用 LAN → `status=no_network`，同时立即 `shutdown` 节点（设备列表马上只剩本机，符合设计稿No network 的样子）。
- 从无到有，或者签名变了（换了 Wi‑Fi、换了接口，哪怕 IP 碰巧相同；DHCP 换了 IP）→ 等 2 秒防抖，然后按 §5.7 重启节点。
- **采样失败不等于断网**：采样出错时保持上一次的状态并记日志，不切到 No network。
- 时间预算：检测 ≤ 3 秒，加防抖 2 秒，加 mDNS 解析和拨号（重连扫描每 5 秒一次）。恢复的目标在 15 秒以内，T10 录屏核对。
- **首次使用的网络授权**（只在干净安装的安装包上才能测到，用 CLI 在终端里验证测不出来）：
  - macOS：从 15 开始有「本地网络」隐私权限。Info.plist 要写 `NSLocalNetworkUsageDescription`，`NSBonjourServices` 里声明 `_localclip._tcp`。第一次做发现时系统会弹框。用户拒绝后发现会静默失败，所以在 `waiting_for_devices` 状态下，提示块要提醒「检查系统设置 → 隐私与安全性 → 本地网络」。
  - Windows：第一次监听 TCP 端口和 mDNS（UDP 5353）时，防火墙可能弹框。MSI 安装时写入防火墙规则：**只放行 LocalClip 的 exe，只限「专用网络」配置文件**，同时放行 TCP 入站和 UDP 5353；卸载时删除。实现（D30）：用 `bundle.windows.wix.fragmentPaths` 加一个 `.wxs` fragment，再用 `componentRefs` 引用它。首选 `WixFirewallExtension` 的 `<fire:FirewallException Program="[#主程序文件 id]" Profile="private" Scope="any">`，TCP 和 UDP 5353 各一条（Tauri 的打包器会自动加载 fragment 里引用的 WiX 扩展，但没有找到用过防火墙扩展的先例，要先验证）。不行就改用 `WixUtilExtension` 的 `WixQuietExec`：安装时以 deferred、不模拟用户的方式执行 `netsh advfirewall firewall add rule name="LocalClip" dir=in action=allow program="<安装路径>\LocalClip.exe" profile=private protocol=TCP`（UDP 5353 再加一条），卸载时 `netsh advfirewall firewall delete rule name="LocalClip"`。Windows 只出 MSI，不出 NSIS（NSIS 包里没有这条规则）。CI 上静默安装 MSI 后用 `netsh advfirewall firewall show rule` 检查规则确实写入（TC）；弹框和放行后的实际效果由手动测试。
  - **T9 实际做法（首选方案成功）**：`desktop/src-tauri/wix/firewall.wxs` 里的组件 `LocalClipFirewall`，用 `FirewallException` 挂在打包器的主程序文件上（`Program="[#Path]"`），`Profile="private"`、`Scope="any"`，TCP 一条（不限端口）、UDP 5353 一条；`tauri.conf.json` 用 `bundle.windows.wix.fragmentPaths` 和 `componentRefs` 引入，`bundle.targets` 为 `msi`、`app`、`dmg`。打包器按 fragment 里的 `fire:` 命名空间自动加载 `WixFirewallExtension.dll`（读过 tauri-bundler 2.11.1 源码确认）。
  - **Edge traversal 是 Yes**：这是 WiX 3 `FirewallException` 的默认值，WiX 3 没有属性能关（WiX 4 才有 `EdgeTraversal`）。规则只在 Private 配置文件下生效，局域网场景影响很小，接受。真机上看到这一项不用当作异常（写进 Windows 清单，§10.3）。
  - 两项都纳入 T10 验收。

### 7.5 设置页（DesktopPanel 的 Settings 状态，按设计稿）
从上到下：
- **剪贴板权限提示**（只在 macOS 的 `clipboard_permission` 为 `needs_allow` 或 `denied` 时显示）：黄色提示块，标题「Clipboard access」，右侧标「Not allowed」，说明文字「LocalClip can't read what you copy on this Mac.」。按钮按 `clipboard_action` 显示（§6.2）：`"allow"` 时是「Allow access」（调用 `allow_clipboard_access`），`"open_settings"` 时是「Open System Settings」（调用 `open_clipboard_privacy_settings`）。权限恢复后自动消失（§6.2）。主面板顶部也要有对应提示，见 §6.2。
- 「This device」：Device name（修改后重启节点）。
- 「Group」：Start a new group（§7.6.2）、Join another group（§7.6.3）。
- 「General」：Launch at login、Sync（和组卡片上的开关同源）。
- 「Files」（Auto-receive files）：**v0.4.0 不做**，整块不显示。
- 「About」：Version（取 `app_version`）、Source code on GitHub（调用 `open_source_page`）。
- 底栏：版本号和「Quit LocalClip」。
- 面板高度随内容变化（有提示约 862，无提示时更短），窗口高度跟随（§5.3）。

### 7.6 组管理：移出设备和新建组

#### 7.6.1 移出设备（软踢，D16）
- 入口：鼠标悬停在设备列表里非本机的那一行时，右侧出现「…」（设计稿），菜单里只有「Stop syncing」，点击后在面板内弹出确认框。确认框文案：「Stop syncing with {name}? / This device will stop syncing with {name}. Other devices in the group are not affected. To remove it from everyone, start a new group.」按钮是 Cancel 和红色的 Stop syncing。本机那一行没有「…」。
- 行为：沿用现有核心逻辑。`block_device` 加入 blocklist 并持久化，断开当前连接，以后拒绝它的入站、不再拨号，设备列表里也不再显示它。
- 撤销：v0.4.0 没有「恢复同步」入口（设计里没有）。撤销的办法是新建组或重新加入组（这两种操作都会清空 blocklist，D17）。核心里的 `unblock_device` 保留，供以后使用。
- 局限（写进 02 和 08）：对方仍然知道组码，仍然能和组里其他设备同步；没有长期身份密钥，对方换一个 device_id 就能重新连上本机。真正隔离只能靠新建组。

#### 7.6.2 新建组（D17）
- 入口：设置 → Group → Start a new group，弹出确认框（设计稿）：「Start a new group? / This Mac leaves the current group and gets a new code. Other devices need the new code to join again.」，按钮是 Cancel 和 Start new group。Windows 上把文案里的「This Mac」换成「This PC」。确认后回到主面板，显示新码。
- 行为：生成新码 → 写入钥匙串或 DPAPI（失败就保持原组，并报错）→ 清空 blocklist 和最近列表 → 用新码重启节点。**不通知其他设备**，它们继续留在旧组，互相之间照常同步；要跟过来，就在它们上面输入新码。
- Empty 状态里的「New group」走同一条代码路径，只是不需要确认框。

#### 7.6.3 加入另一个组（D18）
- 入口：设置 → Group → Join another group，弹出确认框（设计稿），确认框里直接带 6 位码输入框，说明文字「This Mac leaves the current group.」（Windows 用「This PC」），下面只有一个 Cancel 按钮。**输满 6 位自动提交**，和 Empty 状态的输入行为一致；取消就留在原组，什么都不改。
- 校验失败（不是 6 位数字），或者输入的就是当前组码：留在确认框里，输入框显示错误态。当前组码的提示语是「You're already in this group.」。
- 行为：同 `join_group(code)`。先写新码，成功后清空 blocklist 和最近列表，再重启节点；失败就保持原组并报错。

#### 7.6.4 如果要做成「全组生效」的移出（只做评估，v0.4.0 不做）
| 做法 | 能做到什么 | 代价 |
|---|---|---|
| A. 广播 `Kick{target}`，收到的设备都把目标加进 blocklist | 在线成员都不再和它同步 | 新消息类型、离线成员上线后的补发、撤销时的冲突处理，约 2–3 天。**但挡不住人**：组员之间没有权限高低，谁都能踢谁，被踢的一方也能反过来踢；没有身份密钥，对方换个 device_id 就能回来，因为它仍然知道组码。这只是表面上的全组移出 |
| B. 「移出并换码」：本机生成新码，经加密通道只发给除目标以外的在线成员，大家一起切到新组 | 真正隔离（对方不知道新码） | 新消息 `Rekey{new_code}`、切换时序（一起切还是逐个切）、不在线的成员要手动输码，约 3–4 天。另外，新码是用旧组密钥加密传输的；被移出的设备如果当时在同一 Wi‑Fi 上抓包，理论上仍能解出新码（当前握手没有前向保密）。在「友好的小型 LAN」威胁模型下可以接受，但不完美 |

决定：v0.4.0 保持软踢；全组生效以后再做，到时按做法 B 和 Noise 升级（Phase 5 E5）一起评估。

### 7.7 界面实现
- 按设计稿的桌面主面板（Joined、Empty 和各场景）、桌面补充（设备菜单、停止同步确认、设置和权限提示、新建组确认、加入其他组）、桌面设置页和设计系统实现。
- 颜色和间距：把 `LocalClip / Color`（Light / Dark）和 `LocalClip / Dimension` 变量导出成 CSS 变量，跟随系统深浅色（`prefers-color-scheme`）。T8 先只做了 Light，T10 按 D34 补上 Dark（`7c01290`）：`color-scheme: light dark`，Dark 值全部来自设计系统，图标颜色按同一 token 的 Dark 值映射。
- 状态点和开关用 CSS 画，不用设计稿导出的 SVG（要按状态变色）；错误横幅的警告图标用同一个 SVG 做蒙版染成红色。其他图标用设计稿导出的 SVG 原件。
- 设计稿里没有、开发时补的英文文案（Starting、Not syncing、Sync paused、加入失败的三种提示、Local Network 提醒、主面板的剪贴板权限提示等），完整列表在 test-record.md 的 T8 一节，手动测试清单 F8 里一并看。
- 字体：Inter 和 Geist Mono 的 woff2 放在 `static/fonts`，不走 CDN。
- 文案用英文，与设计稿一致。
-设计稿里最近列表有一条 PDF 示例，v0.4.0 只做文本和图片，文件类型的样式先不实现。
- Empty 状态的 6 位输入：输满 6 位自动提交；支持粘贴 6 位数字；失败时输入框显示错误态。
- 组卡片的复制按钮调用 `copy_group_code`，按钮短暂变成「Copied」。

---

## 8. 退役 SwiftUI Mac 版（D14，T11）
> 状态：T11 时暂不做，等手动测试清单的验收通过后再按本节执行。`scripts/smoke_macos_gui.sh`、`smoke_macos_image.sh` 已在 T11 删除（`b9aef73`）。
- 前提：T10 验收全部通过。
- 删除 `desktop-macos/LocalClipMac/`；从 `desktop-macos/project.yml` 移除 `LocalClipMac` target，重新 `xcodegen generate`，提交生成的工程。
- 删除 `scripts/smoke_macos_gui.sh`、`scripts/smoke_macos_image.sh`（都是测 SwiftUI Mac 版的）。
- **不删 `scripts/build_macos_app.sh`**：T9 已把它重写成 Tauri 桌面版的 Mac 构建脚本（`npm ci` → `npx tauri build --bundles app,dmg`，用 Apple Development 证书签名、不公证，最后 `codesign --verify --deep --strict`）。
- `LocalClipKit`、`LocalClipiOS`、`LocalClipShare` 保留给移动阶段（CMP 原型的结论出来之前不动）。
- 删除后要确认 `xcodebuild -scheme LocalClipiOS` 仍能构建。

---

## 9. 分步任务

每一步做完都要能单独验证。估时按一个人连续开发的天数，不含手动测试的时间。

**流程（D24）**：在 `0.4.0` 分支上开发。每交回一批，先粗查是否符合本方案，再细查代码；CI 全绿、审查意见都处理完就合并 `main`。需要真机或前台才能验证的项进手动测试清单（§10.3），不挡合并。实现和本方案不一致时，以确认后的实现为准，并同步改本文档。

| # | 任务 | 产出 / 怎么验证 | 估时 |
|---|---|---|---|
| T0 | **探针（已完成，2026-12-24）**：托盘加按需建窗、macOS 剪贴板权限、`netdev` 接口数据；Windows 部分在 CI 上跑。结果见 `test-record.md` 的 T0 段落，已据此改了 D26–D30、§5.3、§6.2、§6.3、§7.4 | 已完成 | 1.5 |
| TC | **CI**：新增 `.github/workflows/ci.yml`，见下方「TC 的内容」。T0 时先搭最小版本（编译 + 打包），T1–T3 完成后补上测试 job；之后每一步提交都要 CI 全绿 | 推到 `0.4.0` 后两个 runner 全绿；MSI 和 dmg 作为 artifact 可以下载 | 1 |
| T1 | 核心：协议 v2（3.1–3.5）、`Unknown` 变体、Hello 字段（含 `instance_id` 和重复连接替换，D25）、发现层的不兼容事件 | 单测：握手版本不匹配被拒；Hello 版本或 channel 不对被拒并发出事件；未知消息不会断开会话；TXT 版本解析（缺省按 1）；对方换了 `instance_id` 重连时新会话立即接管，界面不闪离线，`instance_id` 相同的重复连接仍然只留一条 | 2 |
| T2 | 核心：`shutdown`（任务跟踪、注销回执、超时回收）、`set_paused`、软踢清掉在途内容、`BroadcastError`、新事件字段、embed JSON；FFI 和 JNI 跟进 | 单测：有活跃会话时反复 start → shutdown → start，能绑回同一端口，mDNS 已注销，旧组不再收发；暂停和软踢时，有大图在途也不会再发出或应用；超限返回错误。`cargo build` 整个 workspace 通过 | 2 |
| T3 | CLI 和测试：CLI 支持 v2、`--paused`、打印不兼容事件；更新 `two_node` e2e 和两个冒烟脚本；新增 `smoke_v1_incompatible.sh`（用 `ca7e24e` 编出的 v1 CLI 对 v2 CLI） | 脚本在 Mac 上跑通；包括 v1 CLI 在线超过 60 秒提示仍在、v1 CLI 退出后提示消失 | 1 |
| T4 | 桌面骨架：`desktop-windows` → `desktop`（`git mv`），改 identifier 和版本；托盘、按需窗口（不用私有 API 的窗口外形，§5.3）、定位、单实例、自启、退出；把 CI 的打包和启动检查从 `probes/` 改指 `desktop/`，然后删除 `probes/` 整个目录 | Mac 上能常驻、开关面板、退出后进程消失；面板顶部按钮能点；`tauri.conf.json` 里没有 `macOSPrivateApi`；CI 全绿且不再引用 `probes/` | 2 |
| T5 | 存储和切换：`state.json` 新 schema（原子写入、`group_id` 核对，D31；已按 `group_fp` 做完的部分要改过来）；钥匙串（Mac）和 DPAPI（Win）；Empty 状态；§5.7 串行切换和每一步的失败恢复；日志里去掉组码 | Mac 上检查 `state.json` 没有码；删掉钥匙串条目后启动显示错误横幅；用故障注入（mock 密钥层和写文件失败）单测切换的每一步；DPAPI 的真实加解密测试在 CI 的 `windows-latest` 上跑 | 1.5 |
| T6 | 剪贴板：macOS 轮询和权限状态机（含 `default` 的防反复弹框保护）、归一化哈希防回写和图片兜底跳过（D27）、暂停、最近 3 条（含单测） | Mac 和 CLI 对端互发文本和图片；`recent.rs` 单测；权限状态机单测覆盖四种 `accessBehavior` 和状态之间的切换；两端「图片来回一趟后哈希一致」测试和「B 收图后不再广播」测试（§6.1） | 2 |
| T7 | 网络监控（§7.4 的新规则和 D32 的签名取法，关键字列表用 T0 的真实接口数据做单测）和节点重启；不兼容设备展示；超限和错误提示（Toast，§7.2）；组管理（Stop syncing、新建组，§7.6）。关 Wi‑Fi 和插拔网线的实测移到 T10（前台验收清单 F7） | `netmon` 单测；v1 CLI 出现时显示 Update needed；软踢后 CLI 收不到内容，新建组后旧组的 CLI 收不到内容 | 1.5 |
| T8 | 界面：tokens、字体、组件、Joined / Empty / No network、设置页最简版（§5.1 的单路由视图，不做 Files 一节，§7.5）、`set_panel_height`。深色模式在 T10 补上（D34，`7c01290`） | 和设计稿截图并排对比（T8 用无头浏览器加假的 Tauri 桥渲染面板，逐个状态比，结果见 test-record.md）；`npm test`；真实窗口里的表现进手动测试清单 F8 | 2 |
| T9 | 打包：先做 MSI 防火墙规则的最小样例并在 CI 上验证（D30：规则只放行 LocalClip 的 exe、只限专用网络、卸载时删除），再做正式打包。Mac 用 Apple Development 证书签名、**不公证**、出 dmg（在本机做，证书不放 CI，D28）；Windows 在 CI 上只出 MSI，**不签名**（D23）；更新构建脚本（`scripts/build_macos_app.sh` 重写为 Tauri 版，新增 `scripts/build_windows_app.bat`）；Mac 的 `Info.plist` 写本地网络说明和 `NSBonjourServices`（§7.4）。Mac 包只出 arm64（D35） | Apple Development 签名的 dmg（`codesign --verify --deep --strict` 通过，不公证）；CI artifact 里的 MSI；CI 的安装冒烟确认防火墙规则正确 | 1.5 |
| T10 | 验收：自动化部分只做不占前台的自动化和命令行验证（§10.2「Mac 部分」标「自动化」的项，以及 CI 覆盖的项），结果写进 test-record.md；需要点界面、前台操作或看手感的项全部标「手动测试」，按 §10.3 整理成**手动测试清单**（`manual-test-checklist.md`，Mac 和 Windows 各一份，含 test-record.md 的前台清单 F1–F8） | test-record.md 里自动化的项全部通过；手动测试清单写好 | 1 |
| T11 | 收尾：① 退役 SwiftUI Mac 版（§8，**暂不做**，验收通过后再删，D14）；② 按 §11.1 同步 docs；③ **按 §11.3 修改根目录 `AGENTS.md` 的指定几处，只改这些处**（D21）；④ ~~重新生成 xcframework 和 jniLibs~~ 挪到手机版本的第一步（D15） | iOS scheme 仍能构建；docs 和代码一致；`git diff main -- AGENTS.md` 只包含 §11.3 列出的改动，单独一个提交 | 1 |
| T12 | 核心：同一实例的重复连接两端一致（D36，§3.3 的 ①②③）。不动 xcframework 和 jniLibs（D15，挪到手机版本）；dmg 和 MSI 不单独重打交付，v0.4.0 不再逐版实机验收，用 CI 产物 | 单测：两端握手后 `conn_id` 相等；同一实例的两条连接按两种先后顺序到达，最后都只留 `conn_id` 小的那条，只发一次 `PeerOnline`、不发 `PeerOffline`，之后广播走留下的那条（原来的 `same_instance_duplicate_is_dropped` 拆成 `same_instance_duplicate_smaller_first_keeps_first` 和 `same_instance_duplicate_smaller_second_replaces_first`）；连续触发两次 `maybe_dial` 只发起一次连接；D25 的不同实例替换单测照旧通过。CI：`two_node` 在两个 runner 上各连跑 20 次，全部通过；`two_node` 在等内容期间看到对方离线就直接判失败 | 0.5 |
| T13 | 剪贴板权限：`default` 的防反复弹框保护按 D37 改（§6.2）；新增 debug 专用的 `LOCALCLIP_FAKE_READ_DELAY_MS`（读内容前睡这么久，模拟系统弹框等用户），加进 D33 和 CI 的 release 检查列表 | **单测**（`perm.rs`）：`default` 下连续 20 次快读，一直是 `ok`；2 次慢读后变 `needs_allow`；慢、快、慢交替时不触发；> 1 MiB 的图片读得慢也不计；`needs_allow` 下点 Allow access，快读 → `ok` 并恢复后台读取，慢读 → 仍是 `needs_allow`、按钮变 Open System Settings，`alwaysAllow` → `ok`；`needs_allow` 里每 2 秒查到 `default` 不自动恢复，查到 `alwaysAllow` 恢复；`ask`、`alwaysDeny` 的行为不变。读取侧的慢读判断（计时和 1 MiB 上限）单独一个纯函数，单测覆盖边界值。**模拟**：三个场景放在 CI macOS runner 上的真实剪贴板测试 `clipboard_default_guard_simulation` 里跑，不起 App、不接 CLI 对端，不读写开发机的真实剪贴板。场景：`default`、延迟 0，连读 20 次一直是 `ok`（代表报 `default` 但不弹框的 15.4–26.x）；延迟 1500 ms，第 2 次之后停止后台读取、`clipboard_action="allow"`；延迟改回 0 后走一次 Allow access，恢复读取。debug 构建的 `LOCALCLIP_DEBUG_STDIN` 另有 `read-delay` 和 `allow` 两个命令，可以手动驱动同样的场景（只在 debug 构建里有，D33）。**CI 采数**（只记录、不卡关）：在 GitHub 提供的 macOS 15 和 macOS 26 runner 上各跑一次只读探针，打印 `accessBehavior` 的值，以及读一次文本的耗时，给 15.x/26.x 留一份真实数据；runner 上没有剪贴板时记 SKIPPED。3 分钟的限时只加在探针那一步，不加在整个 job 上，因为编译和测试本身就超过 3 分钟。**真机**：手动测试清单加一项「有 15.x 或 26.x 的 Mac 时，默认状态下连续复制 10 次都能同步、不出现提示」，正式公开发布前要做，不挡 v0.4.0 合并 | 0.5 |

合计约 **21 天**（T0–T13，含 TC 1 天；2026-12-24 按 T0 结果给 T4、T6、T9 各加了 0.5 天；T12、T13 是 2026-12-25 各补的 0.5 天）。T1–T3 可以在纯 Rust 环境里完成，不依赖 UI；T4 之后的 Mac 部分都能在开发机上配合 CLI 对端先验证；Windows 在开发全程靠 CI，真机项进手动测试清单。

**TC 的内容**（`.github/workflows/ci.yml`）：
- 触发：推送到 `0.4.0`、向 `main` 提 PR。矩阵 `os: [macos-latest, windows-latest]`。工具链：Rust stable（不低于 AGENTS.md 的 1.95）、Node 22，开 Rust 和 npm 缓存。
- **核心**：`cd core && cargo test`；`cargo test --test two_node -- --ignored`（同一台 runner 上两个节点走本机回环）。
- **冒烟**：`scripts/smoke_two_processes.sh`、`smoke_reconnect_kick.sh`、`smoke_v1_incompatible.sh`（两个 CLI 进程在同一台 runner 上走本机回环；Windows 用 `shell: bash`，脚本里不能用 macOS 专有命令）。v1 CLI 从 `ca7e24e` 编出来，结果缓存起来。
- **桌面 Rust**：`cd desktop/src-tauri && cargo test`（`recent.rs`、`store.rs`、UiState、§5.7 切换的故障注入；Windows 上加 DPAPI 真实加解密；macOS 上钥匙串用 mock，真实钥匙串测试标 `#[ignore]` 在本机跑）。
- **真实剪贴板**（尽力而为）：`cargo test -- --ignored clipboard_ --test-threads=1`。runner 没有可用剪贴板时记 SKIPPED、不卡关，其他失败卡关；以本机结果为准，见 §6.1。
- **release 不含调试钩子（D33）**：打完 release 包后，「Release build excludes debug hooks」一步逐个搜 release 二进制里的 `LOCALCLIP_DEBUG_CREATE_GROUP`、`LOCALCLIP_DEBUG_JOIN_CODE`、`LOCALCLIP_DEBUG_STDIN`、`LOCALCLIP_DEBUG_` 前缀、`LOCALCLIP_FAKE_ACCESS_BEHAVIOR`、`LOCALCLIP_FAKE_READ_DELAY_MS` 和 `debug_set_access_behavior`，搜到任何一个就失败（`2b9c2e6` 加的这一步原来只搜 `LOCALCLIP_DEBUG_` 前缀，`6e24b35` 补上了后两个）。以后新增调试钩子，要把它的名字加进这份列表。
- **前端**：`npm ci`、`npm run check`（svelte-check）、`npm test`（新增 vitest，只测纯逻辑：相对时间文案、6 位码输入和粘贴的解析、不兼容提示的合并文案、「N devices syncing」的计数）。
- **打包**：`npx tauri build`。Windows 出 MSI（不签名）；macOS 出未签名的 `.app` 和 dmg，只用来确认能打包。两者都上传为 artifact，保留 14 天。
- **Windows 安装冒烟**：在 runner 上 `msiexec /i … /qn` 静默安装，用 `netsh advfirewall firewall show rule` 确认 §7.4 的防火墙规则（只放行 LocalClip 的 exe、只限专用网络）已写入；启动已安装的 exe，10 秒内进程不退出；最后卸载，确认规则一并删除。T9 实际断言（「MSI install smoke (firewall rules)」）：用 `Get-NetFirewallRule` 确认正好 2 条，入站、允许、启用，配置文件只有 Private，程序都是 `C:\Program Files\LocalClip\localclip-desktop.exe`，TCP 一条、UDP 5353 一条；卸载后规则为 0 条、exe 已删除。启动已安装的 exe 之前，先停掉前面 Launch check 留下的 `localclip-desktop` 进程，否则单实例插件会让新进程交给旧实例后直接退出（`fb1b2d7`）。
- **mDNS 回环要先验证**：`two_node` 测试本来就标了 `#[ignore]`，原因是有些 CI 不支持组播。TC 先在两个 runner 上各跑一次：
  - 能跑通：照上面执行。
  - 某个 runner 跑不通：给核心加一个只在测试里编译的 `test-support` feature，允许 `NodeConfig` 直接给对端的回环地址拨号，跳过 mDNS；CLI 在这个 feature 下多一个 `--peer 127.0.0.1:<port>` 参数。这样握手、Hello 校验、同步、暂停、软踢在该系统上仍然能测，mDNS 发现和发现阶段的旧版识别就留给手动测试。发布包不带这个 feature。
- 公开仓库用标准 runner 不收费。不在 CI 里放任何签名证书或公证凭据。
- GitHub 托管的 macOS runner 有时排不到机器、超时被取消：直接重跑，不算失败。

---

## 10. 测试计划

### 10.1 自动化（每步都要跑）
- `cd core && cargo test`（单测）和 `cargo test --test two_node -- --ignored`（e2e）。
- `cd desktop/src-tauri && cargo test`：`recent.rs`、`store.rs`（密钥层用 mock）、UiState 序列化。
- `./scripts/smoke_two_processes.sh`、`./scripts/smoke_reconnect_kick.sh`（升级到 v2 后）、`./scripts/smoke_v1_incompatible.sh`（新增）。
- 前端：`npm run check`（svelte-check）和 `npm test`（vitest）。
- 以上全部也在 CI 的 `macos-latest` 和 `windows-latest` 上跑（TC）。本机先跑通再推送，CI 是 Windows 上的唯一自动验证。

### 10.2 PRD 验收怎么测（落在 `docs/v0.4.0/test-record.md`）

- 「Mac 部分」标「**自动化**」的，是不占前台、不动鼠标的自动化和命令行验证（`pbcopy` / `pbpaste`、`osascript` 写图片到剪贴板、CLI 对端、日志、`footprint`、`cat` / `grep`），结果写进 test-record.md。
- 标「**手动测试**」的，是需要点界面、看界面、前台操作或看手感的，进 §10.3 的 Mac 清单。
- 「Windows 部分」标「手动测试」的，在真实的 Windows 上用 CI 出的未签名 MSI 测（D22、D23），进 §10.3 的 Windows 清单；标「CI」的，开发阶段由 CI 覆盖。

| 验收 | 环境 | 方法要点 | Mac 部分 | Windows 部分 |
|---|---|---|---|---|
| 1 首次打开 | Mac 用 Apple Development 签名、不公证的 dmg（D28），Windows 用**未签名** MSI（安装时手动放行 SmartScreen，记进测试记录，D23）；都在干净状态下（Mac 上先删钥匙串条目和 `~/Library/Application Support/com.localclip.desktop`，并 `tccutil reset` 本地网络和剪贴板权限；Windows 上不要预先放行防火墙） | 录屏，从 B 点 Join 起计时；记录本地网络和防火墙弹框的表现 | 手动测试 | 手动测试 |
| 2 文本 | 同上 | 双向各 5 次，记录延迟（看日志里的时间戳） | 自动化：`pbcopy` / `pbpaste` 对 CLI 对端双向各 5 次，记日志延迟；Mac 和 Windows 真机互传：手动测试 | 手动测试（核心收发 CI 已覆盖） |
| 3 图片 | 同上 | 一张截图；一张 10 MB 以上的 PNG；一张超过 32 MB 的图（看提示） | 自动化：`osascript` 把 PNG 写进剪贴板对 CLI 对端收发，超 32 MB 时看日志和 UiState 里的 toast；Toast 的样子和真机互传：手动测试 | 手动测试 |
| 4 不回弹 | 同上 | 两端开 `RUST_LOG=debug`，确认接收方没有 `broadcast` 日志；截最近列表 | 自动化：日志和 `get_state` 快照里的最近列表；最近列表截图：手动测试 | 手动测试（`recent.rs` 去重 CI 已覆盖） |
| 5 常驻 | 同上 | 关面板后同步照常；Quit 后在活动监视器或任务管理器里看不到进程（含 WebView） | 手动测试（F2–F5）；自动化先确认面板从未打开时同步照常 | 手动测试 |
| 6 开关 | 同上 | A 关闭后，A、B 互相复制都不生效；打开后恢复 | 手动测试（核心暂停单测和 CLI `--paused` 已覆盖） | 手动测试（核心暂停逻辑 CI 已覆盖） |
| 7 断网 | Mac（Wi‑Fi；有网线时再插拔一次） | 录屏计时，两段都要 ≤ 15 秒。T10 和前台验收清单 F7 一起做（从 T7 移来，§7.4） | 手动测试（F7） | 不测 |
| 8 隔离 | Mac + Windows + CLI（另一组码） | CLI 用 `--code` 加入另一组，从 stdin 输入文本 | 自动化 | 手动测试（同机两组 CLI 互不串 CI 已覆盖） |
| 9 重启保持 | 两端 | 退出重开、重启电脑各一次；`cat state.json` 确认没有码、也没有 `gfp`；`grep` 两端日志，确认没有出现组码，也没有当前组 `gfp` 的片段（D31） | 自动化：命令行退出重开、`state.json` 和日志检查；重启电脑：手动测试 | 手动测试（DPAPI 读写 CI 已覆盖） |
| 10 macOS 权限 | ① 单测；② 开发机上的 Mac，用模拟的 `accessBehavior` 值驱动界面；③ macOS 27.3 实机，Apple Development 签名包 | ① 权限状态机单测：四种 `accessBehavior` 的映射、`default` 的防反复弹框保护（D37 的慢读规则，见 T13）、拒绝 → 允许时不重启恢复读取且不补读；② 用调试开关注入 `default`、`ask`、`alwaysDeny`（`default` 再配合 `LOCALCLIP_FAKE_READ_DELAY_MS` 模拟弹框），截图 Allow access、Open System Settings和设置页的提示块，和设计稿并排；③ 27.3 默认状态（`alwaysAllow`）下正常同步、全程不出现系统提示和面板提示。原文的「在系统设置里设为拒绝再允许」在 27.3 默认状态下做不到（App 不在设置列表里，见 §6.3），改成这三项；苹果以后收紧后的真实弹框记为风险 | ① 自动化；②③ 手动测试（要打开面板看界面、看有没有系统提示） | 不适用 |
| 11 开机自启 | 两端 | 重启电脑后，在对端设备列表里能看到本机 | 手动测试（F6） | 手动测试 |
| 12 内存 | 两端 | 两种场景：① 刚启动后空闲；② 先同步过一张接近 32 MiB 的图和一段长文本，再空闲。都是空闲 30 分钟后截图，把所有相关进程（含 WebView）加总 | 自动化：命令行启动、CLI 对端发大图和长文本后空闲 30 分钟，用 `footprint` 加总；开关过面板后的内存：手动测试时顺带看一次活动监视器 | 手动测试 |
| 13 版本不兼容 | Mac + v1 CLI（`ca7e24e`） | v1 CLI 用同一组码启动：v1 那边不出现在线；v2 面板显示「Needs update」和旧版提示。**升级提示只出现在 v2 一侧**：v1 是旧代码，不可能显示提示，它那边只是始终连不上 | 自动化（日志和 `get_state`）；面板里提示的样子：手动测试 | CI（v1 CLI 对 v2 CLI） |
| 14 设计一致 | 两端 | 每个状态截图，和设计稿并排。窗口圆角和阴影按 §5.3 的口径比（用系统的，不和设计稿的值比） | 手动测试（F8） | 手动测试 |
| 补充：加入时的状态 | Mac | 输入一个没有任何设备在用的合法码，应显示「Waiting for devices in this group」，不能显示已连接 | 手动测试 | — |
| 补充：组管理 | Mac + CLI | 对 CLI 执行 Stop syncing 后互相收不到内容，其他组员不受影响；新建组后，旧组的设备看不到本机，在它们上面输入新码后恢复 | 手动测试（要点设备菜单和设置；核心行为 T7 已用 CLI 验证） | — |
| 补充：睡眠唤醒重连（D25） | Mac + CLI | Mac 合盖睡眠 1 分钟再唤醒，CLI 那边不用等 15 秒超时，Mac 重连后立即恢复同步 | 手动测试（合盖会让整台机器睡眠，开发期不做；核心替换逻辑 T1 单测已覆盖） | — |

### 10.3 手动测试清单（Mac 一份、Windows 一份）

下面两份整理成勾选清单 `manual-test-checklist.md`（每项写清怎么操作、看什么算通过）。自动化部分不做其中任何需要点界面或占前台的操作。

**Mac 清单**（Apple Development 签名的 dmg，D28）：
- test-record.md 的前台清单 **F1–F8**：顶部按钮可点、托盘左键开关、失焦收起和 60 秒后销毁、托盘菜单、底栏退出、开机自启、关开 Wi‑Fi 和插拔网线（验收 7）、面板界面和交互（验收 14）。
- §10.2「Mac 部分」标「手动测试」的条目：验收 1（干净状态首次打开，录屏）、2 和 3 的 Mac↔Windows 真机互传和 Toast 样子、4 的最近列表截图、5、6、9 的重启电脑、10 的 ② 模拟权限界面截图和 ③ 27.3 下全程无提示、11、13 的面板提示样子，以及三条补充项（加入时的状态、组管理、睡眠唤醒重连）。
- 和其他 App 之间真实的复制粘贴（文本、截图、大图）。
- 第一次打开 dmg 里的 App：包没有公证（D28），`spctl -a` 判 rejected 是预期的，要在「系统设置 → 隐私与安全性」里点「仍要打开」。记下这一步的表现。
- 深色模式（D34，已在 T10 做完）：系统切到深色，面板和设置页都跟着变，和设计稿的 Dark 变量一致。
- 包只有 arm64（D35），在 Apple 芯片的 Mac 上测。

**Windows 清单**（CI 出的未签名 MSI，D23）。CI 的 runner 没有可交互的桌面，也不在真实的局域网里，所以下面这些只能实机看：
- 安装时 SmartScreen 拦截和手动放行的过程（未签名，D23）。
- 首次运行时防火墙会不会弹框（CI 只能确认规则已写入）；放行后真实局域网里能不能发现 Mac。在「高级安全 Windows Defender 防火墙」里看到 LocalClip 的两条规则带「Edge traversal: Yes」是预期的（WiX 3 的默认值，只在 Private 下生效，§7.4），不算异常。
- 两台真实机器之间的 mDNS 发现和同步（CI 只测同一台机器上的回环），以及换 Wi‑Fi 后的恢复。
- 托盘图标、面板弹出的位置和手感、多显示器、深浅色、和设计稿的一致性。
- 反复开关面板后托盘仍在（`ExitRequested` 拦截）；Quit 后任务管理器里没有残留进程（含 WebView2）。
- 空闲 30 分钟后的总内存（含 WebView2），即验收 12。
- 开机自启（重启电脑后自动在组内）。
- 和其他 App 之间真实的复制粘贴（文本、截图、大图）。
- 只在 T10 交付前最新一次 CI 里真实剪贴板那一步是 SKIPPED（runner 没有可用剪贴板）时才加：图片来回一趟后不会被发回去（§6.1 的 T6 测试在 Windows 上的那一半；T6 时 CI 上已通过）。
- `OperStatus` 是否反映插拔网线、关 Wi‑Fi（§7.4）。

- §10.2「Windows 部分」标「手动测试」的条目（验收 1、2、3、4、5、6、8、9、11、12、14）。

---

## 11. 文档同步清单（本分支内完成，T11）

### 11.1 要改的 docs
| 文件 | 改什么 |
|---|---|
| `04-tech-stack.md` | 总体策略改成「Rust 核心 + 桌面 Tauri（Mac/Win）+ 移动端（CMP 原型待定）」；Windows 和 macOS 两节合并为「桌面」；去掉「为什么不和 Windows 共用 Tauri」；补充 `keyring`、tauri 插件、`if-addrs`、`tokio-util`；更新版本基线 |
| `06-protocol-spec.md` | 按 §3 重写为 v2 |
| `05-architecture.md` | 架构图里 macOS 改成 Tauri 同进程；增加节点生命周期（shutdown / pause / restart）、不兼容事件、宿主侧网络监控 |
| `03-platform-constraints.md` | macOS 小节写入 15.4+ 的「从其他 App 粘贴」和 `accessBehavior`（按 §6.3 的 T0 实测结果写，包括 27.3 默认 `alwaysAllow`、App 不进设置列表、深链接），以及本地网络权限；Windows 小节写入防火墙规则；把「AccessibilityService 能读剪贴板」这条错误表述改为「Android 10+ 只有默认输入法或焦点 App 能读」（移动端策略细节留到移动阶段） |
| `02-requirements.md` | F1.5 写明软踢的局限（§7.6.1）和新建组的语义（§7.6.2）；F1.6 一键复制走 Rust；F2.1；F4 改成桌面弹出面板（Joined / Empty / No network）、最近 3 条、同步开关；N1.3 桌面存储；N2.3 内存口径（含 WebView）；N6.1 Mac 出 dmg |
| `07-directory-structure.md` | `desktop/`；去掉 `LocalClipMac`；补充新的模块文件 |
| `08-risks.md` | 新增：macOS 剪贴板权限、WebView 内存、钥匙串和签名绑定、VPN 下的无网检测；局域网内可从 `gfp` 或一次握手离线穷举组码，以及「`gfp` 不能离开局域网」的约束（§3.2、D31） |
| `phases/phase-2`、`phase-4` | 文件开头加说明：macOS SwiftUI 版和菜单栏部分已被 v0.4.0 取代 |
| `README.md` | 平台表、构建方式（Mac 和 Windows 都用 `desktop/`）、Phase 表 |

### 11.2 本方案不碰
- 根目录 `AGENTS.md` 里 §11.3 以外的任何内容。
- 其他任何层级的 `AGENTS.md`，以及任何 `CLAUDE.md`。

### 11.3 根目录 AGENTS.md 允许修改的几处（T11 做，D21）

**只改下面这些处**，措辞尽量少动，不顺手改别的段落：
- **§3 表格**：
  - macOS 行改成和 Windows 同一套：UI「Tauri 2 + Svelte/TS（菜单栏常驻）」，剪贴板入口「`NSPasteboard` 轮询 `changeCount`」，与核心「同进程直接链 Rust」，加密存储「Keychain」，产物「`.dmg`」。
  - Windows 行的产物改成 `.msi`（v0.4.0 不签名），补上 bundle id `com.localclip.desktop`。
- **§4「图像」一行**：32 MiB 整帧在 v0.4.0 仍然成立，只在后面补一句「文件阶段改为二进制数据通道，见 `docs/06-protocol-spec.md`」。
- **§5 项目结构**：`desktop-windows/` 改成 `desktop/`，下面的文件按 §5.1 列；删掉 `LocalClipMac/` 一行；bundle id 一行里 mac 和 Windows 合并成 `com.localclip.desktop`。
- **§6 构建命令**：macOS 加上 T9 定下的 `./scripts/build_macos_app.sh`（Tauri，`desktop/`；Windows 那行 `scripts\build_windows_app.bat` 已经是对的，不动）；删掉 `-scheme LocalClipMac` 那行；下面那条「`build_macos_app.sh` 和 `smoke_macos_gui.sh` 是旧 SPM 路径、已过时」的提示改成：`build_macos_app.sh` 已在 v0.4.0 重写为 Tauri 构建脚本，`smoke_macos_gui.sh` 在 T11 删除。
- **§8 远程地址**：`git@github.com:S1ashG/localClip.git` 改成 `git@github.com:MonCycleLab/local-clip.git`。

**实际改动**：T11 只改了 §6（`106c503`）。§3 表格、§4「图像」一行、§5 项目结构、§8 远程地址这次没改，和下面几条一样仍然过时，以后再定。

**不在允许范围内、仍然过时的地方**（这次不改，记在这里，以后再定）：
- §2 架构图里 macOS 那一格还写着 SwiftUI。
- §4「设备列表：只显示当前在线」：v0.4.0 会把同组的旧版设备也列出来并标「Needs update」（§7.3）。
- §6 里「Rust 核心测试（14 单测 + 1 双节点 e2e）」的数量，§7 进度表。

---

## 12. 风险

| 风险 | 影响 | 缓解 |
|---|---|---|
| 苹果以后收紧剪贴板权限（27.3 默认不拦，见 §6.3） | 收紧后的真实弹框、撤权、恢复流程从没在真系统上走过，可能和状态机的假设不符 | §6.2 的状态机和防反复弹框保护按查到的值走、不假设结果；单测和模拟界面覆盖；系统更新后复测 |
| 15.4–26.x 上 `accessBehavior` 的真实取值和是否弹框没有实机数据 | 按值判断会在不弹框的系统上误停发送 | D37 改成看读取有没有被拦下来，和版本、取值无关；T13 的 CI 探针在 macOS 15、26 runner 上采数；手动测试清单在 15.x/26.x 真机上补测 |
| WebView 空闲内存超出 80 MB | 验收 12 不过 | D9 按需建窗；T0 在 Mac 上测得约 49.5 MB；Windows 由手动测试 |
| 钥匙串访问和签名绑定 | 换证书后弹框 | 开发和验收都用同一张 Apple Development 证书（D28） |
| 剪贴板来回一趟不完全无损 | 图片被发回去，违反验收 4 | 归一化哈希加 1.5 秒同尺寸兜底（D27）；T6 两端测试 |
| 原生窗口外形和设计稿有差别 | 验收 14 的圆角和阴影对不上 | 已接受，差别写在 §5.3；验收时按 §5.3 的口径比 |
| `objc2-app-kit` 没有 `accessBehavior` 绑定 | 多写几行 unsafe 代码 | `msg_send!` 加 `respondsToSelector:` |
| 同一实例的重复连接在两端选得不一样 | 刚连上就掉线约 5 秒，丢一条内容（D36） | 同一对端只跑一个拨号任务，加两端一致的 `conn_id` 规则（§3.3）；T12 单测和 CI 上 `two_node` 连跑 20 次 |
| 节点 shutdown 有漏网的任务 | 换组后串组或端口占用 | 任务统一登记、超时回收、停不下来就放弃切换（§4.1、§5.7）；T2 单测 |
| 首次本地网络授权或防火墙拦截 | 干净安装后发现不了设备 | Info.plist 声明、MSI 写防火墙规则、提示引导（§7.4）；T10 在干净机器上验收 |
| 判断网络状态的接口数据不可靠 | No network 误报或漏报 | T0 已证实 macOS 的运行状态不可靠，改为按类型、地址和虚拟网卡关键字判断（§7.4）；关 Wi‑Fi 和拔线的实测在 T10（F7） |
| 只有 IPv6 的局域网 | 能看到「Waiting for devices」，但始终连不上（核心只监听 IPv4） | 已知限制，家庭和办公室局域网几乎都有 IPv4；T11 写进 `08-risks.md`；双栈监听以后单独评估（§7.4、D32） |
| 调试钩子混进 release | 别人可以用环境变量或 stdin 驱动正式包 | 全部放在 `#[cfg(debug_assertions)]` 里；CI 搜 release 二进制里的钩子字符串（D33、§9 TC） |
| Windows 包不签名（D23） | 安装时被 SmartScreen 拦截 | 测试时手动放行；正式发布的签名方式见 §1.3 R1 |
| Windows 开发期没有实机（D22） | 托盘、WebView2 内存、防火墙、真实局域网发现方面的问题要到 T10 才暴露 | CI 覆盖核心、DPAPI、打包、防火墙规则写入（TC）；面板按需建窗本来就是保守做法（D9）；T10 整理一张明确的手动测试清单（§10.3），发现问题再回到对应任务修 |
| CI runner 不支持组播 | 回环同步测不了 | TC 的 `test-support` 直连兜底，mDNS 发现留给实机 |
| 大图（接近 32 MiB）接收时内存瞬时升高（base64 + RGBA 解码） | 瞬时内存峰值高 | 验收看空闲内存；大图改走二进制通道放到文件阶段 |
| Mac 包只有 arm64（D35） | Intel Mac 装不上 | 公开发布前改出 universal（arm64 + x86_64）包，和 §1.3 R2 一起做 |
| 公开发布前要评估的两项安全取舍：组码可被离线穷举（6 位码 + 公开 nonce，§3；要堵就换 PAKE，如 CPace / SPAKE2）；MSI 防火墙规则带 Edge traversal = Yes（WiX 3 默认、关不掉，§7.4） | 友好局域网的威胁模型下 v0.4.0 接受；公开发布面对的环境更杂 | 公开发布前一起评估：PAKE 和 Phase 5 的 Noise 升级一起看；Edge traversal 随 WiX 4 或改用 `netsh` 规则时关掉 |

---

## 13. 复核记录

2026-12-25（第十三次）：按 PR #1（`f30367c`）同步 T13：§6.2 加 Open System Settings 状态下的「Try again」；T13 的模拟改在 CI 的 `clipboard_default_guard_simulation` 里跑；D33 加 debug stdin 的 `read-delay`、`allow`；探针限时只加在探针那一步。

2026-12-25（第十二次）：细查发现 §6.2 的 `default` 保护在报 `default` 但不弹框的系统上会停发且无法恢复。新增 D37：按「读取是否被系统拦下来等用户」（慢读）判断，不按系统版本、不设最低版本；§6.2 写细则，§9 加 T13，D33 和 CI 检查列表加 `LOCALCLIP_FAKE_READ_DELAY_MS`，§10.2 验收 10 和 §12 跟着改。

2026-12-25（第十一次）：整版粗查后把 test-record 里还没进本文的偏离补上：D14 和 §8（T11 暂不删 SwiftUI Mac 版，验收通过后再删）、§11.3（只改了 §6）、§4.5 的例外（D36）、§4.6（T1–T3 的补充）、CSP 的两条补充（T4）。

2026-12-25（第十次）：按 T12 的实现（`6bca80f`）同步：§3.3 ① 写明静态对端不进拨号集合，仍用按地址的 busy 标记；T12 的单测名和 `two_node` 的「等内容期间看到对方离线就判失败」。

2026-12-25（第九次）：T12 去掉重新生成 xcframework 和 jniLibs、重打 dmg 和 MSI；D15、T11 ④ 改成「重新生成挪到手机版本的第一步」，和 test-record.md T11 一致。

2026-12-25（第八次）：`two_node` 偶发失败查出核心的真实竞态：同一实例的两条重复连接，两端各留先到的那条，可能选中不同的两条，结果都被关。新增 D36（同一对端只跑一个拨号任务、两端一致的 `conn_id`、留 `conn_id` 小的那条）替代 D25 的「相同时留旧的」，D25 的新实例替换不变；§3.3 写细则，§9 加 T12，§12 加一条风险。

2026-12-24（第七次）：深色模式已在 T10 做完（`7c01290`），D34、§5.1、§7.7、§9 的 T8 行和 §10.3 Mac 清单改成已完成。只改状态，不改方案。

2026-12-24（第六次）：按 T8–T9 的实现同步本文（偏离记在 test-record.md，已接受）：前端结构和单路由设置页（§5.1）；`set_panel_height` 新增，`set_autostart`、`open_source_page` 按实际签名写（§5.3、§5.5）；状态点和开关用 CSS 画、补写文案的出处（§7.7）；深色模式改为 T10 前必补（D34）；D30 结果和 Edge traversal（§7.4）；Mac 只出 arm64（D35）；`build_macos_app.sh` 已重写，T11 不删，§11.3 的 AGENTS.md 改法跟着改（§8、§11.3）；两份手动测试清单补了首次打开、深色模式和 Edge traversal（§10.3）。小调整，不再复核。

2026-12-24（第五次）：Mac 验收里需要真机的项也进手动测试清单。改了 T10、§10.2（加「Mac 部分」一列）、§10.3（拆成 Mac 和 Windows 两份清单）。

2026-12-24（第四次）：按 T6–T7 的实现同步本文（偏离记在 test-record.md，已接受）：模块文件名（§5.1）；新增 `allow_clipboard_access`、`dismiss_toast` 命令和 `clipboard_action`、`toast` 字段（§5.5、§5.6、§6.2、§7.2、§7.5）；网络签名的 IPv4 取法和只有 IPv6 的网络（D32、§7.4）；调试钩子的规矩和 CI 检查（D33、§9 TC，按 `6e24b35` 的检查列表写）；真实剪贴板测试在 CI 上尽力而为，用不了时记 SKIPPED、不算通过（§6.1，按 `6e24b35`）；断网实测移到 T10 F7（§7.4、§9、§10.2）。小调整，不再复核。

2026-12-24（第三次）：`group_fp` 能否反推组码，结论和修改见 D31、§3.2、§5.4。不涉及协议改动。

2026-12-24（第二次）：按 T0 结果和开发中的 11 条疑问修订，D26–D30；小调整，不再复核。

2026-12-24：写入几项决定（D21–D24：AGENTS.md 限定修改、Windows 走 CI、v0.4.0 不签名、开发和审查分工），以及为手机阶段补的 D25 和 §3.7。这些是小调整，不再复核。

单轮复核（基于 `3f7f789`），8 项必改都已处理：

| # | 问题 | 处理位置 |
|---|---|---|
| 1 | 升级提示依赖 mDNS 定时重报，会消失 | §4.4 按发现记录跟踪并发出 `PeerIncompatibleGone`；T3 增加 60 秒和退出两项检查 |
| 2 | 停旧节点必须是重启的前置条件 | §4.1 任务跟踪、注销回执、超时回收、停不下来就报错；§5.7 串行切换；剪贴板监听只建一次；T2 增加活跃会话下反复换组的测试 |
| 3 | 销毁最后一个窗口可能结束托盘进程；失焦会丢失进行中的操作 | §5.2 拦截 `ExitRequested`；§5.3 改成先隐藏，60 秒后再销毁；T0 在 Mac 和 Windows 上都测 |
| 4 | 首次授权时 App 可能不在系统设置列表里；运行中被撤权 | §6.2 增加「Allow access」主动读取、全状态轮询和读前检查；§6.3 T0 走完整条路径 |
| 5 | `if-addrs` 拿不到链路状态；本地网络权限和防火墙 | §7.4 改为以系统报告的链路状态为准，采样失败不等于断网，增加 macOS 本地网络权限和 Windows 防火墙规则；§10.2 在干净机器上验收 |
| 6 | 换组中途失败会不一致；组码写进日志 | §5.4 原子写入和一致性核对（原为 `group_fp`，D31 后改为随机 `group_id`）；§5.7 每一步的恢复规则；`waiting_for_devices` 状态；日志去掉组码并纳入验收 |
| 7 | 暂停和软踢管不到已排队的内容 | §4.2 写任务发送前检查、清空 outbox、宿主写入前再检查、软踢等会话结束才返回；持久化失败不生效 |
| 8 | 最近列表的重新复制与内存预算冲突 | §7.1 改成统一的 16 MiB 预算，超出的条目明确标出（D19）；§10.2 内存验收增加大图和长文本场景 |

