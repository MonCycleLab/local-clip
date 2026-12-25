# 风险与取舍

## 高优先级风险

### R1. iOS 无法真正后台同步
**影响**：用户在 iPhone 上复制内容后，必须 App 在前台才会自动同步；否则要从分享菜单触发。
**缓解**：
- UI 引导用户养成"复制后切到 LocalClip"或"复制后用分享菜单"的习惯
- 长期方案不存在（系统层硬限制）

### R2. Android AccessibilityService 上架 Play Store 困难
**影响**：Google Play 审核要求 AccessibilityService 必须用于真无障碍场景；剪贴板监听不在白名单
**缓解**：
- 直接 APK 分发；用户场景是熟人办公室，不依赖商店
- 长期可考虑双版本：Play 版用前台 Service + 通知栏；自助版用 AccessibilityService

### R3. 国产 Android ROM 的"自启动管理" + MIUI 剪贴板隔离
**影响**：
- MIUI、EMUI、ColorOS 默认禁止应用后台自启动，无障碍服务可能被频繁杀
- MIUI 12+ 把 `READ_CLIPBOARD` appop 默认设为 "ask"（每次询问），后台请求得不到用户应答 → 静默失败
**缓解**：
- 首次启动检测 ROM，弹分步引导：去无障碍设置启用 + 去应用详情打开"自启动" + 电池策略"无限制" + "其他权限"里"后台读取剪贴板"
- 提供"诊断"页：展示无障碍开关、appops 状态、最近一次剪贴板回调是否触发

## 中优先级风险

### R4. mDNS 在企业网络被屏蔽
**影响**：部分企业 WiFi 禁用 mDNS 广播，设备无法互相发现
**缓解**：
- Phase 5 增加"手动输入 IP" fallback
- 失败时给出明确诊断信息

### R5. mDNS 多地址 + IPv6 link-local 噪音
**影响**：现代设备一张网卡可能同时持有 IPv4 + 多个 IPv6（global / link-local / ULA） + VPN 地址。mDNS 把这些都报上来，多数不可路由，导致首次拨号 "No route to host" 噪音
**缓解**（已实现）：
- 节点保存全部地址 → 拨号时 IPv4 优先、跳过 IPv6 link-local、每个 3 秒超时、尝试到一个成功为止
- 5 秒重连扫描自动接管首次连接失败的场景

### R6. 重复连接的 cleanup 竞态
**影响**：mDNS 多次 ServiceResolved 触发多次并行拨号，多条 TCP 同时握手；旧会话退出时如果裸调 `mark_peer_offline` 会**误伤新会话的 outbox**，导致整个 peer 反复掉线
**缓解**（已实现）：
- 每个 run_peer_session 拿一个单调递增 `session_id`，写进 PeerSlot
- 退出时调 `mark_peer_offline_if_session_matches(peer_id, session_id)`，slot 已被替换 → no-op
- mDNS ServiceRemoved 不再触发 mark offline（mdns-sd 频繁误报；以应用层心跳为准）

### R7. 持久化端口被占用
**影响**：上次启动占用了 51234，下次启动该端口被别的程序抢走 → bind 失败
**缓解**（已实现）：
- bind 持久化端口失败时回退到端口 0（系统分配临时端口）
- 把新端口持久化下来，下次复用

## 低优先级风险

### R8. 多人同时复制导致冲突
**场景**：A 在 0.1s 内复制了 X，B 同时复制了 Y。谁同步给谁？
**决策**：last-write-wins，以接收方的接收顺序为准。两个不同来源的事件都执行写入，最终态可能不稳定，但这是 0.1s 内的边缘情况，用户体感上"复制了什么粘贴出来就是什么"。

### R9. 大图传输阻塞文本同步
**影响**：单 TCP 连接里大图字节流在内核 buffer 占位时，同连接上的下一条小消息会排队
**缓解**：
- 图像硬上限 32 MiB，千兆 LAN 下 < 0.5 秒传完
- 心跳 15 秒超时，远大于最大图像传输耗时
- 真要并发文本 + 大图，Phase 5 可考虑迁 QUIC 多 stream（目前评估代价 > 收益，不做）

### R10. 中文 / Emoji 文本在某些系统剪贴板格式上丢失
**缓解**：UTF-8 纯文本路径已验过；富文本（RTF/HTML）暂不支持

## v0.4.0 桌面端（Tauri，macOS + Windows）新增风险

### R11. macOS 剪贴板权限以后收紧
**影响**：macOS 15.4+ 有 `NSPasteboard.accessBehavior`。T0 实测 27.3 上新装的 App 默认 `alwaysAllow`，所以 `ask` / `alwaysDeny` 下真实的弹框、撤权、恢复流程从没在真系统上走过，苹果收紧后可能和状态机的假设不符
**缓解**：权限状态机（`desktop/src-tauri/src/perm.rs`）按查到的值走、不假设结果；连续 2 次读后仍是 `default` 就停止后台读，防止反复弹框；四种值和切换都有单测；系统大版本更新后复测

### R12. WebView 空闲内存
**影响**：WKWebView / WebView2 的常驻子进程单独就可能超过 80 MB 预算（N2.3 口径含 WebView）
**缓解**：面板按需建窗、收起 60 s 后销毁，空闲时只剩 Rust 进程。T0 在 Mac 上测得空闲约 49.5 MB；修掉 macOS 剪贴板调用的 autorelease 泄漏后，收大图后的空闲值和 Windows 的 WebView2 数字在真机上测（手动测试清单）

