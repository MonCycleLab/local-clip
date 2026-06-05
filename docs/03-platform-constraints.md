# 平台底层限制（必读）

本文档记录四大平台剪贴板 API 的硬约束，这些约束**决定了产品形态**而非可绕过的工程难题。任何"为什么不做 X"几乎都能在这里找到答案。

## 通用：剪贴板不存在条目时间戳

**事实**：Windows / macOS / iOS / Android 的剪贴板 API 都只暴露"当前内容"。剪贴板在 OS 层不是一个"历史列表"，而是**单一槽位**。

**含义**：
- 同步工具能记录的"时间"是"本机首次监听到此内容变化的时间"，但前提是设备当时在线监听
- 离线设备重新上线时，无法靠"我本地剪贴板上的最后一条是 X，时间戳 T"来反推应该补传哪些内容

**决策**：放弃"离线重连补传"功能。仅做"加入组之后产生的变化"实时同步。

如果未来想做补传，唯一可行路径是组内选举一台桌面设备作为"持久监听 + 历史服务器"——时间戳由这台设备自己打而非来自 OS。这是 Phase 5 的可选增强。

## iOS

### 关键限制
- iOS 14+：任何对 `UIPasteboard.general` 的读取**都会触发"XX 已从 YY 粘贴"系统提示**
- App 在后台时**几乎不能读剪贴板**（除非通过特定 hack，且这些 hack 随系统更新逐步被堵）
- iOS 16+ 引入 `UIPasteControl`：要求用户显式点击粘贴按钮才能读取，反方向走

### 可用机制
1. **前台监听**：App 处于前台时可以轮询 `UIPasteboard.changeCount`（每次读取仍触发系统提示，可考虑通过用户感知"复制后切到 App"流程减轻）
2. **Share Extension**：用户在任意 App 选"分享 → LocalClip"，扩展进程能拿到分享内容
3. **Keyboard Extension**：可写一个自定义键盘，监听键盘内的复制事件——侵入式，要求用户改默认键盘
4. **Universal Clipboard**：Apple 自己的方案，但仅 Apple 设备间

### 本项目策略
**前台自动 + Share Extension**。App 打开时自动监听；后台时由用户主动从其他 App 的分享菜单触发同步。

### 不做
- 不做 Keyboard Extension（侵入度太高）
- 不做 Background Refresh hack（不稳定，且未来会被封）

## Android

### 关键限制
- Android 10 (API 29) 起，**只有当前前台应用 / 默认输入法（IME） / 设备 Owner 应用**能读取剪贴板
- 后台服务、广播接收器都**不能直接读剪贴板**
- Android 12 (API 31) 起，剪贴板读取也有系统提示

### 可用机制
1. **前台 Service + 通知栏常驻**：把 App 升级为前台服务，可以读剪贴板。**通知栏必须可见**（Android 8+ 强制要求），即使用 `IMPORTANCE_MIN` 也只能折叠不能隐藏
2. **AccessibilityService（无障碍服务）**：能监听 `TYPE_VIEW_TEXT_CHANGED` 等事件 + 读取剪贴板。**真正无感后台**，但需要用户首次到系统设置授予无障碍权限
3. **自定义 IME**：用户把本应用键盘设为默认才能拿到事件——门槛最高

### 本项目策略
**AccessibilityService**。理由：
- 用户明确表态偏好"无通知栏常驻条目"的方案
- 通知栏常驻无法完全隐藏
- 用户的部署场景是直接 APK 分发，不走 Play Store，因此 AccessibilityService 上架困难不是阻塞

### 注意事项
- 首次安装需引导用户去"设置 → 无障碍 → LocalClip → 启用"
- 国产 ROM（MIUI/EMUI/ColorOS）可能额外要求"自启动"白名单
- 系统升级有时会清除无障碍授权，需要 App 启动时检测并提示重新授权

## macOS

### 关键限制
- 几乎无限制——`NSPasteboard.changeCount` 轮询是标准方案
- macOS 14+ 对"读取剪贴板"会显示横幅通知（类似 iOS），但不阻断
- App 沙盒模式下读剪贴板需要 entitlement，但 Mac App Store 之外的分发无强制要求

### 本项目策略
- SwiftUI 菜单栏 App
- 后台轮询 `changeCount`（每 500ms 一次，CPU 开销可忽略）
- 申请 `com.apple.security.cs.allow-unsigned-executable-memory`（FFI 调 Rust 需要）

## Windows

### 关键限制
- 几乎无限制
- `AddClipboardFormatListener` 提供事件驱动监听（比轮询好）
- Win11 也有"剪贴板使用通知"但默认关闭

### 本项目策略
- Tauri 2 (Rust + WebView2)
- 通过 `winapi` 注册 `AddClipboardFormatListener` 拿到剪贴板变化的窗口消息
- 任务栏托盘驻留

## 限制速查表

| 平台 | 后台监听 | 通知提示 | 推荐方案 | 用户额外配置 |
|---|---|---|---|---|
| Windows | ✅ 完全可用 | ❌ 无 | AddClipboardFormatListener | 无 |
| macOS | ✅ 完全可用 | ⚠️ 14+ 有横幅 | NSPasteboard 轮询 | 无 |
| Android | ❌ 默认不可 | ⚠️ 12+ 有提示 | AccessibilityService | 启用无障碍权限 |
| iOS | ❌ 不可 | ⚠️ 14+ 每次提示 | 前台 + Share Extension | 无 |
