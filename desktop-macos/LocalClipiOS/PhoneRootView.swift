import SwiftUI
import UIKit
import LocalClipKit

/// Everything the screens do: `PhoneController` in the app, a recording fake
/// in UI tests.
@MainActor
protocol PhoneActions {
    func syncNow()
    func chooseRemote()
    func chooseLocal()
    func sendSensitive()
    func sendPasted(_ clip: Clip)
    func copyAgain(_ clip: Clip)
    func copyGroupCode()
    func createGroup()
    func joinGroup(_ code: String) -> Bool
    func block(_ deviceId: String)
    func rename(_ name: String)
    func onboardingFinished()
    func openSettings()
}

/// The app's screens over the live controller.
struct PhoneRootView: View {
    @EnvironmentObject var controller: PhoneController
    @EnvironmentObject var engine: SyncEngine

    var body: some View {
        PhoneContent(ui: controller.ui, sync: engine.ui, actions: LiveActions(controller: controller))
    }
}

@MainActor
private struct LiveActions: PhoneActions {
    let controller: PhoneController
    func syncNow() { controller.syncNow() }
    func chooseRemote() { Task { await controller.engine.chooseRemote() } }
    func chooseLocal() { Task { await controller.engine.chooseLocal() } }
    func sendSensitive() { Task { await controller.engine.sendSensitive() } }
    func sendPasted(_ clip: Clip) { Task { await controller.engine.sendPasted(clip) } }
    func copyAgain(_ clip: Clip) { controller.engine.copyAgain(clip) }
    func copyGroupCode() { controller.copyGroupCode() }
    func createGroup() { controller.createGroup() }
    func joinGroup(_ code: String) -> Bool { controller.joinGroup(code) }
    func block(_ deviceId: String) { controller.block(deviceId) }
    func rename(_ name: String) { controller.rename(name) }
    func onboardingFinished() { controller.onboardingFinished() }
    func openSettings() {
        if let url = URL(string: UIApplication.openSettingsURLString) { UIApplication.shared.open(url) }
    }
}

private enum Route: Hashable { case group, settings, join }

/// First launch (local network, join or create), the one-time "Allow paste"
/// page after joining, then the main page with Group and Settings pushed on
/// a native navigation stack.
struct PhoneContent: View {
    let ui: PhoneUI
    let sync: SyncUI
    let actions: PhoneActions
    @State private var introDone = false
    @State private var path: [Route] = []

    var body: some View {
        Group {
            if ui.groupCode == nil {
                NavigationStack(path: $path) {
                    Group {
                        if !introDone && !ui.secretLost && !ui.onboardingDone {
                            LocalNetworkIntro { introDone = true }
                        } else {
                            FirstLaunchPage(ui: ui, actions: actions, onSettings: { path.append(.settings) })
                        }
                    }
                    .navigationDestination(for: Route.self) { destination($0) }
                }
            } else if !ui.onboardingDone {
                AllowPastePage(actions: actions)
            } else {
                NavigationStack(path: $path) {
                    MainPage(ui: ui, sync: sync, actions: actions,
                             onGroup: { path.append(.group) }, onSettings: { path.append(.settings) })
                        .navigationDestination(for: Route.self) { destination($0) }
                }
            }
        }
        .tint(LC.brandPrimary)
    }

    @ViewBuilder private func destination(_ r: Route) -> some View {
        switch r {
        case .group: GroupPage(ui: ui, actions: actions, onJoin: { path.append(.join) }, onNewGroup: { path = [] })
        case .settings: SettingsPage(ui: ui, actions: actions)
        case .join: JoinPage(actions: actions, onJoined: { path = [] })
        }
    }
}

// MARK: - onboarding