### R13. 钥匙串访问和签名绑定（macOS）
**影响**：添加码在钥匙串里，钥匙串条目的访问权限绑定 App 的代码签名。换签名证书（或从 ad-hoc 换成正式签名）后，新包读旧条目会弹系统授权框，用户拒绝就读不到添加码
**缓解**：开发和验收都用同一张 Apple Development 证书；公开发布换 Developer ID 时要处理一次迁移提示

### R14. VPN / 虚拟网卡下的网络判断
**影响**：桌面宿主按网卡类型、地址和虚拟网卡关键字判断"可用 LAN"（macOS 的链路状态不可靠，不能用）。只有 VPN 时显示 No network 是对的；但全隧道 VPN 开着时 Wi‑Fi 网卡仍在，判为可用，局域网设备却可能连不上；关键字漏掉某种虚拟网卡也会误判
**缓解**：关键字列表放在常量里，单测覆盖 T0 记录的真实接口数据；关 Wi‑Fi、插拔网线、开 VPN 在真机上测（手动测试清单）；判断错了也只影响状态显示和重启时机，不影响安全

### R15. 只有 IPv6 的局域网
**影响**：核心只监听 IPv4。纯 IPv6 局域网里能看到 "Waiting for devices"，但始终连不上
**缓解**：已知限制，家庭和办公室局域网几乎都有 IPv4；双栈监听以后单独评估

### R16. 局域网内可离线穷举组码；`gfp` 不能离开局域网
**影响**：PSK 和 `gfp` 都是用公开算法从 6 位码算出来的，组码只有 10^6 种。同一局域网里任何人拿到 mDNS 广播里的 `gfp`，不用连接、1 秒内就能穷举出组码；抓到一次握手（两个公开 nonce 加第一帧密文）也一样
**缓解 / 约束**：
- 符合"友好的小型 LAN"威胁模型，v0.4.0 不改协议
- **`gfp` 只能出现在局域网广播里，不能离开局域网**：不写日志（日志会被贴进公开 issue）、不写配置文件（`state.json` 只存随机 `group_id`）、不进崩溃报告
- 真要堵住，得把握手换成 PAKE（CPace / SPAKE2）。单纯换 Noise 不够：Noise 的 PSK 模式同样能离线验证 10^6 个候选码。公开发布前和 Phase 5 的 Noise 升级一起评估

### R17. 发布包的签名和架构
**影响**：
- Mac dmg 是 Apple Development 签名、未公证、仅 arm64：别的 Mac 上 Gatekeeper 会拦，Intel Mac 装不上
- Windows MSI 未签名：SmartScreen 会拦
- MSI 的防火墙规则带 Edge traversal = Yes（WiX 3 默认、关不掉；规则只在 Private 下生效）
**缓解**：v0.4.0 只面向自己的设备，手动放行。公开发布前：Mac 换 Developer ID 签名 + 公证 + universal（arm64 + x86_64）；Windows 签名；Edge traversal 随 WiX 4 或改用 `netsh` 规则时关掉

## 已主动放弃的功能

| 功能 | 原因 |
|---|---|
| 离线设备重连后历史补传 | OS 剪贴板无条目时间戳；详见 03-platform-constraints.md |
| 跨网络（互联网穿透）同步 | 与"本地优先"原则冲突 |
| 云账户体系 | 隐私 + 复杂度 |
| 剪贴板历史管理器 UI | 范围蔓延，留给 Phase 5 评估 |
| 文件 / 文件夹同步 | 与 LocalSend 重叠；Phase 5+ 考虑 |
| iOS Keyboard Extension | 用户体验侵入度过高 |
| Ed25519 长期身份密钥 + 签名 | LAN + 友好用户的威胁模型用不上；PSK + AEAD 已经够；硬隔离靠旋转添加码 |
| 邀请二维码 + 扫码加入 | 6 位数字添加码口头 / 手输已经够快，QR 反而增加扫码相机权限和实现复杂度 |
| 图像分块（64 KB chunks） | 剪贴板图像 32 MiB 整帧够用；分块带来的重组 / 部分失败 / 进度上报代码量远大于收益 |
| Protobuf 消息编码 | JSON 在 5 种消息体量下足够，调试更友好 |
| QUIC 传输 | TCP + 自起 ChaCha20-Poly1305 握手已经够；QUIC 的多 stream / 连接迁移在剪贴板场景收益小，引入 quinn + rustls 集成成本高 |
| UniFFI 自动绑定 | FFI 表面只有 10 个函数，手写 C ABI + JNI 比配置 UniFFI codegen 更低成本 |
| redb / 核心层持久化 | 各端原生加密存储（Keychain / DPAPI / EncryptedSharedPreferences）成熟好用，没必要在核心库复刻一份 |

## 法律与合规

- **数据本地化**：所有同步走 LAN，无云传输，本身就符合大部分合规
- **加密导出管制**：使用 RustCrypto 系（`chacha20poly1305` / `hkdf` / `sha2`）等纯 Rust 成熟库，加密强度符合通用商用范围
- **Apple 沙盒**：macOS 在 Mac App Store 之外分发可关闭沙盒；如未来上架需评估
- **AccessibilityService 隐私声明**：在 README 和首启动页向用户清晰说明"我们只读剪贴板内容；不读屏幕、不读其他 App 文本"
