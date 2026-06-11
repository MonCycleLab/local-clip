import Foundation
import SwiftUI

/// Single source of truth for both macOS and iOS apps.
///
/// Platform-specific bits — the system clipboard and the device's default
/// name — are injected at construction so this type compiles cleanly on every
/// Apple platform without `#if os(macOS)` clutter.
@MainActor
public final class AppState: ObservableObject {
    @Published public var deviceName: String
    @Published public var groupCode: String
    /// Currently-connected peers, sorted by name. The list shows only devices
    /// that are presently online — offline entries are removed immediately so
    /// the member list stays consistent across all four platforms.
    @Published public var peers: [LocalClipCore.Peer] = []
    @Published public var lastReceivedClip: String?

    public let deviceId: String

    private var core: LocalClipCore?
    private var eventTimer: Timer?
    private let clipboard: ClipboardProvider

    private var onlinePeers: [String: LocalClipCore.Peer] = [:]
    /// Kicked device IDs (persisted, re-applied to the core on start).
    private var blocked: Set<String> = []

    // Persistence destinations — injected so iOS can use an App Group suite
    // / access group to share with the Share Extension.
    private let defaults: UserDefaults
    private let keychainAccessGroup: String?

    private enum Keys {
        static let deviceId = "localclip.deviceId"
        static let deviceName = "localclip.deviceName"
        static let groupCodeLegacy = "localclip.groupCode" // legacy plaintext; migrated to Keychain
        static let blocked = "localclip.blocked"
        static let port = "localclip.port"
    }

    /// - Parameters:
    ///   - clipboard: platform-specific pasteboard implementation
    ///   - defaultDeviceName: shown on first launch; macOS uses
    ///     `Host.current().localizedName`, iOS uses `UIDevice.current.name`
    ///   - sharedDefaults: pass an App Group `UserDefaults(suiteName:)` on iOS;
    ///     `.standard` on macOS
    ///   - keychainAccessGroup: App Group identifier on iOS (e.g.
    ///     `"group.com.localclip.shared"`); `nil` on macOS
    public init(
        clipboard: ClipboardProvider,
        defaultDeviceName: String,
        sharedDefaults: UserDefaults = .standard,
        keychainAccessGroup: String? = nil
    ) {
        self.clipboard = clipboard
        self.defaults = sharedDefaults
        self.keychainAccessGroup = keychainAccessGroup

        let did = sharedDefaults.string(forKey: Keys.deviceId) ?? {
            let new = String(UUID().uuidString.prefix(12).lowercased())
            sharedDefaults.set(new, forKey: Keys.deviceId)
            return new
        }()
        self.deviceId = did
        self.deviceName = sharedDefaults.string(forKey: Keys.deviceName) ?? defaultDeviceName

        // Group code: prefer the Keychain. Migrate a legacy 6-digit
        // UserDefaults value once, then scrub the plaintext copy.
        var code = Keychain.loadGroupCode(accessGroup: keychainAccessGroup)?.filter(\.isNumber)
        if code == nil || code!.count != 6 {
            let legacy = sharedDefaults.string(forKey: Keys.groupCodeLegacy)?.filter(\.isNumber)
            if let legacy, legacy.count == 6 {
                code = legacy
            } else {
                code = LocalClipCore.generateGroupCode()
            }
            Keychain.saveGroupCode(code!, accessGroup: keychainAccessGroup)
            sharedDefaults.removeObject(forKey: Keys.groupCodeLegacy)
        }
        self.groupCode = code!

        self.blocked = Set(sharedDefaults.stringArray(forKey: Keys.blocked) ?? [])

        LocalClipCore.initLogging()
        FileHandle.standardError.write(Data(
            "[localclip] device=\(deviceName) id=\(deviceId) code=\(groupCode)\n".utf8
        ))
        rebuildPeers()
        startNode()
    }

    // MARK: - Group / device management

    public func renameDevice(_ newName: String) {
        let trimmed = newName.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, trimmed != deviceName else { return }
        deviceName = trimmed
        defaults.set(trimmed, forKey: Keys.deviceName)
        restartNode()
    }

    /// Switch to a different group by joining via a peer's code.
    public func joinGroup(code: String) {
        let normalized = code.filter(\.isNumber)
        guard normalized.count == 6, normalized != groupCode else { return }
        switchToGroup(normalized)
    }

