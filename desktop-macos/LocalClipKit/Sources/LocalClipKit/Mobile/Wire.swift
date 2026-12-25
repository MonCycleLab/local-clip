import Foundation

// JSON shapes of the core's bridge (v0.5.0 plan §4.5, §4.7), shared with
// Android's Wire.kt.

public struct ClipVersion: Codable, Equatable, Sendable {
    public var source: String
    public var sourceInstance: String
    public var sourceSeq: UInt64

    public init(source: String, sourceInstance: String = "", sourceSeq: UInt64) {
        self.source = source
        self.sourceInstance = sourceInstance
        self.sourceSeq = sourceSeq
    }

    enum CodingKeys: String, CodingKey { case source, sourceInstance = "source_instance", sourceSeq = "source_seq" }

    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        source = try c.decode(String.self, forKey: .source)
        sourceInstance = try c.decodeIfPresent(String.self, forKey: .sourceInstance) ?? ""
        sourceSeq = try c.decode(UInt64.self, forKey: .sourceSeq)
    }
}

/// Persisted per group (plan §4.5 `SyncState`); the iPhone's marker is `changeCount`.
public struct SyncState: Codable, Equatable, Sendable {
    public var localMarkerHandled: Int64
    public var remoteApplied: ClipVersion?
    public var joinedMarker: Int64?

    public init(localMarkerHandled: Int64 = 0, remoteApplied: ClipVersion? = nil, joinedMarker: Int64? = nil) {
        self.localMarkerHandled = localMarkerHandled
        self.remoteApplied = remoteApplied
        self.joinedMarker = joinedMarker
    }

    enum CodingKeys: String, CodingKey {
        case localMarkerHandled = "local_marker_handled", remoteApplied = "remote_applied", joinedMarker = "joined_marker"
    }
}

public struct RemoteCandidate: Codable, Equatable, Sendable {
    public var from: String
    public var version: ClipVersion
    public var contentHash: String
    public var copiedAtMs: UInt64?

    public init(from: String, version: ClipVersion, contentHash: String, copiedAtMs: UInt64? = nil) {
        self.from = from
        self.version = version
        self.contentHash = contentHash
        self.copiedAtMs = copiedAtMs
    }

    enum CodingKeys: String, CodingKey { case from, version, contentHash = "content_hash", copiedAtMs = "copied_at_ms" }
}

public enum Sensitivity: String, Sendable {
    case sensitive, notSensitive = "not_sensitive", unknown
}

/// `Local` of `DecideInput`.
public enum LocalState: Equatable, Sendable {
    case unchanged
    case changed(marker: Int64, hash: String, sensitivity: Sensitivity)
    /// There is content but reading it was refused (plan §6.3).
    case unreadable(marker: Int64)
    case unsupported(marker: Int64)

    var json: [String: Any] {
        switch self {
        case .unchanged: return ["state": "unchanged"]
        case let .changed(m, h, s): return ["state": "changed", "version_hint": m, "hash": h, "sensitivity": s.rawValue]
        case let .unreadable(m): return ["state": "unreadable", "marker": m]
        case let .unsupported(m): return ["state": "unsupported", "marker": m]
        }
    }
}

func decideInputJSON(state: SyncState, local: LocalState, remote: [RemoteCandidate], live: [RemoteCandidate],
                     onlinePeers: Int, nowMs: UInt64) -> String {
    let enc = JSONEncoder()
    func obj<T: Encodable>(_ v: T) -> Any { (try? JSONSerialization.jsonObject(with: enc.encode(v))) ?? NSNull() }
    var stateObj = obj(state) as? [String: Any] ?? [:]
    if state.remoteApplied == nil { stateObj["remote_applied"] = NSNull() }
    if state.joinedMarker == nil { stateObj["joined_marker"] = NSNull() }
    let root: [String: Any] = [
        "state": stateObj,
        "local": local.json,
        "remote": obj(remote),
        "live": obj(live),
        "online_peers": onlinePeers,
        "now_ms": nowMs,
    ]
    let data = (try? JSONSerialization.data(withJSONObject: root)) ?? Data("{}".utf8)
    return String(decoding: data, as: UTF8.self)
}

public enum Decision: Equatable, Sendable {
    case upToDate(adopt: ClipVersion?)
    case applyRemote(RemoteCandidate)
    case sendLocal
    case skipSensitive
    case askUser(RemoteCandidate, localSendable: Bool)
    case noPeers

    static func parse(_ json: String) -> Decision? {
        struct Raw: Decodable {
            let decision: String
            let adopt: ClipVersion?
            let remote: RemoteCandidate?
            let local_sendable: Bool?
        }
        guard let r = try? JSONDecoder().decode(Raw.self, from: Data(json.utf8)) else { return nil }
        switch r.decision {
        case "up_to_date": return .upToDate(adopt: r.adopt)
        case "apply_remote": return r.remote.map { .applyRemote($0) }
        case "send_local": return .sendLocal
        case "skip_sensitive": return .skipSensitive
        case "ask_user": return r.remote.map { .askUser($0, localSendable: r.local_sendable ?? false) }
        case "no_peers": return .noPeers
        default: return nil
        }
    }
}

/// Clipboard content as it goes on the wire (images always PNG).
public enum Clip: Equatable, Sendable {
    case text(String)
    case image(png: Data, width: Int, height: Int)

