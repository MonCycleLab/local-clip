# 仓库目录结构

实际布局（与代码同步）：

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
├── core/                              # Rust workspace
│   ├── Cargo.toml                     # workspace 根（成员：core/cli/ffi/jni）
│   ├── Cargo.lock                     # 锁定，提交到 git
│   ├── .cargo/config.toml             # Android NDK 链接器配置
│   │
│   ├── localclip-core/                # ★ 跨端共享的核心库 ★
│   │   ├── Cargo.toml
│   │   ├── src/
│   │   │   ├── lib.rs                 # 模块 re-exports
│   │   │   ├── crypto.rs              # 添加码 → HKDF → PSK → 会话密钥；ChaCha20-Poly1305 帧加解密
│   │   │   ├── discovery.rs           # mDNS via `mdns-sd`
│   │   │   ├── transport.rs           # TCP + 握手 + 加密帧；可拆 reader/writer
│   │   │   ├── protocol.rs            # 消息类型（Hello/ClipUpdate/Ping）+ LoopbackGuard
│   │   │   ├── node.rs                # 高层 Node：accept loop、拨号、重连扫描、blocklist、心跳
│   │   │   └── embed.rs               # event_to_json / peers_to_json，给 FFI/JNI 复用
│   │   └── tests/
│   │       └── two_node.rs            # 同进程双节点 e2e 测试（默认 ignored，需 --ignored 跑）
│   │
│   ├── localclip-cli/                 # 开发期调试用 CLI（重要工具）
│   │   ├── Cargo.toml
│   │   └── src/main.rs                # 双进程跑两个 peer 互测；stdin 可发文本 / @img / @kick / @unkick
│   │
│   ├── localclip-ffi/                 # C ABI，给 Swift（macOS/iOS）+ Tauri Mac 预览用
│   │   ├── Cargo.toml                 # crate-type = ["staticlib", "cdylib"]
│   │   ├── include/
│   │   │   └── localclip.h            # 手写头文件
│   │   └── src/lib.rs                 # 暴露 lc_node_* 函数
│   │
│   └── localclip-jni/                 # JNI，给 Kotlin（Android）用
│       ├── Cargo.toml                 # crate-type = ["cdylib"]
│       └── src/lib.rs                 # Java_com_localclip_android_NativeBridge_* 函数 + logcat writer
│
├── desktop-windows/                   # Tauri 2 项目
│   ├── package.json                   # @tauri-apps/cli + Svelte + Vite
│   ├── svelte.config.js               # adapter-static (SPA in WebView)
│   ├── vite.config.js
│   ├── tsconfig.json
│   ├── README.md                      # Windows 端 build / 验证说明
│   ├── src/                           # Svelte 前端
│   │   ├── app.html
│   │   └── routes/
│   │       ├── +layout.ts
│   │       └── +page.svelte           # 两栏 UI
│   └── src-tauri/                     # Rust 后端
│       ├── Cargo.toml                 # 直接依赖 ../../core/localclip-core（同进程，无 FFI）
│       ├── tauri.conf.json
│       ├── build.rs
│       ├── capabilities/
│       └── src/
│           ├── main.rs                # 入口
│           ├── lib.rs                 # Controller + Tauri commands + 事件桥 + clipboard-master 监听
│           └── store.rs               # JSON 配置；Windows 下 DPAPI 加密添加码
│
├── desktop-macos/                     # macOS（Phase 1/2）+ iOS（Phase 4）
│   └── LocalClipMac/                  # 现状：SPM 包，生成 .app；Phase 4 会改建为 Xcode workspace
│       ├── Package.swift
│       ├── Sources/
│       │   ├── CLocalClip/            # 系统库 target：module.modulemap + localclip.h
│       │   │   ├── module.modulemap
│       │   │   └── localclip.h        # 从 core/localclip-ffi/include/ 复制
│       │   └── LocalClipApp/
│       │       ├── LocalClipApp.swift # @main
│       │       ├── ContentView.swift
│       │       ├── AppState.swift     # 状态机：从 NodeEvent 推动 UI、持久化
│       │       ├── PasteboardMonitor.swift  # NSPasteboard.changeCount 轮询
│       │       ├── LocalClipCore.swift      # 包 C ABI（OpaquePointer + nativePollEvent）
│       │       └── Keychain.swift     # 添加码加密存储
│       └── dist/                      # 脚本生成的 .app（gitignore）
│
│   （Phase 4 计划：建 LocalClip.xcworkspace，并行容纳 LocalClip-macOS / LocalClip-iOS /
│     LocalClip-Share / LocalClipKit；同时把上面的 SPM 迁进来；
│     Rust 编译产物升级为 vendor/localclip_core.xcframework）
│
├── mobile-android/                    # Android Studio project
│   ├── settings.gradle.kts
│   ├── build.gradle.kts
│   ├── gradle.properties
│   ├── local.properties               # 含 sdk.dir 绝对路径（gitignore，机器特定）
│   └── app/
│       ├── build.gradle.kts
│       └── src/main/
│           ├── AndroidManifest.xml
│           ├── kotlin/com/localclip/android/
│           │   ├── MainActivity.kt
│           │   ├── LocalClipController.kt       # 单例：node 生命周期、持久化、剪贴板监听、MulticastLock
│           │   ├── NativeBridge.kt              # JNI 对应方法的 external 声明 + loadLibrary
│           │   ├── ClipboardAccessibilityService.kt
│           │   ├── AccessibilityUtil.kt
│           │   └── ui/
│           │       └── AppScreen.kt             # Jetpack Compose 两栏 UI
│           ├── res/
│           │   ├── values/strings.xml
│           │   └── xml/
│           │       ├── accessibility_service_config.xml
│           │       └── file_paths.xml           # FileProvider 配置（图像剪贴板用）
│           └── jniLibs/                         # Rust 编译产物（gitignore，由脚本生成）
│               ├── arm64-v8a/liblocalclip_jni.so
│               ├── armeabi-v7a/liblocalclip_jni.so
│               └── x86_64/liblocalclip_jni.so
│
└── scripts/                           # 构建脚本 + 端到端冒烟脚本
    ├── build_macos_app.sh             # SPM build → 组装 .app → ad-hoc 签名
    ├── build_windows_app.bat          # Windows 上跑：npm install + tauri build → MSI
    ├── build_android_libs.sh          # cargo 编 3 个 ABI 的 .so → 拷进 mobile-android/app/src/main/jniLibs/
    ├── smoke_two_processes.sh         # 双 CLI 进程互通测试
    ├── smoke_macos_gui.sh             # macOS GUI ↔ CLI 文本同步测试
    ├── smoke_macos_image.sh           # macOS GUI ↔ CLI 图像同步测试
    ├── smoke_reconnect_kick.sh        # 重连 + 踢出 + 取消踢出测试
    ├── smoke_jni_host.sh              # 用宿主 JVM 加载 JNI 库验证 Android 桥
    └── jnitest/                       # smoke_jni_host.sh 用的 Java 测试桩
        ├── com/localclip/android/NativeBridge.java
        └── HostHarness.java
