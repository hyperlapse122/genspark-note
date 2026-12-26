import Foundation

/// One Ogg page as read back from a file.
public struct OggPage: Equatable, Sendable {
    public var flags: UInt8
    public var granule: UInt64
    public var serial: UInt32
    public var sequence: UInt32
    public var lacing: [UInt8]
    public var body: Data
    public var byteCount: Int

    public var isEndOfStream: Bool { flags & 0x04 != 0 }
}

public enum OggPageReader {
    /// The leading run of complete pages whose CRC matches, and how many bytes they cover. A crash
    /// can leave half a page at the end; reading stops there.
    public static func pages(in data: Data) -> (pages: [OggPage], validBytes: Int) {
        let bytes = [UInt8](data)
        var pages: [OggPage] = []
        var at = 0
        while at + 27 <= bytes.count, bytes[at..<(at + 4)].elementsEqual("OggS".utf8), bytes[at + 4] == 0 {
            let segments = Int(bytes[at + 26])
            guard at + 27 + segments <= bytes.count else { break }
            let lacing = Array(bytes[(at + 27)..<(at + 27 + segments)])
            let bodyLength = lacing.reduce(0) { $0 + Int($1) }
            let end = at + 27 + segments + bodyLength
            guard end <= bytes.count else { break }
            var page = Array(bytes[at..<end])
            let stored = le(page, 22, 4)
            page.replaceSubrange(22..<26, with: [0, 0, 0, 0])
            guard UInt64(OggCRC.checksum(page)) == stored else { break }
            pages.append(
                OggPage(
                    flags: bytes[at + 5], granule: le(bytes, at + 6, 8), serial: UInt32(le(bytes, at + 14, 4)),
                    sequence: UInt32(le(bytes, at + 18, 4)), lacing: lacing,
                    body: Data(bytes[(at + 27 + segments)..<end]), byteCount: end - at))
            at = end
        }
        return (pages, at)
    }

    private static func le(_ b: [UInt8], _ at: Int, _ count: Int) -> UInt64 {
        (0..<count).reduce(0) { $0 | UInt64(b[at + $1]) << UInt64(8 * $1) }
    }
}

/// Writes an Ogg Opus file as the packets arrive. The headers are on disk before the first packet
/// and every page is synced, so a crash loses at most the audio of the page being built (one
/// second by default). `seal(url:)` repairs such a file afterwards.
public final class OggOpusFileWriter {
    public let url: URL
    public private(set) var bytesWritten = 0
    private var muxer: OggOpusMuxer
    private var handle: FileHandle?

    public init(url: URL, format: OpusStreamFormat, options: OggOpusOptions = OggOpusOptions()) throws {
        self.url = url
        muxer = OggOpusMuxer(format: format, options: options)
        try FileManager.default.createDirectory(
            at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        var attributes: [FileAttributeKey: Any] = [:]
        #if os(iOS)
            // Recording continues while the phone is locked, so the file must stay writable then.
            attributes[.protectionKey] = FileProtectionType.completeUntilFirstUserAuthentication
        #endif
        guard FileManager.default.createFile(atPath: url.path, contents: nil, attributes: attributes)
        else { throw CocoaError(.fileWriteUnknown) }
        handle = try FileHandle(forWritingTo: url)
        try write(muxer.headers())
    }

    /// Audio written so far in 48 kHz samples, including the page still being built.
    public var audioSamples: Int { muxer.totalSamples }

    public func append(_ packet: Data) throws {
        try write(try muxer.push(packet))
    }

    /// Writes the final page and closes the file.
    public func finish() throws {
        try write(muxer.finish())
        try handle?.close()
        handle = nil
    }

    private func write(_ pages: [Data]) throws {
        guard let handle, !pages.isEmpty else { return }
        for page in pages {
            try handle.write(contentsOf: page)
            bytesWritten += page.count
        }
        try handle.synchronize()
    }

    /// Repairs a file whose writer never reached `finish()`: drops a torn last page, then appends an
    /// empty end-of-stream page. Returns the audio duration in milliseconds. Safe to run on a
    /// finished file, which it leaves alone.
    @discardableResult
    public static func seal(url: URL) throws -> Int {
        let data = try Data(contentsOf: url)
        let (pages, validBytes) = OggPageReader.pages(in: data)
        guard let head = pages.first, let opusHead = OpusHead(head.body) else { throw CocoaError(.fileReadCorruptFile) }
        let preSkip = UInt64(opusHead.preSkip)
        let last = pages.last { $0.granule != .max } ?? head
        let duration = Int((max(last.granule, preSkip) - preSkip) / 48)
        guard let tail = pages.last, !tail.isEndOfStream else { return duration }

        let handle = try FileHandle(forUpdating: url)
        defer { try? handle.close() }
        try handle.truncate(atOffset: UInt64(validBytes))
        try handle.seekToEnd()
        var page = [UInt8](repeating: 0, count: 27)
        page.replaceSubrange(0..<4, with: Array("OggS".utf8))
        page[5] = 0x04
        putLE(&page, 6, last.granule, 8)
        putLE(&page, 14, UInt64(tail.serial), 4)
        putLE(&page, 18, UInt64(tail.sequence) + 1, 4)
        putLE(&page, 22, UInt64(OggCRC.checksum(page)), 4)
        try handle.write(contentsOf: Data(page))
        try handle.synchronize()
        return duration
    }
}

/// The settings an Ogg Opus file was written with, from its OpusHead packet.
public struct OpusHead: Equatable, Sendable {
    /// Encoder delay in 48 kHz samples. The phone's encoder sets one; the Note's packets have none.
    public var preSkip: Int
    /// The sample rate of the audio before encoding (`OpusStreamFormat.sampleRate`).
    public var inputSampleRate: Int
    public var channels: Int = 1
}

extension OpusHead {
    init?(_ body: Data) {
        let b = [UInt8](body)
        guard b.count >= 16, b.starts(with: Array("OpusHead".utf8)) else { return nil }
        channels = Int(b[9])
        preSkip = Int(b[10]) | Int(b[11]) << 8
        inputSampleRate = (12..<16).reduce(0) { $0 | Int(b[$1]) << (8 * ($1 - 12)) }
    }

    /// Reads the first page of the file at `url`.
    public static func read(url: URL) throws -> OpusHead {
        let handle = try FileHandle(forReadingFrom: url)
        defer { try? handle.close() }
        let start = try handle.read(upToCount: 512) ?? Data()
        guard let page = OggPageReader.pages(in: start).pages.first, let head = OpusHead(page.body)
        else { throw CocoaError(.fileReadCorruptFile) }
        return head
    }
}
