import CryptoKit
import Foundation
import Testing

@testable import NoteAudio

/// The TypeScript muxer used for reference is canonical. These tests read its fixtures straight from
/// the repository and require byte equality.
struct CoreFixtureTests {
    struct Expected: Decodable {
        struct Digest: Decodable {
            let bytes: Int
            let sha256: String
        }
        struct Chunk: Decodable {
            struct Plan: Decodable {
                let firstPacket: Int
                let lastPacket: Int
            }
            let plan: Plan
            let bytes: Int
            let sha256: String
        }
        struct Format: Decodable {
            let channels: Int
            let sampleRate: Int
        }
        let packets: Int
        let format: Format
        let full: Digest
        let chunks: [Chunk]
    }

    private func loadPackets() throws -> [Data] {
        let bytes = [UInt8](try Data(contentsOf: fixtureURL("noise.opuspackets")))
        var packets: [Data] = []
        var at = 0
        while at < bytes.count {
            let n = Int(bytes[at]) | Int(bytes[at + 1]) << 8
            packets.append(Data(bytes[(at + 2)..<(at + 2 + n)]))
            at += 2 + n
        }
        return packets
    }

    private func mux(_ packets: ArraySlice<Data>, _ format: OpusStreamFormat) throws -> Data {
        var muxer = OggOpusMuxer(format: format)
        var out = muxer.headers()
        for p in packets { out += try muxer.push(p) }
        out += muxer.finish()
        return out.reduce(Data(), +)
    }

    private func sha256(_ data: Data) -> String {
        SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
    }

    private func expected() throws -> Expected {
        try JSONDecoder().decode(Expected.self, from: Data(contentsOf: fixtureURL("expected.json")))
    }

    @Test func fullFileMatchesCoreByteForByte() throws {
        let expected = try expected()
        let packets = try loadPackets()
        #expect(packets.count == expected.packets)
        let ogg = try mux(packets[...], OpusStreamFormat(channels: expected.format.channels, sampleRate: expected.format.sampleRate))
        #expect(ogg.count == expected.full.bytes)
        #expect(sha256(ogg) == expected.full.sha256)
    }

    @Test func everyChunkMatchesCoreByteForByte() throws {
        let expected = try expected()
        let packets = try loadPackets()
        let format = OpusStreamFormat(channels: expected.format.channels, sampleRate: expected.format.sampleRate)
        #expect(!expected.chunks.isEmpty)
        for (i, chunk) in expected.chunks.enumerated() {
            let ogg = try mux(packets[chunk.plan.firstPacket...chunk.plan.lastPacket], format)
            #expect(ogg.count == chunk.bytes, "chunk \(i) size")
            #expect(sha256(ogg) == chunk.sha256, "chunk \(i) digest")
        }
    }

    @Test func fileWriterProducesTheSameBytesAsTheMuxer() throws {
        let packets = try loadPackets()
        let format = OpusStreamFormat(channels: 1, sampleRate: 16000)
        let dir = try temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: dir) }
        let writer = try OggOpusFileWriter(url: dir.appending(path: "a.opus"), format: format)
        for p in packets { try writer.append(p) }
        try writer.finish()
        let onDisk = try Data(contentsOf: writer.url)
        #expect(onDisk == (try mux(packets[...], format)))
        #expect(writer.bytesWritten == onDisk.count)
    }
}

struct OggOpusMuxerTests {
    private func pages(_ data: Data) -> [OggPage] { OggPageReader.pages(in: data).pages }

    @Test func tocSamples() throws {
        #expect(try OpusTOC.samples(Data([0xF8])) == 960)
        #expect(try OpusTOC.samples(Data([0xF9])) == 1920)
        #expect(try OpusTOC.samples(Data([0xFB, 3])) == 2880)
        #expect(try OpusTOC.samples(Data([0x00])) == 480)
        #expect(try OpusTOC.samples(Data([0xC0])) == 120)
        #expect(throws: OggError.emptyPacket) { try OpusTOC.samples(Data()) }
        #expect(throws: OggError.truncatedPacket) { try OpusTOC.samples(Data([0xFB])) }
    }