    /// Generate a fresh group code (effectively leaving the current group).
    public func resetGroup() {
        switchToGroup(LocalClipCore.generateGroupCode())
    }

    private func switchToGroup(_ newCode: String) {
        groupCode = newCode
        Keychain.saveGroupCode(newCode, accessGroup: keychainAccessGroup)
        onlinePeers.removeAll()
        rebuildPeers()
        restartNode()
    }

    /// Kick a device: stop syncing with it; persist across restarts.
    public func kick(_ deviceId: String) {
        blocked.insert(deviceId)
        defaults.set(Array(blocked), forKey: Keys.blocked)
        core?.blockDevice(deviceId)
        onlinePeers.removeValue(forKey: deviceId)
        rebuildPeers()
    }

    /// Put an arbitrary string on the local system clipboard without
    /// broadcasting it (uses the provider's suppress-next-change watermark).
    /// Used by the "Copy code" buttons so the user can paste it into a
    /// message/email to share with someone joining the group.
    public func copyTextLocally(_ text: String) {
        clipboard.writeText(text)
    }

    /// Drain anything the iOS Share Extension queued up while the main app
    /// was backgrounded / not running, and broadcast each entry to peers.
    /// macOS doesn't have a Share Extension so this is a no-op there; the
    /// SharedQueue implementation degrades gracefully if no App Group is
    /// configured.
    public func drainSharedQueue() {
        for entry in SharedQueue.drain() {
            switch entry {
            case .text(let text):
                core?.broadcastText(text)
            case .image(let png):
                // We don't know the original dimensions here, but the receiver
                // doesn't actually need them — `width`/`height` in the
                // ClipUpdate are informational. Pass 0/0 and let the receiver
                // decode the PNG itself when writing it to the clipboard.
                core?.broadcastImage(format: "png", width: 0, height: 0, data: png)
            }
        }
    }

    // MARK: - Node lifecycle

    private func startNode() {
        do {
            let preferred = UInt16(defaults.integer(forKey: Keys.port))
            let c = try LocalClipCore(
                deviceId: deviceId,
                deviceName: deviceName,
                groupCode: groupCode,
                preferredPort: preferred
            )
            self.core = c
            defaults.set(Int(c.listenPort), forKey: Keys.port)
            for id in blocked { c.blockDevice(id) }
            startEventLoop()
            startClipboard()
        } catch {
            print("[localclip] failed to start core: \(error)")
        }
    }

    private func restartNode() {
        clipboard.stop()
        eventTimer?.invalidate(); eventTimer = nil
        core?.stop(); core = nil
        startNode()
    }

    private func startEventLoop() {
        eventTimer?.invalidate()
        eventTimer = Timer.scheduledTimer(withTimeInterval: 0.15, repeats: true) { [weak self] _ in
            Task { @MainActor in self?.drainEvents() }
        }
    }

    private func drainEvents() {
        guard let core else { return }
        var dirty = false
        while let evt = core.pollEvent() {
            switch evt {
            case .peerOnline(let id, let name):
                if blocked.contains(id) { break }
                onlinePeers[id] = LocalClipCore.Peer(deviceId: id, deviceName: name, online: true)
                dirty = true
            case .peerOffline(let id):
                onlinePeers.removeValue(forKey: id)
                dirty = true
            case .clipReceivedText(_, _, _, let text):
                lastReceivedClip = text
                clipboard.writeText(text)
            case .clipReceivedImage(_, let fromName, _, _, let width, let height, let data):
                lastReceivedClip = "[image \(width)×\(height) from \(fromName)]"
                clipboard.writeImage(data)
            }
        }
        if dirty { rebuildPeers() }
    }

    // MARK: - Clipboard wiring

    private func startClipboard() {
        clipboard.start(
            onText: { [weak self] text in self?.core?.broadcastText(text) },
            onImage: { [weak self] image in
                self?.core?.broadcastImage(
                    format: "png",
                    width: image.width,
                    height: image.height,
                    data: image.png
                )
            }
        )
    }

    private func rebuildPeers() {
        peers = onlinePeers.values
            .sorted { $0.deviceName.localizedCaseInsensitiveCompare($1.deviceName) == .orderedAscending }
    }
}
