# AGENTS.md — LocalClip 项目背景（给接力的 AI agent）

> 新对话从这里开始读。这是一个**跨平台局域网剪贴板同步工具**，四端：Windows / macOS / Android / iOS。
> 用户用**中文**交流。回复也用中文。

## 用户偏好（重要）

- **用中文回复。**
- **渐进式、不留尾巴**：每个 Phase 要从实际架构上做完整、自己验证通过再交付，不要做一半丢给用户。
- **遇到与计划偏离时，先判断"改后是否更好"**，更好就采用并同步改 docs；只是开发顺序问题就按 docs 走。
- **docs/ 是真相源**。任何架构问题先查 docs/。改了实现就要同步改 docs，保持一致。
- 用户的设备：Windows PC、MacBook（这台开发机）、Android（Mi 10 / MIUI 13）、iPhone。
- **5 小时用量限制**：别一次做太多步骤导致中途被截断。做完一个可验证的小步就停下汇报。

## 这是什么

同一 WiFi 下，把剪贴板内容（文本 + 图像）在**自己的设备组**内秒级自动同步。本地优先，全程 LAN，无云。用 6 位数字"添加码"分组，同码才同步，避免办公室多人串扰。

## 架构一句话

**Rust 共享核心（`core/localclip-core/`）+ 各端原生 UI**。协议 / 加密 / mDNS 发现 / 状态机只在 Rust 写一次；各端只做 UI + 系统剪贴板调用 + 桥接核心。

- macOS / iOS / Wind(Tauri) 通过 **C ABI**（`core/localclip-ffi/`）调核心
- Android 通过 **JNI**（`core/localclip-jni/`）调核心
- Windows(Tauri) 后端是 Rust，**同进程直接链**核心，无 FFI

## 关键技术决策（都已在 docs 里定稿，别再推翻）

| 项 | 选择 | 不用什么 |
|---|---|---|
| 添加码 | **6 位数字**（如 `427315`） | ~~BIP39 助记词~~ |
| 传输 | **TCP** | ~~QUIC/quinn~~ |
| 握手 | 公开 nonce 交换 → HKDF 派生会话密钥 | ~~TLS-PSK~~ |
| 帧加密 | **ChaCha20-Poly1305**（每帧随机 12B nonce） | — |
| 消息编码 | **JSON**（serde_json），图像走 base64 字段 | ~~Protobuf~~ |
| FFI | **手写 C ABI + 手写 JNI** | ~~UniFFI~~ |
| 持久化 | **各端原生加密存储**（Keychain/DPAPI/EncryptedSharedPreferences） | ~~redb 核心层~~ |
| 设备身份 | 只有 device_id 字符串，**无长期密钥** | ~~Ed25519 签名~~ |
| 图像 | **整帧**，硬上限 `MAX_IMAGE_BYTES = 32 MiB`；帧上限 `MAX_FRAME_BYTES = 48 MiB` | ~~64KB 分块~~ |
| 设备列表 | **只显示当前在线**（掉线即移除，三端一致） | ~~显示离线置灰~~ |
| 邀请 | 6 位码 + 一键复制 | ~~二维码/扫码~~ |
| 心跳 | 5s ping / 15s 超时 / 5s 重连扫描 / 3s connect 超时 | — |
| 踢出 | 本地 blocklist（软踢）；硬隔离靠"New group"换码 | — |

## 进度

| Phase | 内容 | 状态 |
|---|---|---|
| 1 | Rust 核心 + 桌面文本同步 + CLI | ✅ 完成 |
| 2 | 图像同步 + macOS SwiftUI GUI + Keychain/DPAPI | ✅ 完成 |
| 1补 | Windows Tauri 客户端 | ✅ 完成 |
| 3 | Android（Compose + AccessibilityService + JNI） | 🟡 主体完成，有技术债（见下） |
| 4 | iOS（前台自动 + Share Extension）+ macOS 迁 Xcode workspace + 菜单栏驻留 | 🔨 **进行中**（见下） |
| 5 | 历史回看 / 离线补传 / 全局快捷键 / Noise 升级等 | ⏳ 未开始 |

## ⬅️ 当前正在做：Phase 4 iOS（接力点）

**已完成**：
- `scripts/build_rust_apple.sh` 产出 `desktop-macos/vendor/LocalClipCore.xcframework`（macOS universal + iOS arm64 + iOS Sim universal 三 slice）✅
- `desktop-macos/` 用 **XcodeGen**（`project.yml`）生成 Xcode 工程，4 个 target：
  - `LocalClipKit/`（Swift Package，三端共享：LocalClipCore.swift 包 C ABI、AppState.swift 状态机、Keychain、SharedQueue、ClipboardProvider 协议、Views/ContentView.swift）
  - `LocalClipMac/`（macOS 菜单栏 App，MenuBarExtra，MacClipboardProvider 用 NSPasteboard）
  - `LocalClipiOS/`（iOS 主 App，iOSClipboardProvider 用 UIPasteboard，App Group `group.com.localclip.shared`）
  - `LocalClipShare/`（iOS Share Extension，把分享内容写进 App Group 队列，主 App 前台时 drain 广播）