    @Test func headersCarryTheDeviceInputRateAndVendor() {
        var muxer = OggOpusMuxer(format: OpusStreamFormat(sampleRate: 32000))
        let h = pages(muxer.headers().reduce(Data(), +))
        #expect(h.count == 2)
        #expect(h[0].flags == 0x02)
        let head = [UInt8](h[0].body)
        #expect(Array(head[0..<8]) == Array("OpusHead".utf8))
        #expect(head[8] == 1)  // version
        #expect(head[9] == 1)  // mono
        #expect(head[10] == 0 && head[11] == 0)  // pre-skip 0
        #expect(Array(head[12..<16]) == [0x00, 0x7D, 0x00, 0x00])  // 32000 LE
        #expect(head[16...] == [0, 0, 0])  // gain, mapping family
        #expect(h[1].body.starts(with: Array("OpusTags".utf8)))
        #expect(String(decoding: h[1].body.dropFirst(12).prefix(11), as: UTF8.self) == "Note SDK v1")
    }

    @Test func pagesAreOneSecondOfAudioWithMonotonicGranules() throws {
        var muxer = OggOpusMuxer(format: OpusStreamFormat(sampleRate: 16000))
        var out = muxer.headers()
        for i in 0..<250 { out += try muxer.push(opusPacket(fill: UInt8(i))) }  // 5 s
        out += muxer.finish()
        let p = pages(out.reduce(Data(), +))
        #expect(p.map(\.sequence) == Array(0..<UInt32(p.count)))
        #expect(p[2].granule == 48000)  // first audio page: 50 frames
        #expect(p.last?.granule == 250 * 960)
        #expect(p.last?.isEndOfStream == true)
        #expect(p.dropLast().allSatisfy { !$0.isEndOfStream })
        // Strictly increasing until the empty end-of-stream page repeats the last position.
        #expect(zip(p.dropFirst(2).dropLast(), p.dropFirst(3).dropLast()).allSatisfy { $0.granule < $1.granule })
        #expect(p.dropFirst(2).dropLast().last?.granule == p.last?.granule)
    }

    @Test func packetSizesThatAreMultiplesOf255GetAClosingZero() throws {
        var muxer = OggOpusMuxer(format: OpusStreamFormat(sampleRate: 16000))
        var out = muxer.headers()
        for size in [255, 510, 100] { out += try muxer.push(opusPacket(size: size)) }
        out += muxer.finish()
        #expect(pages(out.reduce(Data(), +))[2].lacing == [255, 0, 255, 255, 0, 100])
    }

    @Test func aPacketLargerThanAPageSplitsAndContinues() throws {
        var muxer = OggOpusMuxer(format: OpusStreamFormat(sampleRate: 16000))
        var out = muxer.headers()
        out += try muxer.push(opusPacket(size: 255 * 255 + 1000))
        out += muxer.finish()
        let p = Array(pages(out.reduce(Data(), +)).dropFirst(2))
        #expect(p.count == 3)  // the split packet over two pages, then the empty end-of-stream page
        #expect(p[0].granule == .max)  // ends mid-packet
        #expect(p[1].flags == 0x01)  // continued
        #expect(p[1].granule == UInt64(OpusTOC.clockHz / 50))
        #expect(p[2].flags == 0x04)
    }

    @Test func customOptionsAreHonoured() {
        var muxer = OggOpusMuxer(
            format: OpusStreamFormat(channels: 2, sampleRate: 48000),
            options: OggOpusOptions(preSkip: 312, serial: 0xDEAD_BEEF, vendor: "x"))
        let h = pages(muxer.headers().reduce(Data(), +))
        #expect(h[0].serial == 0xDEAD_BEEF)
        #expect(h[0].body[h[0].body.startIndex + 9] == 2)
        #expect(h[0].body[h[0].body.startIndex + 10] == 0x38 && h[0].body[h[0].body.startIndex + 11] == 0x01)
    }

    @Test func emptyPacketsAreRejected() {
        var muxer = OggOpusMuxer(format: OpusStreamFormat(sampleRate: 16000))
        #expect(throws: OggError.emptyPacket) { try muxer.push(Data()) }
    }
}

struct RecordingFileTests {
    private let format = OpusStreamFormat(sampleRate: 16000)

    private func write(_ count: Int, to dir: URL, finish: Bool) throws -> OggOpusFileWriter {
        let writer = try OggOpusFileWriter(url: dir.appending(path: "r.opus"), format: format)
        for i in 0..<count { try writer.append(opusPacket(fill: UInt8(i % 250))) }
        if finish { try writer.finish() }
        return writer
    }

