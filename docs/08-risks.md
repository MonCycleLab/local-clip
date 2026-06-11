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
