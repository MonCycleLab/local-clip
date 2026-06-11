import Foundation

/// Drop-box between the iOS Share Extension and the main app.
///
/// The Share Extension is a separate process with a short lifetime — opening
/// TCP sockets and trying to talk to peers from inside it is unreliable. So
/// the extension just writes each piece of content as a small JSON envelope
/// into the App Group container, and the main app drains the queue on next
/// foreground / next launch and broadcasts everything that's there.
public enum SharedQueue {

    public enum Entry {
        case text(String)
        case image(Data) // PNG-encoded
    }

    /// The App Group identifier. Must match what's declared in each target's
    /// `.entitlements`.
    public static let appGroup = "group.com.localclip.shared"

    /// Directory inside the App Group container where queue entries live.
    private static func dir() -> URL? {
        let fm = FileManager.default
        guard let container = fm.containerURL(forSecurityApplicationGroupIdentifier: appGroup) else {
            return nil
        }
        let url = container.appendingPathComponent("ShareQueue", isDirectory: true)
        try? fm.createDirectory(at: url, withIntermediateDirectories: true)
        return url
    }

    // MARK: - Producer side (Share Extension)

    public static func enqueueText(_ text: String) {
        guard let dir = dir() else { return }
        let payload: [String: Any] = ["kind": "text", "text": text, "ts": Date().timeIntervalSince1970]
        write(payload, into: dir, ext: "json")
    }

    public static func enqueueImage(_ png: Data) {
        guard let dir = dir() else { return }
        // Write the PNG side-by-side and reference it from the JSON so the
        // envelope itself stays small.
        let ts = Date().timeIntervalSince1970
        let stem = "\(Int(ts * 1000))-\(UUID().uuidString.prefix(6))"
        let imgURL = dir.appendingPathComponent("\(stem).png")
        try? png.write(to: imgURL)
        let payload: [String: Any] = ["kind": "image", "ref": "\(stem).png", "ts": ts]
        write(payload, into: dir, ext: "json", stem: stem)
    }

    // MARK: - Consumer side (main app)

    /// Atomically drain the queue, returning everything that was waiting.
    /// Entries successfully read are immediately deleted from disk.
    @MainActor
    public static func drain() -> [Entry] {
        guard let dir = dir() else { return [] }
        let fm = FileManager.default
        guard let urls = try? fm.contentsOfDirectory(at: dir, includingPropertiesForKeys: nil) else {
            return []
        }
        // Process JSON entries in timestamp order so receivers see the same
        // ordering the user produced.
        let jsons = urls.filter { $0.pathExtension == "json" }
            .sorted { $0.lastPathComponent < $1.lastPathComponent }

        var out: [Entry] = []
        for jsonURL in jsons {
            guard let data = try? Data(contentsOf: jsonURL),
                  let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                  let kind = obj["kind"] as? String else {
                try? fm.removeItem(at: jsonURL)
                continue
            }
            switch kind {
            case "text":
                if let text = obj["text"] as? String, !text.isEmpty {
                    out.append(.text(text))
                }
            case "image":
                if let ref = obj["ref"] as? String {
                    let imgURL = dir.appendingPathComponent(ref)
                    if let png = try? Data(contentsOf: imgURL) {
                        out.append(.image(png))
                    }
                    try? fm.removeItem(at: imgURL)
                }
            default: break
            }
            try? fm.removeItem(at: jsonURL)
        }
        return out
    }

    // MARK: - private

    private static func write(_ payload: [String: Any], into dir: URL, ext: String, stem: String? = nil) {
        let ts = (payload["ts"] as? TimeInterval) ?? Date().timeIntervalSince1970
        let name = stem ?? "\(Int(ts * 1000))-\(UUID().uuidString.prefix(6))"
        let url = dir.appendingPathComponent("\(name).\(ext)")
        if let data = try? JSONSerialization.data(withJSONObject: payload, options: []) {
            try? data.write(to: url, options: .atomic)
        }
    }
}
