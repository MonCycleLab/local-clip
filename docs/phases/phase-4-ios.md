# Phase 4 — iOS 端

> **v0.4.0 说明**：本 Phase 里 macOS 迁 Xcode、SwiftUI 菜单栏驻留的部分已被 v0.4.0 的 Tauri 桌面 App（`desktop/`）取代，`LocalClipMac/` 待删除（plan §8）。iOS 部分不受影响。

> **状态：⏳ 未开始**

## 前置
Phase 1 + Phase 2 已完成（macOS / Windows 互通稳定）。Phase 3 Android 主体已完成（收尾可与本 Phase 并行或之后做）。

## 目标
iPhone 加入设备组：
- App 前台时自动监听剪贴板并同步
- App 后台时通过 Share Extension 由用户主动触发同步
- 接收远端剪贴板写入本地（前台时立即，后台时下次启动 / 用户拉起时）

## 范围

### T1 — 建 Xcode workspace 同时容纳 macOS + iOS
现状是 macOS 用 SPM 跑得很稳，但 iOS Share Extension / 多 target / Provisioning 等只能在 Xcode 项目里组织。所以这一步是**同时**做：

- [ ] 建 `desktop-macos/LocalClip.xcworkspace`
- [ ] 三个 App target：
  - `LocalClip-macOS`：把当前 SPM 的 SwiftUI 代码迁进来（顺手做 `MenuBarExtra` 菜单栏驻留）
  - `LocalClip-iOS`：iOS 主 App
  - `LocalClip-Share`：iOS Share Extension
- [ ] 一个 Swift Package：`LocalClipKit`，放共享数据模型、UI 组件（两栏布局复用）、Engine 包装
- [ ] Rust 编译产物升级：`core/localclip-ffi` 编 xcframework，含 macos arm64 + macos x86_64 + ios arm64 + ios simulator arm64 + ios simulator x86_64 五个 slice
- [ ] 写 `scripts/build_rust_apple.sh` 一键产 xcframework
- [ ] xcframework 路径：`desktop-macos/vendor/localclip_core.xcframework`（gitignore，build 时生成）

### T2 — 主 App：前台自动同步
- [ ] `LocalClip-iOS/LocalClipApp.swift` `@main` 启动 controller
- [ ] `ClipboardWatcher.swift`：
  - 监听 `UIPasteboard.changedNotification`（前台时有效）
  - 切到前台时主动检查 `UIPasteboard.changeCount`
  - 通过共享的 `LocalClipKit.Engine` 广播
- [ ] 收到远端事件 → `UIPasteboard.setItems` / `UIPasteboard.image`
- [ ] SwiftUI 主屏：从 `LocalClipKit` 引共享的两栏视图，和 macOS 看起来一致

### T3 — Share Extension
- [ ] `LocalClip-Share` target
- [ ] 配置 `NSExtensionActivationRule`：接受文本和图像
- [ ] `ShareViewController.swift`：
  - 从 `NSExtensionContext.inputItems` 提取内容
  - 通过 **App Group** 共享 UserDefaults / Keychain 让扩展能读组配置
  - **两种策略择一**：
    - (a) 扩展内开个临时 controller 直接联网广播
    - (b) 扩展只把内容写入 App Group 文件 → 主 App 启动时消费
  - 推荐 (b)：更稳，扩展生命周期短，开 TCP 容易被 OS 杀
- [ ] App Group ID：`group.com.localclip.shared`
- [ ] 测试：从 Safari 长按图片 → 分享 → LocalClip → 桌面端收到

### T4 — 持久化 + Keychain
- [ ] 添加码存 Keychain（`kSecAttrAccessibleAfterFirstUnlock`），用 Keychain Access Group 让主 App + Share Extension 共享
- [ ] 设备 ID / 设备名 / 端口存 App Group `UserDefaults`
- [ ] 应对 App 被系统杀死后重启状态恢复

### T5 — 后台行为
- [ ] App 进入后台时 controller 不立即断开（系统给约 30s）
- [ ] 后台到前台过渡：
  - 主动 reconnect peers
  - 检查 `UIPasteboard.changeCount`，若变了则视为后台期间用户复制了内容 → 广播（核心的 LoopbackGuard 防止 Mac→iOS→Mac 回环）
  - 拉取后台期间收到的远端事件并写剪贴板

### T6 — UI
- [ ] SwiftUI 主屏（与 macOS 共享 `LocalClipKit` 中的视图组件）
- [ ] 设置中的 "Share Extension 使用说明"页：教用户怎么把 LocalClip 加到分享菜单（首次安装后 iOS 默认不显示）
- [ ] 添加码输入框 + 大字展示，同 Android / macOS / Windows 风格

### T7 — 分发
- [ ] 苹果开发者账号 → Ad Hoc / TestFlight 分发
- [ ] 未来评估 App Store 上架可行性（剪贴板访问 + Local Network 权限会被审）

## 验收
- [ ] iPhone 前台时，复制内容自动同步到桌面
- [ ] iPhone 后台时，从分享菜单可手动同步内容
- [ ] 桌面复制 → iPhone 前台时立即可粘贴
- [ ] 桌面复制 → iPhone 后台 → 下次拉起 App，剪贴板已是最新内容
- [ ] App 被杀后重新启动，组关系自动恢复
- [ ] iCloud Universal Clipboard 同时存在不冲突
- [ ] 顺手做的 macOS 菜单栏驻留：关掉窗口后菜单栏图标还在，点击能展开主面板

## 不在范围
- 邀请二维码 / 扫码加入（已主动放弃，6 位数字添加码够用）
- Keyboard Extension（侵入度过高）
- iPad 专属布局（基础上可用，专属适配往后排）
- Apple Watch / visionOS

## 注意事项
- **Info.plist 必备 key**：`NSLocalNetworkUsageDescription`（局域网通信权限说明）、`NSBonjourServices`（声明 mDNS 服务名 `_localclip._tcp`）
- 首次启动会弹 Local Network 权限请求弹窗，文案要写清楚
- iOS 16+ 读剪贴板系统会有"已从 XX 粘贴"横幅，无法规避，引导文案里说清楚

## 完成定义
iPhone + Win + Mac + Android 四端可在 v0.4.0 互通；同时 macOS 端从 SPM 迁入 Xcode workspace，开始有菜单栏驻留。
