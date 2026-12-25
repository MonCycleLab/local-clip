# AGENTS.md — LocalClip 项目背景

> 给在本仓库工作的 AI agent 的宏观背景。这是**稳定的项目说明**，不是某次会话的进度快照。
> 具体"当前在做什么"看 git log 最新提交、`docs/phases/` 里各 Phase 的勾选状态、以及用户给的任务指令。

---

## 0. 与用户协作的方式

- **渐进式、不留尾巴**：每个 Phase 要从实际架构上做完整、自己验证通过再交付，不要做一半丢给用户。
- **偏离计划时先判断"改后是否更好"**：更好就采用并**同步改 docs**；只是开发顺序问题就按 docs 走。
- **docs/ 是真相源**。任何架构/决策问题先查 docs/。改了实现必须同步改 docs，保持一致，不能出现 docs 与代码冲突。

---

## 1. 这是什么 / 目标

**LocalClip** 是一个**跨平台局域网剪贴板同步工具**，覆盖 **Windows / macOS / Android / iOS** 四端。

核心价值：同一 WiFi 下，把剪贴板内容（**文本 + 图像**）在用户**自己的设备组**内秒级自动同步。复制一个 URL / 密码 / 截图，在另一台设备直接粘贴。

设计原则：
1. **本地优先**：全程走 LAN，**不依赖任何云**，不出网。
2. **零信任分组**：用 6 位数字"添加码"分组，组密钥从添加码派生；非同组设备扫到也解不开内容。多人同网各开各组，剪贴板不串。
3. **无感**：桌面端后台自动；移动端在系统允许范围内尽量无感。
4. **轻量原生**：避免 Electron 类全栈浏览器方案。

明确**不做**：互联网穿透/跨网同步、云账户、完整剪贴板历史管理器、离线设备重连补传（OS 剪贴板无条目级时间戳）。详见 `docs/01-background.md` 和 `docs/08-risks.md`。

目标用户：同时持有四类设备的个人；以及小型办公室（同事各自分组）。最终会作为**开源项目公开发布**。

---

## 2. 架构

**Rust 共享核心 + 各平台原生 UI。** 协议 / 加密 / mDNS 发现 / 传输 / 状态机只在 Rust 核心写一次（`core/localclip-core/`）；各端只负责 UI + 系统剪贴板读写 + 桥接核心。

```
        ┌─────────────────────────────────────────┐
        │      core/localclip-core (Rust)          │
        │  discovery(mDNS) · crypto(HKDF+ChaCha)   │
        │  transport(TCP+AEAD) · node(状态机)       │
        │  protocol(消息) · embed(事件JSON)         │
        └─────────────────────────────────────────┘
          ▲C ABI        ▲C ABI         ▲JNI       ▲同进程
   localclip-ffi    localclip-ffi  localclip-jni  (直接链)
          │             │              │            │
      ┌───┴───┐    ┌────┴────┐    ┌────┴────┐  ┌────┴────┐
      │ macOS │    │   iOS   │    │ Android │  │ Windows │
      │SwiftUI│    │ SwiftUI │    │ Compose │  │Tauri+Sv │
      └───────┘    └─────────┘    └─────────┘  └─────────┘
```

数据流：本地剪贴板变化 → 原生监听器抓到 → 调核心 `broadcast_*` → 核心防回写去重 → TCP+加密帧发给组内在线 peer → 对端核心解密去重 → 事件回调宿主 → 宿主写本地剪贴板（带防回写抑制）。

---

## 3. 各端技术框架