private struct LocalNetworkIntro: View {
    let onContinue: () -> Void
    var body: some View {
        VStack(spacing: 0) {
            StepDots(count: 3, current: 0)
            VStack(spacing: 20) {
                ZStack {
                    Circle().fill(LC.bgBrandSubtle.opacity(0.4)).frame(width: 240, height: 240)
                    Circle().fill(LC.bgBrandSubtle).frame(width: 170, height: 170)
                    LogoSymbol(size: 88)
                    floating(.macOS).offset(x: -90, y: -58)
                    floating(.windows).offset(x: 94, y: -40)
                    floating(.android).offset(x: 84, y: 82)
                }
                .frame(width: 260, height: 240)
                Text("Find your devices on Wi‑Fi").lc(.display).multilineTextAlignment(.center)
                Text("LocalClip connects devices on the same network. Nothing goes through the cloud.")
                    .lc(.lead, LC.textSecondary).multilineTextAlignment(.center)
            }
            .padding(.horizontal, 28)
            .frame(maxHeight: .infinity)
            Button("Continue", action: onContinue)
                .buttonStyle(PrimaryButtonStyle())
                .padding(.horizontal, 20).padding(.bottom, 8)
                .accessibilityIdentifier("continue")
        }
        .background(LC.bgCanvas.ignoresSafeArea())
        .toolbar(.hidden, for: .navigationBar)
    }

    private func floating(_ p: Platform) -> some View {
        PlatformAvatar(platform: p, size: 44)
            .overlay(RoundedRectangle(cornerRadius: 44 / 3, style: .continuous).stroke(LC.bgCanvas, lineWidth: 3))
    }
}

private struct FirstLaunchPage: View {
    let ui: PhoneUI
    let actions: PhoneActions
    let onSettings: () -> Void
    var body: some View {
        VStack(spacing: 0) {
            TopBar(onGroup: nil, onSettings: onSettings)
            JoinOrCreate(
                title: "Start a group",
                note: ui.secretLost ? "The saved group can't be read. Join again or start a new group." : nil,
                onCreate: actions.createGroup,
                onCode: actions.joinGroup
            )
        }
        .background(LC.bgCanvas.ignoresSafeArea())
        .toolbar(.hidden, for: .navigationBar)
    }
}

private struct JoinPage: View {
    let actions: PhoneActions
    let onJoined: () -> Void
    var body: some View {
        JoinOrCreate(title: "Join a group", note: nil, onCreate: nil) { code in
            let ok = actions.joinGroup(code)
            if ok { onJoined() }
            return ok
        }
        .background(LC.bgCanvas.ignoresSafeArea())
        .navigationTitle("Join another group")
        .navigationBarTitleDisplayMode(.inline)
    }
}

private struct JoinOrCreate: View {
    let title: String
    let note: String?
    let onCreate: (() -> Void)?
    let onCode: (String) -> Bool
    @State private var code = ""

    var body: some View {
        ScrollView {
            VStack(spacing: 24) {
                Hero()
                Text(title).lc(.display)
                if let note { Text(note).lc(.caption, LC.statusOffline).multilineTextAlignment(.center) }
                if let onCreate {
                    Button(action: onCreate) {
                        Label("New group", systemImage: "plus")
                    }
                    .buttonStyle(PrimaryButtonStyle())
                    .accessibilityIdentifier("new-group")
                    OrDivider(text: "or join with a code")
                }
                CodeInput(code: $code, onComplete: onCode)
                Spacer().frame(height: 40)
            }
            .padding(.horizontal, 24)
            .padding(.vertical, 16)
            .frame(maxWidth: .infinity)
        }
        .scrollBounceBehavior(.basedOnSize)
        .defaultScrollAnchor(.center)
    }
}

private struct AllowPastePage: View {
    let actions: PhoneActions
    var body: some View {
        VStack(spacing: 0) {
            StepDots(count: 3, current: 2)
            VStack(spacing: 20) {
                settingsMock
                Text("Allow paste from other apps").lc(.display).multilineTextAlignment(.center)
                Text("Without it, this iPhone can only receive.").lc(.lead, LC.textSecondary).multilineTextAlignment(.center)
                SystemPasteButton { actions.sendPasted($0) }
            }
            .padding(.horizontal, 28)
            .frame(maxHeight: .infinity)
            VStack(spacing: 8) {
                Button("Open Settings") {
                    actions.openSettings()
                    actions.onboardingFinished()
                }
                .buttonStyle(PrimaryButtonStyle())
                .accessibilityIdentifier("open-settings")
                Button("Not now", action: actions.onboardingFinished)
                    .buttonStyle(GhostButtonStyle(color: LC.textSecondary))
                    .accessibilityIdentifier("not-now")
            }
            .padding(.horizontal, 20).padding(.bottom, 8)
        }
        .background(LC.bgCanvas.ignoresSafeArea())
    }

