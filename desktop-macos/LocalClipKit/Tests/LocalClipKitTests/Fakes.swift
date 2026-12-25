import Foundation
@testable import LocalClipKit

/// In-memory pasteboard: tests never touch the real one (plan §10.2).
@MainActor
final class FakePasteboard: PasteboardPort {
    var changeCount = 0
    var types: [String] = []
    var clip: Clip?
    /// Simulates the "Allow Paste" setting being Deny.
    var refuseReads = false
    var reads = 0
    var writes: [(Clip, Bool)] = []

    var hasStrings: Bool { if case .text = clip { return true } else { return false } }
    var hasImages: Bool { if case .image = clip { return true } else { return false } }

    /// Another app copies `c`.
    func copy(_ c: Clip, sensitive: Bool = false) {
        clip = c
        types = sensitive ? ["public.utf8-plain-text", "org.nspasteboard.ConcealedType"] : ["public.utf8-plain-text"]
        changeCount += 1
    }

    func readString() -> String? {
        reads += 1
        if refuseReads { return nil }
        if case let .text(t) = clip { return t }
        return nil
    }

    func readImage() -> Clip? {
        reads += 1
        if refuseReads { return nil }
        if case .image = clip { return clip }
        return nil
    }

    func write(_ clip: Clip, sensitive: Bool) -> Int {
        writes.append((clip, sensitive))
        self.clip = clip
        types = sensitive ? ["org.nspasteboard.ConcealedType"] : []
        changeCount += 1
        return changeCount
    }
}

@MainActor
final class FakeHost: SyncHost {
    var selfId = "me"
    var handle: UInt = 1
    var isForeground = true
    var onWifi = true
    var discoveryDenied = false
    var groupId: String? = "g"
    var knownDevices: [String] = []
    var syncState = SyncState()
    var nowMs: UInt64 = 1_000_000
    func rememberDevices(_ ids: [String]) { for i in ids where !knownDevices.contains(i) { knownDevices.append(i) } }
    func peerName(_ id: String) -> String? { nil }
    func saveSyncState(_ s: SyncState) { syncState = s }
}

/// Scripted core: canned JSON answers, records calls.
final class FakeCore: CoreAPI, @unchecked Sendable {
    var pull = #"{"online":[{"device_id":"desk","device_name":"Desk","online":true,"platform":"macos"}],"candidates":[],"without_latest":0,"missing_known":[]}"#
    var onPull: () -> Void = {}
    var pulls = 0
    var decision: () -> String = { #"{"decision":"up_to_date"}"# }
    var lastInput: [String: Any]?
    var fetch = #"{"result":"unavailable"}"#
    var fetchFn: (() -> String)?
    var fetches = 0
    var report = #"{"written":1,"queued_only":0,"failed":0,"skipped_no_cap":0}"#
    var broadcasts: [(Clip, Bool)] = []
    var latestLocal: [Clip] = []
    var applied: [String] = []

    func start(configJSON: String) -> UInt { 1 }
    func free(_ handle: UInt) {}
    func pollEvent(_ handle: UInt) -> String? { nil }
    func block(_ handle: UInt, deviceId: String) {}
    func setLatestLocal(_ handle: UInt, clip: Clip) { latestLocal.append(clip) }
    func setLatestApplied(_ handle: UInt, metaJSON: String) { applied.append(metaJSON) }
    func invalidateLatest(_ handle: UInt) {}
    func foregroundPull(_ handle: UInt, knownJSON: String, deadlineMs: UInt32) -> String {
        pulls += 1
        onPull()
        return pull
    }
    func fetchLatest(_ handle: UInt, from: String, source: String, sourceSeq: UInt64, timeoutMs: UInt32) -> String {
        fetches += 1
        return fetchFn?() ?? fetch
    }
    func decide(_ inputJSON: String) -> String {
        lastInput = try? JSONSerialization.jsonObject(with: Data(inputJSON.utf8)) as? [String: Any]
        return decision()
    }
    func broadcast(_ handle: UInt, clip: Clip, sensitive: Bool) -> String {
        broadcasts.append((clip, sensitive))
        return report
    }
    func generateGroupCode() -> String { "123456" }
    func listenPort(_ handle: UInt) -> UInt16 { 0 }
    func advertisement(_ handle: UInt) -> String { "{}" }
    func externalPeerFound(_ handle: UInt, json: String) -> Bool { true }
}