| 端 | UI | 剪贴板入口 | 与核心 | 加密存储 | 产物 |
|---|---|---|---|---|---|
| **macOS** | Tauri 2 + Svelte 5（`desktop/`，菜单栏 + 按需面板） | `NSPasteboard.changeCount` 轮询（300 ms），15.4+ 先查 `accessBehavior` | 同进程直接链 Rust | Keychain（`keyring`） | `.app` + `.dmg`（arm64，Apple Development 签名，未公证） |
| **Windows** | Tauri 2 + Svelte 5（`desktop/`，托盘 + 按需面板） | `AddClipboardFormatListener`（clipboard-master） | 同进程直接链 Rust | DPAPI（`CryptProtectData` 用户域） | `.msi`（未签名，带专用网络防火墙规则） |
| **iOS** | SwiftUI | 前台 `UIPasteboard` + Share Extension | C ABI（localclip-ffi，经 LocalClipKit） | Keychain（App Group 共享） | `.ipa`（TestFlight/直装） |
| **Android** | Jetpack Compose | AccessibilityService | JNI（localclip-jni） | EncryptedSharedPreferences | `.apk` |

- macOS 和 Windows 自 v0.4.0 起是 `desktop/` 下**同一个 Tauri 2 App**（identifier `com.localclip.desktop`），取代原来的 SwiftUI Mac App 和单独的 Windows 客户端。状态全在 Rust 后端，Svelte 前端只渲染快照；剪贴板读写走 `arboard`。
- iOS 用 **`LocalClipKit`** Swift Package（核心包装、状态机、Keychain、共享队列、ClipboardProvider 协议、SwiftUI 视图），主 App 和 Share Extension 只实现平台特定部分。`desktop-macos/LocalClipMac/` 是已被 `desktop/` 取代、待删除的旧 SwiftUI Mac App。
- Apple 工程用 **XcodeGen**（`desktop-macos/project.yml`）生成，不手动维护 `.xcodeproj`。
- 协议自 v0.4.0 起是 v2，和 v1 客户端不兼容。仓库里提交的 Android `jniLibs` 和 iOS xcframework 仍是 v1 时的构建，要和桌面端互通需先重跑 `build_android_libs.sh` / `build_rust_apple.sh`。

---

## 4. 关键技术决策（已定稿，勿推翻；详见 docs/04-tech-stack.md + 06-protocol-spec.md）

| 项 | 选择 | 排除了 |
|---|---|---|
| 添加码 | **6 位数字**（如 `427315`） | BIP39 助记词 |
| 传输 | **TCP** | QUIC/quinn |
| 握手 | 交换公开 16B nonce → HKDF-SHA256 派生会话密钥 | TLS-PSK |
| 帧加密 | **ChaCha20-Poly1305**，每帧随机 12B nonce，长度前缀帧 | — |
| 消息编码 | **JSON**（serde_json），图像走 base64 字段 | Protobuf |
| FFI | **手写 C ABI + 手写 JNI** | UniFFI |
| 持久化 | **各端原生加密存储** | redb 核心层 |
| 设备身份 | 只有 device_id 字符串，**无长期非对称密钥/签名** | Ed25519 |
| 图像 | **整帧**传输，硬上限 `MAX_IMAGE_BYTES=32 MiB`，帧上限 `MAX_FRAME_BYTES=48 MiB` | 64KB 分块 |
| 设备列表 | **只显示当前在线**（掉线即移除，三端一致） | 离线置灰保留 |
| 邀请 | 6 位码 + 一键复制 | 二维码/扫码 |
| 心跳/重连 | 5s ping、15s 超时判离线、5s 重连扫描、3s connect 超时、多地址尝试(IPv4优先/跳过 link-local) | — |
| 踢出 | 本地 blocklist（软踢）；硬隔离靠 "New group" 换码 | 全组共识 kick 消息 |

威胁模型：**友好的小型 LAN**（家人/同事），不是对抗性攻击者。所以 6 位码 + AEAD 足够，不上 Ed25519/Noise。

---

## 5. 项目结构

