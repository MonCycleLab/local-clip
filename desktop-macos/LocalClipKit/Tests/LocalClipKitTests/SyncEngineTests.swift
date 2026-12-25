import XCTest
@testable import LocalClipKit

/// Plan §5.2–§5.5 orchestration over a scripted core and a fake pasteboard.
@MainActor
final class SyncEngineTests: XCTestCase {
    var pb: FakePasteboard!
    var core: FakeCore!
    var host: FakeHost!
    var engine: SyncEngine!

    override func setUp() async throws {
        pb = FakePasteboard()
        core = FakeCore()
        host = FakeHost()
        engine = SyncEngine(core: core, pasteboard: pb, host: host)
    }

    private func sync() async { await engine.sync(deadlineAtMs: host.nowMs + 2_500) }

    private func remote(_ seq: Int, from: String = "desk") -> String {
        #"{"from":"\#(from)","version":{"source":"\#(from)","source_instance":"i","source_seq":\#(seq)},"content_hash":"h\#(seq)","copied_at_ms":\#(host.nowMs - 500)}"#
    }

    private func candidate(_ seq: Int, source: String = "desk") -> String {
        #"{"from":"\#(source)","from_name":"Desk","source":"\#(source)","source_seq":\#(seq),"source_instance":"i","content_hash":"h\#(seq)","kind":"text","bytes":3,"age_ms":500,"fetchable":true,"copied_at_ms":\#(host.nowMs - 500),"rtt_ms":2}"#
    }

    private var localState: String? { (core.lastInput?["local"] as? [String: Any])?["state"] as? String }

