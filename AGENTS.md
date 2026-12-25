# AGENTS.md — LocalClip

给在本仓库工作的 AI agent 的长期规则：项目的技术要求，以及对 agent 的工作要求。这里不记录版本进度和临时状态；版本相关的内容都在 `docs/` 里（见第 1 节）。

---

## 1. 对 agent 的要求

- **docs/ 是真相源**。架构和决策问题先查 `docs/`。改了实现就同步改文档，不能让文档和代码互相矛盾。
- **当前在做什么，看版本文档**：每个版本的需求、技术方案、测试记录放在 `docs/v<版本>/`（通常有 `prd.md`、`plan.md`、`test-record.md`，需要真机验证时还有手动测试清单）。任务指令没说清时，以最新版本目录里的方案为准；`docs/01`–`08` 是跨版本的长期文档。
- **渐进式，不留尾巴**：每一步都按实际架构做完整，自己验证通过再交付，不做一半交出去。
- **偏离方案时先判断改后是否更好**：更好就采用，并同步改方案文档；只是开发顺序不同，就按方案走。
- **文档里已定的技术决定不要擅自推翻**。确实需要改，先说明理由，确认后再同时改代码和文档。

---

## 2. 项目简介

LocalClip 是一个开源的局域网剪贴板同步工具，覆盖 macOS、Windows、iOS、Android。同一局域网内，用户自己的设备组之间自动同步文本和图片。

设计原则：
1. **本地优先**：只走局域网，不依赖任何云服务，不收集遥测。
2. **按组隔离**：用 6 位数字组码分组，组密钥由组码派生；不在同一组的设备即使发现了也解不开内容。
3. **尽量无感**：在各平台系统允许的范围内自动同步。
4. **轻量原生**：不用 Electron 这类自带完整浏览器的方案。

目标用户、非目标和取舍见 `docs/01-background.md`、`docs/02-requirements.md`、`docs/08-risks.md`。

---

## 3. 架构和技术栈

**Rust 共享核心 + 各平台宿主。** 协议、加密、发现、传输、状态机只在 Rust 核心（`core/localclip-core/`）里写一次；各平台宿主只负责界面、系统剪贴板读写、系统安全存储和调用核心。

- 桌面（macOS、Windows）：同一个 Tauri 2 + Svelte 应用，和核心同进程直接链接。
- iOS：原生界面，经**手写 C ABI**（`core/localclip-ffi`，头文件 `include/localclip.h`）调用核心。
- Android：原生界面，经**手写 JNI**（`core/localclip-jni`）调用核心。
- 调试 CLI（`core/localclip-cli`）：和真实设备同协议的对端，用于测试和排查。

各平台具体用什么界面框架、剪贴板怎么读、密钥存在哪里、怎么打包，见 `docs/03-platform-constraints.md` 和 `docs/04-tech-stack.md`；模块职责和数据流见 `docs/05-architecture.md`。

**协议**：正式定义在 `docs/06-protocol-spec.md`，代码在 `core/localclip-core/src/protocol.rs`。改协议先改文档；只有不兼容的改动才升主版本，同一主版本内用新增 capability 或新消息类型扩展，未知消息和字段要忽略（规则见 `docs/06` 的「协议演化」）。

**长期技术决定**（理由见 `docs/04`、`docs/06`；要改先按第 1 节说明理由）：

| 项 | 选择 | 不用 |
|---|---|---|
| 传输 | TCP | QUIC |
| 握手 | 交换公开随机数，HKDF-SHA256 派生会话密钥 | TLS-PSK |
| 帧加密 | ChaCha20-Poly1305，长度前缀帧 | — |
| 消息编码 | JSON（serde_json） | Protobuf |
| 核心接口 | 手写 C ABI 和手写 JNI | UniFFI |
| 密钥存储 | 各平台系统安全存储 | 核心层数据库 |
| 设备身份 | 只有设备 id 字符串，没有长期非对称密钥 | Ed25519 签名 |
| 设备列表 | 只显示当前在线的设备 | 离线设备置灰保留 |
| 邀请 | 6 位组码 | 二维码 |

具体参数（大小上限、心跳和超时等）以 `docs/06` 为准。威胁模型是友好的小型局域网（家人、同事），不是对抗性攻击者；已知限制见 `docs/06` 的「安全模型」和 `docs/08`。

---

## 4. 目录结构

```
core/              Rust workspace：localclip-core（核心）、localclip-cli、localclip-ffi、localclip-jni
desktop/           桌面应用（macOS + Windows）：Tauri 2 + Svelte
desktop-macos/     Apple 平台的 Xcode 工程（XcodeGen 生成）和预编译的核心 xcframework
mobile-android/    Android 工程（Gradle）和预编译的核心 .so
scripts/           构建脚本和冒烟脚本
docs/              长期文档（01–08）和各版本文档（v<版本>/）
.github/workflows/ CI
```

更细的结构和各目录职责见 `docs/07-directory-structure.md`。

---

## 5. 构建、测试和 CI