    /// The Settings option the user should pick, drawn as in the design.
    private var settingsMock: some View {
        VStack(spacing: 0) {
            HStack(spacing: 10) {
                LogoSymbol(size: 28)
                Text("Paste from Other Apps").lc(.bodyStrong)
                Spacer()
            }
            .padding(.horizontal, 16).padding(.top, 14).padding(.bottom, 10)
            option("Ask", selected: false)
            option("Deny", selected: false)
            option("Allow", selected: true)
        }
        .frame(width: 300)
        .background(LC.bgSurface)
        .clipShape(RoundedRectangle(cornerRadius: 20, style: .continuous))
        .shadow(color: LC.rgb(0x0D1A24).opacity(0.08), radius: 12, y: 8)
        .accessibilityHidden(true)
    }

    private func option(_ text: String, selected: Bool) -> some View {
        VStack(spacing: 0) {
            Rectangle().fill(LC.borderDefault).frame(height: 1)
            HStack {
                Text(text).lc(.body, selected ? LC.textBrand : LC.textPrimary)
                Spacer()
                if selected { Image(systemName: "checkmark").font(.system(size: 14, weight: .semibold)).foregroundStyle(LC.textBrand) }
            }
            .padding(.horizontal, 16)
            .frame(height: 45)
            .background(selected ? LC.bgBrandSubtle : .clear)
        }
    }
}

// MARK: - main

private struct TopBar: View {
    let onGroup: (() -> Void)?
    let onSettings: () -> Void
    var body: some View {
        HStack(spacing: 8) {
            LogoSymbol(size: 32)
            Text("LocalClip").lc(.title)
            Spacer()
            if let onGroup {
                Button(action: onGroup) {
                    Image(systemName: "person.2").font(.system(size: 17, weight: .regular))
                        .foregroundStyle(LC.textPrimary)
                        .frame(width: 40, height: 40)
                        .background(LC.bgSubtle, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
                }
                .accessibilityLabel("Group and devices")
                .accessibilityIdentifier("open-group")
            }
            Button(action: onSettings) {
                Image(systemName: "gearshape").font(.system(size: 19, weight: .regular))
                    .foregroundStyle(LC.textSecondary)
                    .frame(width: 40, height: 40)
            }
            .accessibilityLabel("Settings")
            .accessibilityIdentifier("open-settings")
        }
        .padding(.leading, 20).padding(.trailing, 12).padding(.vertical, 8)
    }
}

private struct MainPage: View {
    let ui: PhoneUI
    let sync: SyncUI
    let actions: PhoneActions
    let onGroup: () -> Void
    let onSettings: () -> Void

