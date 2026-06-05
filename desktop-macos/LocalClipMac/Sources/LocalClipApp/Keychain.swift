import Foundation
import Security

/// Minimal wrapper over the macOS Keychain for storing the group code, which
/// is the one piece of sensitive state (the PSK is derived from it). Device id
/// and name are not secret and stay in UserDefaults.
enum Keychain {
    private static let service = "com.localclip.groupcode"
    private static let account = "default"

    static func saveGroupCode(_ code: String) {
        let data = Data(code.utf8)
        // Delete any existing item first, then add fresh.
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
        ]
        SecItemDelete(query as CFDictionary)

        var attrs = query
        attrs[kSecValueData as String] = data
        attrs[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlock
        SecItemAdd(attrs as CFDictionary, nil)
    }

    static func loadGroupCode() -> String? {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
            kSecReturnData as String: true,
            kSecMatchLimit as String: kSecMatchLimitOne,
        ]
        var out: CFTypeRef?
        guard SecItemCopyMatching(query as CFDictionary, &out) == errSecSuccess,
              let data = out as? Data,
              let code = String(data: data, encoding: .utf8) else {
            return nil
        }
        return code
    }
}
