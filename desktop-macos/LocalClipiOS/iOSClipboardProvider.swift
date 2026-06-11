import UIKit
import Foundation
import LocalClipKit

/// `ClipboardProvider` implementation backed by `UIPasteboard.general`.
///
/// On iOS we drive the watch from `UIPasteboard.changedNotification` (fires
/// while the app is in the foreground) plus an explicit poll at app-resume
/// time so we still pick up changes that happened while we were backgrounded
/// — `iOSAppLifecycle.swift` calls `recheck()` in that case.
///
/// Reading `UIPasteboard.general` from a foreground app on iOS 14+ shows the
/// "X pasted from Y" system banner. There is no way around that — it's the
/// platform's tax for being able to read user content.
@MainActor
final class iOSClipboardProvider: ClipboardProvider {
    private var onText: ((String) -> Void)?
    private var onImage: ((PNGImage) -> Void)?
    private var observer: NSObjectProtocol?
    private var lastSeenCount: Int = UIPasteboard.general.changeCount

    func start(
        onText: @escaping (String) -> Void,
        onImage: @escaping (PNGImage) -> Void
    ) {
        self.onText = onText
        self.onImage = onImage
        self.lastSeenCount = UIPasteboard.general.changeCount

        observer = NotificationCenter.default.addObserver(
            forName: UIPasteboard.changedNotification,
            object: nil,
            queue: .main,
        ) { [weak self] _ in
            Task { @MainActor in self?.tick() }
        }
    }

    func stop() {
        if let observer { NotificationCenter.default.removeObserver(observer) }
        observer = nil
        onText = nil
        onImage = nil
    }

    func writeText(_ text: String) {
        UIPasteboard.general.string = text
        suppressNextChange()
    }

    func writeImage(_ png: Data) {
        if let img = UIImage(data: png) {
            UIPasteboard.general.image = img
        } else {
            UIPasteboard.general.setData(png, forPasteboardType: "public.png")
        }
        suppressNextChange()
    }

    /// Public so the app delegate can poke us when the app comes back to the
    /// front, in case `changedNotification` didn't fire while we were
    /// backgrounded.
    func recheck() {
        tick()
    }

    private func suppressNextChange() {
        lastSeenCount = UIPasteboard.general.changeCount
    }

    private func tick() {
        let pb = UIPasteboard.general
        let count = pb.changeCount
        guard count != lastSeenCount else { return }
        lastSeenCount = count

        if let text = pb.string, !text.isEmpty {
            onText?(text)
            return
        }
        if let img = pb.image, let png = img.pngData() {
            onImage?(PNGImage(
                png: png,
                width: Int(img.size.width * img.scale),
                height: Int(img.size.height * img.scale)
            ))
        }
    }
}
