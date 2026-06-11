import AppKit
import Foundation
import LocalClipKit

/// `ClipboardProvider` implementation backed by `NSPasteboard`.
///
/// macOS doesn't push pasteboard events, so we poll `changeCount` on a timer.
/// 0.4 s is responsive enough for clipboard work without being wasteful.
@MainActor
final class MacClipboardProvider: ClipboardProvider {
    private var onText: ((String) -> Void)?
    private var onImage: ((PNGImage) -> Void)?
    private var timer: Timer?
    private var lastSeenCount: Int = NSPasteboard.general.changeCount

    func start(
        onText: @escaping (String) -> Void,
        onImage: @escaping (PNGImage) -> Void
    ) {
        self.onText = onText
        self.onImage = onImage
        self.lastSeenCount = NSPasteboard.general.changeCount
        timer?.invalidate()
        timer = Timer.scheduledTimer(withTimeInterval: 0.4, repeats: true) { [weak self] _ in
            Task { @MainActor in self?.tick() }
        }
    }

    func stop() {
        timer?.invalidate()
        timer = nil
        onText = nil
        onImage = nil
    }

    func writeText(_ text: String) {
        let pb = NSPasteboard.general
        pb.clearContents()
        pb.setString(text, forType: .string)
        suppressNextChange()
    }

    func writeImage(_ png: Data) {
        let pb = NSPasteboard.general
        pb.clearContents()
        pb.setData(png, forType: .png)
        suppressNextChange()
    }

    /// Read the post-write change count and adopt it as the watermark so the
    /// upcoming tick sees no change and won't re-broadcast.
    private func suppressNextChange() {
        lastSeenCount = NSPasteboard.general.changeCount
    }

    private func tick() {
        let pb = NSPasteboard.general
        let count = pb.changeCount
        guard count != lastSeenCount else { return }
        lastSeenCount = count

        // Prefer text; fall back to image. (Mirrors the Android / Windows
        // policy — genuine text copies have .string and no image type;
        // screenshots have an image type and no .string.)
        if let text = pb.string(forType: .string), !text.isEmpty {
            onText?(text)
        } else if let image = Self.readImageAsPNG(pb) {
            onImage?(image)
        }
    }

    /// Read whatever image is on the pasteboard, normalize to PNG so every
    /// peer agrees on the bytes.
    static func readImageAsPNG(_ pb: NSPasteboard) -> PNGImage? {
        let candidates: [NSPasteboard.PasteboardType] = [.png, .tiff]
        var raw: Data?
        for type in candidates {
            if let d = pb.data(forType: type) { raw = d; break }
        }
        guard let raw, let rep = NSBitmapImageRep(data: raw),
              let png = rep.representation(using: .png, properties: [:]) else {
            return nil
        }
        return PNGImage(png: png, width: rep.pixelsWide, height: rep.pixelsHigh)
    }
}
