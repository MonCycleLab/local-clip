import Foundation
import CLocalClip

/// Swift-friendly wrapper around the Rust C ABI in `localclip-ffi`.
///
/// One `LocalClipCore` instance owns one running node. Drop it (or call
/// `stop()`) to free Rust-side resources.
///
/// Shared across all Apple platforms (macOS / iOS / Share Extension) through
/// the LocalClipKit package — the underlying C symbols come from the
/// `LocalClipCore.xcframework` binary target.
public final class LocalClipCore {
    private var handle: OpaquePointer?
    public private(set) var deviceId: String
    public private(set) var deviceName: String
    public private(set) var groupCode: String

    public enum Event {
        case peerOnline(deviceId: String, deviceName: String)
        case peerOffline(deviceId: String)
        case clipReceivedText(from: String, fromName: String, timestampMs: UInt64, text: String)
        case clipReceivedImage(from: String, fromName: String, timestampMs: UInt64,
                               format: String, width: Int, height: Int, data: Data)
    }

    public struct Peer: Identifiable, Hashable, Sendable {
        public let deviceId: String
        public let deviceName: String
        public let online: Bool
        public var id: String { deviceId }

        public init(deviceId: String, deviceName: String, online: Bool) {
            self.deviceId = deviceId
            self.deviceName = deviceName
            self.online = online
        }
    }

    /// One-time logging init for the Rust core.
    public static func initLogging() {
        lc_init_logging()
    }

    /// Fresh 6-digit numeric group code.
    public static func generateGroupCode() -> String {
        guard let raw = lc_generate_group_code() else { return "" }
        defer { lc_string_free(raw) }
        return String(cString: raw)
    }

    public init(deviceId: String, deviceName: String, groupCode: String, preferredPort: UInt16 = 0) throws {
        self.deviceId = deviceId
        self.deviceName = deviceName
        self.groupCode = groupCode

        let h: OpaquePointer? = deviceId.withCString { did in
            deviceName.withCString { name in
                groupCode.withCString { code in
                    return lc_node_start(did, name, code, preferredPort)
                }
            }
        }
        guard let h else {
            throw NSError(domain: "LocalClipCore", code: 1, userInfo: [
                NSLocalizedDescriptionKey: "failed to start node"
            ])
        }
        self.handle = h
    }

    /// The TCP port actually bound (persist + reuse for stable reconnects).
    public var listenPort: UInt16 {
        guard let h = handle else { return 0 }
        return lc_node_listen_port(h)
    }

    deinit {
        stop()
    }

    public func stop() {
        if let h = handle {
            lc_node_free(h)
            handle = nil
        }
    }

    public func broadcastText(_ text: String) {
        guard let h = handle else { return }
        text.withCString { cstr in
            lc_node_broadcast_text(h, cstr)
        }
    }

    public func blockDevice(_ deviceId: String) {
        guard let h = handle else { return }
        deviceId.withCString { lc_node_block_device(h, $0) }
    }

    public func unblockDevice(_ deviceId: String) {
        guard let h = handle else { return }
        deviceId.withCString { lc_node_unblock_device(h, $0) }
    }

    public func broadcastImage(format: String, width: Int, height: Int, data: Data) {
        guard let h = handle, !data.isEmpty else { return }
        format.withCString { fmt in
            data.withUnsafeBytes { (raw: UnsafeRawBufferPointer) in
                let ptr = raw.bindMemory(to: UInt8.self).baseAddress
                lc_node_broadcast_image(h, fmt, UInt32(width), UInt32(height), ptr, data.count)
            }
        }
    }

    /// Pull the next queued event, or nil if there are none right now.
    public func pollEvent() -> Event? {
        guard let h = handle, let raw = lc_node_poll_event(h) else {
            return nil
        }
        defer { lc_string_free(raw) }
        let json = String(cString: raw)
        return Self.parseEvent(json)
    }

    public func currentPeers() -> [Peer] {
        guard let h = handle, let raw = lc_node_peers_json(h) else {
            return []
        }
        defer { lc_string_free(raw) }
        let json = String(cString: raw)
        guard let data = json.data(using: .utf8),
              let arr = try? JSONSerialization.jsonObject(with: data) as? [[String: Any]] else {
            return []
        }
        return arr.compactMap { dict in
            guard let did = dict["device_id"] as? String,
                  let name = dict["device_name"] as? String,
                  let online = dict["online"] as? Bool else { return nil }
            return Peer(deviceId: did, deviceName: name, online: online)
        }
    }

    private static func parseEvent(_ json: String) -> Event? {
        guard let data = json.data(using: .utf8),
              let dict = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let type = dict["type"] as? String else { return nil }
        switch type {
        case "peer_online":
            guard let did = dict["device_id"] as? String,
                  let name = dict["device_name"] as? String else { return nil }
            return .peerOnline(deviceId: did, deviceName: name)
        case "peer_offline":
            guard let did = dict["device_id"] as? String else { return nil }
            return .peerOffline(deviceId: did)
        case "clip_received_text":
            guard let from = dict["from"] as? String,
                  let fromName = dict["from_name"] as? String,
                  let ts = dict["timestamp_ms"] as? UInt64,
                  let text = dict["text"] as? String else { return nil }
            return .clipReceivedText(from: from, fromName: fromName, timestampMs: ts, text: text)
        case "clip_received_image":
            guard let from = dict["from"] as? String,
                  let fromName = dict["from_name"] as? String,
                  let ts = dict["timestamp_ms"] as? UInt64,
                  let format = dict["format"] as? String,
                  let width = dict["width"] as? Int,
                  let height = dict["height"] as? Int,
                  let b64 = dict["data_b64"] as? String,
                  let data = Data(base64Encoded: b64) else { return nil }
            return .clipReceivedImage(from: from, fromName: fromName, timestampMs: ts,
                                      format: format, width: width, height: height, data: data)
        default:
            return nil
        }
    }
}
