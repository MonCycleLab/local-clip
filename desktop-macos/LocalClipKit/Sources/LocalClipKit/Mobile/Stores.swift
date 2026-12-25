import Foundation
import Security

/// `{"v":1,"code":"…","group_id":"…"}` (plan §6.5). Never logged.
public struct GroupSecret: Codable, Equatable, Sendable, CustomStringConvertible {
    public var v: Int = 1
    public var code: String
    public var groupId: String

    public init(code: String, groupId: String) {
        self.code = code
        self.groupId = groupId
    }

    enum CodingKeys: String, CodingKey { case v, code, groupId = "group_id" }
    public var description: String { "GroupSecret(v: \(v))" }
}

public enum SecretRead: Equatable, Sendable {
    case none
    case ok(GroupSecret)
    /// Present but unreadable: back to joining, never a new code.
    case unreadable
}

public protocol SecretStore: AnyObject {
    func load() -> SecretRead
    func save(_ secret: GroupSecret) -> Bool
    func clear()
}

/// Keychain, this device only, after first unlock, not in iCloud Keychain.
public final class KeychainSecretStore: SecretStore {
    private let service: String
    private let account = "group"

    public init(service: String = "com.localclip.group.v1") { self.service = service }

    private var base: [String: Any] {
        [kSecClass as String: kSecClassGenericPassword,
         kSecAttrService as String: service,
         kSecAttrAccount as String: account,
         kSecAttrSynchronizable as String: false]
    }

    public func load() -> SecretRead {
        var q = base
        q[kSecReturnData as String] = true
        q[kSecMatchLimit as String] = kSecMatchLimitOne
        var out: CFTypeRef?
        let status = SecItemCopyMatching(q as CFDictionary, &out)
        if status == errSecItemNotFound { return .none }
        guard status == errSecSuccess, let data = out as? Data,
              let s = try? JSONDecoder().decode(GroupSecret.self, from: data), s.v == 1, !s.code.isEmpty else {
            return .unreadable
        }
        return .ok(s)
    }

    public func save(_ secret: GroupSecret) -> Bool {
        guard let data = try? JSONEncoder().encode(secret) else { return false }
        SecItemDelete(base as CFDictionary)
        var attrs = base
        attrs[kSecValueData as String] = data
        attrs[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        return SecItemAdd(attrs as CFDictionary, nil) == errSecSuccess
    }

    public func clear() { SecItemDelete(base as CFDictionary) }
}

/// The config file (plan §6.5): no group code, no fingerprint, no clipboard
/// content or hashes of sensitive content.
public struct PhoneState: Codable, Equatable, Sendable {
    public var deviceId: String
    public var deviceName: String
    public var groupId: String?
    public var knownDevices: [String] = []
    public var syncState = SyncState()
    public var onboardingDone = false
    public var blocked: [String] = []

    public init(deviceId: String, deviceName: String) {
        self.deviceId = deviceId
        self.deviceName = deviceName
    }

    enum CodingKeys: String, CodingKey {
        case deviceId = "device_id", deviceName = "device_name", groupId = "group_id", knownDevices = "known_devices"
        case syncState = "sync_state", onboardingDone = "onboarding_done", blocked
    }

    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        deviceId = try c.decode(String.self, forKey: .deviceId)
        deviceName = try c.decode(String.self, forKey: .deviceName)
        groupId = try c.decodeIfPresent(String.self, forKey: .groupId)
        knownDevices = try c.decodeIfPresent([String].self, forKey: .knownDevices) ?? []
        syncState = try c.decodeIfPresent(SyncState.self, forKey: .syncState) ?? SyncState()
        onboardingDone = try c.decodeIfPresent(Bool.self, forKey: .onboardingDone) ?? false
        blocked = try c.decodeIfPresent([String].self, forKey: .blocked) ?? []
    }
}

/// JSON under Application Support, written atomically.
public final class StateFile {
    private let url: URL

    public init(url: URL) { self.url = url }

    public static func standard() -> StateFile {
        let dir = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        return StateFile(url: dir.appendingPathComponent("state.json"))
    }

    public func load() -> PhoneState? {
        guard let data = try? Data(contentsOf: url) else { return nil }
        return try? JSONDecoder().decode(PhoneState.self, from: data)
    }

    @discardableResult
    public func save(_ state: PhoneState) -> Bool {
        guard let data = try? JSONEncoder().encode(state) else { return false }
        return (try? data.write(to: url, options: [.atomic])) != nil
    }
}
