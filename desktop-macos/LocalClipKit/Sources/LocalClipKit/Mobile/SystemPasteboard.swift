#if os(iOS)
import UIKit
import UniformTypeIdentifiers

/// `UIPasteboard.general` (plan §6.2). `changeCount`, `types`, `hasStrings`
/// and `hasImages` don't raise the "Allow Paste" prompt; reading does.
@MainActor
public final class SystemPasteboard: PasteboardPort {
    private let pb = UIPasteboard.general

    public init() {}

    public var changeCount: Int { pb.changeCount }
    public var types: [String] { pb.types }
    public var hasStrings: Bool { pb.hasStrings }
    public var hasImages: Bool { pb.hasImages }

    public func readString() -> String? { pb.string }

    public func readImage() -> Clip? {
        if let png = pb.data(forPasteboardType: UTType.png.identifier), let img = UIImage(data: png), let cg = img.cgImage {
            return .image(png: png, width: cg.width, height: cg.height)
        }
        guard let img = pb.image, let png = img.pngData(), let cg = img.cgImage else { return nil }
        return .image(png: png, width: cg.width, height: cg.height)
    }

    public func write(_ clip: Clip, sensitive: Bool) -> Int {
        var item: [String: Any]
        switch clip {
        case let .text(t): item = [UTType.utf8PlainText.identifier: t]
        case let .image(png, _, _): item = [UTType.png.identifier: png]
        }
        if sensitive { item["org.nspasteboard.ConcealedType"] = Data() }
        pb.setItems([item], options: sensitive ? [.localOnly: true] : [:])
        return pb.changeCount
    }
}
#endif
