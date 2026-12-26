import Foundation

@testable import NoteKit

/// Throwaway keys. The vendor constants are private and never appear in tests.
let testCredentials = NoteCredentials(appKey: "TESTAPPKEY000001", aesKeyHex: "000102030405060708090a0b0c0d0e0f")!

extension Data {
    init(ascii: String) { self.init(ascii.utf8) }
    var text: String { String(decoding: self, as: UTF8.self) }
}

/// A manufacturer-data blob for an advertisement (offsets from the byte
/// after AD type 0xFF).
func manufacturerData(
    sku: String = "602", idMark: String = "GSPKHW", flags: UInt8 = 0x40, abilities: UInt32 = 0x0200_0000,
    proto: UInt8 = 24, sku2: String = "02", magic: String = "NV", color: UInt8 = 3
) -> Data {
    var b = [UInt8](repeating: 0, count: 26)
    b.replaceSubrange(0..<3, with: Array(sku.utf8))
    b.replaceSubrange(3..<9, with: [0x02, 0xCD, 0x9C, 0xF3, 0x2B, 0x01])
    b.replaceSubrange(9..<15, with: Array(idMark.utf8))
    b[15] = flags
    for i in 0..<4 { b[16 + i] = UInt8(truncatingIfNeeded: abilities >> UInt32(24 - 8 * i)) }
    b[20] = proto
    b.replaceSubrange(21..<23, with: Array(sku2.utf8))
    b.replaceSubrange(23..<25, with: Array(magic.utf8))
    b[25] = color
    return Data(b)
}

/// A 20 ms CELT packet (TOC 0xF8) of the given size, filled so each packet is distinguishable.
func opusPacket(size: Int = 40, fill: UInt8 = 0) -> Data {
    var d = Data(repeating: fill, count: size)
    d[0] = 0xF8
    return d
}

func fixtureURL(_ name: String, file: StaticString = #filePath) -> URL {
    var url = URL(fileURLWithPath: "\(file)")
    for _ in 0..<3 { url.deleteLastPathComponent() }
    return url.appending(path: "Fixtures/\(name)")
}

func temporaryDirectory() throws -> URL {
    let url = FileManager.default.temporaryDirectory.appending(path: "notekit-\(UUID().uuidString)")
    try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
    return url
}
