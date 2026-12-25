import Foundation

/// SyncCapsule states (plan §5.6).
public enum SyncCapsule: Equatable, Sendable {
    /// Before the first sync of this foreground session.
    case idle
    case synced(atMs: UInt64)
    case syncing
    case sent(count: Int)
    case received(fromName: String)
    case choice
    case skippedSensitive
    case unavailable(Reason)

    public enum Reason: Equatable, Sendable {
        case noPeers, notOnWifi, localNetworkOff, sentToNone, tooLarge, cannotProvide
    }
}

/// The two-way card of an `AskUser` decision.
public struct PendingChoice: Equatable, Sendable {
    public var remote: RemoteCandidate
    public var fromName: String
    /// `nil` when the preview fetch failed; fetched again on choosing it.
    public var remoteClip: Clip?
    /// `nil` when the phone's content couldn't be read ("New content on the phone").
    public var localClip: Clip?
    public var localSendable: Bool
    public var marker: Int64

    public init(remote: RemoteCandidate, fromName: String, remoteClip: Clip?, localClip: Clip?, localSendable: Bool, marker: Int64) {
        self.remote = remote
        self.fromName = fromName
        self.remoteClip = remoteClip
        self.localClip = localClip
        self.localSendable = localSendable
        self.marker = marker
    }
}

/// Sensitive local content waiting for the Send button (memory only).
public struct PendingSensitive: Equatable, Sendable {
    public var clip: Clip
    public var marker: Int64

    public init(clip: Clip, marker: Int64) {
        self.clip = clip
        self.marker = marker
    }
}

/// "Last received / last sent" cards; memory only (plan §5.6).
public struct RecentItem: Equatable, Sendable {
    public var clip: Clip
    public var device: String
    public var atMs: UInt64
    public var sentTo: Int = 0

    public init(clip: Clip, device: String, atMs: UInt64, sentTo: Int = 0) {
        self.clip = clip
        self.device = device
        self.atMs = atMs
        self.sentTo = sentTo
    }
}

public struct SyncUI: Equatable, Sendable {
    public var capsule: SyncCapsule = .idle
    public var choice: PendingChoice?
    public var sensitive: PendingSensitive?
    public var received: [RecentItem] = []
    public var sent: [RecentItem] = []
    /// Reading was refused this session (plan §6.3): receive only.
    public var receiveOnly = false

    public init(capsule: SyncCapsule = .idle, choice: PendingChoice? = nil, sensitive: PendingSensitive? = nil,
                received: [RecentItem] = [], sent: [RecentItem] = [], receiveOnly: Bool = false) {
        self.capsule = capsule
        self.choice = choice
        self.sensitive = sensitive
        self.received = received
        self.sent = sent
        self.receiveOnly = receiveOnly
    }
}

/// What the engine needs from the app around it.
@MainActor
public protocol SyncHost: AnyObject {
    var selfId: String { get }
    /// Running node handle, 0 when there is none.
    var handle: UInt { get }
    var isForeground: Bool { get }
    var onWifi: Bool { get }
    var discoveryDenied: Bool { get }
    var groupId: String? { get }
    var knownDevices: [String] { get }
    func rememberDevices(_ ids: [String])
    func peerName(_ id: String) -> String?
    var syncState: SyncState { get }
    func saveSyncState(_ s: SyncState)
    var nowMs: UInt64 { get }
}

/// The foreground sync of plan §5.2–§5.5, as on Android (SyncEngine.kt): one
/// round decides one write; live clips arriving meanwhile are buffered as
/// candidates (§5.3); only what was actually done is recorded.
///
/// Own-source filter: candidates whose `source` is this phone are dropped
/// before `decide` — the phone can't learn the `source_seq` of its own sends,
/// so `remote_applied` can't cover them, and they are never news to it.
@MainActor
public final class SyncEngine: ObservableObject {
    public static let pullDeadlineMs: UInt64 = 2_500
    static let maxRounds = 3
    static let minPullMs: UInt64 = 300
    static let fetchTimeoutMs: UInt32 = 5_000
    static let recentMax = 5

    @Published public private(set) var ui = SyncUI()

    private let core: CoreAPI
    private let pasteboard: PasteboardPort
    private unowned let host: SyncHost

    private var busy = false
    /// A sync or a user action is using the node (the node must not be freed).
    public var isBusy: Bool { busy }
    private var syncing = false
    private var buffer: [Live] = []
    /// Live clips that arrived during a non-sync operation; applied after it.
    private var deferred: [CoreEvent.ClipReceived] = []

