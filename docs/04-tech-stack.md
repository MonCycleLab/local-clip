# 技术选型

## 总体策略

**「Rust 共享核心 + 各平台原生 UI + 手写 C ABI/JNI 跨语言绑定」**

把跨平台一致的逻辑（协议 / 加密 / 发现 / 传输 / 状态机）抽到 Rust 核心库 `localclip-core`，编译为各端可用的二进制（.dll / .dylib / .a / .so）；UI 与剪贴板访问由各端原生代码实现，通过手写的 C ABI（macOS / iOS / Windows 同进程）和 JNI（Android）调用核心。

> **关于 UniFFI**：早期方案曾打算用 UniFFI 自动生成 Swift / Kotlin 绑定。实际开发中我们的 FFI 表面就 10 个函数，**手写 C ABI/JNI 的成本反而比 UniFFI 的 codegen 配置 + xcframework / Kotlin glue 集成更低**。所以暂时不引入 UniFFI；如果将来 FFI 接口扩展到几十个函数，可以再迁。

为什么 Rust 核心 + 原生 UI：

| 选项 | 优 | 缺 | 结论 |
|---|---|---|---|
| 全 Electron | 上手快 | 内存/电量/原生集成差，与"原生偏好"矛盾 | ❌ |
| 全 Flutter | 一份代码出四端 | 剪贴板/系统集成弱，尤其 iOS；不算"原生" | ❌ |
| 全 React Native | 移动端强 | 桌面端弱 | ❌ |
| 各端独立原生 | 体验最佳 | 协议要写四份，长期漂移 | ❌ |
| **Rust 核心 + 原生 UI** | 协议单源 + 各端真原生 | 首次搭 FFI 成本 1~2 天 | ✅ |

参考案例：1Password 7+、Signal 部分模块、Bitwarden、Dropbox。

## 各平台细分

### Windows
| 项 | 选择 |
|---|---|
| UI 框架 | **Tauri 2** (Rust + WebView2) |
| UI 语言 | TypeScript + Svelte（轻量；React/Vue 也行，看个人偏好） |
| 剪贴板监听 | **AddClipboardFormatListener** via `clipboard-master` crate（封装了 Win32 message-only window） |
| 剪贴板 I/O | `arboard` crate（跨平台读写 API） |
| 与 Rust 核心 | **同进程直接调用**（同语言，不需要 FFI） |
| 添加码加密存储 | DPAPI（`CryptProtectData` 用户域） |
| 打包 | `tauri-bundler` → MSI / 便携 exe |

**为什么 Tauri 而不是 WinUI3/WPF**：
- WinUI3 需要 C# / WinRT 投影，跟 Rust 核心要走 FFI，多一层成本
- Tauri 与 Rust 核心同语言，零 FFI 成本
- WebView2 在 Win10+ 内置，无需附带 runtime

### macOS
| 项 | 选择 |
|---|---|
| UI 框架 | **SwiftUI**（macOS 13+） |
| 形态 | 菜单栏 App（`MenuBarExtra` API，规划中） |
| 剪贴板监听 | `NSPasteboard.changeCount` 轮询，~400ms 间隔 |
| 与 Rust 核心 | Swift ↔ Rust via **手写 C ABI**（`localclip-ffi` 暴露 staticlib + 头文件，SwiftPM `linkerSettings.unsafeFlags` 静态链入；iOS 阶段会升级成 xcframework） |
| 添加码加密存储 | Keychain（`kSecAttrAccessibleAfterFirstUnlock`） |
| 打包 | SPM 构建可执行 + 脚本组装 `.app`（自包含、ad-hoc 签名；iOS 阶段会迁进 Xcode workspace） |

**为什么不和 Windows 共用 Tauri**：
- 菜单栏驻留 + 原生通知 + 未来可能的 Accessibility 集成，SwiftUI 体验显著优于 WebView 方案
- 与 iOS 端可共享 `LocalClipKit` Swift package（数据模型、协议事件类型）

