# 技术选型

## 总体策略

**「Rust 共享核心 + 各平台原生 UI + UniFFI 跨语言绑定」**

把跨平台一致的逻辑（协议 / 加密 / 发现 / 状态机 / 持久化）抽到 Rust 核心库 `localclip-core`，编译为各端可用的二进制（.dll / .dylib / .a / .so）；UI 与剪贴板访问由各端原生代码实现，通过 [UniFFI](https://github.com/mozilla/uniffi-rs) 自动生成 Swift / Kotlin 绑定。

为什么这样选：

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
| 剪贴板监听 | `AddClipboardFormatListener` via `winapi` crate |
| 与 Rust 核心 | **同进程直接调用**（同语言，不需要 FFI） |
| 打包 | `tauri-bundler` → MSI |

**为什么 Tauri 而不是 WinUI3/WPF**：
- WinUI3 需要 C# / WinRT 投影，跟 Rust 核心要走 FFI，多一层成本
- Tauri 与 Rust 核心同语言，零 FFI 成本
- WebView2 在 Win10+ 内置，无需附带 runtime

### macOS
| 项 | 选择 |
|---|---|
| UI 框架 | **SwiftUI**（macOS 13+） |
| 形态 | 菜单栏 App（`MenuBarExtra` API） |
| 剪贴板监听 | `NSPasteboard.changeCount` 轮询，500ms 间隔 |
| 与 Rust 核心 | Swift ↔ Rust via **UniFFI**（自动生成 .swift 绑定） |
| 打包 | Xcode → .app → .dmg |

**为什么不和 Windows 共用 Tauri**：
- 菜单栏驻留 + 原生通知 + 未来可能的 Accessibility 集成，SwiftUI 体验显著优于 WebView 方案
- 与 iOS 端可共享 `LocalClipKit` Swift package（数据模型、协议事件类型）

### iOS
| 项 | 选择 |
|---|---|
| UI 框架 | **SwiftUI**（iOS 16+） |
| 主 App | 前台时自动监听剪贴板 |
| Share Extension | 用户从分享菜单触发同步 |
| 与 Rust 核心 | 同 macOS，共享 UniFFI 绑定 |
| 共享代码 | 与 macOS 共用 `LocalClipKit` Swift package |
| 打包 | Xcode → .ipa（TestFlight 或开发者签名直装） |

### Android
| 项 | 选择 |
|---|---|
| UI 框架 | **Jetpack Compose**（Kotlin） |
| 剪贴板监听 | **AccessibilityService** |
| 与 Rust 核心 | Kotlin ↔ Rust via **UniFFI**（自动生成 .kt 绑定 + JNI） |
| 打包 | Gradle → APK（直接分发） |

**为什么不用 KMP（Kotlin Multiplatform）**：
- KMP 不能直接 ship 到 iOS 原生 UI 之上；混用复杂度高
- Rust 核心一份吃四端更直接

### Rust 核心
| 模块 | crate 选择 |
|---|---|
| 异步运行时 | `tokio` |
| mDNS | `mdns-sd` 或 `astro-dnssd`（macOS 用 Bonjour 也行） |
| 传输（QUIC） | `quinn` |
| TLS | `rustls`（不依赖 OpenSSL） |
| 加密原语 | `ring` 或 `aws-lc-rs` |
| 协议序列化 | `prost`（Protobuf） |
| FFI 暴露 | `uniffi` |
| 序列化（本地配置） | `serde` + `serde_json` |
| 日志 | `tracing` + `tracing-subscriber` |
| 错误处理 | `thiserror` |
| 数据库（持久化） | `redb` 或 `sled`（嵌入式 KV，无 C 依赖） |

### 协议层
| 项 | 选择 |
|---|---|
| 设备发现 | mDNS / DNS-SD，服务名 `_localclip._tcp.local.` |
| 传输 | QUIC over UDP（fallback TCP+TLS） |
| 鉴权 | 组 PSK 派生自添加码（HKDF），TLS-PSK 或 Noise NK 握手 |
| 消息格式 | Protobuf |
| 添加码格式 | BIP39 词表，4-6 词 |

## 依赖版本基线

记录初始版本，便于未来 agent 知道"当时是基于什么版本设计的"：

```
Rust: 1.78+ (stable)
Tokio: 1.x
Tauri: 2.x
SwiftUI / iOS / macOS: iOS 16+ / macOS 13+
Kotlin: 1.9+
Jetpack Compose: BOM 2024.x
Android SDK: minSdk 26 (Android 8), targetSdk 34
Xcode: 15+
Android Studio: Hedgehog+
```
