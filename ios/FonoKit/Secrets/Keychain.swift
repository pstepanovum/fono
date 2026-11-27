import Foundation
import Security

/// The phone's own Deepgram key. It stays on this iPhone: not synced to iCloud Keychain, not in any
/// backup that leaves the device, never in the mirror (docs/SYNC.md, "Secrets and settings").
public enum DeepgramKeychain {
    static let service = "dev.pstepanov.fono"
    static let account = "deepgram"

    private static var base: [String: Any] {
        [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
            kSecAttrSynchronizable as String: kCFBooleanFalse!,
        ]
    }

    public static func read() -> String? {
        var query = base
        query[kSecReturnData as String] = true
        query[kSecMatchLimit as String] = kSecMatchLimitOne
        var item: CFTypeRef?
        guard SecItemCopyMatching(query as CFDictionary, &item) == errSecSuccess, let data = item as? Data else { return nil }
        return String(data: data, encoding: .utf8)
    }

    public static var hasKey: Bool { read() != nil }

    public static func save(_ key: String) throws {
        delete()
        var query = base
        query[kSecValueData as String] = Data(key.utf8)
        query[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        let status = SecItemAdd(query as CFDictionary, nil)
        guard status == errSecSuccess else {
            throw NSError(domain: NSOSStatusErrorDomain, code: Int(status), userInfo: [NSLocalizedDescriptionKey: "Could not save the key on this iPhone (\(status))."])
        }
    }

    public static func delete() {
        SecItemDelete(base as CFDictionary)
    }
}

/// Checks a Deepgram key the way `deepgram::verify_key` does on the Mac.
public enum DeepgramKeyCheck {
    public enum Failure: LocalizedError, Equatable {
        case rejected
        case answered(Int)
        case offline(String)

        public var errorDescription: String? {
            switch self {
            case .rejected: return "Deepgram did not accept this key."
            case .answered(let code): return "Deepgram answered \(code)."
            case .offline(let detail): return "Could not reach Deepgram: \(detail)"
            }
        }
    }

    public static func verify(_ key: String, session: URLSession = .shared) async -> Failure? {
        var request = URLRequest(url: URL(string: "https://api.deepgram.com/v1/projects")!)
        request.setValue("Token \(key.trimmingCharacters(in: .whitespacesAndNewlines))", forHTTPHeaderField: "Authorization")
        request.timeoutInterval = 20
        do {
            let (_, response) = try await session.data(for: request)
            let code = (response as? HTTPURLResponse)?.statusCode ?? 0
            switch code {
            case 200: return nil
            case 401, 403: return .rejected
            default: return .answered(code)
            }
        } catch {
            return .offline(error.localizedDescription)
        }
    }
}