    private struct Live {
        let ev: CoreEvent.ClipReceived
        let atMs: UInt64
        var candidate: RemoteCandidate { RemoteCandidate(from: ev.from, version: ev.version, contentHash: ev.contentHash, copiedAtMs: atMs) }
    }

    private struct LocalSeen {
        let state: LocalState
        let marker: Int64
        let clip: Clip?
    }

    private enum Step { case done, again }

    public init(core: CoreAPI, pasteboard: PasteboardPort, host: SyncHost) {
        self.core = core
        self.pasteboard = pasteboard
        self.host = host
    }

    /// One foreground sync. `deadlineAtMs`: the pull deadline (2.5 s after
    /// returning to the foreground). Ignored while something is running.
    public func sync(deadlineAtMs: UInt64) async {
        guard !busy else { return }
        busy = true
        syncing = true
        set(.syncing)
        defer {
            syncing = false
            let left = buffer
            buffer = []
            // Not chosen this round: listed, not written (§5.3).
            for l in left where !l.ev.sensitive { addReceived(l.ev.clip, from: l.ev.fromName, at: l.atMs) }
            finishOperation()
        }
        for _ in 0..<Self.maxRounds {
            if await round(deadlineAtMs: deadlineAtMs) == .done { return }
        }
        set(.idle) // kept changing under us; the next tap tries again
    }

    private func round(deadlineAtMs: UInt64) async -> Step {
        if !host.onWifi { return unavailable(.notOnWifi) }
        if host.discoveryDenied { return unavailable(.localNetworkOff) }
        let h = host.handle
        if h == 0 { return unavailable(.noPeers) }

        let now = host.nowMs
        let remaining = deadlineAtMs > now ? max(deadlineAtMs - now, Self.minPullMs) : Self.minPullMs
        let known = stringListJSON(host.knownDevices)
        let core = self.core
        let pull = await Task.detached { PullResult.parse(core.foregroundPull(h, knownJSON: known, deadlineMs: UInt32(remaining))) }.value
        host.rememberDevices(pull.online)

        if !host.isForeground { return abandon() }
        let group = host.groupId
        let local = seeLocal(host.syncState)
        let state = host.syncState

        let live = buffer
        let remote = pull.candidates.filter { $0.version.source != host.selfId }
            .map { RemoteCandidate(from: $0.from, version: $0.version, contentHash: $0.contentHash, copiedAtMs: $0.copiedAtMs) }
        let liveCands = live.filter { !$0.ev.sensitive && $0.ev.version.source != host.selfId }.map(\.candidate)
        var names: [String: String] = [:]
        for c in pull.candidates { names[c.from] = c.fromName }
        for l in live { names[l.ev.from] = l.ev.fromName }

        let input = decideInputJSON(state: state, local: local.state, remote: remote, live: liveCands,
                                    onlinePeers: pull.online.count, nowMs: host.nowMs)
        guard let decision = Decision.parse(core.decide(input)) else { return unavailable(.cannotProvide) }

        if !stillSame(group: group, marker: local.marker) { return .again }
        return await execute(decision, state: state, local: local, live: live, names: names)
    }

    private func seeLocal(_ state: SyncState) -> LocalSeen {
        let marker = Int64(pasteboard.changeCount)
        if marker == state.localMarkerHandled { return LocalSeen(state: .unchanged, marker: marker, clip: nil) }
        switch pasteboard.readLocal() {
        case .unsupported: return LocalSeen(state: .unsupported(marker: marker), marker: marker, clip: nil)
        case .refused:
            ui.receiveOnly = true
            return LocalSeen(state: .unreadable(marker: marker), marker: marker, clip: nil)
        case let .content(clip, sensitivity):
            return LocalSeen(state: .changed(marker: marker, hash: clip.contentHash, sensitivity: sensitivity), marker: marker, clip: clip)
        }
    }

