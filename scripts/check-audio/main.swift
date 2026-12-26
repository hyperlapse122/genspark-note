import Foundation

let fixtures = URL(fileURLWithPath: "ios/NoteKit/Fixtures")
let bytes = try Data(contentsOf: fixtures.appendingPathComponent("noise.opuspackets"))
var packets = [Data]()
var offset = 0
while offset < bytes.count {
    let length = Int(bytes[offset]) + 256 * Int(bytes[offset + 1])
    offset += 2
    packets.append(bytes.subdata(in: offset..<(offset + length)))
    offset += length
}

struct Fixture: Decodable {
    struct Chunk: Decodable {
        struct Plan: Decodable {
            let firstPacket: Int
            let lastPacket: Int
        }
        let plan: Plan
    }
    let packets: Int
    let chunks: [Chunk]
}

let manifest = try Data(contentsOf: fixtures.appendingPathComponent("expected.json"))
let fixture = try JSONDecoder().decode(Fixture.self, from: manifest)
precondition(packets.count == fixture.packets)
let ranges = fixture.chunks.map { $0.plan.firstPacket..<($0.plan.lastPacket + 1) }
let destination = URL(fileURLWithPath: CommandLine.arguments[1])
for (index, range) in ([packets.indices] + ranges).enumerated() {
    var muxer = OggOpusMuxer(format: OpusStreamFormat(channels: 1, sampleRate: 16000))
    var pages = muxer.headers()
    for packet in packets[range] { pages += try muxer.push(packet) }
    pages += muxer.finish()
    try pages.reduce(Data(), +).write(to: destination.appendingPathComponent("file\(index)"))
}
