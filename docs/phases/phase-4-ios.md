# Phase 4 — iOS 端

## 前置
Phase 3 完成，三端协议成熟。Phase 2 的 macOS `LocalClipKit` 已就绪。

## 目标
iPhone 加入设备组：
- App 前台时自动监听剪贴板并同步
- App 后台时通过 Share Extension 由用户主动触发同步
- 接收远端剪贴板写入本地（前台时立即，后台时下次启动 / 用户拉起时）

## 范围

### T1 — iOS 工程接入 LocalClipKit
- [ ] Xcode workspace 已含 `LocalClip-iOS` target
- [ ] 依赖 `LocalClipKit` Swift Package（与 macOS 共享）
- [ ] xcframework 已含 iOS arm64 + iOS simulator slices（Phase 2 完成）

### T2 — 主 App：前台自动同步
- [ ] `LocalClipApp.swift` 启动 Engine
- [ ] `ClipboardWatcher.swift`：
  - 监听 `UIPasteboard.changedNotification`（前台时有效）
  - 切到前台时主动检查 `UIPasteboard.changeCount`
  - `Engine.submit_local_clipboard`
- [ ] 收到远端事件 → `UIPasteboard.setItems`
- [ ] SwiftUI 主屏布局，与 macOS 端共享 UI 组件（`LocalClipKit` 内）

### T3 — Share Extension
- [ ] 新建 `LocalClip-Share` target
- [ ] 配置 `NSExtensionActivationRule`：接受文本和图像
- [ ] `ShareViewController.swift`：
  - 从 `NSExtensionContext.inputItems` 提取内容
  - 通过 **App Group** 共享 UserDefaults / Keychain 让扩展能读组配置
  - 扩展内开个临时 Engine 或者把内容写入 App Group 文件 → 主 App 启动时消费
  - 第二种更稳：扩展只负责"放进队列"，不直接发网络
- [ ] App Group 配置：`group.com.localclip.shared`
- [ ] 测试：从 Safari 长按图片 → 分享 → LocalClip → 桌面端收到

### T4 — 持久化 + Keychain
- [ ] 长期密钥存 Keychain（`kSecAttrAccessibleAfterFirstUnlock`）
- [ ] 设备组配置存 App Group UserDefaults
- [ ] 应对 App 被系统杀死后重启状态恢复

### T5 — 后台行为
- [ ] App 进入后台时 Engine 不立即断开（系统给约 30s）
- [ ] 后台到前台过渡：
  - 主动 reconnect peers
  - 检查 `UIPasteboard.changeCount`，若变了则视为后台期间用户复制了内容（弹个轻提示询问是否同步？避免 iOS 弹"已粘贴"）
  - 拉取后台期间收到的远端事件并写剪贴板

### T6 — 接受/拒绝远端写入
- [ ] iOS 14+ 写剪贴板不会弹提示，可静默
- [ ] 但写入大量内容可能与系统 Universal Clipboard 冲突；测试

### T7 — UI
- [ ] SwiftUI 主屏（与 macOS 共享 LocalClipKit 中的视图组件）
- [ ] 设置中的 "Share Extension 使用说明"
- [ ] 二维码扫描加入设备组

### T8 — 分发
- [ ] 苹果开发者账号 → Ad Hoc / TestFlight 分发
- [ ] 未来评估 App Store 上架可行性（剪贴板访问 + Local Network 权限会被审）

## 验收
- [ ] iPhone 前台时，复制内容自动同步到桌面
- [ ] iPhone 后台时，从分享菜单可手动同步内容
- [ ] 桌面复制 → iPhone 前台时立即可粘贴
- [ ] 桌面复制 → iPhone 后台 → 下次拉起 App，剪贴板已是最新内容
- [ ] App 被杀后重新启动，组关系自动恢复
- [ ] iCloud Universal Clipboard 同时存在不冲突

## 不在范围
- Keyboard Extension（已主动排除）
- iPad 专属布局（基础上可用，专属适配往后排）
- Apple Watch / visionOS

## 注意事项
- **Info.plist 必备 key**：`NSLocalNetworkUsageDescription`（局域网通信权限说明）、`NSBonjourServices`（声明 mDNS 服务名）
- 首次启动会弹 Local Network 权限请求弹窗，文案要写清楚
- iOS 16+ `UIPasteControl` 不强制；我们读剪贴板系统会有横幅，无法规避

## 完成定义
iPhone + Win + Mac + Android 四端可在 v0.4.0 互通。
