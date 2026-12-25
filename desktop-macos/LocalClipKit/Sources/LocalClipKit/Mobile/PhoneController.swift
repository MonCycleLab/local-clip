import Foundation
import Network

/// What the screens show besides the sync state.
public struct PhoneUI: Equatable, Sendable {
    public struct Peer: Equatable, Sendable, Identifiable {
        public var deviceId: String
        public var name: String
        public var platform: String
        public var id: String { deviceId }

        public init(deviceId: String, name: String, platform: String) {
            self.deviceId = deviceId
            self.name = name
            self.platform = platform
        }
    }

    public var deviceName = ""
    /// Shown on the invite screen only; never logged or stored outside the Keychain.
    public var groupCode: String?
    public var peers: [Peer] = []
    public var onWifi = true
    public var localNetworkOff = false
    /// The stored code couldn't be read: back to joining, never a new code (plan §6.5).
    public var secretLost = false
    public var onboardingDone = false

    public init(deviceName: String = "", groupCode: String? = nil, peers: [Peer] = [], onWifi: Bool = true,
                localNetworkOff: Bool = false, secretLost: Bool = false, onboardingDone: Bool = false) {
        self.deviceName = deviceName
        self.groupCode = groupCode
        self.peers = peers
        self.onWifi = onWifi
        self.localNetworkOff = localNetworkOff
        self.secretLost = secretLost
        self.onboardingDone = onboardingDone
    }
}

/// Plan §5.1 / §6: the node runs only while the app is in the foreground
/// (started on `.active` with `dial_all`, shut down on `.background` inside
/// a background task the app provides); each foreground session syncs once
/// on arrival; tapping the capsule syncs again.
@MainActor
public final class PhoneController: ObservableObject {
    @Published public private(set) var ui = PhoneUI()
    public let engine: SyncEngine

    private let core: CoreAPI
    private let secrets: SecretStore
    private let stateFile: StateFile
    private let pasteboard: PasteboardPort
    private let appVersion: String
    private let hostImpl: Host

    private var state: PhoneState
    private var secret: GroupSecret?
    private var handle: UInt = 0
    private var foreground = false
    private var foregroundAtMs: UInt64 = 0
    private var pollTask: Task<Void, Never>?
    private var nodeTask: Task<Void, Never>?
    private var path: NWPathMonitor?
    private var online: [String: PhoneUI.Peer] = [:]

    public init(core: CoreAPI = NodeCore.shared, secrets: SecretStore = KeychainSecretStore(),
                stateFile: StateFile = .standard(), pasteboard: PasteboardPort, deviceName: String, appVersion: String) {
        self.core = core
        self.secrets = secrets
        self.stateFile = stateFile
        self.pasteboard = pasteboard
        self.appVersion = appVersion
        let loaded = stateFile.load() ?? PhoneState(deviceId: UUID().uuidString.lowercased(), deviceName: deviceName)
        state = loaded
        let host = Host()
        hostImpl = host
        engine = SyncEngine(core: core, pasteboard: pasteboard, host: host)
        host.owner = self
        stateFile.save(state)

        switch secrets.load() {
        case let .ok(s) where s.groupId == state.groupId: secret = s
        case .ok, .unreadable: ui.secretLost = state.groupId != nil
        case .none: ui.secretLost = state.groupId != nil
        }
        ui.deviceName = state.deviceName
        ui.groupCode = secret?.code
        ui.onboardingDone = state.onboardingDone
    }

    // MARK: lifecycle

    public func enterForeground() {
        guard !foreground else { return }
        foreground = true
        foregroundAtMs = Self.now()
        engine.newSession()
        startPathMonitor()
        let deadline = foregroundAtMs + SyncEngine.pullDeadlineMs
        nodeTask = Task {
            await startNode()
            if secret != nil { await engine.sync(deadlineAtMs: deadline) }
        }
    }

    /// `finish` ends the app's background task once the node is down.
    public func enterBackground(finish: @escaping @Sendable () -> Void = {}) {
        guard foreground else { return finish() }
        foreground = false
        engine.onBackground()
        path?.cancel()
        path = nil
        Task {
            await nodeTask?.value
            await stopNode()
            finish()
        }
    }

    /// Capsule tap: sync again.
    public func syncNow() {
        guard secret != nil else { return }
        Task { await engine.sync(deadlineAtMs: Self.now() + SyncEngine.pullDeadlineMs) }
    }

    public func onboardingFinished() {
        state.onboardingDone = true
        ui.onboardingDone = true
        stateFile.save(state)
    }

    // MARK: group

    public func createGroup() { enterGroup(code: core.generateGroupCode()) }

    /// False if `code` isn't 6 digits.
    @discardableResult
    public func joinGroup(_ code: String) -> Bool {
        let digits = code.filter(\.isNumber)
        guard digits.count == 6 else { return false }
        enterGroup(code: digits)
        return true
    }

