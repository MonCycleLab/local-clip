# Phase 3 — Android 端

## 前置
Phase 2 完成，Win + Mac 互通稳定，协议成熟。

## 目标
Android 设备能加入同一设备组，与桌面端互相同步文本和图像。剪贴板**真正后台监听**（通过 AccessibilityService）。

## 范围

### T1 — Rust 核心 for Android
- [ ] `scripts/build-rust-android.sh`：用 `cargo-ndk` 编译四 ABI
  - arm64-v8a (主)
  - armeabi-v7a
  - x86_64（模拟器）
- [ ] 产物拷贝到 `mobile-android/app/src/main/jniLibs/<abi>/libloalclip_core.so`
- [ ] UniFFI 生成 Kotlin 绑定到 `mobile-android/app/src/main/java/com/localclip/core/`

### T2 — Android 工程骨架
- [ ] Android Studio 项目，Jetpack Compose, minSdk 26, targetSdk 34
- [ ] `App.kt` 单例 Engine
- [ ] DI（Hilt 可选）或手写 ServiceLocator

### T3 — AccessibilityService
- [ ] `ClipboardA11yService extends AccessibilityService`
- [ ] `accessibility_service_config.xml`：
  - `accessibilityEventTypes="typeViewTextChanged|typeWindowContentChanged"`
  - `canRetrieveWindowContent="false"`（我们不需要读屏幕）
  - 申请 `BIND_ACCESSIBILITY_SERVICE` 权限
- [ ] 在 `onAccessibilityEvent` 中读 `ClipboardManager.primaryClip`
- [ ] 调 `Engine.submit_local_clipboard`
- [ ] 收到 `on_clipboard_received` → 写 `ClipboardManager.setPrimaryClip`

### T4 — 引导流程
- [ ] 首次启动检测 AccessibilityService 是否启用
- [ ] 未启用 → 引导页 + "去设置"按钮（`Settings.ACTION_ACCESSIBILITY_SETTINGS`）
- [ ] 引导文案：清晰说明"我们只读剪贴板，不读屏幕"
- [ ] 提示用户在国产 ROM 上额外加自启动白名单（按 ROM 分类显示链接）

### T5 — Compose GUI
- [ ] 单 Activity + Compose Navigation
- [ ] 主屏：
  - 上半屏：设备名（可编辑） + 添加码（含复制 + 二维码）
  - 下半屏：未入组 → "加入设备组"按钮 → 弹输入框 / 扫码（用 ML Kit）
  - 已入组：peer 列表 + 邀请新设备按钮 + 退出组按钮
- [ ] 设置页：设备名、踢出、退出组、AccessibilityService 状态指示

### T6 — 网络监听
- [ ] 监听 `ConnectivityManager` 网络变化
- [ ] WiFi 断开时 `Engine.pause()`，连回 WiFi 时 `resume()`
- [ ] 不在 WiFi 下时主页明确提示"未连接 WiFi"

### T7 — 图像支持
- [ ] `ClipDescription` mime 包含 `image/*` 时读 Uri → 解码 Bitmap → submit
- [ ] 收到图像 → 写 ContentResolver 的 image Uri 到 ClipData

### T8 — 国产 ROM 适配（按需）
- [ ] MIUI / Hyper OS：自启动白名单 + 后台运行白名单
- [ ] EMUI / HarmonyOS：受保护后台应用
- [ ] ColorOS / OriginOS：自启动 + 后台冻结白名单
- [ ] 用 `Build.MANUFACTURER` 分流提示

## 验收
- [ ] Android → Win/Mac 文本同步
- [ ] Win/Mac → Android 文本同步（粘贴时可见）
- [ ] 图像双向
- [ ] 锁屏后再解锁，复制粘贴仍能同步
- [ ] WiFi 断开 → Android 主屏提示；重新连接 → 自动恢复
- [ ] 卸载后无残留（无障碍权限自动撤销）

## 不在范围
- Play Store 上架（直接 APK 分发）
- 前台 Service + 通知方案（设计上已排除）
- Android TV / Wear OS

## 完成定义
发布 APK v0.3.0，能在主流 Android（Pixel + 小米 + 三星）上稳定运行。
