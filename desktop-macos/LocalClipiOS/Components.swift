import SwiftUI
import UniformTypeIdentifiers
import UIKit
import LocalClipKit

// Building blocks of the phone screens after the design system components
// (Logo, PlatformAvatar, ActivityCard, SyncStatusCapsule, ConflictCard,
// PermissionBanner, Button, CodeInput). UI icons are SF Symbols; the logo is
// the design's vector.

/// Logo symbol: gradient tile with the glyph inset as designed (10.83 % / 11.67 % / 12.5 %).
struct LogoSymbol: View {
    let size: CGFloat
    var body: some View {
        ZStack(alignment: .topLeading) {
            LC.logoGradient
            Image(decorative: "LogoGlyph").resizable()
                .frame(width: size * 0.7667, height: size * 0.7667)
                .offset(x: size * 0.1167, y: size * 0.1083)
        }
        .frame(width: size, height: size)
        .clipShape(RoundedRectangle(cornerRadius: size * 7.467 / 32, style: .continuous))
        .accessibilityHidden(true)
    }
}

/// Empty-state hero: two brand rings around the 88 pt logo.
struct Hero: View {
    var body: some View {
        ZStack {
            Circle().fill(LC.bgBrandSubtle.opacity(0.4)).frame(width: 184, height: 184)
            Circle().fill(LC.bgBrandSubtle).frame(width: 140, height: 140)
            LogoSymbol(size: 88)
        }
    }
}

enum Platform {
    case macOS, windows, iOS, android, other

    init(_ s: String) {
        switch s.lowercased() {
        case "macos", "mac": self = .macOS
        case "windows", "win": self = .windows
        case "ios": self = .iOS
        case "android": self = .android
        default: self = .other
        }
    }

    var label: String {
        switch self {
        case .macOS: return "macOS"
        case .windows: return "Windows"
        case .iOS: return "iOS"
        case .android: return "Android"
        case .other: return "Device"
        }
    }

    var symbol: String {
        switch self {
        case .macOS: return "laptopcomputer"
        case .windows, .other: return "desktopcomputer"
        case .iOS: return "iphone"
        case .android: return "candybarphone"
        }
    }

    var colors: (fg: Color, bg: Color) {
        switch self {
        case .macOS: return (LC.platformMacos, LC.platformMacosBg)
        case .windows, .other: return (LC.platformWindows, LC.platformWindowsBg)
        case .iOS: return (LC.platformIos, LC.platformIosBg)
        case .android: return (LC.platformAndroid, LC.platformAndroidBg)
        }
    }
}

/// Avatar tile: radius size/3, icon size·5/9.
struct PlatformAvatar: View {
    let platform: Platform
    let size: CGFloat
    var body: some View {
        Image(systemName: platform.symbol)
            .font(.system(size: size * 5 / 9 * 0.8, weight: .regular))
            .foregroundStyle(platform.colors.fg)
            .frame(width: size, height: size)
            .background(platform.colors.bg, in: RoundedRectangle(cornerRadius: size / 3, style: .continuous))
            .accessibilityHidden(true)
    }
}

struct SectionLabel: View {
    let text: String
    var color: Color = LC.textTertiary
    var body: some View { Text(text.uppercased()).lc(.section, color) }
}

/// Primary (L) button.
struct PrimaryButtonStyle: ButtonStyle {
    var color: Color = LC.brandPrimary
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .lc(.headline, LC.textOnBrand)
            .frame(maxWidth: .infinity)
            .padding(.vertical, 16).padding(.horizontal, 20)
            .background(color.opacity(configuration.isPressed ? 0.85 : 1), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
    }
}

/// Ghost (L) button.
struct GhostButtonStyle: ButtonStyle {
    var color: Color = LC.textBrand
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .lc(.headline, color)
            .frame(maxWidth: .infinity)
            .padding(.vertical, 16).padding(.horizontal, 20)
            .opacity(configuration.isPressed ? 0.6 : 1)
    }
}

// MARK: - main page parts

struct ActivityCard<Meta: View>: View {
    let title: String
    let time: String
    let preview: String
    var onCopy: (() -> Void)?
    @ViewBuilder var meta: Meta

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                SectionLabel(text: title)
                Spacer()
                Text(time).lc(.caption, LC.textTertiary)
            }
            HStack(alignment: .top, spacing: 12) {
                Text(preview).lc(.body).lineLimit(3).frame(maxWidth: .infinity, alignment: .leading)
                if let onCopy {
                    Button(action: onCopy) {
                        Image(systemName: "doc.on.doc").font(.system(size: 14))
                            .foregroundStyle(LC.textSecondary)
                            .frame(width: 32, height: 32)
                            .background(LC.bgSubtle, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                    }
                    .accessibilityLabel("Copy")
                }
            }
            HStack(spacing: 0) { meta }
        }
        .padding(16)
        .background(LC.bgSurface, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
        .cardShadow()
    }
}

