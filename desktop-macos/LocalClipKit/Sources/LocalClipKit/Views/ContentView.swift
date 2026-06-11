import SwiftUI

/// The two-pane layout shared by macOS and iOS. All clipboard / platform work
/// is delegated to `AppState` so this view contains no `NSPasteboard` or
/// `UIPasteboard` calls and compiles on every Apple platform.
public struct ContentView: View {
    @EnvironmentObject var state: AppState
    @State private var editingName = false
    @State private var draftName = ""
    @State private var showJoinSheet = false
    @State private var showInviteSheet = false
    @State private var peerToKick: LocalClipCore.Peer?

    public init() {}

    public var body: some View {
        VStack(spacing: 0) {
            topPane
            Divider()
            bottomPane
        }
        .frame(minWidth: 380, minHeight: 420)
    }

    // MARK: - Top: this device

    private var topPane: some View {
        VStack(alignment: .leading, spacing: 16) {
            HStack {
                Text("This device").font(.caption).foregroundStyle(.secondary)
                Spacer()
            }

            HStack {
                if editingName {
                    TextField("Device name", text: $draftName, onCommit: commitName)
                        .textFieldStyle(.roundedBorder)
                        .frame(maxWidth: 240)
                    Button("Save", action: commitName)
                    Button("Cancel") { editingName = false }
                } else {
                    Text(state.deviceName)
                        .font(.title2.weight(.semibold))
                    Button {
                        draftName = state.deviceName
                        editingName = true
                    } label: {
                        Image(systemName: "pencil")
                    }
                    .buttonStyle(.borderless)
                }
                Spacer()
            }

            VStack(alignment: .leading, spacing: 6) {
                Text("Group code").font(.caption).foregroundStyle(.secondary)
                HStack(spacing: 8) {
                    Text(state.groupCode)
                        .font(.system(.title, design: .monospaced).weight(.bold))
                        .textSelection(.enabled)
                    Button {
                        state.copyTextLocally(state.groupCode)
                    } label: {
                        Image(systemName: "doc.on.doc")
                    }
                    .buttonStyle(.borderless)
                    Spacer()
                    Button("New group") {
                        state.resetGroup()
                    }
                }
                Text("Other devices type this code to join the group.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
        }
        .padding(20)
    }

    // MARK: - Bottom: peers / join

    private var bottomPane: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text("Group members").font(.caption).foregroundStyle(.secondary)
                Spacer()
                Button {
                    showInviteSheet = true
                } label: {
                    Label("Add device", systemImage: "plus.circle")
                }
                Button {
                    showJoinSheet = true
                } label: {
                    Label("Join group", systemImage: "person.crop.circle.badge.plus")
                }
                .buttonStyle(.borderedProminent)
            }

            if state.peers.isEmpty {
                VStack(spacing: 8) {
                    Spacer(minLength: 20)
                    Image(systemName: "wifi.exclamationmark")
                        .font(.largeTitle)
                        .foregroundStyle(.tertiary)
                    Text("No other devices yet")
                        .font(.headline)
                        .foregroundStyle(.secondary)
                    Text("Tap \u{201C}Add device\u{201D} to share this code, or \u{201C}Join group\u{201D} to enter another device's code.")
                        .font(.caption)
                        .foregroundStyle(.tertiary)
                        .multilineTextAlignment(.center)
                    Spacer()
                }
                .frame(maxWidth: .infinity)
            } else {
                List(state.peers) { peer in
                    HStack(spacing: 8) {
                        Circle()
                            .fill(Color.green)
                            .frame(width: 10, height: 10)
                        VStack(alignment: .leading, spacing: 1) {
                            Text(peer.deviceName).font(.body.weight(.medium))
                            Text("online")
                                .font(.caption)
                                .foregroundStyle(.green)
                        }
                        Spacer()
                        Button(role: .destructive) {
                            peerToKick = peer
                        } label: {
                            Image(systemName: "person.fill.xmark")
                        }
                        .buttonStyle(.borderless)
                    }
                    .padding(.vertical, 2)
                }
                .listStyle(.inset)
            }

            if let last = state.lastReceivedClip {
                Divider()
                VStack(alignment: .leading, spacing: 4) {
                    Text("Last received").font(.caption).foregroundStyle(.secondary)
                    Text(last)
                        .font(.callout.monospaced())
                        .lineLimit(3)
                        .truncationMode(.middle)
                        .textSelection(.enabled)
                }
            }
        }
        .padding(20)
        .sheet(isPresented: $showJoinSheet) {
            JoinGroupSheet { code in state.joinGroup(code: code) }
        }
        .sheet(isPresented: $showInviteSheet) {
            InviteSheet(code: state.groupCode)
        }
        .confirmationDialog(
            "Kick \(peerToKick?.deviceName ?? "this device")?",
            isPresented: Binding(get: { peerToKick != nil }, set: { if !$0 { peerToKick = nil } }),
            presenting: peerToKick
        ) { peer in
            Button("Kick \(peer.deviceName)", role: .destructive) {
                state.kick(peer.deviceId)
                peerToKick = nil
            }
            Button("Cancel", role: .cancel) { peerToKick = nil }
        } message: { _ in
            Text("It will stop syncing with this device. You can re-add it later by sharing the code.")
        }
    }

    private func commitName() {
        state.renameDevice(draftName)
        editingName = false
    }
}

struct InviteSheet: View {
    @Environment(\.dismiss) private var dismiss
    @EnvironmentObject var state: AppState
    let code: String
    @State private var copied = false

    var body: some View {
        VStack(spacing: 16) {
            Text("Add a device").font(.title3.weight(.semibold))
            Text("On the other device, open LocalClip, tap \u{201C}Join group\u{201D}, and enter this code:")
                .font(.caption)
                .foregroundStyle(.secondary)
                .multilineTextAlignment(.center)
            Text(code)
                .font(.system(size: 44, weight: .bold, design: .monospaced))
                .tracking(6)
                .textSelection(.enabled)
                .padding(.vertical, 4)
            Button {
                state.copyTextLocally(code)
                copied = true
            } label: {
                Label(copied ? "Copied" : "Copy code", systemImage: copied ? "checkmark" : "doc.on.doc")
            }
            .buttonStyle(.borderedProminent)
            Button("Done") { dismiss() }
                .buttonStyle(.borderless)
        }
        .padding(28)
    }
}

struct JoinGroupSheet: View {
    @Environment(\.dismiss) private var dismiss
    @State private var code = ""
    let onSubmit: (String) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text("Join existing group").font(.title3.weight(.semibold))
            Text("Enter the code shown on another device.")
                .font(.caption)
                .foregroundStyle(.secondary)
            TextField("e.g. 427315", text: $code)
                .textFieldStyle(.roundedBorder)
                .font(.system(.title3, design: .monospaced))
            HStack {
                Spacer()
                Button("Cancel") { dismiss() }
                Button("Join") {
                    onSubmit(code)
                    dismiss()
                }
                .buttonStyle(.borderedProminent)
                .disabled(code.filter(\.isNumber).count != 6)
            }
        }
        .padding(24)
    }
}
