import CommonCrypto
import Foundation

/// The vendor constants for the appkey handshake. They are secrets: the app reads them from the
/// build environment, tests use their own values.
public struct NoteCredentials: Sendable, Equatable {
    public let appKey: [UInt8]
    public let aesKey: [UInt8]

    /// `appKey` is 16 ASCII characters, `aesKeyHex` is 32 hex digits.
    public init?(appKey: String, aesKeyHex: String) {
        let app = Array(appKey.utf8)
        guard app.count == 16, let aes = Self.bytes(fromHex: aesKeyHex), aes.count == 16 else {
            return nil
        }
        self.appKey = app
        self.aesKey = aes
    }

    private static func bytes(fromHex hex: String) -> [UInt8]? {
        let digits = Array(hex.utf8)
        guard digits.count % 2 == 0 else { return nil }
        var out: [UInt8] = []
        for i in stride(from: 0, to: digits.count, by: 2) {
            guard let hi = nibble(digits[i]), let lo = nibble(digits[i + 1]) else { return nil }
            out.append(hi << 4 | lo)
        }
        return out
    }

    private static func nibble(_ c: UInt8) -> UInt8? {
        switch c {
        case UInt8(ascii: "0")...UInt8(ascii: "9"): c - UInt8(ascii: "0")
        case UInt8(ascii: "a")...UInt8(ascii: "f"): c - UInt8(ascii: "a") + 10
        case UInt8(ascii: "A")...UInt8(ascii: "F"): c - UInt8(ascii: "A") + 10
        default: nil
        }
    }
}

/// `*APP#appkey#<32 bytes>#`: IV(16) followed by AES-128-CBC of the 16-byte app key, which is
/// `E(appKey xor IV)`. The device parser ends a frame at `#` (0x23), so neither the IV nor the
/// ciphertext may contain that byte, and the packet is drawn again until neither does.
public enum AppKeyAuth {
    public static let packetLength = 32
    private static let maxAttempts = 64

    public static func packet(
        credentials: NoteCredentials,
        randomIV: () -> [UInt8] = { (0..<16).map { _ in UInt8.random(in: 0...255) } }
    ) -> Data? {
        for _ in 0..<maxAttempts {
            let iv = randomIV()
            guard iv.count == 16, let ct = cbc(encrypt: true, credentials.aesKey, iv, credentials.appKey)
            else { return nil }
            if !iv.contains(0x23) && !ct.contains(0x23) { return Data(iv + ct) }
        }
        return nil
    }

    /// The app key inside a packet. Tests use this to check the packet round-trips.
    public static func appKey(inPacket packet: Data, credentials: NoteCredentials) -> [UInt8]? {
        let bytes = [UInt8](packet)
        guard bytes.count == packetLength else { return nil }
        return cbc(encrypt: false, credentials.aesKey, Array(bytes[0..<16]), Array(bytes[16...]))
    }

    private static func cbc(encrypt: Bool, _ key: [UInt8], _ iv: [UInt8], _ input: [UInt8]) -> [UInt8]? {
        var out = [UInt8](repeating: 0, count: input.count + kCCBlockSizeAES128)
        var moved = 0
        let status = CCCrypt(
            CCOperation(encrypt ? kCCEncrypt : kCCDecrypt), CCAlgorithm(kCCAlgorithmAES), 0,
            key, key.count, iv, input, input.count, &out, out.count, &moved)
        guard status == kCCSuccess, moved == input.count else { return nil }
        return Array(out[0..<moved])
    }
}
