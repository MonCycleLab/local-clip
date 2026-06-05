# Phase 2 — 图像同步 + GUI 完整化

## 前置
Phase 1 已完成，桌面双端能稳定同步文本。

## 目标
1. 剪贴板**图像**自动同步（PNG / JPEG 位图）
2. macOS SwiftUI 端上线，与 Windows 互通
3. GUI 完整化：邀请二维码、踢出确认、设置面板、菜单栏图标状态

## 范围（In Scope）

### T1 — Rust 核心：图像支持
- [ ] `ImageRef` + `ImageChunk` 协议消息实现
- [ ] 分块发送：图像 → 64KB chunks，附带索引和总数
- [ ] 接收方按 `image_hash` 拼装；完整后回调
- [ ] 图像去重：已知 hash 不重复发
- [ ] 压缩：发送前若是 PNG > 1MB 转 JPEG 90%（可选）

### T2 — Rust 核心：富文本（可选）
评估投入产出：HTML / RTF 在四端剪贴板格式差异大。Phase 2 仅做"基础文本 + 图像"；富文本若实现，作为 `ClipboardEvent.type` 扩展。

### T3 — macOS SwiftUI 端
- [ ] **UniFFI 集成**：
  - `localclip.udl` 定义接口
  - `scripts/build-rust-apple.sh` 编译 `localclip_core.xcframework`（含 macos arm64/x86_64, ios arm64, ios-simulator arm64/x86_64）
  - 生成 `LocalClipCore.swift` 绑定
- [ ] `LocalClipKit` Swift Package 封装：
  - `Engine`（包装 Rust `LocalClipEngine`）
  - `ClipboardBridge`（监听 NSPasteboard + 写入）
  - 把 Rust callback 转 Swift `AsyncStream`
- [ ] `LocalClip-macOS` 菜单栏 App
  - `MenuBarExtra` API
  - SwiftUI 主窗口：上下两栏布局
  - `NSPasteboard.changeCount` 轮询 500ms
  - 收到事件 → `NSPasteboard.general.setString` / `setData` for image
- [ ] 与 Windows 端互通测试

### T4 — GUI 完整化（两端同步推进）
- [ ] 邀请二维码：添加码 base32 编码成 QR
- [ ] 扫码加入（macOS 用相机；Windows 不做扫码，只支持手输）
- [ ] 设备列表显示：设备图标 + 名称 + 平台 + 在线状态
- [ ] 踢出确认对话框
- [ ] 设置面板：
  - 自定义设备名
  - 添加码旋转按钮
  - "退出此组"按钮
  - 大小限制阈值（默认 20MB）
- [ ] 菜单栏图标动态：连接数 / 无组 / 全部离线
- [ ] 收到同步时**默认不通知**，设置中可开启

### T5 — 持久化加密
- [ ] 长期密钥用平台 KeyStore 保护
  - macOS：Keychain
  - Windows：DPAPI / Windows Credential Manager
- [ ] Engine 启动时从 KeyStore 读

### T6 — 自动更新（桌面）
- [ ] Tauri 自带 updater
- [ ] macOS Sparkle 或类似

## 验收
- [ ] Win → Mac、Mac → Win 文本同步
- [ ] 截图（Cmd+Shift+Ctrl+4 截到剪贴板）→ Win 端粘贴出现
- [ ] Win 截图工具截图 → Mac 端粘贴出现
- [ ] 大图（5-15MB）传输 < 3s
- [ ] 邀请新设备扫二维码加入
- [ ] 踢出设备后该设备下次启动时被拒绝
- [ ] 长期密钥确认保存在 Keychain（macOS）/ Credential Manager（Windows）

## 完成定义
Win + Mac 双端发布 v0.2.0，能完整覆盖个人日常用的文本 + 图像跨设备粘贴需求。