```

## 各目录职责一句话

| 路径 | 职责 |
|---|---|
| `docs/` | 设计文档，agent 阅读起点 |
| `core/localclip-core/` | 共享协议 / 加密 / 发现 / 传输 / 状态机；改协议都改这里 |
| `core/localclip-cli/` | 命令行调试工具；早期开发主战场 |
| `core/localclip-ffi/` | C ABI，给 Swift / Tauri 用 |
| `core/localclip-jni/` | JNI，给 Kotlin 用 |
| `desktop-windows/` | Windows Tauri App |
| `desktop-macos/LocalClipMac/` | macOS SwiftUI App（Phase 4 后会迁入 Xcode workspace 和 iOS 共存） |
| `mobile-android/` | Android App |
| `scripts/` | 构建脚本 + 端到端冒烟脚本 |

## 跨端编译产物

| 目标 | 产物 | 输出位置 | 怎么用 |
|---|---|---|---|
| Windows | `localclip-tauri.exe` + `LocalClip_*.msi` | `desktop-windows/src-tauri/target/release/` | 直接拷便携 exe 或装 MSI |
| macOS（SPM 现状） | `liblocalclip_ffi.a` + `LocalClip.app` | `core/target/{debug,release}/` + `desktop-macos/LocalClipMac/dist/` | 双击 .app |
| macOS / iOS（Phase 4 之后） | `LocalClipCore.xcframework` | `desktop-macos/vendor/`（规划） | Xcode workspace 引入 |
| Android | `liblocalclip_jni.so` × 3 ABI + `app-debug.apk` | `mobile-android/app/src/main/jniLibs/<abi>/` 和 `mobile-android/app/build/outputs/apk/` | `adb install` |

> **生成产物在 git 里的处理**：所有 `target/`、`.build/`、`dist/`、`build/`、`jniLibs/`、`node_modules/`、`.gradle/`、`local.properties`、`.svelte-kit/` 都已加入 `.gitignore`。仓库只追踪源码、配置、文档、脚本，总大小 ~700 KB。Clone 后用 `scripts/` 下的脚本重新生成。
