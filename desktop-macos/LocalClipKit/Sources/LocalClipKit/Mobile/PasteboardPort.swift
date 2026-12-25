import Foundation

/// The system pasteboard as the sync engine sees it (plan §6.2). The app
/// uses `SystemPasteboard`; tests inject a fake so they never touch the real
/// one. Only `readString` / `readImage` can raise the "Allow Paste" prompt.
@MainActor
public protocol PasteboardPort: AnyObject {
    var changeCount: Int { get }
    /// Type identifiers only (no prompt).
    var types: [String] { get }
    var hasStrings: Bool { get }
    var hasImages: Bool { get }
    func readString() -> String?
    /// PNG bytes and size; non-PNG images are converted.
    func readImage() -> Clip?
    /// Writes and returns the new `changeCount`.
    func write(_ clip: Clip, sensitive: Bool) -> Int
}

/// What one look at the pasteboard found (plan §6.2, §6.3).
enum LocalRead: Equatable {
    case content(Clip, Sensitivity)
    /// Empty or a format LocalClip doesn't sync.
    case unsupported
    /// It says it has text or an image, but reading gave nothing: refused.
    case refused
}

enum PasteboardTypes {
    /// Password managers mark copies with these (nspasteboard.org).
    static let sensitive: Set<String> = ["org.nspasteboard.ConcealedType", "org.nspasteboard.TransientType"]
}

@MainActor
extension PasteboardPort {
    func readLocal() -> LocalRead {
        let sensitivity: Sensitivity = types.contains(where: PasteboardTypes.sensitive.contains) ? .sensitive : .notSensitive
        let strings = hasStrings, images = hasImages
        if !strings && !images { return .unsupported }
        if images, let img = readImage() { return .content(img, sensitivity) }
        if strings, let s = readString(), !s.isEmpty { return .content(.text(s), sensitivity) }
        return .refused
    }
}