    @Test func `The settings a file was written with read back from its header`() throws {
        let dir = try temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: dir) }
        let writer = try OggOpusFileWriter(
            url: dir.appending(path: "r.opus"), format: OpusStreamFormat(sampleRate: 32000),
            options: OggOpusOptions(preSkip: 312))
        #expect(try OpusHead.read(url: writer.url) == OpusHead(preSkip: 312, inputSampleRate: 32000))
        try Data("not ogg".utf8).write(to: writer.url)
        #expect(throws: CocoaError.self) { try OpusHead.read(url: writer.url) }
    }

    @Test func fileExistsWithHeadersBeforeAnyAudio() throws {
        let dir = try temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: dir) }
        let writer = try OggOpusFileWriter(url: dir.appending(path: "r.opus"), format: format)
        let data = try Data(contentsOf: writer.url)
        #expect(OggPageReader.pages(in: data).pages.count == 2)
    }

    @Test func audioIsOnDiskWhileRecording() throws {
        let dir = try temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: dir) }
        let writer = try write(120, to: dir, finish: false)  // 2.4 s, two full pages flushed
        let pages = OggPageReader.pages(in: try Data(contentsOf: writer.url)).pages
        #expect(pages.count == 4)  // head, tags, two audio pages; 20 frames still pending
    }

    @Test func aCrashedRecordingIsRepairedByTheSeal() throws {
        let dir = try temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: dir) }
        let writer = try write(120, to: dir, finish: false)
        // Half of a page, as a crash mid-write leaves it.
        let handle = try FileHandle(forWritingTo: writer.url)
        try handle.seekToEnd()
        try handle.write(contentsOf: Data("OggS".utf8) + Data(repeating: 0, count: 10))
        try handle.close()

        let duration = try OggOpusFileWriter.seal(url: writer.url)
        #expect(duration == 2000)  // the two flushed pages: 100 frames
        let pages = OggPageReader.pages(in: try Data(contentsOf: writer.url))
        #expect(pages.validBytes == (try Data(contentsOf: writer.url)).count)
        #expect(pages.pages.last?.isEndOfStream == true)
        #expect(pages.pages.last?.granule == 100 * 960)
        #expect(pages.pages.map(\.sequence) == Array(0..<UInt32(pages.pages.count)))
    }

    @Test func sealingAFinishedFileChangesNothing() throws {
        let dir = try temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: dir) }
        let writer = try write(75, to: dir, finish: true)
        let before = try Data(contentsOf: writer.url)
        #expect(try OggOpusFileWriter.seal(url: writer.url) == 1500)
        #expect(try Data(contentsOf: writer.url) == before)
    }

    @Test func recordingRotatesFilesAtTheChunkLength() throws {
        let dir = try temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: dir) }
        let recorder = ChunkedOggRecorder(directory: dir, stem: "rec", format: format, chunkMs: 2000)  // 100 frames
        for i in 0..<250 { try recorder.append(opusPacket(fill: UInt8(i % 250))) }
        #expect(recorder.audioMs == 5000)
        let chunks = try recorder.finish()
        #expect(chunks.map(\.fileName) == ["rec.0.opus", "rec.1.opus", "rec.2.opus"])
        #expect(chunks.map(\.startMs) == [0, 2000, 4000])
        #expect(chunks.map(\.endMs) == [2000, 4000, 5000])
        for chunk in chunks {
            let size = try FileManager.default.attributesOfItem(atPath: dir.appending(path: chunk.fileName).path)[.size] as? Int
            #expect(size == chunk.bytes)
        }
    }

    @Test func recoverListsAndSealsEveryChunkOfACrashedRecording() throws {
        let dir = try temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: dir) }
        let recorder = ChunkedOggRecorder(directory: dir, stem: "rec", format: format, chunkMs: 2000)
        for i in 0..<160 { try recorder.append(opusPacket(fill: UInt8(i))) }  // second file left open
        let chunks = try ChunkedOggRecorder.recover(directory: dir, stem: "rec")
        #expect(chunks.map(\.index) == [0, 1])
        #expect(chunks[0].startMs == 0 && chunks[0].endMs == 2000)
        #expect(chunks[1].startMs == 2000)
        #expect(chunks[1].endMs == 3000)  // 60 frames written, 50 of them flushed to a page
    }

    @Test func recoverDropsAFileThatNeverGotAudio() throws {
        let dir = try temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: dir) }
        let recorder = ChunkedOggRecorder(directory: dir, stem: "rec", format: format)
        for i in 0..<10 { try recorder.append(opusPacket(fill: UInt8(i))) }  // under one page
        #expect(try ChunkedOggRecorder.recover(directory: dir, stem: "rec").isEmpty)
        #expect(!FileManager.default.fileExists(atPath: dir.appending(path: "rec.0.opus").path))
    }

    @Test func recordingWithoutAudioHasNoChunks() throws {
        let dir = try temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: dir) }
        let recorder = ChunkedOggRecorder(directory: dir, stem: "rec", format: format)
        #expect(try recorder.finish().isEmpty)
    }
}