### iOS
| 项 | 选择 |
|---|---|
| UI 框架 | **SwiftUI**（iOS 16+） |
| 主 App | 前台时自动监听剪贴板 |
| Share Extension | 用户从分享菜单触发同步 |
| 与 Rust 核心 | 同 macOS，复用 `localclip-ffi` 的 C ABI（xcframework 含 iOS arm64 + iOS Simulator slices） |
| 共享代码 | 与 macOS 共用 `LocalClipKit` Swift package |
| 添加码加密存储 | Keychain（App Group 共享给主 App + Share Extension） |
| 打包 | Xcode → .ipa（TestFlight 或开发者签名直装） |

### Android
| 项 | 选择 |
|---|---|
| UI 框架 | **Jetpack Compose**（Kotlin） |
| 剪贴板监听 | **AccessibilityService** |
| 与 Rust 核心 | Kotlin ↔ Rust via **手写 JNI**（`localclip-jni` crate 用 `jni` crate 暴露 `Java_com_localclip_android_NativeBridge_*` 符号；编译为 `.so` 塞进 jniLibs） |
| 添加码加密存储 | EncryptedSharedPreferences（AndroidX Security） |
| 打包 | Gradle → APK（直接分发） |

**为什么不用 KMP（Kotlin Multiplatform）**：
- KMP 不能直接 ship 到 iOS 原生 UI 之上；混用复杂度高
- Rust 核心一份吃四端更直接

### Rust 核心
| 模块 | crate 选择 |
|---|---|
| 异步运行时 | `tokio` |
| mDNS | `mdns-sd`（纯 Rust，跨四端均能跑） |
| 传输 | `tokio::net::TcpListener` / `TcpStream`（标准库 TCP；不引入 QUIC） |
| 加密原语 | `chacha20poly1305` + `hkdf` + `sha2`（RustCrypto；纯 Rust 无 C 依赖，便于交叉编译 Android） |
| 消息序列化 | `serde` + `serde_json`（消息体小、调试友好；不引入 Protobuf） |
| FFI 暴露 | **手写**：C ABI（`localclip-ffi`，给 Swift 用）+ JNI（`localclip-jni`，给 Kotlin 用，`jni` crate） |
| Base64（图像负载） | `base64` |
| 日志 | `tracing` + `tracing-subscriber`（Android 用自定义 writer 接 logcat） |
| 错误处理 | `thiserror` + `anyhow` |
| 持久化 | **不在核心库做**——各端用平台原生加密存储（详见上面各端 "添加码加密存储" 行） |

### 协议层
| 项 | 选择 |
|---|---|
| 设备发现 | mDNS / DNS-SD，服务名 `_localclip._tcp.local.`，TXT 记录里带组指纹（SHA-256(PSK) 前 8 字节） |
| 传输 | **TCP**，监听端口随机分配（持久化下次复用以保持地址稳定）、mDNS SRV 记录广播实际端口 |
| 鉴权握手 | 双方交换 16 字节公开随机 nonce → HKDF-SHA256(PSK, sorted(nonceA‖nonceB)) → 32 字节会话密钥 |
| 帧加密 | ChaCha20-Poly1305，每帧新生成 12 字节 nonce 前缀；长度前缀 4 字节小端 |
| 消息格式 | **JSON**（`serde_json`）；二进制负载（图像）字段用 base64 |
| 心跳 | 5 秒一次 `Ping` 消息；15 秒无消息判定离线 |
| 重连 | 多地址记录 + 每 5 秒重连扫描，3 秒连接超时 |
| 添加码格式 | **6 位数字字符串**（如 `427315`） |

## 依赖版本基线

记录初始版本，便于未来 agent 知道"当时是基于什么版本设计的"：

```
Rust: 1.95+ (stable)
Tokio: 1.x
Tauri: 2.x
SwiftUI / iOS / macOS: iOS 16+ / macOS 13+
Kotlin: 2.0+
Jetpack Compose: BOM 2024.09+
Android SDK: minSdk 26 (Android 8), targetSdk 34
Android NDK: 26.x
Xcode: 15+
Android Studio: Hedgehog+
Node.js: 22+ (LTS, 给 Tauri 的 Svelte 前端用)
```
