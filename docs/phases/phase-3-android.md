# Phase 3 — Android 端

> **状态：🟡 主体已实现并在 Mi 10 (MIUI 13) 真机验证过 LAN 同步；MIUI 后台读取需要用户手动放权；当前实现有一处偏离 docs 需要在收尾时回滚（详见下方"已知技术债"）**

## 前置
Phase 2 完成，Win + Mac 互通稳定，协议成熟。

## 目标
Android 设备能加入同一设备组，与桌面端互相同步文本和图像。剪贴板**后台监听**（通过 AccessibilityService）。

## 范围

### T1 — Rust 核心 for Android
- [x] `scripts/build_android_libs.sh`：用 `cargo build --target` 编译 3 个 ABI
  - arm64-v8a（主）
  - armeabi-v7a
  - x86_64（模拟器）
- [x] 产物拷贝到 `mobile-android/app/src/main/jniLibs/<abi>/liblocalclip_jni.so`
- [x] **手写 JNI 桥**（替代原计划的 UniFFI）：`localclip-jni` crate，用 `jni` crate 暴露 `Java_com_localclip_android_NativeBridge_*` 符号
- [x] tracing → logcat：自定义 `MakeWriter` 调 `__android_log_write`，cfg-gated 只在 Android 编译时启用

### T2 — Android 工程骨架
- [x] Gradle 项目，Jetpack Compose，minSdk 26，targetSdk 34，Kotlin 2.0
- [x] `LocalClipController` 单例（不引 DI 框架，手写够用）

### T3 — AccessibilityService
- [x] `ClipboardAccessibilityService extends AccessibilityService`
- [x] `accessibility_service_config.xml`：
  - `accessibilityEventTypes="typeWindowStateChanged"`
  - `canRetrieveWindowContent="false"`（明确不读屏幕，配合用户引导文案）
  - 申请 `BIND_ACCESSIBILITY_SERVICE` 权限
- [x] `onServiceConnected` 调 `LocalClipController.ensureStarted(applicationContext)` 启动核心
- [x] 剪贴板监听 / 写入由 `LocalClipController` 实现：`ClipboardManager.OnPrimaryClipChangedListener` + `cm.primaryClip` / `cm.setPrimaryClip`

### T4 — 引导流程
- [x] `AccessibilityUtil.isEnabled` 检测无障碍开关
- [x] 主屏卡片提示"启用后台同步"+ "Open Accessibility settings" 按钮跳系统设置
- [ ] **国产 ROM 引导文案**（已知缺失）：按 `Build.MANUFACTURER` 分流，弹"启用自启动 + 电池策略无限制 + MIUI 'Other permissions' 里允许后台读剪贴板"清单 — 收尾阶段补
- [ ] **"诊断"页**：展示无障碍是否开、appops READ_CLIPBOARD 状态、最近一次 onClipChanged 是否触发 — 收尾阶段补

### T5 — Compose GUI
- [x] 单 Activity + Compose 主屏
- [x] 上半屏：设备名（可编辑）+ 6 位数字添加码（含复制按钮）；删除了原计划的二维码
- [x] 下半屏：未入组 → "Join group" 按钮 → 6 位数字输入 dialog（不做扫码）
- [x] 已入组 → peer 列表（小绿点 + 设备名）+ "+ Add" / "Join" 按钮 + 踢出
- [ ] 设置页（拆出来）：设备名、AccessibilityService 状态、退出组 — 当前都在主屏，可后续拆

### T6 — 网络监听
- [ ] **监听 `ConnectivityManager` 网络变化**（已知缺失）
- [ ] WiFi 断开时主屏明确提示"未连接 WiFi"
- [ ] WiFi 切换时主动重启 node + MulticastLock — 收尾阶段补

### T7 — 图像支持
- [x] `ClipDescription` mime 包含 `image/*` 时读 Uri → BitmapFactory 解 → 重新 PNG 编码 → broadcast
- [x] 收到图像 → 写到 cache/clip_images/clip.png → 通过 FileProvider 暴露 content URI → 用 ClipData.newUri 放到剪贴板
- [ ] 实机端到端验证图像双向（当前只验过 Mac→Phone "Last received" UI 显示）— 收尾阶段补

### T8 — MulticastLock + 其他权限
- [x] `CHANGE_WIFI_MULTICAST_STATE` 权限 + `WifiManager.createMulticastLock` 持锁（mDNS 在 WiFi 上必需）
- [x] EncryptedSharedPreferences 加密存储添加码（AndroidX Security）

### T9 — 国产 ROM 适配
- [x] 已知 MIUI 必须用户手动启用：自启动 + 电池无限制 + 其他权限里"后台读取剪贴板"
- [ ] 引导清单按 ROM 分流（MIUI / EMUI / ColorOS / OriginOS） — 收尾阶段补

## 已知技术债（收尾时要还的）

### 🟥 T-debt-1：拆掉 `SyncForegroundService`
开发过程中遇到 MIUI 后台 `OnPrimaryClipChangedListener` 不触发的问题，**我自作主张加了一个前台 Service + 通知**来强保活。这违反 docs 的明确设计决定（见下面"不在范围"）。MIUI 的根因实际是 appops `READ_CLIPBOARD` 默认 "ask"，用户手动改成 "allow" 就好，**不需要**前台 Service。

收尾要做的事：
- [ ] 删除 `SyncForegroundService.kt`
- [ ] 删除 `AndroidManifest.xml` 里 `FOREGROUND_SERVICE` / `FOREGROUND_SERVICE_DATA_SYNC` / `POST_NOTIFICATIONS` 权限
- [ ] 删除 `MainActivity.onCreate` 里 `SyncForegroundService.start(...)` + POST_NOTIFICATIONS 申请
- [ ] 写好 MIUI 引导清单（T4 / T9）来兜底"无前台 Service 也得能正常工作"

## 验收

- [x] Android → Win/Mac 文本同步（在 Mi 10 真机 + 同 WiFi 的 Mac 上端到端验过）
- [x] Win/Mac → Android 文本同步（"Last received" 显示 + 可粘贴）
- [ ] 图像双向 — 端到端真机验
- [ ] 锁屏后再解锁，复制粘贴仍能同步（依赖 AccessibilityService 后台 + 用户已放权）
- [ ] WiFi 断开 → Android 主屏提示；重新连接 → 自动恢复
- [ ] 卸载后无残留（无障碍权限自动撤销）

## 不在范围
- Play Store 上架（直接 APK 分发）
- **前台 Service + 通知方案**（设计上已排除；详见 T-debt-1）
- Android TV / Wear OS

## 完成定义
发布 APK v0.3.0，能在主流 Android（Pixel + 小米 + 三星）上稳定运行；MIUI 等国产 ROM 用户跟着引导清单一次性配置完就 work。