    private func execute(_ d: Decision, state: SyncState, local: LocalSeen, live: [Live], names: [String: String]) async -> Step {
        let handled = local.state == .unchanged ? state.localMarkerHandled : local.marker
        switch d {
        case let .upToDate(adopt):
            var s = state
            s.localMarkerHandled = handled
            if let adopt { s.remoteApplied = adopt }
            host.saveSyncState(s)
            set(.synced(atMs: host.nowMs))
            return .done
        case .noPeers:
            return unavailable(.noPeers)
        case .skipSensitive:
            guard let clip = local.clip else { return .again }
            var s = state
            s.localMarkerHandled = handled
            host.saveSyncState(s)
            ui.sensitive = PendingSensitive(clip: clip, marker: local.marker)
            set(.skippedSensitive)
            return .done
        case .sendLocal:
            guard let clip = local.clip else { return .again }
            return await send(clip, state: state, marker: local.marker, adopt: nil)
        case let .applyRemote(rc):
            let clip: Clip
            switch await content(of: rc, live: live) {
            case let .clip(c): clip = c
            case .gone: return .again
            case let .failed(r): return unavailable(r)
            }
            if !stillSame(group: host.groupId, marker: local.marker) { return .again }
            return apply(rc, clip: clip, fromName: name(of: rc.from, names), state: state)
        case let .askUser(rc, localSendable):
            var preview: Clip?
            switch await content(of: rc, live: live) {
            case let .clip(c): preview = c
            case .gone: return .again
            case .failed: preview = nil
            }
            ui.choice = PendingChoice(remote: rc, fromName: name(of: rc.from, names), remoteClip: preview,
                                      localClip: local.clip, localSendable: localSendable, marker: local.marker)
            set(.choice)
            return .done
        }
    }

    /// The user picked the remote clip on the two-way card.
    public func chooseRemote() async {
        guard !busy, let c = ui.choice else { return }
        busy = true
        defer { finishOperation() }
        ui.choice = nil
        guard stillSame(group: host.groupId, marker: c.marker) else { return set(.idle) }
        var clip = c.remoteClip
        if clip == nil {
            switch await fetch(c.remote) {
            case let .clip(x): clip = x
            case .gone: return set(.unavailable(.cannotProvide))
            case let .failed(r): return set(.unavailable(r))
            }
        }
        _ = apply(c.remote, clip: clip!, fromName: c.fromName, state: host.syncState)
    }

    /// The user picked the phone's clip: send it if sendable, else keep it.
    public func chooseLocal() async {
        guard !busy, let c = ui.choice else { return }
        busy = true
        defer { finishOperation() }
        ui.choice = nil
        guard stillSame(group: host.groupId, marker: c.marker) else { return set(.idle) }
        let state = host.syncState
        if c.localSendable, let clip = c.localClip {
            _ = await send(clip, state: state, marker: c.marker, adopt: c.remote.version)
        } else {
            var s = state
            s.localMarkerHandled = c.marker
            s.remoteApplied = c.remote.version
            host.saveSyncState(s)
            set(.synced(atMs: host.nowMs))
        }
    }

    /// Send button for skipped sensitive content (§5.5).
    public func sendSensitive() async {
        guard !busy, let p = ui.sensitive else { return }
        busy = true
        defer { finishOperation() }
        ui.sensitive = nil
        let h = host.handle
        guard h != 0, stillSame(group: host.groupId, marker: p.marker) else { return set(.idle) }
        let core = self.core
        let r = await Task.detached { SendReport.parse(core.broadcast(h, clip: p.clip, sensitive: true)) }.value
        set(r.written >= 1 ? .sent(count: r.written) : .unavailable(.sentToNone))
    }

    /// Content the system paste control handed over (plan §6.3): sent once,
    /// like a sendable local copy, even when reading is refused.
    public func sendPasted(_ clip: Clip) async {
        guard !busy else { return }
        busy = true
        defer { finishOperation() }
        _ = await send(clip, state: host.syncState, marker: Int64(pasteboard.changeCount), adopt: nil)
    }

    /// Copy button on a recent card or the invite card: write `clip` again as
    /// the app's own write, so the next sync doesn't take it for a new local
    /// copy and send it (the group code goes in marked sensitive).
    public func copyAgain(_ clip: Clip, sensitive: Bool = false) {
        guard !busy else { return }
        let marker = Int64(pasteboard.write(clip, sensitive: sensitive))
        var s = host.syncState
        s.localMarkerHandled = marker
        host.saveSyncState(s)
    }

    /// A live `ClipUpdate`: buffered during a sync, else written now (§5.1).
    public func onLive(_ ev: CoreEvent.ClipReceived) {
        if syncing {
            buffer.append(Live(ev: ev, atMs: host.nowMs))
            return
        }
        if busy {
            deferred.append(ev)
            return
        }
        applyLive(ev)
    }

