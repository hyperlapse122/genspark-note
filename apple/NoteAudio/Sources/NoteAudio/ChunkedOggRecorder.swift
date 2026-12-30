import Foundation

/// One finished chunk file of a recording. `overlapMs` is how much of its start repeats the end of
/// the previous chunk (0 when chunks are consecutive).
public struct RecordedChunk: Codable, Equatable, Sendable {
    public var index: Int
    public var fileName: String
    public var startMs: Int
    public var endMs: Int
    public var bytes: Int
    public var overlapMs: Int
    public var channels: Int?

    public init(index: Int, fileName: String, startMs: Int, endMs: Int, bytes: Int, overlapMs: Int = 0, channels: Int? = nil) {
        self.index = index
        self.fileName = fileName
        self.startMs = startMs
        self.endMs = endMs
        self.bytes = bytes
        self.overlapMs = overlapMs
        self.channels = channels
    }

    /// Indexes written before chunks could overlap have no `overlapMs`.
    public init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        index = try c.decode(Int.self, forKey: .index)
        fileName = try c.decode(String.self, forKey: .fileName)
        startMs = try c.decode(Int.self, forKey: .startMs)
        endMs = try c.decode(Int.self, forKey: .endMs)
        bytes = try c.decode(Int.self, forKey: .bytes)
        overlapMs = try c.decodeIfPresent(Int.self, forKey: .overlapMs) ?? 0
        channels = try c.decodeIfPresent(Int.self, forKey: .channels)
    }
}

/// Records a stream into Ogg Opus files of at most `chunkMs` of new audio each (the web app's
/// `DEFAULT_CHUNK_MS`, 60 minutes, so every file is one STT request). Files are named
/// `<stem>.<index>.opus` in `directory`.
///
/// With `overlapMs` above 0, chunk k (k > 0) opens with the last `overlapMs` of chunk k - 1, as
/// the reference muxer lays chunks out, so speaker matching has audio both chunks
/// share. A live recording cannot look ahead, so a boundary is exactly a multiple of `chunkMs`
/// and is not moved to a quiet spot the way `planChunks` does.
public final class ChunkedOggRecorder {
    public static let defaultChunkMs = 60 * 60_000
    public static let defaultOverlapMs = 30_000

    private let directory: URL
    private let stem: String
    private var format: OpusStreamFormat
    private var options: OggOpusOptions
    private let chunkSamples: Int
    private let overlapSamples: Int
    private var nextBoundary: Int
    private var writer: OggOpusFileWriter?
    private var finished: [RecordedChunk] = []
    /// Every packet appended so far, in 48 kHz samples.
    private var total = 0
    private var chunkStart = 0
    private var chunkOverlap = 0
    /// The newest packets covering at least `overlapSamples`: the seed of the next chunk.
    private var recent: [(packet: Data, samples: Int)] = []
    private var recentSamples = 0

    public init(
        directory: URL, stem: String, format: OpusStreamFormat, options: OggOpusOptions = OggOpusOptions(),
        chunkMs: Int = defaultChunkMs, overlapMs: Int = 0
    ) {
        precondition(overlapMs >= 0 && chunkMs > overlapMs, "chunkMs must exceed overlapMs")
        self.directory = directory
        self.stem = stem
        self.format = format
        self.options = options
        chunkSamples = chunkMs * 48
        nextBoundary = chunkSamples
        overlapSamples = overlapMs * 48
    }

    public var audioMs: Int { total / 48 }

    public func append(_ packet: Data) throws {
        let samples = try OpusTOC.samples(packet)
        if writer != nil, total + samples > nextBoundary {
            try closeCurrent()
            nextBoundary += chunkSamples
        }
        if writer == nil {
            chunkOverlap = recentSamples
            chunkStart = total - recentSamples
            let opened = try OggOpusFileWriter(
                url: Self.url(directory, stem, finished.count), format: format, options: options)
            writer = opened
            for seed in recent { try opened.append(seed.packet) }
        }
        try writer?.append(packet)
        total += samples
        if overlapSamples > 0 {
            recent.append((packet, samples))
            recentSamples += samples
            while let first = recent.first, recentSamples - first.samples >= overlapSamples {
                recent.removeFirst()
                recentSamples -= first.samples
            }
        }
    }

    public func changeFormat(_ format: OpusStreamFormat, options: OggOpusOptions) throws {
        try closeCurrent()
        self.format = format
        self.options = options
        nextBoundary = total + chunkSamples
        recent.removeAll()
        recentSamples = 0
    }

    /// Closes the open file and returns every chunk. A recording with no audio returns none.
    public func finish() throws -> [RecordedChunk] {
        try closeCurrent()
        return finished
    }

    private func closeCurrent() throws {
        guard let writer else { return }
        try writer.finish()
        let samples = writer.audioSamples
        finished.append(
            RecordedChunk(
                index: finished.count, fileName: writer.url.lastPathComponent,
                startMs: chunkStart / 48, endMs: (chunkStart + samples) / 48,
                bytes: writer.bytesWritten, overlapMs: chunkOverlap / 48, channels: format.channels == 1 ? nil : format.channels))
        self.writer = nil
    }

    /// Seals the chunk files a crashed recording left behind and lists them in order. Pass the
    /// `overlapMs` the recording was made with: each later chunk starts that far before the previous
    /// one ended, which is right to within one packet (20 ms).
    public static func recover(directory: URL, stem: String, overlapMs: Int = 0) throws -> [RecordedChunk] {
        var chunks: [RecordedChunk] = []
        var endMs = 0
        var previousChannels: Int?
        for index in 0... {
            let url = Self.url(directory, stem, index)
            guard FileManager.default.fileExists(atPath: url.path) else { break }
            let duration = try OggOpusFileWriter.seal(url: url)
            // A crash before the first page of audio left only headers. Nothing to upload.
            guard duration > 0 else {
                try FileManager.default.removeItem(at: url)
                break
            }
            let size = try FileManager.default.attributesOfItem(atPath: url.path)[.size] as? Int ?? 0
            let channels = try OpusHead.read(url: url).channels
            let overlap = previousChannels == channels ? min(overlapMs, duration) : 0
            previousChannels = channels
            let startMs = endMs - overlap
            chunks.append(
                RecordedChunk(
                    index: index, fileName: url.lastPathComponent, startMs: startMs,
                    endMs: startMs + duration, bytes: size, overlapMs: overlap, channels: channels == 1 ? nil : channels))
            endMs = startMs + duration
        }
        return chunks
    }

    private static func url(_ directory: URL, _ stem: String, _ index: Int) -> URL {
        directory.appending(path: "\(stem).\(index).opus")
    }
}