```
core/                          Rust workspace（成员：core / cli / ffi / jni）
  localclip-core/src/          crypto · discovery · transport · protocol · node · embed
  localclip-core/tests/        two_node.rs（同进程双节点 e2e，默认 ignored）
  localclip-cli/               调试 CLI（serve --name [--code --port --id --paused]；stdin: 文本 / @img <path> / @kick <id> / @unkick <id>）
  localclip-ffi/               C ABI（给 Swift / iOS）+ include/localclip.h（手写头文件）
  localclip-jni/               JNI（给 Kotlin），符号 Java_com_localclip_android_NativeBridge_*
desktop/                       桌面 App（macOS + Windows）：Tauri 2 + Svelte 5
  src/routes/+page.svelte      唯一路由：主面板 + 设置页 + 对话框
  src/lib/                     tokens.css（浅色 + 深色）· ui.ts · components/ · icons/
  src-tauri/src/               lib.rs（Controller、commands、UiState 快照、事件桥）· group.rs · clip.rs · watch.rs
                               · perm.rs · netmon.rs · recent.rs · panel.rs · store.rs（state.json）· secret.rs（Keychain / DPAPI）
  src-tauri/wix/firewall.wxs   MSI 防火墙规则（专用网络：TCP + UDP 5353）
desktop-macos/                 Apple 工程（XcodeGen）
  project.yml                  XcodeGen spec（改了它要 `xcodegen generate`）
  LocalClip.xcodeproj/         生成的工程（提交到 git）
  LocalClipKit/                Swift Package：iOS 共享代码
  LocalClipiOS/                iOS 主 App target（iOSClipboardProvider=UIPasteboard）
  LocalClipShare/              iOS Share Extension target（写 App Group 队列）
  LocalClipMac/                旧 SwiftUI 菜单栏 App，已被 desktop/ 取代，待删除
  vendor/                      LocalClipCore.xcframework（build_rust_apple.sh 生成）
mobile-android/                Gradle + Compose
  app/src/main/kotlin/com/localclip/android/   MainActivity · LocalClipController · NativeBridge · ClipboardAccessibilityService · AccessibilityUtil · SyncForegroundService（技术债）· ui/AppScreen
  app/src/main/jniLibs/<abi>/  liblocalclip_jni.so（build_android_libs.sh 生成）
scripts/                       构建脚本（build_macos_app.sh · build_windows_app.bat · build_rust_apple.sh · build_android_libs.sh）+ 冒烟脚本（smoke_*.sh）
docs/                          设计文档（01-08 + phases/1-5 + v0.4.0/）—— 真相源
.github/workflows/ci.yml       CI：macOS + Windows 上跑核心测试、冒烟、桌面测试、打包、启动检查、MSI 安装冒烟
```

App Group（iOS）：`group.com.localclip.shared`。Bundle id：桌面（macOS + Windows）=`com.localclip.desktop`，iOS=`com.localclip.ios`，Share=`com.localclip.ios.share`，Android=`com.localclip.android`（旧 SwiftUI Mac App 为 `com.localclip.mac`）。

---

## 6. 构建 / 测试 / 验证命令

```bash
# Rust 核心测试（14 单测 + 1 双节点 e2e）
cd core && cargo test
cd core && cargo test --test two_node -- --ignored --nocapture

# 桌面冒烟（CLI↔CLI / 重连+踢出）
./scripts/smoke_two_processes.sh
./scripts/smoke_reconnect_kick.sh

# CLI 调试对端（验证任意端同步用；code 换成对端打印的 6 位码）
cd core && cargo run --release --bin localclip -- serve --name mac-cli --code 427315

# macOS 桌面 App（Tauri，desktop/；出 .app + .dmg）
./scripts/build_macos_app.sh

# Windows（在 Windows 机器上跑，出 MSI）
scripts\build_windows_app.bat

# Apple：生成工程 + 建 xcframework + 构建
cd desktop-macos && xcodegen generate
./scripts/build_rust_apple.sh                                   # 改了 Rust 核心后要重跑并重新提交 vendor/xcframework
xcodebuild -project desktop-macos/LocalClip.xcodeproj -scheme LocalClipiOS -destination 'platform=iOS Simulator,name=iPhone 16 Pro' build
xcrun simctl boot "iPhone 16 Pro"; open -a Simulator
xcrun simctl install booted <LocalClip.app 路径>; xcrun simctl launch --console-pty booted com.localclip.ios

# Android（出 .so + APK；改了 Rust 核心后重跑 build_android_libs.sh 并重新提交 jniLibs）
./scripts/build_android_libs.sh
cd mobile-android && gradle :app:assembleDebug
```

