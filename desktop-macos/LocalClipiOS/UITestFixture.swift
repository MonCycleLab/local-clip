#if DEBUG
import SwiftUI
import LocalClipKit

/// UI tests only (debug builds): `-uiTestScenario <name>` shows the screens
/// over fixed state and records the actions, with no node and no pasteboard
/// (plan §10.2). Not compiled into release builds.
enum UITestFixture {
    static var scenario: String? {
        let args = ProcessInfo.processInfo.arguments
        guard let i = args.firstIndex(of: "-uiTestScenario"), i + 1 < args.count else { return nil }
        return args[i + 1]
    }
}

@MainActor
final class FixtureModel: ObservableObject, PhoneActions {
    @Published var ui: PhoneUI
    @Published var sync: SyncUI
    @Published var log: [String] = []

    static let capsules: [SyncCapsule] = [
        .idle, .syncing, .sent(count: 1), .unavailable(.noPeers), .unavailable(.notOnWifi),
        .unavailable(.localNetworkOff), .unavailable(.sentToNone), .unavailable(.tooLarge), .unavailable(.cannotProvide),
    ]

    init(_ scenario: String) {
        let now = UInt64(Date().timeIntervalSince1970 * 1000)
        let peers = [
            PhoneUI.Peer(deviceId: "mac-1", name: "MacBook Pro", platform: "macos"),
            PhoneUI.Peer(deviceId: "win-1", name: "Studio PC", platform: "windows"),
        ]
        let grouped = PhoneUI(deviceName: "Test iPhone", groupCode: "427315", peers: peers, onboardingDone: true)
        ui = grouped
        sync = SyncUI(capsule: .synced(atMs: now))
        switch scenario {
        case "first":
            ui = PhoneUI(deviceName: "Test iPhone")
        case "lost":
            ui = PhoneUI(deviceName: "Test iPhone", secretLost: true)
        case "onboarding":
            ui = PhoneUI(deviceName: "Test iPhone", groupCode: "427315")
        case "cards":
            sync = SyncUI(capsule: .synced(atMs: now),
                          received: [RecentItem(clip: .text("Meeting moved to 3:30"), device: "Studio PC", atMs: now)],
                          sent: [RecentItem(clip: .text("Ship on Friday"), device: "", atMs: now - 120_000, sentTo: 2)])
        case "received":
            sync = SyncUI(capsule: .received(fromName: "Studio PC"),
                          received: [RecentItem(clip: .text("hello"), device: "Studio PC", atMs: now)])
        case "choice":
            let rc = RemoteCandidate(from: "mac-1", version: ClipVersion(source: "mac-1", sourceSeq: 7), contentHash: "h")
            sync = SyncUI(capsule: .choice, choice: PendingChoice(remote: rc, fromName: "MacBook Pro", remoteClip: .text("from the mac"),
                                                                 localClip: nil, localSendable: false, marker: 1))
        case "sensitive":
            sync = SyncUI(capsule: .skippedSensitive, sensitive: PendingSensitive(clip: .text("secret"), marker: 1))
        case "offline":
            ui.onWifi = false
            ui.localNetworkOff = true
            sync = SyncUI(capsule: .unavailable(.localNetworkOff))
        case "receiveOnly":
            sync = SyncUI(capsule: .synced(atMs: now), receiveOnly: true)
        default:
            // "capsule-<n>": the main screen with capsule state n.
            if scenario.hasPrefix("capsule-"), let n = Int(scenario.dropFirst(8)), Self.capsules.indices.contains(n) {
                sync = SyncUI(capsule: Self.capsules[n])
            }
        }
    }

    func syncNow() { log.append("sync") }
    func chooseRemote() { log.append("remote") }
    func chooseLocal() { log.append("local") }
    func sendSensitive() { log.append("sendSensitive") }
    func sendPasted(_ clip: Clip) { log.append("pasted") }
    func copyAgain(_ clip: Clip) { log.append("copy") }
    func copyGroupCode() { log.append("copyCode") }
    func createGroup() {
        log.append("create")
        ui.groupCode = "111222"
    }
    func joinGroup(_ code: String) -> Bool {
        log.append("join")  // the code shows on the group page; never logged
        ui.groupCode = code
        return true
    }
    func block(_ deviceId: String) { log.append("block:\(deviceId)") }
    func rename(_ name: String) {
        log.append("rename:\(name)")
        ui.deviceName = name
    }
    func onboardingFinished() {
        log.append("onboarded")
        ui.onboardingDone = true
    }
    func openSettings() { log.append("settings") }
}

struct FixtureRoot: View {
    @StateObject var model: FixtureModel

    var body: some View {
        PhoneContent(ui: model.ui, sync: model.sync, actions: model)
            .overlay(alignment: .top) {
                // Read by the UI tests; nearly invisible.
                Text(model.log.joined(separator: ",")).font(.system(size: 6))
                    .accessibilityIdentifier("action-log")
                    .opacity(0.02)
                    .padding(.top, 4)
            }
    }
}
#endif