```bash
# Rust 核心
cd core && cargo build --workspace --all-targets
cd core && cargo test --workspace
cd core && cargo test --test two_node -- --ignored --nocapture   # 同进程双节点 e2e

# 冒烟脚本（CLI 对 CLI）
./scripts/smoke_two_processes.sh
./scripts/smoke_reconnect_kick.sh

# CLI 调试对端（code 换成对端显示的组码；其余参数见 serve --help）
cd core && cargo run --release --bin localclip -- serve --name cli-peer --code <组码>

# 桌面
cd desktop && npm ci && npm run check && npm test
cd desktop/src-tauri && cargo test
./scripts/build_macos_app.sh          # macOS 包
scripts\build_windows_app.bat         # Windows 包（在 Windows 上）

# Apple
cd desktop-macos && xcodegen generate  # 改了 project.yml 后
./scripts/build_rust_apple.sh          # 重新生成核心 xcframework
xcodebuild -project desktop-macos/LocalClip.xcodeproj -scheme LocalClipiOS \
  -destination 'platform=iOS Simulator,name=<模拟器名>' build   # 有测试 target 后用 test

# Android
./scripts/build_android_libs.sh        # 重新生成核心 .so
cd mobile-android && gradle :app:assembleDebug
```

某个版本新增的测试和脚本，以该版本 `plan.md` 的测试一节为准；工具链版本基线见 `docs/04-tech-stack.md`。

**CI**（`.github/workflows/ci.yml`）在指向 `main` 的 PR 上运行，必须全绿才能合并。除了构建和测试，CI 还检查：
- 被跟踪的文件里没有个人路径和私网 IPv4 地址（见第 7 节）；
- 发布构建里不含测试专用入口和调试钩子。

新增测试专用入口放在 `test-support` feature 后面，新增调试钩子放在 `cfg(debug_assertions)` 后面，并把对应的发布构建检查加进 CI。

---

## 6. 代码约定

- 跨平台一致的逻辑（协议、同步规则、去重、状态机）放 Rust 核心，宿主不重复实现。宿主只做核心做不了的事：界面、系统剪贴板、系统权限、系统安全存储。
- 改核心对外接口时，C 头文件、JNI 和各宿主的调用一起改，同一个提交里保持能编译。
- Apple 工程用 XcodeGen 生成：改 `desktop-macos/project.yml`，再 `xcodegen generate`，不手改 `.xcodeproj`。
- **预编译产物要和源码同步**：`desktop-macos/vendor/` 下的 xcframework、`mobile-android/.../jniLibs/` 下的 `.so` 和生成的 `LocalClip.xcodeproj` 都提交到 git，方便 clone 后直接编译。改了 `core/` 后重跑 `build_rust_apple.sh` / `build_android_libs.sh`，产物和源码一起提交。版本方案另有安排时以版本方案为准。
- 只忽略纯构建缓存（`target/`、`node_modules/`、`.build/`、`DerivedData/`、`.gradle/` 等）和机器特定文件（`local.properties`、`.DS_Store`），规则见 `.gitignore`。
- 测试数据和文档示例里的 IP 地址用文档专用网段（`192.0.2.0/24`、`198.51.100.0/24`、`203.0.113.0/24`）。

---

## 7. 安全和隐私（硬性要求）

- **组码和组指纹不进日志、不进配置文件、不进崩溃报告**。组码只存在系统安全存储（钥匙串、DPAPI、Keystore 等）里；配置文件只放和组码无关的数据。原因见 `docs/06` 的「已知限制：局域网内可以离线穷举组码」。
- 所有数据只在局域网内传输，不上传、不收集遥测。
- **仓库是公开的**。被跟踪的文件（代码、文档、测试）以及提交信息、PR 描述里都不写：本机路径、用户名、设备信息、真实截图、人名、内部沟通内容。文档写成中性的项目文档，不写谁在哪天决定了什么。
- CI 的个人路径和私网地址检查必须保持通过；不要为了通过检查而放宽它，确实需要例外的测试文件要写明理由。

---

## 8. 测试要求

- 能自动验证的先在本机或 CI 上自动验证；只有真机才能验证的，写进该版本的手动测试清单，最后统一做。
- **读写真实剪贴板的长时间测试一律用假剪贴板**（注入的替身实现），不占用开发机的真实剪贴板。确实要测真实剪贴板的，只做短时间的往返检查。
- **不占用前台**：测试不抢开发机的焦点、鼠标和键盘；iOS 模拟器测试不打开 Simulator.app，跑完执行 `xcrun simctl shutdown`。
- Windows、Android 的自动化测试放进 GitHub Actions；iOS 在本机用 `xcodebuild` 加模拟器跑。

---

## 9. 提交和 PR

- 远程仓库 `https://github.com/MonCycleLab/local-clip.git`，默认分支 `main`。改动走分支和 PR 合入 `main`，不直接推送 `main`。
- 提交作者使用 GitHub 提供的 noreply 邮箱（`<id>+<用户名>@users.noreply.github.com`），不用个人或公司邮箱。
- 提交信息用英文，带类型前缀（如 `feat:`、`fix:`、`docs:`、`ci:`、`chore:`、`release:`）。
- 提交信息和 PR 描述同样遵守第 7 节的隐私要求。
- AI agent 生成的提交，信息末尾带 Co-Authored-By 行，写明生成它的模型和 noreply 邮箱，格式：
  ```
  Co-Authored-By: <模型名> <noreply 邮箱>
  ```