    var body: some View {
        TimelineView(.periodic(from: .now, by: 30)) { _ in
            let now = Fmt.nowMs()
            VStack(spacing: 0) {
                TopBar(onGroup: onGroup, onSettings: onSettings)
                ScrollView {
                    VStack(alignment: .leading, spacing: 16) {
                        if ui.localNetworkOff {
                            PermissionBanner(text: "Local network access is off", action: "Fix", onAction: actions.openSettings)
                        }
                        if !ui.onWifi {
                            NotOnWifiRow(onSettings: actions.openSettings)
                        } else if !ui.peers.isEmpty {
                            ConnectionPill(platforms: ui.peers.map { Platform($0.platform) })
                        }
                        cards(now: now)
                    }
                    .padding(.horizontal, 16).padding(.top, 4).padding(.bottom, 24)
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
            .safeAreaInset(edge: .bottom) { bottom(now: now) }
        }
        .background(LC.bgCanvas.ignoresSafeArea())
        .toolbar(.hidden, for: .navigationBar)
    }

    @ViewBuilder private func cards(now: UInt64) -> some View {
        let received = sync.received.first
        let sent = sync.sent.first
        if let r = received {
            ActivityCard(title: "Last received", time: Fmt.relative(r.atMs, now: now), preview: Fmt.preview(r.clip),
                         onCopy: { actions.copyAgain(r.clip) }) {
                let platform = ui.peers.first { $0.name == r.device }.map { Platform($0.platform) } ?? .other
                PlatformAvatar(platform: platform, size: 20)
                Text("From \(r.device)").lc(.captionStrong, LC.textSecondary).padding(.leading, 8)
                Spacer(minLength: 0)
                if sent.map({ r.atMs >= $0.atMs }) ?? true { OnClipboardChip() }
            }
            .accessibilityIdentifier("last-received")
        }
        if let s = sent {
            ActivityCard(title: "Last sent", time: Fmt.relative(s.atMs, now: now), preview: Fmt.preview(s.clip)) {
                Image(systemName: "checkmark").font(.system(size: 11, weight: .semibold)).foregroundStyle(LC.textBrand)
                Text("Sent to \(Fmt.devices(s.sentTo))").lc(.captionStrong, LC.textBrand).padding(.leading, 6)
            }
            .accessibilityIdentifier("last-sent")
        }
    }

    private func bottom(now: UInt64) -> some View {
        VStack(spacing: 14) {
            if let c = sync.choice { ConflictCard(options: options(c)) }
            VStack(spacing: 8) {
                if sync.receiveOnly {
                    ReceiveOnlyHint(onAllow: actions.openSettings, onPasted: actions.sendPasted)
                }
                SettlingCapsule(capsule: sync.capsule, stamp: max(sync.received.first?.atMs ?? 0, sync.sent.first?.atMs ?? 0),
                                now: now, onTap: actions.syncNow, onSend: actions.sendSensitive)
            }
        }
        .padding(.horizontal, 16).padding(.bottom, 10)
    }

    private func options(_ c: PendingChoice) -> [ConflictOption] {
        let remote = ui.peers.first { $0.deviceId == c.remote.from }.map { Platform($0.platform) } ?? .other
        return [
            ConflictOption(platform: remote, title: "Use from \(c.fromName)",
                           preview: c.remoteClip.map(Fmt.preview) ?? "…", action: actions.chooseRemote),
            ConflictOption(platform: .iOS, title: c.localSendable ? "Send from iPhone" : "Keep the iPhone's",
                           preview: c.localClip.map(Fmt.preview) ?? "New content on the phone", action: actions.chooseLocal),
        ]
    }
}

/// Sent / Received stay a few seconds, then the capsule shows Synced (design note).
private struct SettlingCapsule: View {
    let capsule: SyncCapsule
    /// Changes with every new received / sent item, so a repeat of the same state settles again.
    let stamp: UInt64
    let now: UInt64
    let onTap: () -> Void
    let onSend: () -> Void
    @State private var settled: SyncCapsule?
    @State private var settledAt: UInt64 = 0

    static let settleSeconds: Double = 3

    var body: some View {
        CapsuleView(look: look, onTap: onTap, onSend: onSend)
            .task(id: TaskKey(capsule: capsule, stamp: stamp)) {
                settled = nil
                switch capsule {
                case .sent, .received:
                    try? await Task.sleep(nanoseconds: UInt64(Self.settleSeconds * 1_000_000_000))
                    guard !Task.isCancelled else { return }
                    settledAt = Fmt.nowMs()
                    settled = capsule
                default:
                    break
                }
            }
    }

    /// A new task for every change, even to an equal value after a round trip.
    private struct TaskKey: Equatable {
        let capsule: SyncCapsule
        let stamp: UInt64
    }

    private var look: CapsuleLook {
        if settled != nil, settled == capsule { return .synced(title: "Synced", trailing: Fmt.relative(settledAt, now: max(now, settledAt))) }
        switch capsule {
        case .idle: return .synced(title: "Tap to sync", trailing: nil)
        case let .synced(at): return .synced(title: "Synced", trailing: Fmt.relative(at, now: max(now, at)))
        case .syncing: return .syncing
        case let .sent(n): return .sent("Sent to \(Fmt.devices(n))")
        case let .received(name): return .received("Received from \(name)")
        case .choice: return .choose
        case .skippedSensitive: return .sensitive
        case let .unavailable(r):
            switch r {
            case .noPeers: return .unavailable("No devices online")
            case .notOnWifi, .localNetworkOff: return .unavailable("Sync unavailable")
            case .sentToNone: return .unavailable("Sent to 0 devices")
            case .tooLarge: return .unavailable("Too large to fetch")
            case .cannotProvide: return .unavailable("Not available right now")
            }
        }
    }
}

// MARK: - group

private struct GroupPage: View {
    let ui: PhoneUI
    let actions: PhoneActions
    let onJoin: () -> Void
    let onNewGroup: () -> Void
    @State private var stopping: PhoneUI.Peer?
    @State private var newGroup = false

    var body: some View {
        let code = ui.groupCode ?? ""
        ScrollView {
            VStack(alignment: .leading, spacing: 20) {
                inviteCard(code)
                VStack(alignment: .leading, spacing: 8) {
                    HStack(spacing: 6) {
                        SectionLabel(text: "Online")
                        SectionLabel(text: "\(ui.peers.count + 1)").opacity(0.6)
                    }
                    .padding(.leading, 4)
                    VStack(spacing: 0) {
                        DeviceRow(platform: .iOS, name: ui.deviceName, thisDevice: true, onMore: nil)
                        ForEach(ui.peers) { p in
                            DeviceRow(platform: Platform(p.platform), name: p.name, thisDevice: false) { stopping = p }
                        }
                    }
                    .padding(.horizontal, 8).padding(.vertical, 6)
                    .background(LC.bgSurface, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
                }
                VStack(spacing: 0) {
                    Button { newGroup = true } label: { Label("Start a new group", systemImage: "plus") }
                        .buttonStyle(GhostButtonStyle())
                    Button(action: onJoin) { Label("Join another group", systemImage: "arrow.right.to.line") }
                        .buttonStyle(GhostButtonStyle())
                        .accessibilityIdentifier("join-another")
                }
            }
            .padding(.horizontal, 16).padding(.top, 8).padding(.bottom, 24)
        }
        .background(LC.bgCanvas.ignoresSafeArea())
        .navigationTitle("Group")
        .navigationBarTitleDisplayMode(.inline)
        .confirmationDialog(
            stopping.map { "Stop syncing with \($0.name)?" } ?? "",
            isPresented: Binding(get: { stopping != nil }, set: { if !$0 { stopping = nil } }),
            titleVisibility: .visible,
            presenting: stopping
        ) { p in
            Button("Stop syncing", role: .destructive) { actions.block(p.deviceId) }
            Button("Cancel", role: .cancel) {}
        } message: { p in
            Text("This device will stop syncing with \(p.name). Other devices in the group are not affected. To remove it from everyone, start a new group.")
        }
        .confirmationDialog("Start a new group?", isPresented: $newGroup, titleVisibility: .visible) {
            Button("Start new group") {
                actions.createGroup()
                onNewGroup()
            }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("This phone leaves the current group and gets a new code. Other devices need the new code to join again.")
        }
    }

    private func inviteCard(_ code: String) -> some View {
        VStack(alignment: .leading, spacing: 16) {
            SectionLabel(text: "Group code", color: LC.textOnInverse).opacity(0.55)
            Text(Fmt.code(code)).lc(.code, LC.textOnInverse).accessibilityIdentifier("group-code")
            Text("Enter this code on another device on the same Wi‑Fi.").lc(.caption, LC.textOnInverse).opacity(0.6)
            HStack(spacing: 10) {
                Button(action: actions.copyGroupCode) {
                    Label("Copy code", systemImage: "doc.on.doc")
                        .lc(.headline)
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, 16)
                        .background(LC.bgSurface, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
                }
                .accessibilityIdentifier("copy-code")
                ShareLink(item: "LocalClip group code: \(Fmt.code(code))") {
                    Image(systemName: "square.and.arrow.up").font(.system(size: 18, weight: .regular))
                        .foregroundStyle(LC.textOnInverse)
                        .frame(width: 52, height: 52)
                        .background(LC.textOnInverse.opacity(0.12), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
                }
                .accessibilityLabel("Share")
            }
        }
        .padding(.horizontal, 20).padding(.top, 20).padding(.bottom, 16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(LC.bgInverse, in: RoundedRectangle(cornerRadius: 24, style: .continuous))
    }
}

private struct DeviceRow: View {
    let platform: Platform
    let name: String
    let thisDevice: Bool
    let onMore: (() -> Void)?

    var body: some View {
        HStack(spacing: 0) {
            HStack(spacing: 12) {
                PlatformAvatar(platform: platform, size: 36)
                VStack(alignment: .leading, spacing: 2) {
                    HStack(spacing: 6) {
                        Text(name).lc(.bodyStrong).lineLimit(1)
                        if thisDevice {
                            Text("This device").lc(.captionStrong, LC.textBrand)
                                .padding(.horizontal, 6).padding(.vertical, 2)
                                .background(LC.bgBrandSubtle, in: RoundedRectangle(cornerRadius: 6, style: .continuous))
                        }
                    }
                    Text(platform.label).lc(.caption, LC.textSecondary)
                }
                Spacer(minLength: 0)
            }
            .padding(8)
            if let onMore {
                Button(action: onMore) {
                    Image(systemName: "ellipsis").font(.system(size: 17, weight: .semibold))
                        .foregroundStyle(LC.textPrimary)
                        .frame(width: 40, height: 40)
                }
                .accessibilityLabel("More, \(name)")
            } else {
                Color.clear.frame(width: 40, height: 40)
            }
        }
    }
}

// MARK: - settings

private struct SettingsPage: View {
    let ui: PhoneUI
    let actions: PhoneActions
    @State private var renaming = false
    @State private var name = ""

    var body: some View {
        List {
            Section {
                Button {
                    name = ui.deviceName
                    renaming = true
                } label: {
                    row("Device name", value: ui.deviceName, chevron: true)
                }
                .accessibilityIdentifier("device-name")
                Button(action: actions.openSettings) {
                    row("Paste from other apps", value: nil, chevron: true)
                }
            } header: { SectionLabel(text: "This device") }
            Section {
                row("Version", value: Self.version, chevron: false)
                Link(destination: URL(string: "https://github.com/MonCycleLab/local-clip")!) {
                    row("Source code on GitHub", value: nil, chevron: true)
                }
            } header: { SectionLabel(text: "About") }
        }
        .listStyle(.insetGrouped)
        .scrollContentBackground(.hidden)
        .background(LC.bgCanvas.ignoresSafeArea())
        .navigationTitle("Settings")
        .navigationBarTitleDisplayMode(.inline)
        .alert("Device name", isPresented: $renaming) {
            TextField("Device name", text: $name)
            Button("Save") { actions.rename(name) }
            Button("Cancel", role: .cancel) {}
        }
    }

    private func row(_ label: String, value: String?, chevron: Bool) -> some View {
        HStack(spacing: 12) {
            Text(label).lc(.body)
            Spacer()
            if let value { Text(value).lc(.body, LC.textSecondary).lineLimit(1) }
            if chevron { Image(systemName: "chevron.right").font(.system(size: 13, weight: .semibold)).foregroundStyle(LC.textTertiary) }
        }
        .frame(minHeight: 32)
        .contentShape(Rectangle())
    }

    static var version: String {
        Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? ""
    }
}
