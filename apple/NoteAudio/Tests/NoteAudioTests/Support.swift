import Foundation

/// A 20 ms CELT packet (TOC 0xF8) of the given size, filled so each packet is distinguishable.
func opusPacket(size: Int = 40, fill: UInt8 = 0) -> Data {
    var d = Data(repeating: fill, count: size)
    d[0] = 0xF8
    return d
}

func fixtureURL(_ name: String, file: StaticString = #filePath) -> URL {
    var url = URL(fileURLWithPath: "\(file)")
    for _ in 0..<5 { url.deleteLastPathComponent() }
    return url.appending(path: "crates/note-audio/fixtures/\(name)")
}

func temporaryDirectory() throws -> URL {
    let url = FileManager.default.temporaryDirectory.appending(path: "note-audio-\(UUID().uuidString)")
    try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
    return url
}