> ⚠️ `scripts/build_macos_app.sh` 已在 v0.4.0 重写为 Tauri 构建脚本（`desktop/`）；`scripts/smoke_macos_gui.sh` 和 `smoke_macos_image.sh` 在 T11 删除。

环境基线：Rust 1.95+ / Node 22+ / Xcode 16+（iOS 18 SDK）/ Android NDK 26 + SDK 34 / Kotlin 2.0 / Tauri 2 / xcodegen。Apple Rust targets：aarch64-apple-darwin、x86_64-apple-darwin、aarch64-apple-ios、aarch64-apple-ios-sim、x86_64-apple-ios。

---

## 7. 进度概览

| Phase | 内容 | 状态 |
|---|---|---|
| 1 | Rust 核心 + 桌面文本同步 + CLI | ✅ |
| 2 | 图像同步 + macOS GUI + Keychain/DPAPI | ✅ |
| 1补 | Windows Tauri 客户端 | ✅ |
| 3 | Android（Compose + AccessibilityService + JNI） | 🟡 主体完成，有技术债 |
| 4 | iOS + macOS 迁 Xcode workspace + 菜单栏驻留 | 🔨 进行中 |
| 5 | 历史回看/离线补传/全局快捷键/Noise 升级等 | ⏳ |

各 Phase 的详细任务清单与勾选状态在 `docs/phases/`。

**已知技术债**：Phase 3 期间为绕 MIUI 后台读剪贴板限制，违反 docs 加了个前台 Service（`mobile-android/.../SyncForegroundService.kt`）。docs 明确排除前台 Service 方案，MIUI 根因是 appops `READ_CLIPBOARD` 默认 "ask"（用户手动改 allow 即可）。Android 收尾时要拆掉这个 Service、改回纯 AccessibilityService + 写国产 ROM 引导。记在 `docs/phases/phase-3-android.md` 的 T-debt-1。

---

## 8. Git

远程：`https://github.com/MonCycleLab/local-clip.git`（默认分支 main，公开开源仓库）。

```bash
git clone https://github.com/MonCycleLab/local-clip.git
```

改动走 PR 合到 main；CI（`.github/workflows/ci.yml`）在 PR 上运行，除构建和测试外还检查被跟踪文件里不能有个人路径和私网 IPv4 地址（文档和测试用 192.0.2.0/24 等文档专用网段）。

**仓库策略**：这是要公开的开源项目，凡是别人 clone 后**编译/使用需要的文件都进 git**——包括跨平台预编译产物（`desktop-macos/vendor/*.xcframework`、`mobile-android/.../jniLibs/*.so`）和生成的 Xcode 工程（`LocalClip.xcodeproj`），降低 clone 后的编译门槛。**只忽略**纯构建缓存（`target/`、`node_modules/`、`.build/`、`DerivedData/`、`.gradle/` 等，由 cargo/npm/gradle/xcodebuild 自动重建）和机器特定文件（`local.properties`、`.DS_Store`）。详见 `.gitignore` 注释。

> 注意：xcframework 和 jniLibs 是 Rust 核心的编译产物。**改了 `core/` 后**要重跑 `build_rust_apple.sh` / `build_android_libs.sh` 重新生成并**一并提交**，否则提交里的二进制会和源码不同步。

AI agent 生成的提交，信息末尾带 Co-Authored-By 行，例如：
```
Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
```
