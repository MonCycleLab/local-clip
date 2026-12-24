# 仓库目录结构

实际布局（与代码同步）：

```
localClip/
├── README.md
├── LICENSE
├── .github/workflows/ci.yml           # CI：macOS + Windows 上跑核心测试和冒烟、桌面测试、启动检查、MSI 安装冒烟
├── docs/                              # 设计文档
│   ├── 01-background.md
│   ├── 02-requirements.md
│   ├── 03-platform-constraints.md
│   ├── 04-tech-stack.md
│   ├── 05-architecture.md
│   ├── 06-protocol-spec.md
│   ├── 07-directory-structure.md
│   ├── 08-risks.md
│   ├── v0.4.0/                       # v0.4.0 方案、测试记录、手动测试清单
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
│   ├── localclip-ffi/                 # C ABI，给 Swift（iOS / LocalClipKit）用
│   │   ├── Cargo.toml                 # crate-type = ["staticlib", "cdylib"]
│   │   ├── include/
│   │   │   └── localclip.h            # 手写头文件
│   │   └── src/lib.rs                 # 暴露 lc_node_* 函数
│   │
│   └── localclip-jni/                 # JNI，给 Kotlin（Android）用
│       ├── Cargo.toml                 # crate-type = ["cdylib"]
│       └── src/lib.rs                 # Java_com_localclip_android_NativeBridge_* 函数 + logcat writer
│
├── desktop/                           # ★ 桌面 App：macOS + Windows 同一套（Tauri 2，v0.4.0 起）
│   ├── package.json                   # @tauri-apps/cli + Svelte 5 + Vite + vitest
│   ├── svelte.config.js               # adapter-static（SPA in WebView）
│   ├── vite.config.js
│   ├── tsconfig.json
│   ├── README.md                      # 桌面端 build / 验证说明
│   ├── static/fonts/                  # Inter / Geist Mono（OFL）
│   ├── src/                           # Svelte 前端（状态全在 Rust，前端只渲染快照）
│   │   ├── app.html
│   │   ├── routes/
│   │   │   ├── +layout.svelte / +layout.ts
│   │   │   └── +page.svelte           # 单路由：主面板（Joined / Empty / No network）+ 设置页 + 对话框
│   │   └── lib/
│   │       ├── tokens.css             # 设计系统变量：浅色 + 深色
│   │       ├── ui.ts / ui.test.ts     # UiState 类型和纯函数（vitest）
│   │       ├── components/            # Button / DeviceRow / ClipItem / CodeInput / Dialog / Switch / Toast …
│   │       └── icons/
│   └── src-tauri/                     # Rust 后端
│       ├── Cargo.toml                 # 直接依赖 ../../core/localclip-core（同进程，无 FFI）
│       ├── tauri.conf.json
│       ├── Info.plist                 # macOS：本地网络用途说明、Bonjour 服务类型
│       ├── build.rs
│       ├── capabilities/
│       ├── wix/firewall.wxs           # MSI 防火墙规则（Private：TCP + UDP 5353）
│       └── src/
│           ├── main.rs                # 入口
│           ├── lib.rs                 # Controller、Tauri commands、UiState 快照、事件桥
│           ├── group.rs               # 组成员和节点生命周期：启动、串行切换（新建 / 加入 / 重启）
│           ├── clip.rs                # 剪贴板内容、归一化哈希、宿主侧防回写；macOS 调用包在 autorelease pool 里
│           ├── watch.rs               # 剪贴板监听：macOS 300 ms 轮询 / Windows clipboard-master
│           ├── perm.rs                # macOS 剪贴板权限（accessBehavior）状态机
│           ├── netmon.rs              # 网络监视：可用 LAN 判定 + 去抖重启节点
│           ├── recent.rs              # 最近 3 条（只在内存）
│           ├── panel.rs               # 托盘 + 按需面板窗口（收起 60 s 后销毁）
│           ├── store.rs               # state.json（不含添加码）
│           └── secret.rs              # 添加码：macOS 钥匙串 / Windows DPAPI
│
├── desktop-macos/                     # Apple 工程（XcodeGen）：iOS + 待退役的 SwiftUI Mac App
│   ├── project.yml                    # XcodeGen spec
│   ├── LocalClip.xcodeproj/           # 生成的工程（提交到 git）
│   ├── LocalClipKit/                  # Swift Package：核心包装、状态机、Keychain、共享队列、SwiftUI 视图
│   ├── LocalClipiOS/                  # iOS 主 App（UIPasteboard）
│   ├── LocalClipShare/                # iOS Share Extension（写 App Group 队列）
│   ├── LocalClipMac/                  # 旧 SwiftUI 菜单栏 App，已被 desktop/ 取代；按 v0.4.0 plan §8 验收通过后删除
│   └── vendor/LocalClipCore.xcframework   # Rust 核心（build_rust_apple.sh 生成，提交到 git）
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
│           └── jniLibs/                         # Rust 编译产物（build_android_libs.sh 生成，提交到 git）
│               ├── arm64-v8a/liblocalclip_jni.so
│               ├── armeabi-v7a/liblocalclip_jni.so
│               └── x86_64/liblocalclip_jni.so
│
└── scripts/                           # 构建脚本 + 端到端冒烟脚本
    ├── build_macos_app.sh             # 桌面 App（desktop/）的 macOS 构建 → .app + .dmg，Apple Development 签名、未公证
    ├── build_windows_app.bat          # Windows 上跑：desktop/ 的 npm install + tauri build → MSI
    ├── build_rust_apple.sh            # 编 LocalClipCore.xcframework → desktop-macos/vendor/
    ├── build_android_libs.sh          # cargo 编 3 个 ABI 的 .so → 拷进 mobile-android/app/src/main/jniLibs/（NDK 位置取 ANDROID_NDK_HOME / ANDROID_HOME）
    ├── smoke_two_processes.sh         # 双 CLI 进程互通测试
    ├── smoke_lib.sh                   # 冒烟脚本共用的 bash 函数（macOS bash 3.2 / Git Bash 通用）
    ├── smoke_v1_incompatible.sh       # v1 CLI 和 v2 CLI 同组：显示不兼容、不连接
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
| `core/localclip-ffi/` | C ABI，给 Swift（iOS）用 |
| `core/localclip-jni/` | JNI，给 Kotlin 用 |
| `desktop/` | 桌面 App（macOS + Windows，Tauri 2） |
| `desktop-macos/` | iOS App + Share Extension + LocalClipKit；`LocalClipMac/` 是待删除的旧 SwiftUI Mac App |
| `mobile-android/` | Android App |
| `scripts/` | 构建脚本 + 端到端冒烟脚本 |

## 跨端编译产物

| 目标 | 产物 | 输出位置 | 怎么用 |
|---|---|---|---|
| Windows | `localclip-desktop.exe` + `LocalClip_*.msi` | `desktop/src-tauri/target/release/`（MSI 在 `bundle/msi/`） | 装 MSI |
| macOS | `LocalClip.app` + `LocalClip_*_aarch64.dmg` | `desktop/src-tauri/target/release/bundle/{macos,dmg}/` | 打开 dmg 拖进"应用程序" |
| iOS | `LocalClipCore.xcframework` | `desktop-macos/vendor/` | Xcode 工程引入 |
| Android | `liblocalclip_jni.so` × 3 ABI + `app-debug.apk` | `mobile-android/app/src/main/jniLibs/<abi>/` 和 `mobile-android/app/build/outputs/apk/` | `adb install` |

> **生成产物在 git 里的处理**：纯构建缓存（`target/`、`.build/`、`build/`、`node_modules/`、`.gradle/`、`.svelte-kit/`、`DerivedData/`）和机器特定文件（`local.properties`、`.DS_Store`）在 `.gitignore` 里。跨平台预编译产物（`desktop-macos/vendor/*.xcframework`、`mobile-android/.../jniLibs/*.so`）和生成的 `LocalClip.xcodeproj` **提交到 git**，降低 clone 后的编译门槛；改了 `core/` 要重新生成并一并提交。