struct OnClipboardChip: View {
    var body: some View {
        HStack(spacing: 4) {
            Image(systemName: "clipboard").font(.system(size: 10, weight: .semibold))
            Text("On clipboard").lc(.captionStrong, LC.textBrand)
        }
        .foregroundStyle(LC.textBrand)
        .padding(.horizontal, 8).padding(.vertical, 3)
        .background(LC.bgBrandSubtle, in: Capsule())
    }
}

struct ConnectionPill: View {
    let platforms: [Platform]
    var body: some View {
        HStack(spacing: 8) {
            HStack(spacing: -6) {
                ForEach(Array(platforms.prefix(4).enumerated()), id: \.offset) { _, p in
                    PlatformAvatar(platform: p, size: 24)
                        .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).stroke(LC.bgSurface, lineWidth: 2))
                }
            }
            Text("\(platforms.count) \(platforms.count == 1 ? "device" : "devices") connected").lc(.bodyStrong)
            Circle().fill(LC.brandPrimary).frame(width: 8, height: 8)
        }
        .padding(.leading, 6).padding(.trailing, 14).padding(.vertical, 6)
        .background(LC.bgSurface, in: Capsule())
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("connection")
    }
}

struct NotOnWifiRow: View {
    let onSettings: () -> Void
    var body: some View {
        HStack(spacing: 12) {
            HStack(spacing: 8) {
                Image(systemName: "wifi.slash").font(.system(size: 15, weight: .medium))
                Text("Not on Wi‑Fi").lc(.headline, LC.statusOffline)
            }
            .foregroundStyle(LC.statusOffline)
            Button("Wi‑Fi settings", action: onSettings)
                .lc(.bodyStrong, LC.textBrand)
                .padding(.horizontal, 12).padding(.vertical, 8)
        }
    }
}

struct PermissionBanner: View {
    let text: String
    let action: String
    let onAction: () -> Void
    var body: some View {
        HStack(spacing: 12) {
            Image(systemName: "wifi.slash").font(.system(size: 16, weight: .medium)).foregroundStyle(LC.statusOffline)
            Text(text).lc(.bodyStrong).frame(maxWidth: .infinity, alignment: .leading)
            Button(action, action: onAction)
                .lc(.bodyStrong, LC.textBrand)
                .padding(.horizontal, 12).padding(.vertical, 8)
        }
        .padding(.leading, 16).padding(.trailing, 8).padding(.vertical, 12)
        .background(LC.statusOfflineBg, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
    }
}

// MARK: - capsule

/// What the capsule shows (SyncStatusCapsule in the design).
enum CapsuleLook: Equatable {
    case synced(title: String, trailing: String?)
    case syncing
    case sent(String)
    case received(String)
    case choose
    case sensitive
    case unavailable(String)
}

struct CapsuleView: View {
    let look: CapsuleLook
    let onTap: () -> Void
    let onSend: () -> Void

    var body: some View {
        HStack(spacing: 12) {
            content
        }
        .padding(.leading, 10)
        .padding(.trailing, look == .sensitive ? 12 : 22)
        .frame(maxWidth: .infinity, minHeight: 64, maxHeight: 64)
        .background(background)
        .clipShape(Capsule())
        .shadow(color: raised ? LC.rgb(0x0A5E66).opacity(0.28) : .clear, radius: 10, y: 8)
        .contentShape(Capsule())
        .onTapGesture(perform: onTap)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("capsule")
        .accessibilityAddTraits(.isButton)
        .accessibilityHint("Sync again")
    }

    private var raised: Bool {
        switch look {
        case .synced, .syncing, .choose: return true
        default: return false
        }
    }

    @ViewBuilder private var background: some View {
        switch look {
        case .synced, .syncing: LC.logoGradient
        case .sent, .received: LC.bgBrandSubtle
        case .choose: LC.bgSurface
        case .sensitive: LC.statusPausedBg
        case .unavailable: LC.bgSubtle
        }
    }

