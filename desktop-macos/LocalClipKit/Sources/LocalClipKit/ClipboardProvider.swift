import Foundation

/// Platform-agnostic interface to the system clipboard.
///
/// macOS provides this via `NSPasteboard` (in LocalClipMac/), iOS via
/// `UIPasteboard` (in LocalClipiOS/). LocalClipKit doesn't depend on either
/// system framework — apps inject a concrete provider when constructing
/// `AppState`.
@MainActor
public protocol ClipboardProvider: AnyObject {
    /// Begin watching the system clipboard. Callbacks fire on the main actor
    /// when a new local clip (not one we wrote ourselves) appears.
    func start(
        onText: @escaping (String) -> Void,
        onImage: @escaping (PNGImage) -> Void
    )

    /// Stop watching. Idempotent.
    func stop()

    /// Write a received text clip to the system clipboard. The provider must
    /// arrange so the next change notification it observes (the one caused by
    /// this write) is **not** delivered to the `onText` callback.
    func writeText(_ text: String)

    /// Write a received image (PNG bytes) to the system clipboard. Same
    /// suppression semantics as `writeText`.
    func writeImage(_ png: Data)
}

/// PNG image bytes plus their pixel dimensions, the lingua franca for image
/// clips moving through LocalClip. Every platform normalizes its system
/// clipboard image to PNG so all peers agree on the bytes.
public struct PNGImage: Sendable {
    public let png: Data
    public let width: Int
    public let height: Int

    public init(png: Data, width: Int, height: Int) {
        self.png = png
        self.width = width
        self.height = height
    }
}
