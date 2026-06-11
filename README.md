# LocalClip

> 跨平台局域网剪贴板同步 —— 同 WiFi 下的 Windows / macOS / Android / iOS 之间，自动把你的剪贴板内容（文本 + 图像）在**自己的设备组**内秒级同步。**本地优先**，所有流量走 LAN，不经任何云。

复制一条 URL、密码、一张截图就能在另一台设备直接粘贴出来。和办公室同事各自一组，剪贴板不会互相串。

---

## 目前状态

| Phase | 内容 | 状态 |
|---|---|---|
| 1 | Rust 核心（mDNS 发现 + PSK 握手 + 心跳 + 重连）、桌面文本同步 PoC、CLI 调试工具 | ✅ |
| 2 | 图像同步、macOS SwiftUI GUI、Keychain 加密添加码、踢出/邀请、可重连稳定连接 | ✅ |
| 1（补） | Windows Tauri 客户端、DPAPI 加密添加码、AddClipboardFormatListener | ✅ |
| 3 | Android（Kotlin/Compose + AccessibilityService + JNI 桥）、APK | 🟡 基本可用；MIUI 后台读取需手动放权 |
| 4 | iOS（前台自动 + Share Extension） | ⏳ 未开始 |
| 5 | 历史回看、离线补传、Noise 协议升级 等 | ⏳ |

CLI + macOS SwiftUI + Windows Tauri 在 LAN 上互通，已通过端到端冒烟。

---

## 平台覆盖

| 端 | UI 框架 | 剪贴板入口 | 持久化加密 | 安装产物 |
|---|---|---|---|---|
| macOS | SwiftUI（原生） | `NSPasteboard` | Keychain | `.app`（脚本生成） |
| Windows | Tauri 2 + Svelte | `AddClipboardFormatListener` via `clipboard-master` | DPAPI (`CryptProtectData`) | `.msi` 安装包 / 便携 `.exe` |
| Android | Jetpack Compose | AccessibilityService | EncryptedSharedPreferences | `.apk` |
| iOS | SwiftUI + Share Extension | 前台 `UIPasteboard` + 分享菜单 | Keychain (App Group) | `.ipa` (TestFlight) |
| CLI | 终端 | stdin（调试用） | 无 | `cargo run -p localclip-cli` |

所有平台共用同一份 **Rust 核心**（`core/localclip-core/`），协议、加密、发现、状态机只在那里实现一次。各端只负责 UI + 剪贴板的系统调用。

---

## 5 秒上手

1. 两台设备**装上 LocalClip** 并保持在**同一 WiFi**。
2. 在 A 设备上看屏幕显示的 6 位**添加码**（例如 `427315`）。
3. 在 B 设备上点 **Join group** → 输入 `427315` → Join。
4. 几秒后双方都能在成员列表看到对方（绿点 = online）。
5. 任意一边复制一段文本或一张图片，另一边 **⌘/Ctrl + V** 直接粘贴。

不同人想各开一组，各自点 **New group** 生成自己的码即可，组与组互不串扰。

---

## Clone 之后怎么编译运行

```bash
git clone git@github.com:S1ashG/localClip.git
cd localClip
```

### macOS 端 —— SwiftUI 原生版（推荐日常用）

**前置一次性装好**：
- Rust（`curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh`）
- Xcode Command Line Tools（`xcode-select --install`，含 Swift 编译器；不需要装完整 Xcode）

**一行命令构建**：
```bash
./scripts/build_macos_app.sh
open desktop-macos/LocalClipMac/dist/LocalClip.app
```

产物：`desktop-macos/LocalClipMac/dist/LocalClip.app`（自包含、~4 MB、ad-hoc 签名）。
首次打开右键 → 打开 → 仍要打开（绕过未签名验证）。

### Windows 端 —— Tauri + Svelte

