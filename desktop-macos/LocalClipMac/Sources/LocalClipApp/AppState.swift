import Foundation
import AppKit
import SwiftUI

/// Single source of truth for the SwiftUI app.
@MainActor
final class AppState: ObservableObject {
    @Published var deviceName: String
    @Published var groupCode: String
    /// Derived, UI-facing list (online first, then by name).
    @Published var peers: [LocalClipCore.Peer] = []
    @Published var lastReceivedClip: String?

    let deviceId: String
    private var core: LocalClipCore?
    private var eventTimer: Timer?
    private var pasteboard: PasteboardMonitor?

    /// Currently-connected peers (live). The list now shows only devices that
    /// are presently online; offline entries are removed immediately. This
    /// keeps the member list consistent across Mac and Android and avoids
    /// ghost devices that used to linger from old sessions.
    private var onlinePeers: [String: LocalClipCore.Peer] = [:]
    /// Kicked device IDs (persisted, re-applied to the core on start).
    private var blocked: Set<String> = []

    private static let kDeviceId = "localclip.deviceId"
    private static let kDeviceName = "localclip.deviceName"
    private static let kGroupCode = "localclip.groupCode" // legacy plaintext; migrated to Keychain
    private static let kBlocked = "localclip.blocked"
    private static let kPort = "localclip.port"

    init() {
        let defaults = UserDefaults.standard

        let did = defaults.string(forKey: Self.kDeviceId) ?? {
            let new = String(UUID().uuidString.prefix(12).lowercased())
            defaults.set(new, forKey: Self.kDeviceId)
            return new
        }()
        self.deviceId = did

        self.deviceName = defaults.string(forKey: Self.kDeviceName) ?? Host.current().localizedName ?? "mac"

        // Group code: prefer the Keychain. Migrate a legacy 6-digit UserDefaults
        // value once, then scrub the plaintext copy.
        var code = Keychain.loadGroupCode()?.filter(\.isNumber)
        if code == nil || code!.count != 6 {
            let legacy = defaults.string(forKey: Self.kGroupCode)?.filter(\.isNumber)
            if let legacy, legacy.count == 6 {
                code = legacy
            } else {
                code = LocalClipCore.generateGroupCode()
            }
            Keychain.saveGroupCode(code!)
            defaults.removeObject(forKey: Self.kGroupCode)
        }
        self.groupCode = code!

        self.blocked = Set(defaults.stringArray(forKey: Self.kBlocked) ?? [])

        LocalClipCore.initLogging()
        FileHandle.standardError.write(Data(
            "[localclip] device=\(deviceName) id=\(deviceId) code=\(groupCode)\n".utf8
        ))
        rebuildPeers()
        startNode()
    }

    // MARK: - Group / device management

    func renameDevice(_ newName: String) {
        let trimmed = newName.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, trimmed != deviceName else { return }
        deviceName = trimmed
        UserDefaults.standard.set(trimmed, forKey: Self.kDeviceName)
        restartNode()
    }

    /// Switch to a different group by joining via a peer's code.
    func joinGroup(code: String) {
        let normalized = code.filter(\.isNumber)
        guard normalized.count == 6, normalized != groupCode else { return }
        switchToGroup(normalized)
    }

    /// Generate a fresh group code (effectively leaving the current group).
    func resetGroup() {
        switchToGroup(LocalClipCore.generateGroupCode())
    }

    private func switchToGroup(_ newCode: String) {
        groupCode = newCode
        Keychain.saveGroupCode(newCode)
        // New group means a different member set; live list resets to empty
        // and repopulates from PeerOnline events as the new peers connect.
        onlinePeers.removeAll()
        rebuildPeers()
        restartNode()
    }

    /// Kick a device out of the group view: stop syncing with it, drop it from
    /// the roster, and remember the block across restarts.
    func kick(_ deviceId: String) {
        blocked.insert(deviceId)
        UserDefaults.standard.set(Array(blocked), forKey: Self.kBlocked)
        core?.blockDevice(deviceId)
        onlinePeers.removeValue(forKey: deviceId)
        rebuildPeers()
    }

    // MARK: - Node lifecycle

    private func startNode() {
        do {
            let preferred = UInt16(UserDefaults.standard.integer(forKey: Self.kPort))
            let c = try LocalClipCore(deviceId: deviceId, deviceName: deviceName,
                                      groupCode: groupCode, preferredPort: preferred)
            self.core = c
            // Persist the actually-bound port so restarts keep a stable address.
            UserDefaults.standard.set(Int(c.listenPort), forKey: Self.kPort)
            // Re-apply persisted blocklist.
            for id in blocked { c.blockDevice(id) }
            startEventLoop()
            startPasteboardMonitor()
        } catch {
            print("[localclip] failed to start core: \(error)")
        }
    }

    private func restartNode() {
        pasteboard?.stop(); pasteboard = nil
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
                writeTextSuppressingRebroadcast(text)
            case .clipReceivedImage(_, let fromName, _, _, let width, let height, let data):
                lastReceivedClip = "[image \(width)×\(height) from \(fromName)]"
                writeImageSuppressingRebroadcast(data)
            }
        }
        if dirty {
            rebuildPeers()
        }
    }

    // MARK: - Pasteboard

    private func startPasteboardMonitor() {
        pasteboard = PasteboardMonitor(
            onText: { [weak self] text in self?.core?.broadcastText(text) },
            onImage: { [weak self] image in
                self?.core?.broadcastImage(format: "png", width: image.width, height: image.height, data: image.png)
            }
        )
        pasteboard?.start()
    }

    private func writeTextSuppressingRebroadcast(_ text: String) {
        let pb = NSPasteboard.general
        pb.clearContents()
        pb.setString(text, forType: .string)
        pasteboard?.suppressNextChange()
    }

    private func writeImageSuppressingRebroadcast(_ png: Data) {
        let pb = NSPasteboard.general
        pb.clearContents()
        pb.setData(png, forType: .png)
        pasteboard?.suppressNextChange()
    }

    // MARK: - Roster helpers

    private func rebuildPeers() {
        peers = onlinePeers.values
            .sorted { $0.deviceName.localizedCaseInsensitiveCompare($1.deviceName) == .orderedAscending }
    }
}