    private func applyLive(_ ev: CoreEvent.ClipReceived) {
        let marker = Int64(pasteboard.write(ev.clip, sensitive: ev.sensitive))
        var s = host.syncState
        s.localMarkerHandled = marker
        if ev.sensitive {
            host.saveSyncState(s)
            return
        }
        let h = host.handle
        if h != 0 { core.setLatestApplied(h, metaJSON: appliedMetaJSON(ev.version, ageMs: 0)) }
        s.remoteApplied = ev.version
        host.saveSyncState(s)
        addReceived(ev.clip, from: ev.fromName, at: host.nowMs)
        set(.received(fromName: ev.fromName))
    }

    /// Leaving the foreground: drop what lives in memory only (§5.5).
    public func onBackground() {
        buffer = []
        deferred = []
        ui.choice = nil
        ui.sensitive = nil
        ui.capsule = .idle
    }

    /// New or joined group: nothing pending carries over.
    public func reset() {
        onBackground()
        ui = SyncUI()
    }

    /// Next foreground session: judge receive-only again (plan §5.6).
    public func newSession() {
        ui.receiveOnly = false
    }

    // MARK: - steps

    private func send(_ clip: Clip, state: SyncState, marker: Int64, adopt: ClipVersion?) async -> Step {
        let h = host.handle
        if h == 0 { return unavailable(.noPeers) }
        let core = self.core
        let r = await Task.detached { SendReport.parse(core.broadcast(h, clip: clip, sensitive: false)) }.value
        if r.error == "too_large" {
            var s = state
            s.localMarkerHandled = marker
            host.saveSyncState(s)
            return unavailable(.tooLarge)
        }
        if r.error == nil { core.setLatestLocal(h, clip: clip) }
        if r.written < 1 { return unavailable(.sentToNone) }
        var s = state
        s.localMarkerHandled = marker
        if let adopt { s.remoteApplied = adopt }
        host.saveSyncState(s)
        ui.sent = Array(([RecentItem(clip: clip, device: "", atMs: host.nowMs, sentTo: r.written)] + ui.sent).prefix(Self.recentMax))
        set(.sent(count: r.written))
        return .done
    }

    private func apply(_ rc: RemoteCandidate, clip: Clip, fromName: String, state: SyncState) -> Step {
        let marker = Int64(pasteboard.write(clip, sensitive: false))
        let h = host.handle
        let now = host.nowMs
        let age = rc.copiedAtMs.map { now > $0 ? now - $0 : 0 } ?? 0
        if h != 0 { core.setLatestApplied(h, metaJSON: appliedMetaJSON(rc.version, ageMs: age)) }
        var s = state
        s.localMarkerHandled = marker
        s.remoteApplied = rc.version
        host.saveSyncState(s)
        addReceived(clip, from: fromName, at: now)
        set(.received(fromName: fromName))
        return .done
    }

    private enum Got { case clip(Clip), gone, failed(SyncCapsule.Reason) }

    private func content(of rc: RemoteCandidate, live: [Live]) async -> Got {
        if let l = live.first(where: { $0.ev.version == rc.version }) { return .clip(l.ev.clip) }
        return await fetch(rc)
    }

    private func fetch(_ rc: RemoteCandidate) async -> Got {
        let h = host.handle
        if h == 0 { return .failed(.cannotProvide) }
        let core = self.core
        let timeout = Self.fetchTimeoutMs
        let r = await Task.detached {
            FetchOutcome.parse(core.fetchLatest(h, from: rc.from, source: rc.version.source,
                                                sourceSeq: rc.version.sourceSeq, timeoutMs: timeout))
        }.value
        switch r {
        case let .ok(c): return .clip(c)
        case .gone: return .gone
        case .tooLarge: return .failed(.tooLarge)
        case .unavailable: return .failed(.cannotProvide)
        }
    }

    /// Step 6: still in the foreground, same group, same local marker.
    private func stillSame(group: String?, marker: Int64) -> Bool {
        host.isForeground && group != nil && host.groupId == group && Int64(pasteboard.changeCount) == marker
    }

    private func finishOperation() {
        busy = false
        let pending = deferred
        deferred = []
        pending.forEach(applyLive)
    }

    private func name(of id: String, _ names: [String: String]) -> String {
        if let n = names[id], !n.isEmpty { return n }
        return host.peerName(id) ?? id
    }

    private func addReceived(_ clip: Clip, from: String, at: UInt64) {
        ui.received = Array(([RecentItem(clip: clip, device: from, atMs: at)] + ui.received).prefix(Self.recentMax))
    }

    private func set(_ c: SyncCapsule) { ui.capsule = c }

    private func unavailable(_ r: SyncCapsule.Reason) -> Step {
        set(.unavailable(r))
        return .done
    }

    private func abandon() -> Step {
        set(.idle)
        return .done
    }
}