**前置一次性装好**（去 Windows 机器上）：
- Rust（[rustup.rs](https://rustup.rs)，选 MSVC toolchain）
- Node.js LTS（[nodejs.org](https://nodejs.org)）
- Visual Studio Build Tools 2022（勾选 **Desktop development with C++**）
- WebView2 Runtime（Win10 21H2+ / Win11 已自带）

**一行命令构建**：
```cmd
scripts\build_windows_app.bat
```

产物在 `desktop-windows\src-tauri\target\release\`：
- `localclip-tauri.exe` —— **便携 exe**，重命名成 `LocalClip.exe` 拷走就能跑（不需要安装）
- `bundle\msi\LocalClip_0.3.0_x64_en-US.msi` —— **正式安装包**，双击装、加开始菜单图标、控制面板能卸载

想在 Mac 上预览 Windows 那边长什么样：
```bash
cd desktop-windows && npm install
npm run tauri build -- --bundles app
open src-tauri/target/release/bundle/macos/LocalClip.app
```

详见 [desktop-windows/README.md](desktop-windows/README.md)。

### Android 端（🟡 当前只验证了同 WiFi 真机连接）

**前置一次性装好**：
- Rust（同上）
- JDK 17（`brew install openjdk@17`）
- Android cmdline-tools + platform-tools (adb) + NDK 26.x + platform 34

**两步构建**：
```bash
# 1. 编译 Rust → 3 个 ABI 的 .so，自动塞进 jniLibs/
./scripts/build_android_libs.sh

# 2. Gradle 打 APK
cd mobile-android
gradle :app:assembleDebug
# 产物: app/build/outputs/apk/debug/app-debug.apk
```

无线 adb 装到真机：
```bash
adb pair <phone-ip>:<pair-port> <pairing-code>
adb connect <phone-ip>:<port>
adb install -r mobile-android/app/build/outputs/apk/debug/app-debug.apk
```

**MIUI 用户额外步骤**（已知必需）：设置 → 应用 → 管理应用 → LocalClip
- 启用 **自启动**
- 电池 → **无限制**
- 其他权限 → **后台读取剪贴板** → 允许

### 调试 CLI —— 不带 GUI 也能跑两台 peer 互测

```bash
cd core
cargo run --release --bin localclip -- serve --name laptop
# 打印一个添加码，例如 427315；在另一个终端：
cargo run --release --bin localclip -- serve --name desktop --code 427315
# stdin 敲文本即同步给对端
```

scripts/ 下有一系列冒烟脚本可以一键验证（参见下面"测试"一节）。

---

## 项目结构（一句话版，详细见 [docs/07-directory-structure.md](docs/07-directory-structure.md)）

```
localClip/
├── docs/                        # 设计文档：从问题陈述到分阶段计划
├── core/                        # ★ 跨端共享的 Rust 核心 ★
│   ├── localclip-core/          #   协议 / 加密 / mDNS / 节点
│   ├── localclip-cli/           #   调试 CLI
│   ├── localclip-ffi/           #   给 Swift（macOS/iOS）用的 C ABI
│   └── localclip-jni/           #   给 Kotlin（Android）用的 JNI
├── desktop-macos/LocalClipMac/  # SwiftUI 原生 App（SPM 构建，无 Xcode 项目）
├── desktop-windows/             # Tauri 2 + Svelte/TypeScript
│   ├── src-tauri/               #   Rust 后端（同进程链 Rust 核心）
│   └── src/routes/              #   Svelte UI
├── mobile-android/              # Gradle + Jetpack Compose
└── scripts/                     # 构建脚本 + 端到端冒烟脚本
```

---

## 测试

仓库里 14 个 Rust 单测 + 1 个两节点 e2e + 几个端到端冒烟脚本，全在 [scripts/](scripts/) 下：

```bash
# Rust 单元 + 集成测试（包含 e2e 两节点）
cd core && cargo test
cd core && cargo test --test two_node -- --ignored --nocapture

# 桌面 CLI 双进程：A↔B 文本互发
./scripts/smoke_two_processes.sh

# macOS GUI ↔ CLI 文本 + 图像
./scripts/smoke_macos_gui.sh
./scripts/smoke_macos_image.sh

# 重连健壮性 + 踢出 / 取消踢出
./scripts/smoke_reconnect_kick.sh

# JNI 桥（用宿主 JVM 验证 Android FFI 路径）
./scripts/smoke_jni_host.sh
```

---

## 安全模型简述（详见 [docs/02-requirements.md](docs/02-requirements.md) N 节）

- **添加码** → HKDF-SHA256 派生 **组 PSK**。添加码本身不上网，只用于本地派生。
- 设备间走 **TCP + ChaCha20-Poly1305**，从 PSK 派生会话密钥；非同组扫到对方也解不开包。
- 每条同步事件附 **内容哈希**，防回写 + 跨设备去重。
- 应用层 **心跳**（5s ping / 15s 超时）+ **多地址重连扫描**，掉线 ≤ 15s 内可见。
- 添加码本地存储：macOS 在 **Keychain**，Windows 用 **DPAPI**（`CryptProtectData` 用户域），Android 用 **EncryptedSharedPreferences**。

---

## 不做什么（明确范围）

- **不做** 互联网穿透 / 跨网络同步（坚持局域网）
- **不做** 云端账户体系
- **不做** 剪贴板历史管理器（Maccy / Ditto 类）—— Phase 5 之后再评估
- **不做** 离线设备重连后历史补传（OS 剪贴板无条目级时间戳，详见 [docs/03-platform-constraints.md](docs/03-platform-constraints.md)）

---

## 文档导览

| 文档 | 看什么 |
|---|---|
| [01-background](docs/01-background.md) | 问题陈述、为什么不复用现有方案 |
| [02-requirements](docs/02-requirements.md) | 功能 + 非功能需求 |
| [03-platform-constraints](docs/03-platform-constraints.md) | **重要**：四端剪贴板 API 底层硬限制 |
| [04-tech-stack](docs/04-tech-stack.md) | 各端技术选型理由 |
| [05-architecture](docs/05-architecture.md) | 系统架构总览 |
| [06-protocol-spec](docs/06-protocol-spec.md) | 同步协议详细规范 |
| [07-directory-structure](docs/07-directory-structure.md) | 仓库目录布局解释 |
| [08-risks](docs/08-risks.md) | 风险与取舍 |
| [phases/phase-1..5](docs/phases/) | 各阶段范围、验收、不在范围 |

---

## 路线图

短期：
- iOS 主 App + Share Extension（docs Phase 4）
- 把 Android 的前台 Service 还原成 docs 设计里的纯 AccessibilityService 方案 + 写一份 MIUI 引导流程

中期（Phase 5）：
- 剪贴板**本地历史回看**
- macOS / Windows **全局快捷键**
- 一台桌面机当**持久监听**给离线设备**补传**
- 协议升级到 Noise NK 握手

---

## License

MIT — see [LICENSE](LICENSE)（待补）