    @ViewBuilder private var content: some View {
        switch look {
        case let .synced(title, trailing):
            lead(.clear) { Image(decorative: "LogoMono").resizable().frame(width: 30, height: 30).foregroundStyle(.white) }
            capsuleTitle(title, .white)
            Spacer(minLength: 0)
            if let trailing { Text(trailing).lc(.captionStrong, .white).opacity(0.75) }
        case .syncing:
            lead(.clear) { ProgressView().tint(.white).controlSize(.regular) }
            capsuleTitle("Syncing…", .white)
            Spacer(minLength: 0)
        case let .sent(text):
            lead(LC.brandPrimary) { Image(systemName: "checkmark").font(.system(size: 18, weight: .semibold)).foregroundStyle(.white) }
            capsuleTitle(text, LC.textBrand)
            Spacer(minLength: 0)
        case let .received(text):
            lead(LC.brandDeep) { Image(systemName: "clipboard").font(.system(size: 18, weight: .medium)).foregroundStyle(.white) }
            capsuleTitle(text, LC.textBrand)
            Spacer(minLength: 0)
        case .choose:
            lead(LC.bgBrandSubtle) { Image(systemName: "arrow.up.arrow.down").font(.system(size: 18, weight: .medium)).foregroundStyle(LC.brandPrimary) }
            capsuleTitle("Choose one to keep", LC.textPrimary)
            Spacer(minLength: 0)
        case .sensitive:
            lead(LC.bgSurface) { Image(systemName: "lock").font(.system(size: 18, weight: .medium)).foregroundStyle(LC.statusPaused) }
            capsuleTitle("Sensitive copy skipped", LC.textPrimary)
            Spacer(minLength: 0)
            Button(action: onSend) {
                Text("Send").lc(.captionStrong, LC.textBrand)
                    .padding(.horizontal, 16).padding(.vertical, 8)
                    .background(LC.bgSurface, in: Capsule())
            }
            .accessibilityIdentifier("send-sensitive")
        case let .unavailable(text):
            lead(LC.bgSurface) { Image(decorative: "LogoMono").resizable().frame(width: 30, height: 30).foregroundStyle(LC.textTertiary) }
            capsuleTitle(text, LC.textTertiary)
            Spacer(minLength: 0)
        }
    }

    private func lead<V: View>(_ bg: Color, @ViewBuilder _ v: () -> V) -> some View {
        v().frame(width: 44, height: 44).background(bg, in: Circle())
    }