    func testApplyRemoteFetchesWritesAndRecords() async {
        core.pull = #"{"online":[{"device_id":"desk"}],"candidates":[\#(candidate(7))],"without_latest":0,"missing_known":[]}"#
        let r = remote(7)
        core.decision = { #"{"decision":"apply_remote","remote":\#(r)}"# }
        core.fetch = #"{"result":"ok","payload":{"kind":"text","text":"from desk"}}"#
        await sync()
        XCTAssertEqual(pb.clip, .text("from desk"))
        XCTAssertEqual(engine.ui.capsule, .received(fromName: "Desk"))
        XCTAssertEqual(host.syncState.remoteApplied, ClipVersion(source: "desk", sourceInstance: "i", sourceSeq: 7))
        XCTAssertEqual(host.syncState.localMarkerHandled, Int64(pb.changeCount))
        XCTAssertTrue(core.applied.first?.contains(#""age_ms":500"#) ?? false)
        XCTAssertEqual(host.knownDevices, ["desk"])
        XCTAssertEqual(engine.ui.received.first?.device, "Desk")
    }

    func testSendLocalSetsLatestAndAdvancesWhenWritten() async {
        pb.copy(.text("phone"))
        core.decision = { #"{"decision":"send_local"}"# }
        core.report = #"{"written":2,"queued_only":0,"failed":0,"skipped_no_cap":0}"#
        await sync()
        XCTAssertEqual(engine.ui.capsule, .sent(count: 2))
        XCTAssertEqual(core.broadcasts.map(\.0), [.text("phone")])
        XCTAssertEqual(core.latestLocal, [.text("phone")])
        XCTAssertEqual(host.syncState.localMarkerHandled, 1)
        XCTAssertNil(host.syncState.remoteApplied)
        let local = core.lastInput?["local"] as? [String: Any]
        XCTAssertEqual(local?["state"] as? String, "changed")
        XCTAssertEqual(local?["hash"] as? String, Clip.text("phone").contentHash)
        XCTAssertNil(local?["copied_at_ms"], "the iPhone has no copy time")
    }

    func testSendToNoneKeepsTheMarker() async {
        pb.copy(.text("phone"))
        core.decision = { #"{"decision":"send_local"}"# }
        core.report = #"{"written":0,"queued_only":1,"failed":0,"skipped_no_cap":0}"#
        await sync()
        XCTAssertEqual(engine.ui.capsule, .unavailable(.sentToNone))
        XCTAssertEqual(core.latestLocal.count, 1)
        XCTAssertEqual(host.syncState.localMarkerHandled, 0)
    }

    func testSensitiveTypesAreSkippedThenSentOnRequest() async {
        pb.copy(.text("pw"), sensitive: true)
        core.decision = { #"{"decision":"skip_sensitive"}"# }
        await sync()
        XCTAssertEqual((core.lastInput?["local"] as? [String: Any])?["sensitivity"] as? String, "sensitive")
        XCTAssertEqual(engine.ui.capsule, .skippedSensitive)
        XCTAssertTrue(core.broadcasts.isEmpty)
        XCTAssertEqual(host.syncState.localMarkerHandled, 1)

        core.report = #"{"written":1,"queued_only":0,"failed":0,"skipped_no_cap":1}"#
        await engine.sendSensitive()
        XCTAssertEqual(core.broadcasts.first?.1, true)
        XCTAssertTrue(core.latestLocal.isEmpty)
        XCTAssertEqual(engine.ui.capsule, .sent(count: 1))
        XCTAssertNil(engine.ui.sensitive)
    }

    func testSensitiveSendRechecksTheMarker() async {
        pb.copy(.text("pw"), sensitive: true)
        core.decision = { #"{"decision":"skip_sensitive"}"# }
        await sync()
        pb.copy(.text("other"))
        await engine.sendSensitive()
        XCTAssertTrue(core.broadcasts.isEmpty)
    }

    func testRefusedReadIsUnreadableAndReceiveOnly() async {
        pb.copy(.text("secret to the app"))
        pb.refuseReads = true
        let r = remote(7)
        core.decision = { #"{"decision":"ask_user","remote":\#(r),"local_sendable":false}"# }
        core.fetch = #"{"result":"ok","payload":{"kind":"text","text":"desk"}}"#
        await sync()
        XCTAssertEqual(localState, "unreadable")
        XCTAssertTrue(engine.ui.receiveOnly)
        XCTAssertNil(engine.ui.choice?.localClip)
        XCTAssertEqual(engine.ui.choice?.localSendable, false)

        await engine.chooseLocal() // "keep the phone's"
        XCTAssertTrue(core.broadcasts.isEmpty)
        XCTAssertTrue(pb.writes.isEmpty)
        XCTAssertEqual(host.syncState.localMarkerHandled, 1)
        XCTAssertEqual(host.syncState.remoteApplied?.sourceSeq, 7)

        engine.newSession()
        XCTAssertFalse(engine.ui.receiveOnly)
    }

    func testEmptyPasteboardIsUnsupportedNotRefused() async {
        pb.changeCount = 3
        await sync()
        XCTAssertEqual(localState, "unsupported")
        XCTAssertFalse(engine.ui.receiveOnly)
        XCTAssertEqual(pb.reads, 0)
    }

    func testPasteControlContentIsSentOnce() async {
        pb.copy(.text("x"))
        pb.refuseReads = true
        await engine.sendPasted(.text("pasted"))
        XCTAssertEqual(core.broadcasts.map(\.0), [.text("pasted")])
        XCTAssertEqual(host.syncState.localMarkerHandled, 1)
    }

    func testNoPeersAdvancesNothing() async {
        pb.copy(.text("phone"))
        core.decision = { #"{"decision":"no_peers"}"# }
        await sync()
        XCTAssertEqual(engine.ui.capsule, .unavailable(.noPeers))
        XCTAssertEqual(host.syncState, SyncState())
    }

    func testNotOnWifiAndLocalNetworkOffDoNotPull() async {
        host.onWifi = false
        await sync()
        XCTAssertEqual(engine.ui.capsule, .unavailable(.notOnWifi))
        host.onWifi = true
        host.discoveryDenied = true
        await sync()
        XCTAssertEqual(engine.ui.capsule, .unavailable(.localNetworkOff))
        XCTAssertEqual(core.pulls, 0)
    }

    func testOwnSourceCandidatesAreNotNews() async {
        core.pull = #"{"online":[],"candidates":[\#(candidate(3, source: "me"))],"without_latest":0,"missing_known":[]}"#
        await sync()
        XCTAssertEqual((core.lastInput?["remote"] as? [Any])?.count, 0)
    }

    func testCopyAgainIsAnOwnWriteNotANewLocalCopy() async {
        engine.copyAgain(.text("427315"), sensitive: true)
        XCTAssertEqual(pb.writes.count, 1)
        XCTAssertEqual(pb.writes.first?.0, .text("427315"))
        XCTAssertEqual(pb.writes.first?.1, true)
        XCTAssertEqual(host.syncState.localMarkerHandled, Int64(pb.changeCount))
        await sync()
        XCTAssertEqual(localState, "unchanged")
        XCTAssertTrue(core.broadcasts.isEmpty)
    }

    func testUnchangedMarkerIsNotRead() async {
        pb.copy(.text("phone"))
        host.syncState = SyncState(localMarkerHandled: 1)
        await sync()
        XCTAssertEqual(pb.reads, 0)
        XCTAssertEqual(localState, "unchanged")
    }

    func testLiveClipDuringThePullIsACandidateNotAWrite() async {
        pb.copy(.text("phone"))
        let engine = self.engine!
        let ev = live(11, "live text")
        core.onPull = { DispatchQueue.main.sync { MainActor.assumeIsolated { engine.onLive(ev) } } }
        let r = remote(11)
        core.decision = { #"{"decision":"apply_remote","remote":\#(r)}"# }
        await sync()
        XCTAssertEqual((core.lastInput?["live"] as? [Any])?.count, 1)
        XCTAssertEqual(core.fetches, 0)
        XCTAssertEqual(pb.writes.map(\.0), [.text("live text")])
    }

    func testLiveClipNotChosenIsListedNotWritten() async {
        pb.copy(.text("phone"))
        let engine = self.engine!
        let ev = live(11, "live text")
        core.onPull = { DispatchQueue.main.sync { MainActor.assumeIsolated { engine.onLive(ev) } } }
        core.decision = { #"{"decision":"send_local"}"# }
        await sync()
        XCTAssertTrue(pb.writes.isEmpty)
        XCTAssertEqual(engine.ui.received.first?.clip, .text("live text"))
    }

    func testLiveClipWhileIdleIsWrittenAndRecorded() async {
        engine.onLive(live(4, "hello"))
        XCTAssertEqual(pb.writes.map(\.0), [.text("hello")])
        XCTAssertEqual(host.syncState.remoteApplied?.sourceSeq, 4)
        XCTAssertEqual(host.syncState.localMarkerHandled, Int64(pb.changeCount))
        XCTAssertTrue(core.applied.first?.contains(#""age_ms":0"#) ?? false)
    }

    func testSensitiveLiveClipIsWrittenMarkedAndNotKept() async {
        engine.onLive(live(4, "pw", sensitive: true))
        XCTAssertEqual(pb.writes.first?.1, true)
        XCTAssertTrue(core.applied.isEmpty)
        XCTAssertTrue(engine.ui.received.isEmpty)
        XCTAssertNil(host.syncState.remoteApplied)
    }

    func testChangedMarkerBeforeExecutingRestarts() async {
        pb.copy(.text("phone"))
        var calls = 0
        let pb = self.pb!
        core.decision = {
            calls += 1
            if calls == 1 { MainActor.assumeIsolated { pb.copy(.text("newer")) } }
            return #"{"decision":"send_local"}"#
        }
        await sync()
        XCTAssertEqual(calls, 2)
        XCTAssertEqual(core.broadcasts.map(\.0), [.text("newer")])
        XCTAssertEqual(host.syncState.localMarkerHandled, 2)
    }

    func testGoneRestartsAndFailuresShowTheReason() async {
        var n = 0
        let r = remote(7)
        core.decision = { #"{"decision":"apply_remote","remote":\#(r)}"# }
        core.fetchFn = {
            n += 1
            return n == 1 ? #"{"result":"gone"}"# : #"{"result":"timeout"}"#
        }
        await sync()
        XCTAssertEqual(n, 2)
        XCTAssertEqual(engine.ui.capsule, .unavailable(.cannotProvide))
        XCTAssertTrue(pb.writes.isEmpty)
        core.fetchFn = { #"{"result":"too_large"}"# }
        await sync()
        XCTAssertEqual(engine.ui.capsule, .unavailable(.tooLarge))
    }

    func testAskUserThenSendThePhones() async {
        pb.copy(.text("phone"))
        let r = remote(7)
        core.decision = { #"{"decision":"ask_user","remote":\#(r),"local_sendable":true}"# }
        core.fetch = #"{"result":"ok","payload":{"kind":"text","text":"desk text"}}"#
        await sync()
        XCTAssertEqual(engine.ui.capsule, .choice)
        XCTAssertEqual(engine.ui.choice?.remoteClip, .text("desk text"))
        XCTAssertEqual(host.syncState.localMarkerHandled, 0)
        await engine.chooseLocal()
        XCTAssertEqual(core.broadcasts.map(\.0), [.text("phone")])
        XCTAssertEqual(host.syncState.remoteApplied?.sourceSeq, 7)
        XCTAssertEqual(host.syncState.localMarkerHandled, 1)
    }

    func testAskUserThenUseTheRemote() async {
        pb.copy(.text("phone"))
        let r = remote(7)
        core.decision = { #"{"decision":"ask_user","remote":\#(r),"local_sendable":true}"# }
        core.fetch = #"{"result":"ok","payload":{"kind":"text","text":"desk text"}}"#
        await sync()
        await engine.chooseRemote()
        XCTAssertEqual(pb.writes.map(\.0), [.text("desk text")])
        XCTAssertEqual(host.syncState.remoteApplied?.sourceSeq, 7)
        XCTAssertNil(engine.ui.choice)
    }

    func testBackgroundDropsPendingSensitiveContent() async {
        pb.copy(.text("pw"), sensitive: true)
        core.decision = { #"{"decision":"skip_sensitive"}"# }
        await sync()
        engine.onBackground()
        XCTAssertNil(engine.ui.sensitive)
        XCTAssertEqual(engine.ui.capsule, .idle)
    }

    private func live(_ seq: UInt64, _ text: String, sensitive: Bool = false) -> CoreEvent.ClipReceived {
        CoreEvent.ClipReceived(from: "desk", fromName: "Desk", version: ClipVersion(source: "desk", sourceInstance: "i", sourceSeq: seq),
                               contentHash: "h\(seq)", clip: .text(text), sensitive: sensitive)
    }
}

final class StoreTests: XCTestCase {
    func testStateFileRoundTripAndFields() throws {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("lc-state-\(UUID().uuidString).json")
        defer { try? FileManager.default.removeItem(at: url) }
        let file = StateFile(url: url)
        XCTAssertNil(file.load())
        var s = PhoneState(deviceId: "d", deviceName: "Phone")
        s.groupId = "g"
        s.knownDevices = ["a"]
        s.syncState = SyncState(localMarkerHandled: 4, remoteApplied: ClipVersion(source: "a", sourceSeq: 2), joinedMarker: 3)
        XCTAssertTrue(file.save(s))
        XCTAssertEqual(file.load(), s)
        let text = try String(contentsOf: url, encoding: .utf8)
        for k in ["device_id", "device_name", "group_id", "known_devices", "sync_state", "onboarding_done", "blocked", "joined_marker"] {
            XCTAssertTrue(text.contains("\"\(k)\""), k)
        }
        XCTAssertFalse(text.contains("code"))
    }

    func testSecretDescriptionHidesTheCode() {
        XCTAssertFalse(String(describing: GroupSecret(code: "427315", groupId: "g")).contains("427315"))
    }

    func testWireParsing() {
        XCTAssertEqual(Decision.parse(#"{"decision":"no_peers"}"#), .noPeers)
        XCTAssertNil(Decision.parse(#"{"error":"input"}"#))
        XCTAssertEqual(FetchOutcome.parse(#"{"result":"not_connected"}"#), .unavailable)
        XCTAssertEqual(SendReport.parse(#"{"error":"too_large","bytes":1,"limit":0}"#).error, "too_large")
        XCTAssertEqual(CoreEvent.parse(#"{"type":"discovery_denied"}"#), .discoveryDenied)
        let png = Data([1, 2, 3])
        if case let .ok(.image(d, w, _)) = FetchOutcome.parse(#"{"result":"ok","payload":{"kind":"image","format":"png","width":2,"height":3,"data":"\#(png.base64EncodedString())"}}"#) {
            XCTAssertEqual(d, png)
            XCTAssertEqual(w, 2)
        } else {
            XCTFail("image payload")
        }
    }
}

final class KeychainSecretStoreTests: XCTestCase {
    func testRoundTripAndClear() throws {
        let store = KeychainSecretStore(service: "com.localclip.test.\(UUID().uuidString)")
        defer { store.clear() }
        // A test bundle without a host app has no Keychain access on the iOS
        // simulator (errSecMissingEntitlement); there the real Keychain is
        // checked on a device (manual checklist). macOS hosts run it.
        if store.load() == .unreadable { throw XCTSkip("no Keychain access in this test bundle") }
        XCTAssertEqual(store.load(), .none)
        let s = GroupSecret(code: "427315", groupId: "g1")
        XCTAssertTrue(store.save(s))
        XCTAssertEqual(store.load(), .ok(s))
        store.clear()
        XCTAssertEqual(store.load(), .none)
    }
}
