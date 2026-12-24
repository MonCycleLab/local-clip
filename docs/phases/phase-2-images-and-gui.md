# Phase 2 — 图像同步 + macOS GUI 完整化

> **v0.4.0 说明**：本 Phase 的 macOS SwiftUI 版 GUI 和菜单栏部分已被 v0.4.0 的 Tauri 桌面 App（`desktop/`，macOS 和 Windows 同一套）取代，见 `docs/v0.4.0/plan.md`。下文保留为历史记录。

> **状态：✅ 主要任务已完成（图像同步、踢出/邀请、Keychain/DPAPI、在线指示等）；菜单栏驻留 + 自动更新待 Phase 4 顺手做或 Phase 5 单独做**

## 前置
Phase 1 已完成，桌面双端能稳定同步文本。

## 目标
1. 剪贴板**图像**自动同步（PNG 位图）
2. macOS SwiftUI 端 GUI 完整化，与 Windows 互通
3. 踢出确认、添加码加密存储、设置面板雏形

## 范围（In Scope）

### T1 — Rust 核心：图像支持
- [x] `ClipPayload::Image { format, width, height, data }` 协议消息变体（在同一个 `ClipUpdate` enum 内）
- [x] **整帧发送**：图像作为 base64 字段塞进 `ClipUpdate.payload.data`；硬上限 `MAX_IMAGE_BYTES = 32 MiB`，覆盖 5K Retina 全屏截图等绝大多数场景
- [x] 接收端 `LoopbackGuard` 按内容哈希去重：相同图像不重复广播 / 不重复写剪贴板
- [x] 超限处理：`broadcast_image` 检测 size > 32 MiB → 写 WARN 日志 + 丢弃，不影响后续同步
- [ ] 压缩：发送前若是超大 PNG 转 JPEG（暂不做；超过上限就直接拒绝更省事，多数图像本来就在范围内）

> **不做图像分块的理由**：剪贴板图像几乎都 < 10 MB，千兆 LAN 下 32 MiB 整帧 < 0.5 秒；分块带来的重组 / 乱序 / 部分失败 / 超时 / 进度上报代码远大于收益。真要超大文件传输（Phase 5 文件同步），到时单独引入新消息类型。

### T2 — Rust 核心：富文本（不做）
HTML / RTF 在四端剪贴板格式差异大，复杂度高、收益小。暂不支持，剪贴板"复制富文本"在 LocalClip 这边会作为纯文本同步。

### T3 — macOS SwiftUI 端
- [x] **C ABI 集成**（替代原计划的 UniFFI）：
  - `localclip-ffi` crate 暴露 staticlib + 手写 `localclip.h`
  - SPM 包 + `CLocalClip` 系统库 target + module.modulemap
  - `linkerSettings.unsafeFlags` 直接静态链入 `.a`
- [x] LocalClipApp + ContentView + AppState + PasteboardMonitor + LocalClipCore + Keychain（6 个 Swift 文件，~750 行）
- [x] `NSPasteboard.changeCount` 轮询 400ms
- [x] 收到事件 → `NSPasteboard.general.setString(...)` / `setData(png, forType: .png)`
- [x] 与 Windows Tauri 端 / CLI 互通测试
- [ ] **菜单栏驻留**（`MenuBarExtra` API）—— Phase 4 顺手做（迁入 Xcode workspace 时一起改造入口）

> 关于 LocalClipKit：原计划在 Phase 2 就抽出 macOS / iOS 共享的 Swift Package。当前 macOS 单端 SPM 跑得很稳，所以把它推到 Phase 4 和 iOS 一起做，避免来回重构入口。

### T4 — GUI 完整化（两端同步推进）

**已做**：
- [x] **大字显示 + 一键复制添加码**：上栏直接展示 6 位数字，旁边复制按钮 + "New group"
- [x] "Add device" 弹窗：超大字添加码 + 复制按钮（替代原计划的二维码 —— 二维码已主动放弃，理由见 08-risks.md）
- [x] "Join group" 弹窗：6 位数字输入框 + 实时校验
- [x] 设备列表：原生 ListItem + 小圆点（绿=online，列表只显示当前在线的设备，offline 直接移除以保持三端一致）
- [x] 踢出确认对话框（macOS 用 `confirmationDialog`，Tauri 用自实现 modal）
- [x] 添加码加密存储（macOS Keychain / Windows DPAPI / Android EncryptedSharedPreferences）
- [x] 持久化端口 + blocklist
- [x] **收到同步时不弹通知**（无感原则）

**未做（推到后续）**：
- [ ] ~~邀请二维码 / 扫码加入~~ —— 主动放弃，6 位数字添加码 + 一键复制已经够
- [ ] 设置面板：自定义设备名 ✓、"New group" ✓、大小限制阈值显示（默认 32 MiB，UI 暴露开关）— Phase 5
- [ ] 菜单栏图标动态状态 —— Phase 4 顺手做

### T5 — 持久化加密
- [x] 添加码用平台原生加密存储：
  - macOS：Keychain（`kSecAttrAccessibleAfterFirstUnlock`）
  - Windows：DPAPI（`CryptProtectData` 用户域，base64 后存 JSON 配置）
- [x] 启动时自动从原生存储读出
- [x] 旧版明文存储 → 检测到自动迁移到加密版

### T6 — 自动更新（推迟）
- [ ] Tauri 自带 updater — Phase 5
- [ ] macOS Sparkle 或同类 — Phase 5

## 验收

- [x] Win → Mac、Mac → Win 文本同步
- [x] macOS 截图（Cmd+Shift+Ctrl+4 截到剪贴板）→ 对端粘贴出现
- [x] 10 MB 级 PNG 传输 < 1 秒（LAN 千兆）
- [x] 踢出设备后该设备不再出现在成员列表 + 不再尝试同步
- [x] 添加码加密保存在 Keychain（macOS） / DPAPI 加密的 JSON（Windows）

冒烟脚本：
- `scripts/smoke_macos_gui.sh`（文本；v0.4.0 已删除）
- `scripts/smoke_macos_image.sh`（图像；v0.4.0 已删除）
- `scripts/smoke_reconnect_kick.sh`（重连 + 踢出 + 取消踢出）

## 完成定义
Win + Mac 双端能完整覆盖个人日常的文本 + 图像跨设备粘贴需求；添加码安全保存；踢出有效。
