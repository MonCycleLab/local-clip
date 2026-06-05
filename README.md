# LocalClip

跨平台局域网剪贴板同步工具 —— 支持 Windows / macOS / iOS / Android 之间通过 LAN 自动同步剪贴板内容（文本 + 图像），以**设备组**隔离避免多人混用。

## 这是什么

办公室或家里同时使用多台设备时，剪贴板无法跨平台同步是一个高频痛点。Apple Universal Clipboard 只覆盖 Apple 设备；LocalSend 这类工具需要手动操作。LocalClip 的目标是：

- 同一 WiFi 下**无感自动同步**剪贴板（文本 + 图像，未来扩展文件）
- 以"添加码"组成设备组，**只有同组设备之间互相同步**
- 各平台**原生 UI + 共享 Rust 核心**

## 文档地图

| 文档 | 内容 |
|---|---|
| docs/01-background.md | 项目背景、问题陈述、为什么不用现成方案 |
| docs/02-requirements.md | 功能性 + 非功能性需求 |
| docs/03-platform-constraints.md | **必读**：各平台剪贴板 API 底层限制 |
| docs/04-tech-stack.md | 各平台技术选型与依据 |
| docs/05-architecture.md | 系统架构总览 |
| docs/06-protocol-spec.md | 同步协议规范 |
| docs/07-directory-structure.md | 仓库目录布局 |
| docs/08-risks.md | 风险与取舍 |
| docs/phases/phase-1-desktop-text-sync.md | Phase 1：桌面双端文本同步 PoC |
| docs/phases/phase-2-images-and-gui.md | Phase 2：图像 + GUI |
| docs/phases/phase-3-android.md | Phase 3：Android |
| docs/phases/phase-4-ios.md | Phase 4：iOS |
| docs/phases/phase-5-enhancements.md | Phase 5：可选增强 |

## 当前状态

🚧 Phase 0 —— 文档与方案设计阶段。