    private func capsuleTitle(_ text: String, _ color: Color) -> some View {
        Text(text).lc(.capsule, color).lineLimit(1)
    }
}

/// "Receive only · Allow paste" above the capsule, with the system paste
/// control to send one copy by hand (plan §6.3).
struct ReceiveOnlyHint: View {
    let onAllow: () -> Void
    let onPasted: (Clip) -> Void
    var body: some View {
        HStack(spacing: 6) {
            Image(systemName: "lock").font(.system(size: 11, weight: .medium)).foregroundStyle(LC.textSecondary)
            Text("Receive only").lc(.caption, LC.textSecondary)
            SystemPasteButton(onPasted: onPasted).controlSize(.mini)
            Spacer(minLength: 0)
            Button(action: onAllow) {
                HStack(spacing: 4) {
                    Text("Allow paste").lc(.captionStrong, LC.textBrand)
                    Image(systemName: "chevron.right").font(.system(size: 10, weight: .semibold)).foregroundStyle(LC.textBrand)
                }
            }
            .accessibilityIdentifier("allow-paste")
        }
        .padding(.horizontal, 16).padding(.vertical, 4)
        .background(LC.bgSurface, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
    }
}

/// The system paste control (`UIPasteControl` behind SwiftUI's `PasteButton`):
/// hands over the content without the "Allow Paste" prompt.
struct SystemPasteButton: View {
    let onPasted: (Clip) -> Void
    var body: some View {
        PasteButton(supportedContentTypes: [.image, .plainText]) { providers in
            guard let p = providers.first else { return }
            if p.canLoadObject(ofClass: UIImage.self) {
                _ = p.loadObject(ofClass: UIImage.self) { obj, _ in
                    guard let img = obj as? UIImage, let png = img.pngData(), let cg = img.cgImage else { return }
                    let clip = Clip.image(png: png, width: cg.width, height: cg.height)
                    DispatchQueue.main.async { onPasted(clip) }
                }
            } else {
                _ = p.loadObject(ofClass: String.self) { s, _ in
                    guard let s, !s.isEmpty else { return }
                    DispatchQueue.main.async { onPasted(.text(s)) }
                }
            }
        }
        .buttonBorderShape(.capsule)
        .labelStyle(.titleAndIcon)
        .tint(LC.brandPrimary)
    }
}

// MARK: - conflict card

struct ConflictOption {
    let platform: Platform
    let title: String
    let preview: String
    let action: () -> Void
}

struct ConflictCard: View {
    let options: [ConflictOption]
    var body: some View {
        VStack(spacing: 0) {
            ForEach(Array(options.enumerated()), id: \.offset) { i, o in
                if i > 0 { Rectangle().fill(LC.borderDefault).frame(height: 1) }
                Button(action: o.action) {
                    HStack(spacing: 12) {
                        PlatformAvatar(platform: o.platform, size: 36)
                        VStack(alignment: .leading, spacing: 2) {
                            Text(o.title).lc(.bodyStrong).lineLimit(1)
                            Text(o.preview).lc(.caption, LC.textSecondary).lineLimit(1)
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                        Image(systemName: "chevron.right").font(.system(size: 13, weight: .semibold)).foregroundStyle(LC.textTertiary)
                    }
                    .padding(12)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
        }
        .padding(6)
        .background(LC.bgSurface, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
        .popoverShadow()
    }
}

// MARK: - onboarding parts

struct StepDots: View {
    let count: Int
    let current: Int
    var body: some View {
        HStack(spacing: 6) {
            ForEach(0..<count, id: \.self) { i in
                RoundedRectangle(cornerRadius: 3)
                    .fill(i <= current ? LC.brandPrimary : LC.borderStrong)
                    .frame(width: i == current ? 24 : 8, height: 6)
            }
        }
        .padding(.vertical, 8)
    }
}

/// Six cells over a hidden number field; the sixth digit joins (no button).
struct CodeInput: View {
    @Binding var code: String
    let onComplete: (String) -> Bool
    @FocusState private var focused: Bool

    var body: some View {
        ZStack {
            TextField("", text: $code)
                .keyboardType(.numberPad)
                .focused($focused)
                .opacity(0.02)
                .accessibilityIdentifier("code-input")
                .onChange(of: code) { _, v in
                    let digits = String(v.filter(\.isNumber).prefix(6))
                    if digits != v { code = digits; return }
                    if digits.count == 6, !onComplete(digits) { code = "" }
                }
            HStack(spacing: 8.8) {
                ForEach(0..<6, id: \.self) { i in cell(i) }
            }
            .allowsHitTesting(false)
        }
        .frame(height: 57.2)
        .contentShape(Rectangle())
        .onTapGesture { focused = true }
    }

    private func cell(_ i: Int) -> some View {
        let chars = Array(code)
        let active = focused && i == min(chars.count, 5)
        return ZStack {
            RoundedRectangle(cornerRadius: 8.8, style: .continuous).fill(LC.bgSubtle)
            RoundedRectangle(cornerRadius: 8.8, style: .continuous)
                .strokeBorder(active ? LC.brandPrimary : LC.borderDefault, lineWidth: active ? 2.2 : 1.1)
            if i < chars.count {
                Text(String(chars[i])).lc(.codeCell)
            } else if active {
                Rectangle().fill(LC.brandPrimary).frame(width: 2.2, height: 24.2)
            }
        }
        .frame(width: 48.4, height: 57.2)
    }
}

struct OrDivider: View {
    let text: String
    var body: some View {
        HStack(spacing: 12) {
            Rectangle().fill(LC.borderDefault).frame(height: 1)
            Text(text).lc(.caption, LC.textTertiary).fixedSize()
            Rectangle().fill(LC.borderDefault).frame(height: 1)
        }
    }
}

// MARK: - formatting

enum Fmt {
    static func relative(_ atMs: UInt64, now: UInt64) -> String {
        let s = (now > atMs ? now - atMs : 0) / 1000
        switch s {
        case ..<60: return "Just now"
        case ..<3600: return "\(s / 60) min ago"
        case ..<86_400: return "\(s / 3600) h ago"
        case ..<(2 * 86_400): return "Yesterday"
        default: return "\(s / 86_400) d ago"
        }
    }

    static func devices(_ n: Int) -> String { n == 1 ? "1 device" : "\(n) devices" }

    static func code(_ c: String) -> String {
        c.count == 6 ? "\(c.prefix(3)) \(c.suffix(3))" : c
    }

    static func preview(_ clip: Clip) -> String {
        switch clip {
        case let .text(t):
            return String(t.split(whereSeparator: \.isWhitespace).joined(separator: " ").prefix(200))
        case let .image(_, w, h):
            return "Image \(w)×\(h)"
        }
    }

    static func nowMs() -> UInt64 { UInt64(Date().timeIntervalSince1970 * 1000) }
}
