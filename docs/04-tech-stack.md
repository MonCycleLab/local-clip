# 技术选型

## 总体策略

**「Rust 共享核心 + 桌面 Tauri（macOS / Windows 同一套）+ 移动端（方案待定）」**（v0.4.0 起）

把跨平台一致的逻辑（协议 / 加密 / 发现 / 传输 / 状态机）抽到 Rust 核心库 `localclip-core`。桌面端（macOS 和 Windows）是同一个 Tauri 2 应用（`desktop/`），和核心同进程直接链接，不需要 FFI；移动端通过手写的 C ABI（iOS）和 JNI（Android）调用核心。移动端 UI 走原生还是 Compose Multiplatform，等 CMP 原型的结论出来再定，现有的 SwiftUI iOS 和 Compose Android 代码先保留。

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

### 桌面（macOS + Windows，v0.4.0 起同一套）
| 项 | 选择 |
|---|---|
| UI 框架 | **Tauri 2**（macOS 用 WKWebView，Windows 用 WebView2），目录 `desktop/` |
| UI 语言 | TypeScript + **Svelte 5**（runes）+ SvelteKit（`adapter-static`，单路由）；纯逻辑用 vitest 测 |
| 形态 | 菜单栏 / 托盘常驻；点图标弹出面板（按需创建窗口，关了 60 秒后销毁 WebView）。`tauri-plugin-positioner` 定位到托盘旁，`tauri-plugin-single-instance` 单实例，`tauri-plugin-autostart` 开机自启，`tauri-plugin-opener` 打开链接和系统设置 |
| 剪贴板监听 | macOS：`NSPasteboard.changeCount` 轮询（300 ms，`objc2-app-kit`）；Windows：**AddClipboardFormatListener** via `clipboard-master` |
| 剪贴板 I/O | `arboard`；图片在线上一律 PNG（`image` crate 编解码） |
| macOS 剪贴板权限 | 15.4+ 查 `NSPasteboard.accessBehavior`（`objc2` 的 `msg_send!`），按状态显示提示 |
| 网络状态 | `netdev`（接口类型、地址、虚拟网卡过滤），判断有没有可用局域网 |
| 与 Rust 核心 | **同进程直接调用**（同语言，不需要 FFI） |
| 添加码加密存储 | macOS：Keychain（`keyring` crate，`apple-native`）；Windows：DPAPI（`CryptProtectData` 用户域，`windows` crate）。配置 `state.json` 里没有添加码 |
| 打包 | macOS：`.app` + `.dmg`（v0.4.0 用 Apple Development 证书签名、不公证，只出 arm64）；Windows：MSI（v0.4.0 不签名，安装时写入防火墙规则，WiX fragment） |

**为什么 macOS 也改用 Tauri**（v0.4.0，替代原来的 SwiftUI 菜单栏 App）：
- 两个桌面端一套界面（按设计稿的桌面主面板），不用维护两份
- 和 Rust 核心同进程，省掉 C ABI 这一层
- 内存用「按需创建窗口」控制：面板没打开时没有 WebView 进程

### iOS
| 项 | 选择 |
|---|---|
| UI 框架 | **SwiftUI**（iOS 16+） |
| 主 App | 前台时自动监听剪贴板 |
| Share Extension | 用户从分享菜单触发同步 |
| 与 Rust 核心 | 复用 `localclip-ffi` 的 C ABI（xcframework 含 iOS arm64 + iOS Simulator slices） |
| 共享代码 | `LocalClipKit` Swift package（原来和 SwiftUI Mac 版共用；Mac 版在 v0.4.0 退役） |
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
| 异步运行时 | `tokio`；任务取消用 `tokio-util` 的 `CancellationToken`，节点能干净地 shutdown / 重启 |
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
| 设备发现 | mDNS / DNS-SD，服务名 `_localclip._tcp.local.`，TXT 记录里带协议版本 `v`、平台 `os` 和组指纹（SHA-256(PSK) 前 8 字节） |
| 传输 | **TCP**，监听端口随机分配（持久化下次复用以保持地址稳定）、mDNS SRV 记录广播实际端口 |
| 鉴权握手 | 双方交换 16 字节公开随机 nonce → HKDF-SHA256(PSK, sorted(nonceA‖nonceB)) → 32 字节会话密钥 |
| 帧加密 | ChaCha20-Poly1305，每帧新生成 12 字节 nonce 前缀；长度前缀 4 字节小端 |
| 消息格式 | **JSON**（`serde_json`）；二进制负载（图像）字段用 base64。协议 v2，见 `06-protocol-spec.md` |
| 心跳 | 5 秒一次 `Ping` 消息；15 秒无消息判定离线 |
| 重连 | 多地址记录 + 每 5 秒重连扫描，3 秒连接超时 |
| 添加码格式 | **6 位数字字符串**（如 `427315`） |

## 依赖版本基线

记录初始版本，便于未来 agent 知道"当时是基于什么版本设计的"：

```
Rust: 1.95+ (stable)
Tokio: 1.x
Tauri: 2.x（桌面，macOS + Windows）
Svelte: 5.x，SvelteKit 2.x，TypeScript 5.6，vitest 3
Node.js: 22+ (LTS)
macOS: 13+；剪贴板权限按 15.4+ 的 accessBehavior 处理，v0.4.0 在 27.3 上验证
Windows: 10 / 11（WebView2 内置）
SwiftUI / iOS: iOS 16+
Kotlin: 2.0+
Jetpack Compose: BOM 2024.09+
Android SDK: minSdk 26 (Android 8), targetSdk 34
Android NDK: 26.x
Xcode: 16+（iOS 18 SDK）
```