    /// Hex SHA-256 of the payload bytes, as the core's `content_hash`.
    public var contentHash: String {
        switch self {
        case let .text(t): return SHA256Hex.of(Data(t.utf8))
        case let .image(png, _, _): return SHA256Hex.of(png)
        }
    }

    static func from(payload p: [String: Any]) -> Clip? {
        switch p["kind"] as? String {
        case "text": return (p["text"] as? String).map { .text($0) }
        case "image":
            guard let b64 = p["data"] as? String, let d = Data(base64Encoded: b64) else { return nil }
            return .image(png: d, width: p["width"] as? Int ?? 0, height: p["height"] as? Int ?? 0)
        default: return nil
        }
    }
}

public struct PullCandidate: Equatable, Sendable {
    public var from: String
    public var fromName: String
    public var version: ClipVersion
    public var contentHash: String
    public var copiedAtMs: UInt64?
}

public struct PullResult: Equatable, Sendable {
    public var online: [String]
    public var candidates: [PullCandidate]

    static func parse(_ json: String) -> PullResult {
        guard let o = try? JSONSerialization.jsonObject(with: Data(json.utf8)) as? [String: Any] else {
            return PullResult(online: [], candidates: [])
        }
        let online = (o["online"] as? [[String: Any]] ?? []).compactMap { $0["device_id"] as? String }
        let cands = (o["candidates"] as? [[String: Any]] ?? []).map { c in
            PullCandidate(
                from: c["from"] as? String ?? "",
                fromName: c["from_name"] as? String ?? "",
                version: ClipVersion(source: c["source"] as? String ?? "", sourceInstance: c["source_instance"] as? String ?? "",
                                     sourceSeq: (c["source_seq"] as? NSNumber)?.uint64Value ?? 0),
                contentHash: c["content_hash"] as? String ?? "",
                copiedAtMs: (c["copied_at_ms"] as? NSNumber)?.uint64Value
            )
        }
        return PullResult(online: online, candidates: cands)
    }
}

public enum FetchOutcome: Equatable, Sendable {
    case ok(Clip)
    case gone
    case tooLarge
    /// unavailable, timeout, not_connected, or anything unexpected.
    case unavailable

    static func parse(_ json: String) -> FetchOutcome {
        guard let o = try? JSONSerialization.jsonObject(with: Data(json.utf8)) as? [String: Any] else { return .unavailable }
        switch o["result"] as? String {
        case "ok": return (o["payload"] as? [String: Any]).flatMap(Clip.from(payload:)).map { .ok($0) } ?? .unavailable
        case "gone": return .gone
        case "too_large": return .tooLarge
        default: return .unavailable
        }
    }
}

public struct SendReport: Equatable, Sendable {
    public var written: Int
    public var error: String?

    static func parse(_ json: String) -> SendReport {
        guard let o = try? JSONSerialization.jsonObject(with: Data(json.utf8)) as? [String: Any] else {
            return SendReport(written: 0, error: "invalid")
        }
        return SendReport(written: o["written"] as? Int ?? 0, error: o["error"] as? String)
    }
}

/// Node events the app handles (`embed::event_to_json`).
public enum CoreEvent: Equatable, Sendable {
    case peerOnline(deviceId: String, name: String, platform: String)
    case peerOffline(deviceId: String)
    case discoveryDenied
    case clipReceived(ClipReceived)

    public struct ClipReceived: Equatable, Sendable {
        public var from: String
        public var fromName: String
        public var version: ClipVersion
        public var contentHash: String
        public var clip: Clip
        public var sensitive: Bool
    }

    static func parse(_ json: String) -> CoreEvent? {
        guard let o = try? JSONSerialization.jsonObject(with: Data(json.utf8)) as? [String: Any] else { return nil }
        func received(_ clip: Clip) -> CoreEvent {
            let from = o["from"] as? String ?? ""
            return .clipReceived(ClipReceived(
                from: from, fromName: o["from_name"] as? String ?? "",
                version: ClipVersion(source: from, sourceInstance: o["source_instance"] as? String ?? "",
                                     sourceSeq: (o["seq"] as? NSNumber)?.uint64Value ?? 0),
                contentHash: o["content_hash"] as? String ?? "", clip: clip,
                sensitive: o["sensitive"] as? Bool ?? false))
        }
        switch o["type"] as? String {
        case "peer_online":
            return .peerOnline(deviceId: o["device_id"] as? String ?? "", name: o["device_name"] as? String ?? "",
                               platform: o["platform"] as? String ?? "")
        case "peer_offline": return .peerOffline(deviceId: o["device_id"] as? String ?? "")
        case "discovery_denied": return .discoveryDenied
        case "clip_received_text": return (o["text"] as? String).map { received(.text($0)) }
        case "clip_received_image":
            guard let b64 = o["data_b64"] as? String, let d = Data(base64Encoded: b64) else { return nil }
            return received(.image(png: d, width: o["width"] as? Int ?? 0, height: o["height"] as? Int ?? 0))
        default: return nil
        }
    }
}

func appliedMetaJSON(_ v: ClipVersion, ageMs: UInt64) -> String {
    let o: [String: Any] = ["source": v.source, "source_instance": v.sourceInstance, "source_seq": v.sourceSeq, "age_ms": ageMs]
    return String(decoding: (try? JSONSerialization.data(withJSONObject: o)) ?? Data(), as: UTF8.self)
}

func stringListJSON(_ items: [String]) -> String {
    String(decoding: (try? JSONSerialization.data(withJSONObject: items)) ?? Data("[]".utf8), as: UTF8.self)
}
