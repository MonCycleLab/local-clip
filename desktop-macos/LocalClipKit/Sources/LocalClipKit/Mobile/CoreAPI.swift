import CLocalClip
import Foundation

/// The core calls the phone makes (v0.5.0 plan §4.7). `NodeCore` goes
/// through the C ABI; unit tests use a fake. Blocking calls are made off the
/// main actor by the caller. A handle of 0 means no node.
public protocol CoreAPI: AnyObject, Sendable {
    func start(configJSON: String) -> UInt
    func free(_ handle: UInt)
    func pollEvent(_ handle: UInt) -> String?
    func block(_ handle: UInt, deviceId: String)
    func setLatestLocal(_ handle: UInt, clip: Clip)
    func setLatestApplied(_ handle: UInt, metaJSON: String)
    func invalidateLatest(_ handle: UInt)
    /// Blocking: PullResult JSON.
    func foregroundPull(_ handle: UInt, knownJSON: String, deadlineMs: UInt32) -> String
    /// Blocking: FetchResult JSON.
    func fetchLatest(_ handle: UInt, from: String, source: String, sourceSeq: UInt64, timeoutMs: UInt32) -> String
    /// Pure: DecideInput JSON → Decision JSON.
    func decide(_ inputJSON: String) -> String
    /// Blocking (about 2 s at most): SendReport JSON or an error JSON.
    func broadcast(_ handle: UInt, clip: Clip, sensitive: Bool) -> String
    func generateGroupCode() -> String
    func listenPort(_ handle: UInt) -> UInt16
    func advertisement(_ handle: UInt) -> String
    func externalPeerFound(_ handle: UInt, json: String) -> Bool
}

/// The Rust core through `localclip-ffi`.
public final class NodeCore: CoreAPI, @unchecked Sendable {
    public static let shared = NodeCore()

    private func node(_ h: UInt) -> OpaquePointer? { OpaquePointer(bitPattern: h) }

    private func take(_ raw: UnsafeMutablePointer<CChar>?) -> String {
        guard let raw else { return "" }
        defer { lc_string_free(raw) }
        return String(cString: raw)
    }

    public func start(configJSON: String) -> UInt {
        guard let p = configJSON.withCString({ lc_node_start_v2($0) }) else { return 0 }
        return UInt(bitPattern: p)
    }

    public func free(_ handle: UInt) { lc_node_free(node(handle)) }

    public func pollEvent(_ handle: UInt) -> String? {
        guard let raw = lc_node_poll_event(node(handle)) else { return nil }
        return take(raw)
    }

    public func block(_ handle: UInt, deviceId: String) { deviceId.withCString { lc_node_block_device(node(handle), $0) } }

    public func setLatestLocal(_ handle: UInt, clip: Clip) {
        switch clip {
        case let .text(t): t.withCString { lc_node_set_latest_local_text(node(handle), $0) }
        case let .image(png, w, h):
            png.withUnsafeBytes { raw in
                lc_node_set_latest_local_image(node(handle), "png", UInt32(w), UInt32(h),
                                               raw.bindMemory(to: UInt8.self).baseAddress, png.count)
            }
        }
    }

    public func setLatestApplied(_ handle: UInt, metaJSON: String) {
        metaJSON.withCString { lc_node_set_latest_applied(node(handle), $0) }
    }

    public func invalidateLatest(_ handle: UInt) { lc_node_invalidate_latest(node(handle)) }

    public func foregroundPull(_ handle: UInt, knownJSON: String, deadlineMs: UInt32) -> String {
        take(knownJSON.withCString { lc_node_foreground_pull(node(handle), $0, deadlineMs) })
    }

    public func fetchLatest(_ handle: UInt, from: String, source: String, sourceSeq: UInt64, timeoutMs: UInt32) -> String {
        take(from.withCString { f in source.withCString { s in lc_node_fetch_latest(node(handle), f, s, sourceSeq, timeoutMs) } })
    }

    public func decide(_ inputJSON: String) -> String { take(inputJSON.withCString { lc_sync_decide($0) }) }

    public func broadcast(_ handle: UInt, clip: Clip, sensitive: Bool) -> String {
        let s: Int32 = sensitive ? 1 : 0
        switch clip {
        case let .text(t): return take(t.withCString { lc_node_broadcast_text_v2(node(handle), $0, s) })
        case let .image(png, w, h):
            return take(png.withUnsafeBytes { raw in
                lc_node_broadcast_image_v2(node(handle), "png", UInt32(w), UInt32(h),
                                           raw.bindMemory(to: UInt8.self).baseAddress, png.count, s)
            })
        }
    }

    public func generateGroupCode() -> String { take(lc_generate_group_code()) }
    public func listenPort(_ handle: UInt) -> UInt16 { lc_node_listen_port(node(handle)) }
    public func advertisement(_ handle: UInt) -> String { take(lc_node_advertisement(node(handle))) }
    public func externalPeerFound(_ handle: UInt, json: String) -> Bool {
        json.withCString { lc_node_external_peer_found(node(handle), $0) } == 1
    }
}
