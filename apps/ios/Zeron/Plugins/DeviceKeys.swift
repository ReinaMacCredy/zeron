import Foundation

/// This phone's own key, by account: on this device only, never synced or in a backup.
final class DeviceKeys: DeviceKeyStore, @unchecked Sendable {
    private static let service = "sh.zeron.ios.device-key"

    func load(account: String) -> Data? { Keychain.load(service: Self.service, account: account) }

    func save(account: String, pkcs8: Data) -> Bool {
        Keychain.save(pkcs8, service: Self.service, account: account, access: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly)
    }

    func clear(account: String) { Keychain.delete(service: Self.service, account: account) }
}
