import Foundation

/// A Genspark Note seen while scanning.
public struct NoteAdvertisement: Equatable, Sendable {
    public var name: String
    public var sku: String
    public var address: String
    public var idMark: String
    public var flags: Int
    public var abilities: UInt32
    public var protocolVersion: Int
    public var sku2: String
    public var color: Int

    public func hasAbility(_ ability: NoteProtocol.Ability) -> Bool {
        abilities & (1 << UInt32(ability.rawValue)) != 0
    }

    /// Bit 0x40 of the flags byte: the device is bound to an account.
    public var isBound: Bool { flags & 0x40 != 0 }

    /// SKU 601...606 map to 0...5. 602 (earbud form factor) is type 1 and gets extra setup.
    public var deviceType: Int {
        switch sku {
        case "601": 0
        case "602": 1
        case "603": 2
        case "604": 3
        case "605": 4
        case "606": 5
        default: -1
        }
    }

    public var isSecondBrainNote: Bool { name == NoteProtocol.advertisedName }
}

/// Parses the manufacturer-specific data of an advertisement.
///
/// CoreBluetooth hands over the bytes after the AD type 0xFF, the same bytes the Android PoC reads
/// from `[i+2]` on. The device puts its own layout there, so the first two bytes are not a company
/// id here: offsets 0..<3 are the SKU. Layout (offset: field):
/// 0..<3 SKU, 3..<9 BLE address, 9..<15 idMark, 15 flags, 16..<20 abilities, 20 protocol version, 21..<23 SKU2,
/// 23..<25 magic "NV", 25 color.
public enum AdParser {
    /// Keep restored connections in sync with the device after a successful bind.
    public static func markBound(_ data: inout Data) {
        guard data.count >= 16 else { return }
        data[data.startIndex + 15] |= 0x40
    }

    /// Returns nil for anything that is not a Note with protocol 21 or newer.
    ///
    /// Abilities are read most-significant byte first, as the Android PoC does on the device
    /// (big-endian). It only gates optional setup
    /// commands, and SKU 602 sends them regardless, so the difference has not shown up.
    public static func parse(manufacturerData data: Data, localName: String?) -> NoteAdvertisement? {
        let b = [UInt8](data)
        // The PoC rejects an AD structure shorter than 17 bytes; the type byte is not in `data`.
        guard b.count >= 16 else { return nil }
        let sku = ascii(b, 0, 3)
        guard let sku, sku.allSatisfy({ $0 >= " " && $0 <= "~" }) else { return nil }
        guard let idMark = ascii(b, 9, 6), !idMark.isEmpty else { return nil }
        guard let name = localName, !name.isEmpty else { return nil }

        let flags = Int(Int8(bitPattern: b[15]))
        var abilities: UInt32 = 0
        if b.count >= 20 {
            abilities = b[16...19].reduce(0) { $0 << 8 | UInt32($1) }
        }
        let proto = b.count >= 21 ? Int(b[20]) : 0
        let sku2 = b.count >= 23 ? ascii(b, 21, 2) ?? "" : ""
        let magic = b.count >= 25 ? ascii(b, 23, 2) : nil
        let color = b.count >= 26 ? Int(Int8(bitPattern: b[25])) : 0

        guard magic == "NV" else { return nil }
        guard proto >= NoteProtocol.minimumProtocolVersion else { return nil }
        let address = b[3..<9].map { String(format: "%02X", $0) }.joined(separator: ":")
        return NoteAdvertisement(
            name: name, sku: sku, address: address, idMark: idMark, flags: flags, abilities: abilities,
            protocolVersion: proto, sku2: sku2, color: color)
    }

    private static func ascii(_ b: [UInt8], _ at: Int, _ count: Int) -> String? {
        guard at + count <= b.count else { return nil }
        return String(bytes: b[at..<(at + count)], encoding: .isoLatin1)
    }
}
