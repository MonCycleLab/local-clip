import AppKit
import Foundation

/// Polls `NSPasteboard.general` for `changeCount` increments and reports new
/// text or image content.
///
/// macOS doesn't push pasteboard events, so we poll on a Timer. 0.4s feels
/// responsive enough for clipboard work without being wasteful.
@MainActor
final class PasteboardMonitor {
    /// Normalized PNG bytes + pixel dimensions.
    struct Image {
        let png: Data
        let width: Int
        let height: Int
    }

    private let onText: (String) -> Void
    private let onImage: (Image) -> Void
    private var timer: Timer?
    private var lastSeenCount: Int

    init(onText: @escaping (String) -> Void, onImage: @escaping (Image) -> Void) {
        self.onText = onText
        self.onImage = onImage
        self.lastSeenCount = NSPasteboard.general.changeCount
    }

    func start() {
        timer = Timer.scheduledTimer(withTimeInterval: 0.4, repeats: true) { [weak self] _ in
            Task { @MainActor in
                self?.tick()
            }
        }
    }

    func stop() {
        timer?.invalidate()
        timer = nil
    }

    /// Call right AFTER writing a peer's clip to the pasteboard. We read the
    /// post-write change count and adopt it as the watermark, so the upcoming
    /// tick sees no change and won't re-broadcast. Reading once after the write
    /// captures the final count no matter how many increments the write caused.
    func suppressNextChange() {
        lastSeenCount = NSPasteboard.general.changeCount
    }

    private func tick() {
        let pb = NSPasteboard.general
        let count = pb.changeCount
        guard count != lastSeenCount else { return }
        lastSeenCount = count

        // Prefer text: genuine text copies carry .string but no image type,
        // while screenshots / copied image files carry an image type but no
        // .string. Falling back to image only when there's no string avoids
        // accidentally shipping a large image when the user copied text that
        // merely happened to include an image representation.
        if let text = pb.string(forType: .string), !text.isEmpty {
            onText(text)
        } else if let image = Self.readImageAsPNG(pb) {
            onImage(image)
        }
    }

    /// Read whatever image is on the pasteboard and normalize it to PNG so all
    /// peers agree on the bytes. Returns nil if there's no image.
    static func readImageAsPNG(_ pb: NSPasteboard) -> Image? {
        let candidates: [NSPasteboard.PasteboardType] = [.png, .tiff]
        var raw: Data?
        for type in candidates {
            if let d = pb.data(forType: type) {
                raw = d
                break
            }
        }
        guard let raw, let rep = NSBitmapImageRep(data: raw),
              let png = rep.representation(using: .png, properties: [:]) else {
            return nil
        }
        return Image(png: png, width: rep.pixelsWide, height: rep.pixelsHigh)
    }
}
