import Foundation

/// The PlayStation Network sign-in, kept in a file beside the pairing keys (the file `rp`
/// reads too): it travels with the app's setup (export and import), and a rebuilt app reads it
/// without the system asking. Readable only by this user (0600); never logged.
final class SignInFile: PsnTokenStore, Sendable {
    static let shared = SignInFile()

    private var url: URL { Pairing.keysDirectory.appending(path: "psn-sign-in.json") }

    func load() throws -> Data? {
        try? Data(contentsOf: url)
    }

    func save(blob: Data) throws {
        let dir = Pairing.keysDirectory
        do {
            try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
            try blob.write(to: url, options: [.atomic, .completeFileProtectionUnlessOpen])
            try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: url.path(percentEncoded: false))
            #if os(iOS)
            var values = URLResourceValues()
            values.isExcludedFromBackup = true
            var file = url
            try? file.setResourceValues(values)
            #endif
        } catch {
            throw PsnStoreError.Failed(reason: "the sign-in could not be saved")
        }
    }

    func clear() throws {
        try? FileManager.default.removeItem(at: url)
    }

    /// The refresh token and account ID, for an exported settings file. The blob is rp-psn's
    /// (`Tokens::to_blob`): version 1 JSON.
    var exported: (refreshToken: String, accountID: String)? {
        guard let data = try? load(), let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let refresh = json["refresh"] as? String, !refresh.isEmpty,
              let account = json["account_id"] as? String else { return nil }
        return (refresh, account)
    }

    /// Keeps a sign-in from an imported settings file, unless one is kept already. The access
    /// token is left expired, so the engine asks Sony for a new one on first use.
    func adopt(refreshToken: String, accountID: String) -> Bool {
        guard exported == nil, !refreshToken.isEmpty, !accountID.isEmpty else { return false }
        let blob: [String: Any] = ["v": 1, "access": "", "refresh": refreshToken, "expires_at": 0, "account_id": accountID]
        guard let data = try? JSONSerialization.data(withJSONObject: blob) else { return false }
        return (try? save(blob: data)) != nil
    }
}
