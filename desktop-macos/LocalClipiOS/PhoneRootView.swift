import SwiftUI
import LocalClipKit

/// Minimal working screen until the designed UI (T9, plan §9): join or
/// create, capsule, two-way card, sensitive Send.
struct PhoneRootView: View {
    @EnvironmentObject var controller: PhoneController
    @EnvironmentObject var engine: SyncEngine
    @State private var code = ""

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(controller.ui.deviceName).font(.title2)
            if let groupCode = controller.ui.groupCode {
                Text("Group code \(groupCode)")
                Button(capsuleText(engine.ui.capsule)) { controller.syncNow() }
                if engine.ui.receiveOnly { Text("Receive only") }
                if let c = engine.ui.choice {
                    Button("Use from \(c.fromName)") { Task { await engine.chooseRemote() } }
                    Button(c.localSendable ? "Send from iPhone" : "Keep the iPhone's") { Task { await engine.chooseLocal() } }
                }
                if engine.ui.sensitive != nil {
                    Button("Send") { Task { await engine.sendSensitive() } }
                }
                Text("Online: \(controller.ui.peers.map(\.name).joined(separator: ", "))")
            } else {
                if controller.ui.secretLost { Text("The saved group can't be read. Join again or create a new group.") }
                TextField("Group code", text: $code).keyboardType(.numberPad)
                Button("Join") { controller.joinGroup(code) }.disabled(code.count != 6)
                Button("New group") { controller.createGroup() }
            }
            Spacer()
        }
        .padding()
    }

    private func capsuleText(_ c: SyncCapsule) -> String {
        switch c {
        case .idle: return "Sync"
        case .synced: return "Synced"
        case .syncing: return "Syncing…"
        case let .sent(n): return "Sent to \(n) devices"
        case let .received(name): return "Received from \(name)"
        case .choice: return "Choose one to keep"
        case .skippedSensitive: return "Sensitive copy skipped"
        case let .unavailable(r):
            switch r {
            case .noPeers: return "No devices online"
            case .notOnWifi, .localNetworkOff: return "Sync unavailable"
            case .sentToNone: return "Sent to 0 devices"
            case .tooLarge: return "Too large to fetch"
            case .cannotProvide: return "Not available right now"
            }
        }
    }
}
