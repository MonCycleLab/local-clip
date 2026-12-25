import XCTest
@testable import LocalClipKit

/// Plan §10.2 (iOS): the phone's `SyncEngine` over the real core, against a
/// second real node in this process ("desk"). Both run with external
/// discovery and are handed each other's advertisement on loopback, so no
/// test-only library is needed and no network beyond loopback is used.
@MainActor
final class CoreIntegrationTests: XCTestCase {
    final class Node {
        let id: String
        let handle: UInt
        var events: [CoreEvent] = []

        init(id: String, code: String) {
            self.id = id
            handle = NodeCore.shared.start(configJSON:
                #"{"device_id":"\#(id)","name":"\#(id)","code":"\#(code)","port":0,"platform":"ios","app_version":"test","dial_all":true,"discovery":"external"}"#)
        }

        /// Tell `other` where this node is.
        func introduce(to other: Node) {
            let ad = (try? JSONSerialization.jsonObject(with: Data(NodeCore.shared.advertisement(handle).utf8))) as? [String: Any] ?? [:]
            var txt: [String: String] = [:]
            for pair in ad["txt"] as? [[String]] ?? [] where pair.count == 2 { txt[pair[0]] = pair[1] }
            let peer: [String: Any] = ["txt": txt, "addrs": ["127.0.0.1"], "port": ad["port"] as? Int ?? 0]
            let json = String(decoding: try! JSONSerialization.data(withJSONObject: peer), as: UTF8.self)
            XCTAssertTrue(NodeCore.shared.externalPeerFound(other.handle, json: json))
        }

        func drain() {
            while let j = NodeCore.shared.pollEvent(handle) { if let e = CoreEvent.parse(j) { events.append(e) } }
        }

        var clips: [CoreEvent.ClipReceived] {
            drain()
            return events.compactMap { if case let .clipReceived(c) = $0 { return c } else { return nil } }
        }

        func close() { NodeCore.shared.free(handle) }
    }

    var desk: Node!
    var phoneNode: Node!
    var pb: FakePasteboard!
    var host: FakeHost!
    var engine: SyncEngine!

    override func setUp() async throws {
        let code = NodeCore.shared.generateGroupCode()
        desk = Node(id: "desk-a", code: code)
        phoneNode = Node(id: "zz-phone", code: code)
        XCTAssertNotEqual(desk.handle, 0)
        XCTAssertNotEqual(phoneNode.handle, 0)
        desk.introduce(to: phoneNode) // only the phone learns of the desk: it must dial
        pb = FakePasteboard()
        host = FakeHost()
        host.selfId = "zz-phone"
        host.handle = phoneNode.handle
        engine = SyncEngine(core: NodeCore.shared, pasteboard: pb, host: host)
    }

    override func tearDown() async throws {
        phoneNode.close()
        desk.close()
    }

    private func sync() async {
        host.nowMs = UInt64(Date().timeIntervalSince1970 * 1000)
        await engine.sync(deadlineAtMs: host.nowMs + SyncEngine.pullDeadlineMs)
    }

    private func waitFor(_ what: String, timeout: TimeInterval = 8, _ cond: () -> Bool) async {
        let end = Date().addingTimeInterval(timeout)
        while Date() < end {
            if cond() { return }
            try? await Task.sleep(nanoseconds: 50_000_000)
        }
        XCTFail("timed out waiting for \(what)")
    }

    private func waitOnline() async {
        await waitFor("desk online") {
            phoneNode.drain()
            return phoneNode.events.contains { if case .peerOnline(deviceId: "desk-a", _, _) = $0 { return true } else { return false } }
        }
    }

    func testReceivesTheDesksClipThenDoesNotEcho() async {
        NodeCore.shared.setLatestLocal(desk.handle, clip: .text("from desk"))
        await sync()
        XCTAssertEqual(engine.ui.capsule, .received(fromName: "desk-a"))
        XCTAssertEqual(pb.clip, .text("from desk"))
        XCTAssertEqual(host.syncState.remoteApplied?.source, "desk-a")
        await sync()
        if case .synced = engine.ui.capsule {} else { XCTFail("expected synced, got \(engine.ui.capsule)") }
        try? await Task.sleep(nanoseconds: 300_000_000)
        XCTAssertTrue(desk.clips.isEmpty)
    }

    func testSendsAPhoneCopyAndOffersItAsLatest() async {
        await waitOnline()
        pb.copy(.text("from phone"))
        await sync()
        XCTAssertEqual(engine.ui.capsule, .sent(count: 1))
        await waitFor("clip at desk") { desk.clips.contains { $0.clip == .text("from phone") } }
        let h = desk.handle
        let pull = await Task.detached { PullResult.parse(NodeCore.shared.foregroundPull(h, knownJSON: "[]", deadlineMs: 2_000)) }.value
        XCTAssertEqual(pull.candidates.first?.version.source, "zz-phone")
    }

    func testSensitiveCopyIsSkippedUntilSend() async {
        await waitOnline()
        pb.copy(.text("pw"), sensitive: true)
        await sync()
        XCTAssertEqual(engine.ui.capsule, .skippedSensitive)
        await engine.sendSensitive()
        XCTAssertEqual(engine.ui.capsule, .sent(count: 1))
        await waitFor("sensitive clip at desk") { desk.clips.contains { $0.sensitive && $0.clip == .text("pw") } }
    }

    func testContentFromBeforeJoiningIsNotSent() async {
        await waitOnline()
        pb.copy(.text("old"))
        host.syncState = SyncState(localMarkerHandled: 0, joinedMarker: Int64(pb.changeCount))
        await sync()
        if case .synced = engine.ui.capsule {} else { XCTFail("expected synced, got \(engine.ui.capsule)") }
        try? await Task.sleep(nanoseconds: 300_000_000)
        XCTAssertTrue(desk.clips.isEmpty)
    }

    func testBothChangedWithoutAPhoneTimeAsksTheUser() async {
        await waitOnline()
        NodeCore.shared.setLatestLocal(desk.handle, clip: .text("desk"))
        pb.copy(.text("phone"))
        await sync()
        XCTAssertEqual(engine.ui.capsule, .choice)
        XCTAssertEqual(engine.ui.choice?.remoteClip, .text("desk"))
        await engine.chooseRemote()
        XCTAssertEqual(pb.clip, .text("desk"))
    }

    func testReceiveOnlyStillReceives() async {
        await waitOnline()
        pb.copy(.text("unreadable"))
        pb.refuseReads = true
        NodeCore.shared.setLatestLocal(desk.handle, clip: .text("desk"))
        await sync()
        XCTAssertTrue(engine.ui.receiveOnly)
        XCTAssertEqual(engine.ui.capsule, .choice) // rule 9: never overwrite unread phone content silently
        XCTAssertNil(engine.ui.choice?.localClip)
    }

    func testLiveClipWhileIdleIsWritten() async {
        await waitOnline()
        let h = desk.handle
        _ = await Task.detached { NodeCore.shared.broadcast(h, clip: .text("live"), sensitive: false) }.value
        await waitFor("live clip") {
            phoneNode.drain()
            for e in phoneNode.events { if case let .clipReceived(c) = e { engine.onLive(c) } }
            phoneNode.events.removeAll()
            return pb.clip == .text("live")
        }
        XCTAssertEqual(host.syncState.remoteApplied?.source, "desk-a")
    }
}
