import Foundation

public enum OggError: Error, Equatable, Sendable {
    case emptyPacket
    case truncatedPacket
}

/// Opus decodes on a fixed 48 kHz clock whatever the capture rate (RFC 7845 section 4).
public enum OpusTOC {
    public static let clockHz = 48000

    /// Frame size in tenths of a millisecond for a TOC config number (RFC 6716 table 2).
    private static func frameTenthsMs(_ config: Int) -> Int {
        if config < 12 { return [100, 200, 400, 600][config % 4] }  // SILK
        if config < 16 { return config % 2 == 0 ? 100 : 200 }  // hybrid
        return [25, 50, 100, 200][config % 4]  // CELT
    }

    /// Samples at 48 kHz that one packet decodes to, read from its TOC byte.
    public static func samples(_ packet: Data) throws -> Int {
        guard let toc = packet.first else { throw OggError.emptyPacket }
        let code = Int(toc & 3)
        var frames = 1
        if code == 1 || code == 2 {
            frames = 2
        } else if code == 3 {
            guard packet.count > 1 else { throw OggError.truncatedPacket }
            frames = Int(packet[packet.startIndex + 1] & 0x3f)
        }
        return frameTenthsMs(Int(toc >> 3)) * frames * clockHz / 10000
    }
}

/// Ogg CRC32: polynomial 0x04C11DB7, init 0, MSB first, no reflection, no final xor.
public enum OggCRC {
    private static let table: [UInt32] = (0..<256).map { i in
        var r = UInt32(i) << 24
        for _ in 0..<8 { r = r & 0x8000_0000 != 0 ? (r << 1) ^ 0x04c1_1db7 : r << 1 }
        return r
    }

    public static func checksum(_ bytes: [UInt8]) -> UInt32 {
        var crc: UInt32 = 0
        for b in bytes { crc = (crc << 8) ^ table[Int((crc >> 24) ^ UInt32(b))] }
        return crc
    }
}

public struct OpusStreamFormat: Equatable, Sendable {
    public var channels: Int
    /// Input sample rate for OpusHead. Informational: decoders always output 48 kHz.
    public var sampleRate: Int

    public init(channels: Int = 1, sampleRate: Int) {
        self.channels = channels
        self.sampleRate = sampleRate
    }
}

public struct OggOpusOptions: Equatable, Sendable {
    /// Encoder lookahead in 48 kHz samples that decoders drop from the start.
    public var preSkip: Int
    public var serial: UInt32
    /// A page is flushed once it holds this much audio.
    public var pageMs: Int
    public var vendor: String

    public init(preSkip: Int = 0, serial: UInt32 = 1, pageMs: Int = 1000, vendor: String = "Note SDK v1") {
        self.preSkip = preSkip
        self.serial = serial
        self.pageMs = pageMs
        self.vendor = vendor
    }
}

/// Streaming Ogg Opus writer (RFC 3533, RFC 7845).
/// Call `headers()`, `push(_:)` per packet, then `finish()`; each returns finished pages.
public struct OggOpusMuxer: Sendable {
    private static let maxSegments = 255
    private static let flagContinued: UInt8 = 0x01
    private static let flagBOS: UInt8 = 0x02
    private static let flagEOS: UInt8 = 0x04
    private static let noGranule: UInt64 = .max

    private var seq: UInt32 = 0
    private var granule = 0  // 48 kHz samples of audio flushed so far, preSkip excluded
    private var pending: [Data] = []
    private var pendingSegments = 0
    private var pendingSamples = 0
    private let format: OpusStreamFormat
    private let options: OggOpusOptions
    private let pageSamples: Int

    public init(format: OpusStreamFormat, options: OggOpusOptions = OggOpusOptions()) {
        self.format = format
        self.options = options
        pageSamples = options.pageMs * 48000 / 1000
    }

    /// Audio pushed so far in 48 kHz samples, flushed or not.
    public var totalSamples: Int { granule + pendingSamples }

    /// The OpusHead and OpusTags pages. Emit these first.
    public mutating func headers() -> [Data] {
        var head = [UInt8](repeating: 0, count: 19)
        head.replaceSubrange(0..<8, with: Array("OpusHead".utf8))
        head[8] = 1  // version
        head[9] = UInt8(format.channels)
        putLE(&head, 10, UInt64(options.preSkip), 2)
        putLE(&head, 12, UInt64(format.sampleRate), 4)
        // output gain 0 and channel mapping family 0 are the zero bytes already there.

        let vendor = Array(options.vendor.utf8)
        var tags = [UInt8](repeating: 0, count: 8 + 4 + vendor.count + 4)
        tags.replaceSubrange(0..<8, with: Array("OpusTags".utf8))
        putLE(&tags, 8, UInt64(vendor.count), 4)
        tags.replaceSubrange(12..<(12 + vendor.count), with: vendor)
        // user comment count stays 0.
        return writePages([Data(head)], flags: Self.flagBOS, granule: 0)
            + writePages([Data(tags)], flags: 0, granule: 0)
    }

