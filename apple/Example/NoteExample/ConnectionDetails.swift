import Foundation
import Security

struct OwnerKeys: Codable {
    let appKey: String
    let authKeyHex: String

    func save(for owner: String) throws {
        let query = Self.query(for: owner)
        let data = try JSONEncoder().encode(self)
        let status = SecItemUpdate(query as CFDictionary, [kSecValueData: data] as CFDictionary)
        if status == errSecItemNotFound {
            var item = query
            item[kSecValueData] = data
            item[kSecAttrAccessible] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
            guard SecItemAdd(item as CFDictionary, nil) == errSecSuccess else { throw AppIssue.keychain }
        } else if status != errSecSuccess {
            throw AppIssue.keychain
        }
    }

    static func load(for owner: String) throws -> Self {
        var query = query(for: owner)
        query[kSecReturnData] = true
        query[kSecMatchLimit] = kSecMatchLimitOne
        var result: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &result)
        if status == errSecItemNotFound { throw AppIssue.missingKeys }
        guard status == errSecSuccess, let data = result as? Data else { throw AppIssue.keychain }
        return try JSONDecoder().decode(Self.self, from: data)
    }

    static func query(for owner: String) -> [CFString: Any] {
        [
            kSecClass: kSecClassGenericPassword,
            kSecAttrService: "dev.h82.note.example.owner-keys",
            kSecAttrAccount: owner,
        ]
    }
}

struct BridgeDetails: Decodable {
    let url: String
    let token: String

    init(data: Data) throws {
        guard data.count <= 16_384,
              let ready = try? JSONDecoder().decode(Self.self, from: data),
              let endpoint = URLComponents(string: ready.url),
              endpoint.scheme == "ws", endpoint.user == nil, endpoint.password == nil,
              let host = endpoint.host, ["127.0.0.1", "localhost", "[::1]", "::1"].contains(host),
              !ready.token.isEmpty
        else { throw AppIssue.bridgeDetails }
        self = ready
    }

    static func read(_ url: URL) throws -> Self {
        let accessed = url.startAccessingSecurityScopedResource()
        defer { if accessed { url.stopAccessingSecurityScopedResource() } }
        do {
            let file = try FileHandle(forReadingFrom: url)
            defer { try? file.close() }
            let data = try file.read(upToCount: 16_385) ?? Data()
            return try Self(data: data)
        } catch {
            throw AppIssue.bridgeDetails
        }
    }
}

enum AppIssue: Error {
    case bridgeDetails
    case missingKeys
    case keychain
    case playback
    case localImport
    case deviceControl
}