- **三 target 都构建通过**（macOS + iOS Simulator）✅
- iOS 应用在 iPhone 16 Pro 模拟器**启动成功**（日志见 code=、node starting）✅

**待验证（接力者从这里继续）**：
- ⬜ **iOS 模拟器 ↔ Mac 的 LAN 同步还没验通**。iOS app 起来了，但 CLI 对端没连上。
  - 怀疑：① iOS 首次启动有 **Local Network 权限弹窗**，模拟器里要在 UI 上点允许；② 模拟器 mDNS 多播能否到达宿主 LAN 上的 CLI/Mac app 存疑（这是模拟器已知限制，和 Android emulator 同理）。
  - **更可靠的验证路径**：开**两个 iOS 模拟器**互相同步（同宿主网络栈），或 **iOS 模拟器 ↔ 这台 Mac 上新建的 Xcode macOS app**。如果模拟器 mDNS 实在不通，就上**真机**（用户的 iPhone，免费 Apple ID 7 天签名直装即可——用户已选"模拟器先跑通，真机后补"）。
- ⬜ Share Extension 端到端验证（从 Safari 分享 → 队列 → 主 App 广播）
- ⬜ macOS 菜单栏 App 实际跑一下（MenuBarExtra 弹窗）

**验证命令**（已知可用）：
```bash
# 重新生成 Xcode 工程（改了 project.yml 后）
cd desktop-macos && xcodegen generate

# 重建 xcframework（改了 Rust 核心后）
./scripts/build_rust_apple.sh

# 构建 + 跑 iOS 模拟器
xcodebuild -project desktop-macos/LocalClip.xcodeproj -scheme LocalClipiOS \
  -configuration Debug -destination 'platform=iOS Simulator,name=iPhone 16 Pro' build
xcrun simctl boot "iPhone 16 Pro"; open -a Simulator
xcrun simctl install booted <path-to-LocalClip.app>
xcrun simctl launch --console-pty booted com.localclip.ios   # 看 stderr 日志

# 构建 macOS 菜单栏 app
xcodebuild -project desktop-macos/LocalClip.xcodeproj -scheme LocalClipMac \
  -configuration Debug -destination 'platform=macOS' build

# CLI 对端（验证同步用），代码替换成 iOS 打印的 code
core/target/release/localclip serve --name mac-cli --code <6位码>
```

## Phase 3 Android 技术债（回头要还，记在 docs/phases/phase-3-android.md 的 T-debt-1）

我之前为解决 MIUI 后台读剪贴板，**违反 docs 加了一个前台 Service**（`SyncForegroundService.kt`）。docs 明确排除前台 Service 方案。MIUI 根因其实是 appops `READ_CLIPBOARD` 默认 "ask"，用户手动改 allow 即可。**收尾时要拆掉这个 Service**，改回纯 AccessibilityService + 写 MIUI 引导清单。Android 当前能用（前台 + on-resume 同步通），不急。

## 目录速查

```
core/                       Rust workspace（核心+CLI+FFI+JNI）
  localclip-core/src/       crypto/discovery/transport/protocol/node/embed
  localclip-cli/            调试 CLI（serve --name --code；stdin: 文本 / @img / @kick）
  localclip-ffi/            C ABI（给 Swift/Tauri）+ include/localclip.h
  localclip-jni/            JNI（给 Kotlin）
desktop-windows/            Tauri 2 + Svelte（src-tauri/src/lib.rs + store.rs；src/routes/+page.svelte）
desktop-macos/              Apple workspace（project.yml + LocalClipKit + LocalClipMac/iOS/Share）
mobile-android/             Gradle + Compose（app/src/main/kotlin/com/localclip/android/）
scripts/                    build_*.sh + smoke_*.sh
docs/                       设计文档（01-08 + phases/）
```

## 构建/测试速查

```bash
# Rust 核心测试（14 单测 + 1 e2e）
cd core && cargo test
cd core && cargo test --test two_node -- --ignored --nocapture

# 桌面冒烟
./scripts/smoke_two_processes.sh        # CLI↔CLI 文本
./scripts/smoke_macos_gui.sh            # 旧 SPM macOS GUI（Phase 4 后改用 Xcode 构建的 app）
./scripts/smoke_reconnect_kick.sh       # 重连+踢出

# 各端构建
./scripts/build_macos_app.sh            # ⚠️ 旧 SPM 路径，Phase 4 迁 Xcode 后需更新成 xcodebuild
./scripts/build_rust_apple.sh           # xcframework
./scripts/build_android_libs.sh         # Android .so × 3 ABI
scripts/build_windows_app.bat           # 在 Windows 上跑，出 MSI
```

> **注意**：`scripts/build_macos_app.sh` 和 `smoke_macos_gui.sh` 还指向已删除的旧 SPM 包（`LocalClipMac/Package.swift`），Phase 4 迁 Xcode 后这俩要更新。macOS app 现在用 `xcodebuild -scheme LocalClipMac` 构建。

## git

远程：`git@github.com:S1ashG/localClip.git`（分支 main）。用户在 Windows / 真机验证时会 pull。**提交/推送前问用户**（除非用户说了直接推）。提交信息末尾带：
```
🤖 Generated with [Claude Code](https://claude.com/claude-code)
Co-Authored-By: Claude <noreply@anthropic.com>
```
