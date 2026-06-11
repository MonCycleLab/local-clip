import Foundation
import Security

/// Wrapper over the Apple Keychain for storing the group code — the one piece
/// of sensitive state, because the PSK is derived from it. Device id / name /
/// blocklist / port are not secret and stay in UserDefaults.
///
/// On iOS, the same code needs to be readable from both the main app and the
/// Share Extension; that's done by setting `kSecAttrAccessGroup` to the App
/// Group identifier (the App Group itself is configured per-target by the
/// `.entitlements` files).
public enum Keychain {
    private static let service = "com.localclip.groupcode"
    private static let account = "default"

    /// Persist a 6-digit group code. Pass `accessGroup` on iOS to share between
    /// the main app and the Share Extension; leave `nil` on macOS for the
    /// per-app default keychain.
    public static func saveGroupCode(_ code: String, accessGroup: String? = nil) {
        let data = Data(code.utf8)
        var query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
        ]
        if let accessGroup {
            query[kSecAttrAccessGroup as String] = accessGroup
        }
        SecItemDelete(query as CFDictionary)

        var attrs = query
        attrs[kSecValueData as String] = data
        attrs[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlock
        SecItemAdd(attrs as CFDictionary, nil)
    }

    public static func loadGroupCode(accessGroup: String? = nil) -> String? {
        var query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
            kSecReturnData as String: true,
            kSecMatchLimit as String: kSecMatchLimitOne,
        ]
        if let accessGroup {
            query[kSecAttrAccessGroup as String] = accessGroup
        }
        var out: CFTypeRef?
        guard SecItemCopyMatching(query as CFDictionary, &out) == errSecSuccess,
              let data = out as? Data,
              let code = String(data: data, encoding: .utf8) else {
            return nil
        }
        return code
    }
}