    private func enterGroup(code: String) {
        let s = GroupSecret(code: code, groupId: UUID().uuidString.lowercased())
        guard secrets.save(s) else { return }
        secret = s
        // M11: remember the marker at joining, without reading the content.
        let joined = Int64(pasteboard.changeCount)
        state.groupId = s.groupId
        state.knownDevices = []
        state.blocked = []
        state.syncState = SyncState(localMarkerHandled: joined, joinedMarker: joined)
        stateFile.save(state)
        engine.reset()
        online = [:]
        ui.groupCode = code
        ui.secretLost = false
        ui.peers = []
        Task {
            await stopNode()
            if foreground { await startNode() }
        }
    }

    /// Settings: new device name; peers see it after the node restarts.
    public func rename(_ name: String) {
        let n = String(name.trimmingCharacters(in: .whitespacesAndNewlines).prefix(64))
        guard !n.isEmpty, n != state.deviceName else { return }
        state.deviceName = n
        ui.deviceName = n
        stateFile.save(state)
        Task {
            await stopNode()
            if foreground { await startNode() }
        }
    }

    /// "Copy code" on the invite card: never sent (marked sensitive, own write).
    public func copyGroupCode() {
        guard let code = secret?.code else { return }
        engine.copyAgain(.text(code), sensitive: true)
    }

    public func block(_ deviceId: String) {
        if !state.blocked.contains(deviceId) { state.blocked.append(deviceId) }
        stateFile.save(state)
        if handle != 0 { core.block(handle, deviceId: deviceId) }
    }

    // MARK: node

    private func startNode() async {
        guard let s = secret, handle == 0, foreground else { return }
        let config: [String: Any] = [
            "device_id": state.deviceId, "name": state.deviceName, "code": s.code, "port": 0,
            "platform": "ios", "app_version": appVersion, "dial_all": true, "blocked": state.blocked,
        ]
        let json = String(decoding: try! JSONSerialization.data(withJSONObject: config), as: UTF8.self)
        let core = self.core
        let h = await Task.detached { core.start(configJSON: json) }.value
        guard h != 0 else { return }
        guard foreground, secret?.groupId == s.groupId else {
            await Task.detached { core.free(h) }.value
            return
        }
        handle = h
        ui.localNetworkOff = false
        pollTask = Task { [weak self] in
            while !Task.isCancelled {
                guard let self, self.handle == h else { return }
                let any = self.pollEvents(h)
                try? await Task.sleep(nanoseconds: any ? 20_000_000 : 150_000_000)
            }
        }
    }

    private func stopNode() async {
        let h = handle
        guard h != 0 else { return }
        handle = 0
        // Calls already on their way to the core finish first (pull and
        // fetch have deadlines, a send waits at most about 2 s).
        while engine.isBusy { try? await Task.sleep(nanoseconds: 50_000_000) }
        pollTask?.cancel()
        pollTask = nil
        online = [:]
        ui.peers = []
        let core = self.core
        await Task.detached { core.free(h) }.value
    }

    private func pollEvents(_ h: UInt) -> Bool {
        var any = false
        while let json = core.pollEvent(h) {
            any = true
            // Event JSON may carry clipboard content: parse, never log it.
            switch CoreEvent.parse(json) {
            case let .peerOnline(id, name, platform)?:
                online[id] = PhoneUI.Peer(deviceId: id, name: name, platform: platform)
                hostImpl.rememberDevices([id])
                ui.peers = online.values.sorted { $0.name < $1.name }
            case let .peerOffline(id)?:
                online[id] = nil
                ui.peers = online.values.sorted { $0.name < $1.name }
            case .discoveryDenied?:
                ui.localNetworkOff = true
            case let .clipReceived(c)?:
                engine.onLive(c)
            case nil:
                break
            }
        }
        return any
    }

    private func startPathMonitor() {
        let m = NWPathMonitor(requiredInterfaceType: .wifi)
        m.pathUpdateHandler = { [weak self] p in
            let ok = p.status == .satisfied
            Task { @MainActor in self?.ui.onWifi = ok }
        }
        m.start(queue: DispatchQueue(label: "localclip.path"))
        path = m
    }

    static func now() -> UInt64 { UInt64(Date().timeIntervalSince1970 * 1000) }

    @MainActor
    private final class Host: SyncHost {
        weak var owner: PhoneController?
        var selfId: String { owner?.state.deviceId ?? "" }
        var handle: UInt { owner?.handle ?? 0 }
        var isForeground: Bool { owner?.foreground ?? false }
        var onWifi: Bool { owner?.ui.onWifi ?? false }
        var discoveryDenied: Bool { owner?.ui.localNetworkOff ?? false }
        var groupId: String? { owner?.state.groupId }
        var knownDevices: [String] { owner?.state.knownDevices ?? [] }
        func rememberDevices(_ ids: [String]) {
            guard let o = owner else { return }
            let add = ids.filter { !o.state.knownDevices.contains($0) }
            guard !add.isEmpty else { return }
            o.state.knownDevices += add
            o.stateFile.save(o.state)
        }
        func peerName(_ id: String) -> String? { owner?.online[id]?.name }
        var syncState: SyncState { owner?.state.syncState ?? SyncState() }
        func saveSyncState(_ s: SyncState) {
            guard let o = owner else { return }
            o.state.syncState = s
            o.stateFile.save(o.state)
        }
        var nowMs: UInt64 { PhoneController.now() }
    }
}
