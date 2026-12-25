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
2. **AccessibilityService（无障碍服务）**：能监听 `TYPE_VIEW_TEXT_CHANGED` 等事件，借此在合适的时机读剪贴板，但需要用户首次到系统设置授予无障碍权限。注意 Android 10+ 只有默认输入法或焦点 App 能读剪贴板，无障碍服务本身并不能保证随时读到，部分 ROM 上还要额外放开读剪贴板权限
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
- `NSPasteboard.changeCount` 轮询是标准方案，读剪贴板本身没有事件 API
- **macOS 15.4+ 剪贴板隐私**：系统新增 `NSPasteboard.accessBehavior`（`default` / `ask` / `alwaysAllow` / `alwaysDeny`），对应"系统设置 → 隐私与安全性 → 从其他 App 粘贴"。非 `alwaysAllow` 时后台读剪贴板可能每次弹询问或被拒
  - T0 实测（macOS 27.3）：新装的 LocalClip 默认就是 `alwaysAllow`，且 App **不出现**在该设置列表里；`ask` / `alwaysDeny` 分支在真机上触发不到，只靠单元测试覆盖
  - 设置页深链：`x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_Pasteboard`
- **本地网络权限**（macOS 15+）：首次用 mDNS / 连局域网设备时系统弹"允许查找本地网络上的设备"。拒绝后发现不到对端且没有报错，只能到"隐私与安全性 → 本地网络"里打开
- 非 App Store 分发不要求沙盒；v0.4.0 的 dmg 是 Apple Development 签名、未公证、仅 arm64（见 08-risks）

### 本项目策略（v0.4.0 起）
- Tauri 2 桌面 App（与 Windows 同一套 `desktop/`），菜单栏托盘 + 按需面板，Rust 后端同进程直接链核心
- 独立线程每 **300 ms** 轮询 `changeCount`（`desktop/src-tauri/src/watch.rs`）
- 读之前查 `accessBehavior`（`desktop/src-tauri/src/perm.rs`）：`alwaysAllow` → 正常读；`ask` 或连续 2 次读后仍是 `default` → 停止后台读，面板显示 "Set up access"，点一次让系统询问，仍不行就打开上面的设置深链；`alwaysDeny` → 直接给打开设置的按钮
- 面板空状态提示用户去"本地网络"里允许 LocalClip（看不到另一台电脑时）
- 原 SwiftUI 菜单栏 App（500 ms 轮询、经 C ABI 调核心）已被取代

## Windows

### 关键限制
- 剪贴板几乎无限制；`AddClipboardFormatListener` 提供事件驱动监听（比轮询好）
- Win11 也有"剪贴板使用通知"但默认关闭
- **Windows 防火墙**：首次监听 TCP / 收 mDNS 时系统会弹防火墙对话框；用户点"取消"或只放行了公用网络时，同网设备连不进来

### 本项目策略
- Tauri 2（Rust + WebView2），与 macOS 同一套 `desktop/`
- `clipboard-master`（内部即 `AddClipboardFormatListener`）拿到剪贴板变化
- 任务栏托盘驻留 + 按需面板
- MSI 安装时用 WiX 片段（`desktop/src-tauri/wix/firewall.wxs`，WixFirewallExtension）给本程序加两条**专用（Private）网络**入站规则：TCP（任意端口）和 UDP 5353（mDNS），卸载时一并删除。规则带 Edge traversal = Yes（WiX 3 默认值、关不掉，只在 Private 下生效，已接受，见 08-risks）。不经 MSI 直接运行 exe 时没有规则，靠系统对话框

## 限制速查表

| 平台 | 后台监听 | 通知提示 | 推荐方案 | 用户额外配置 |
|---|---|---|---|---|
| Windows | ✅ 完全可用 | ❌ 无 | AddClipboardFormatListener | MSI 已加防火墙规则；不经 MSI 运行需手动放行 |
| macOS | ✅ 默认可用 | ⚠️ 15.4+ 可能询问 | NSPasteboard 轮询 | 本地网络权限；必要时"从其他 App 粘贴" |
| Android | ❌ 默认不可 | ⚠️ 12+ 有提示 | AccessibilityService | 启用无障碍权限 |
| iOS | ❌ 不可 | ⚠️ 14+ 每次提示 | 前台 + Share Extension | 无 |
