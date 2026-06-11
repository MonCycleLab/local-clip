import UIKit
import Social
import UniformTypeIdentifiers
import LocalClipKit

/// iOS Share Extension entry point.
///
/// The extension's job is short: read whatever the user shared (text or
/// image), drop it as a JSON envelope (text) or PNG (image) into the App
/// Group container's `ShareQueue/` directory, then dismiss. The main app
/// picks the entries up the next time it comes to the foreground and
/// broadcasts them.
///
/// We do NOT open TCP sockets or talk to peers here — Share Extension
/// processes are short-lived and the OS frequently kills them mid-flight.
final class ShareViewController: SLComposeServiceViewController {

    override func isContentValid() -> Bool { true }

    override func didSelectPost() {
        let inputItems = (extensionContext?.inputItems as? [NSExtensionItem]) ?? []

        Task.detached(priority: .userInitiated) {
            await Self.process(inputItems, fallbackText: self.contentText)
            await MainActor.run {
                self.extensionContext?.completeRequest(returningItems: [], completionHandler: nil)
            }
        }
    }

    override func configurationItems() -> [Any]! { [] }

    // MARK: - Extraction

    private static func process(_ items: [NSExtensionItem], fallbackText: String?) async {
        // First pass: try image attachments (more specific). Fall back to
        // text. If neither, write the fallback text from the composer field.
        if let png = await firstImagePNG(from: items) {
            SharedQueue.enqueueImage(png)
            return
        }
        if let text = await firstText(from: items) {
            SharedQueue.enqueueText(text)
            return
        }
        if let typed = fallbackText, !typed.isEmpty {
            SharedQueue.enqueueText(typed)
        }
    }

    private static func firstImagePNG(from items: [NSExtensionItem]) async -> Data? {
        for item in items {
            for provider in item.attachments ?? [] {
                if provider.hasItemConformingToTypeIdentifier(UTType.image.identifier) {
                    if let img = await loadImage(from: provider), let png = img.pngData() {
                        return png
                    }
                }
            }
        }
        return nil
    }

    private static func firstText(from items: [NSExtensionItem]) async -> String? {
        for item in items {
            for provider in item.attachments ?? [] {
                if provider.hasItemConformingToTypeIdentifier(UTType.plainText.identifier) {
                    if let text: String = await loadString(from: provider, type: UTType.plainText.identifier) {
                        return text
                    }
                }
                if provider.hasItemConformingToTypeIdentifier(UTType.url.identifier) {
                    if let url: URL = await loadObject(from: provider, type: UTType.url.identifier) {
                        return url.absoluteString
                    }
                }
            }
        }
        return nil
    }

    // MARK: - NSItemProvider helpers wrapped in async

    private static func loadImage(from provider: NSItemProvider) async -> UIImage? {
        await withCheckedContinuation { (cont: CheckedContinuation<UIImage?, Never>) in
            provider.loadItem(forTypeIdentifier: UTType.image.identifier, options: nil) { obj, _ in
                if let url = obj as? URL, let data = try? Data(contentsOf: url) {
                    cont.resume(returning: UIImage(data: data))
                } else if let data = obj as? Data {
                    cont.resume(returning: UIImage(data: data))
                } else if let image = obj as? UIImage {
                    cont.resume(returning: image)
                } else {
                    cont.resume(returning: nil)
                }
            }
        }
    }

    private static func loadString(from provider: NSItemProvider, type: String) async -> String? {
        await withCheckedContinuation { (cont: CheckedContinuation<String?, Never>) in
            provider.loadItem(forTypeIdentifier: type, options: nil) { obj, _ in
                if let s = obj as? String { cont.resume(returning: s) }
                else if let url = obj as? URL { cont.resume(returning: url.absoluteString) }
                else { cont.resume(returning: nil) }
            }
        }
    }

    private static func loadObject<T>(from provider: NSItemProvider, type: String) async -> T? {
        await withCheckedContinuation { (cont: CheckedContinuation<T?, Never>) in
            provider.loadItem(forTypeIdentifier: type, options: nil) { obj, _ in
                cont.resume(returning: obj as? T)
            }
        }
    }
}