    /// Pushes one packet. Returns the pages that became ready, usually none or one.
    public mutating func push(_ packet: Data) throws -> [Data] {
        let samples = try OpusTOC.samples(packet)
        let segments = packet.count / 255 + 1
        var out: [Data] = []
        // Keep a packet whole on one page when it fits on one.
        if !pending.isEmpty && pendingSegments + segments > Self.maxSegments {
            out = flush(0)
        }
        pending.append(packet)
        pendingSegments += segments
        pendingSamples += samples
        if pendingSamples >= pageSamples || pendingSegments >= Self.maxSegments {
            out += flush(0)
        }
        return out
    }

    /// Flushes what is left as the final page, marked end of stream. Call once.
    public mutating func finish() -> [Data] { flush(Self.flagEOS) }

    private mutating func flush(_ flags: UInt8) -> [Data] {
        granule += pendingSamples
        let pages = writePages(pending, flags: flags, granule: UInt64(granule + options.preSkip))
        pending = []
        pendingSegments = 0
        pendingSamples = 0
        return pages
    }

    /// Only a packet longer than one page (255 segments) is split; pages that end mid-packet carry
    /// granule position -1 and the next page sets the continued flag.
    private mutating func writePages(_ packets: [Data], flags: UInt8, granule: UInt64) -> [Data] {
        let segments = packets.reduce(0) { $0 + $1.count / 255 + 1 }
        if segments <= Self.maxSegments { return [pageOf(packets, flags: flags, granule: granule)] }

        var lacing: [UInt8] = []
        for p in packets {
            lacing += [UInt8](repeating: 255, count: p.count / 255)
            lacing.append(UInt8(p.count % 255))
        }
        let body = packets.reduce(into: Data()) { $0.append($1) }
        var pages: [Data] = []
        var lacingAt = 0
        var bodyAt = 0
        var continued = false
        repeat {
            let run = Array(lacing[lacingAt..<min(lacingAt + Self.maxSegments, lacing.count)])
            lacingAt += run.count
            let runBytes = run.reduce(0) { $0 + Int($1) }
            let last = lacingAt >= lacing.count
            let midPacket = !last && run.last == 255
            let pageFlags: UInt8 =
                (pages.isEmpty ? flags & Self.flagBOS : 0) | (last ? flags & Self.flagEOS : 0)
                | (continued ? Self.flagContinued : 0)
            pages.append(
                page(
                    body: body.subdata(in: (body.startIndex + bodyAt)..<(body.startIndex + bodyAt + runBytes)),
                    lacing: run, flags: pageFlags, granule: midPacket ? Self.noGranule : granule))
            bodyAt += runBytes
            continued = midPacket
        } while lacingAt < lacing.count
        return pages
    }

    private mutating func pageOf(_ packets: [Data], flags: UInt8, granule: UInt64) -> Data {
        var lacing: [UInt8] = []
        var body = Data()
        for p in packets {
            lacing += [UInt8](repeating: 255, count: p.count / 255)
            lacing.append(UInt8(p.count % 255))
            body.append(p)
        }
        return page(body: body, lacing: lacing, flags: flags, granule: granule)
    }

    private mutating func page(body: Data, lacing: [UInt8], flags: UInt8, granule: UInt64) -> Data {
        var buf = [UInt8](repeating: 0, count: 27)
        buf.replaceSubrange(0..<4, with: Array("OggS".utf8))
        buf[5] = flags
        putLE(&buf, 6, granule, 8)
        putLE(&buf, 14, UInt64(options.serial), 4)
        putLE(&buf, 18, UInt64(seq), 4)
        seq += 1
        buf[26] = UInt8(lacing.count)
        buf += lacing
        buf += body
        putLE(&buf, 22, UInt64(OggCRC.checksum(buf)), 4)
        return Data(buf)
    }
}

func putLE(_ buf: inout [UInt8], _ at: Int, _ value: UInt64, _ count: Int) {
    var v = value
    for i in 0..<count {
        buf[at + i] = UInt8(truncatingIfNeeded: v)
        v >>= 8
    }
}
