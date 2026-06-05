# 仓库目录结构

```
localClip/
├── README.md
├── LICENSE
├── docs/                              # 设计文档
│   ├── 01-background.md
│   ├── 02-requirements.md
│   ├── 03-platform-constraints.md
│   ├── 04-tech-stack.md
│   ├── 05-architecture.md
│   ├── 06-protocol-spec.md
│   ├── 07-directory-structure.md
│   ├── 08-risks.md
│   └── phases/
│       ├── phase-1-desktop-text-sync.md
│       ├── phase-2-images-and-gui.md
│       ├── phase-3-android.md
│       ├── phase-4-ios.md
│       └── phase-5-enhancements.md
│
├── proto/                             # Protobuf 定义（语言无关）
│   └── localclip/
│       └── v1/
│           └── messages.proto
│
├── core/                              # Rust workspace
│   ├── Cargo.toml                     # workspace 根
│   ├── Cargo.lock
│   ├── rust-toolchain.toml            # 锁定工具链版本
│   ├── localclip-core/                # 核心库（编译为 cdylib + staticlib）
│   │   ├── Cargo.toml
│   │   ├── build.rs                   # 编译 .proto，运行 uniffi-bindgen
│   │   ├── src/
│   │   │   ├── lib.rs                 # 对外门面
│   │   │   ├── ffi.rs                 # UniFFI scaffolding
│   │   │   ├── engine.rs              # 顶层 LocalClipEngine
│   │   │   ├── discovery.rs           # mDNS
│   │   │   ├── crypto.rs              # HKDF / Ed25519
│   │   │   ├── transport.rs           # QUIC server + client
│   │   │   ├── protocol/
│   │   │   │   ├── mod.rs
│   │   │   │   ├── handshake.rs
│   │   │   │   ├── events.rs
│   │   │   │   └── anti_loopback.rs
│   │   │   ├── storage.rs             # redb 持久化
│   │   │   └── proto.rs               # prost 生成的代码 (build.rs 引入)
│   │   └── localclip.udl              # UniFFI 接口定义
│   └── localclip-cli/                 # 调试用 CLI（开发期最重要的工具）
│       ├── Cargo.toml
│       └── src/
│           └── main.rs                # 双进程跑两个 peer 互测
│
├── desktop-windows/                   # Tauri 2 项目
│   ├── package.json
│   ├── src-tauri/
│   │   ├── Cargo.toml                 # 依赖 ../../core/localclip-core
│   │   ├── tauri.conf.json
│   │   └── src/
│   │       ├── main.rs
│   │       └── clipboard_win.rs       # AddClipboardFormatListener
│   └── src/                           # 前端 (Svelte/Vue/...)
│       ├── App.svelte
│       ├── routes/
│       └── lib/
│
├── desktop-macos/                     # Xcode workspace（含 macOS + iOS）
│   ├── LocalClip.xcworkspace
│   ├── LocalClipKit/                  # Swift Package：共享数据模型 + Rust 绑定包装
│   │   ├── Package.swift
│   │   └── Sources/LocalClipKit/
│   │       ├── Engine.swift           # 包装 UniFFI 生成的 LocalClipEngine
│   │       ├── ClipboardBridge.swift
│   │       └── Models.swift
│   ├── LocalClip-macOS/               # macOS 菜单栏 App
│   │   ├── LocalClipApp.swift         # @main, MenuBarExtra
│   │   ├── ContentView.swift
│   │   ├── ClipboardWatcher.swift     # NSPasteboard.changeCount
│   │   └── Info.plist
│   ├── LocalClip-iOS/                 # iOS App
│   │   ├── LocalClipApp.swift
│   │   ├── ContentView.swift
│   │   ├── ClipboardWatcher.swift     # UIPasteboard
│   │   └── Info.plist
│   ├── LocalClip-Share/               # iOS Share Extension
│   │   ├── ShareViewController.swift
│   │   └── Info.plist
│   └── vendor/
│       └── localclip_core.xcframework # Rust 编译产物（xcframework）
│
├── mobile-android/                    # Android Studio project
│   ├── build.gradle.kts
│   ├── settings.gradle.kts
│   └── app/
│       ├── build.gradle.kts
│       ├── src/main/
│       │   ├── AndroidManifest.xml
│       │   ├── java/com/localclip/app/
│       │   │   ├── MainActivity.kt
│       │   │   ├── ui/                # Jetpack Compose
│       │   │   ├── service/
│       │   │   │   └── ClipboardA11yService.kt
│       │   │   ├── core/              # 包装 UniFFI 生成的 Kt 绑定
│       │   │   └── App.kt
│       │   ├── res/
│       │   │   └── xml/
│       │   │       └── accessibility_service_config.xml
│       │   └── jniLibs/               # libloalclip_core.so 各 ABI
│       │       ├── arm64-v8a/
│       │       ├── armeabi-v7a/
│       │       └── x86_64/
│       └── src/main/kotlin/com/localclip/core/
│           └── (UniFFI 自动生成)
│
├── scripts/                           # 构建脚本
│   ├── build-rust-android.sh          # cargo ndk 编译四 ABI
│   ├── build-rust-apple.sh            # 编译 xcframework
│   ├── gen-bindings.sh                # 运行 uniffi-bindgen
│   └── release.sh
│
└── .github/workflows/                 # CI（可选）
    ├── core.yml                       # Rust 测试 + 跨平台编译
    ├── desktop-windows.yml
    ├── desktop-macos.yml
    └── android.yml
```

## 各目录职责一句话

| 路径 | 职责 |
|---|---|
| `docs/` | 设计文档，agent 阅读起点 |
| `proto/` | 语言无关的协议定义；`build.rs` 引用 |
| `core/localclip-core/` | 核心库；改协议都改这里 |
| `core/localclip-cli/` | 命令行 PoC 工具；早期开发主战场 |
| `desktop-windows/` | Windows Tauri App |
| `desktop-macos/LocalClipKit/` | macOS 和 iOS 共享的 Swift 代码 |
| `desktop-macos/LocalClip-macOS/` | macOS 菜单栏 App |
| `desktop-macos/LocalClip-iOS/` | iOS 主 App |
| `desktop-macos/LocalClip-Share/` | iOS Share Extension |
| `mobile-android/` | Android App |
| `scripts/` | 跨平台构建脚本 |

## 跨端编译产物

| 目标 | 产物 | 输出位置 |
|---|---|---|
| Windows | `localclip_core.dll` | `desktop-windows/src-tauri/`（同进程链接） |
| macOS | `LocalClipCore.xcframework` | `desktop-macos/vendor/` |
| iOS | 同上（合并在同一 xcframework） | 同上 |
| Android | `libloalclip_core.so` × 3 ABI | `mobile-android/app/src/main/jniLibs/<abi>/` |
