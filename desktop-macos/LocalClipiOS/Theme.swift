import SwiftUI
import UIKit

/// Design-system colors (light and dark variables, the same values as
/// desktop/src/lib/tokens.css and the Android theme); follow the system appearance.
enum LC {
    static let textPrimary = dyn(0x0E1A24, 0xEEF2F5)
    static let textSecondary = dyn(0x566270, 0x9AA6B2)
    static let textTertiary = dyn(0x8A95A1, 0x6B7884)
    static let textBrand = dyn(0x0A8F70, 0x3DDBB0)
    static let textOnBrand = dyn(0xFFFFFF, 0x04201A)
    static let textOnInverse = dyn(0xFFFFFF, 0x0E1A24)
    static let bgSurface = dyn(0xFFFFFF, 0x141E27)
    static let bgCanvas = dyn(0xF4F6F8, 0x0B1218)
    static let bgSubtle = dyn(0xEEF1F4, 0x1C2833)
    static let bgInverse = dyn(0x0E1A24, 0xF4F6F8)
    static let bgBrandSubtle = dyn(0xE2F7F0, 0x0F2E29)
    static let borderDefault = dyn(0xE3E7EB, 0x24313D)
    static let borderStrong = dyn(0xCBD2D9, 0x33424F)
    static let brandPrimary = dyn(0x12B48A, 0x2FD3A6)
    static let brandDeep = dyn(0x0B5E73, 0x0B5E73)
    static let statusPaused = dyn(0xC77A0A, 0xF2B243)
    static let statusPausedBg = dyn(0xFFF3DC, 0x33260F)
    static let statusOffline = dyn(0xD93B41, 0xFF6B70)
    static let statusOfflineBg = dyn(0xFFE8E9, 0x3A1719)
    static let platformMacos = dyn(0x6E56F0, 0xA594FF)
    static let platformMacosBg = dyn(0xEEEAFF, 0x241E45)
    static let platformWindows = dyn(0x1F7AE0, 0x6AAEFF)
    static let platformWindowsBg = dyn(0xE3F0FF, 0x13263D)
    static let platformAndroid = dyn(0x2E9E4F, 0x5ED17F)
    static let platformAndroidBg = dyn(0xE5F6EA, 0x14301D)
    static let platformIos = dyn(0xE8632F, 0xFF9466)
    static let platformIosBg = dyn(0xFFEEE6, 0x3A1E12)

    /// Logo gradient (fixed in both appearances).
    static let logoGradient = LinearGradient(
        stops: [.init(color: rgb(0x22D1A0), location: 0.14286), .init(color: rgb(0x0B5E8A), location: 0.85714)],
        startPoint: .topLeading, endPoint: .bottomTrailing
    )

    static func rgb(_ v: UInt32) -> Color {
        Color(red: Double((v >> 16) & 0xFF) / 255, green: Double((v >> 8) & 0xFF) / 255, blue: Double(v & 0xFF) / 255)
    }

    private static func dyn(_ light: UInt32, _ dark: UInt32) -> Color {
        Color(UIColor { $0.userInterfaceStyle == .dark ? ui(dark) : ui(light) })
    }

    private static func ui(_ v: UInt32) -> UIColor {
        UIColor(red: CGFloat((v >> 16) & 0xFF) / 255, green: CGFloat((v >> 8) & 0xFF) / 255, blue: CGFloat(v & 0xFF) / 255, alpha: 1)
    }
}

/// Text styles of the design system in the system font (SF): sizes, weights,
/// line heights and tracking as designed, only the family differs.
struct LCText: ViewModifier {
    let size: CGFloat
    let weight: Font.Weight
    let lineHeight: CGFloat
    var tracking: CGFloat = 0
    var design: Font.Design = .default

    func body(content: Content) -> some View {
        content
            .font(.system(size: size, weight: weight, design: design))
            .tracking(size * tracking)
            .lineSpacing(max(0, lineHeight - UIFont.systemFont(ofSize: size).lineHeight))
    }
}

enum LCStyle {
    case display, title, capsule, headline, body, bodyStrong, caption, captionStrong, section, lead, code, codeCell

    var modifier: LCText {
        switch self {
        case .display: return LCText(size: 28, weight: .bold, lineHeight: 34, tracking: -0.02)
        case .title: return LCText(size: 20, weight: .semibold, lineHeight: 26, tracking: -0.01)
        case .capsule: return LCText(size: 17, weight: .semibold, lineHeight: 20, tracking: -0.005)
        case .headline: return LCText(size: 15, weight: .semibold, lineHeight: 20, tracking: -0.005)
        case .body: return LCText(size: 14, weight: .regular, lineHeight: 20)
        case .bodyStrong: return LCText(size: 14, weight: .medium, lineHeight: 20)
        case .caption: return LCText(size: 12, weight: .regular, lineHeight: 16)
        case .captionStrong: return LCText(size: 12, weight: .medium, lineHeight: 16)
        case .section: return LCText(size: 11, weight: .semibold, lineHeight: 14, tracking: 0.04)
        case .lead: return LCText(size: 15, weight: .regular, lineHeight: 22)
        case .code: return LCText(size: 40, weight: .semibold, lineHeight: 48, tracking: 0.06, design: .monospaced)
        case .codeCell: return LCText(size: 24, weight: .semibold, lineHeight: 30, design: .monospaced)
        }
    }
}

extension View {
    func lc(_ style: LCStyle, _ color: Color = LC.textPrimary) -> some View {
        modifier(style.modifier).foregroundStyle(color)
    }

    /// Elevation/Card of the design system.
    func cardShadow() -> some View {
        shadow(color: LC.rgb(0x0D1A24).opacity(0.06), radius: 1, y: 1)
            .shadow(color: LC.rgb(0x0D1A24).opacity(0.06), radius: 6, y: 4)
    }

    /// Elevation/Popover of the design system.
    func popoverShadow() -> some View {
        shadow(color: LC.rgb(0x08121A).opacity(0.12), radius: 3, y: 2)
            .shadow(color: LC.rgb(0x08121A).opacity(0.18), radius: 24, y: 18)
    }
}
