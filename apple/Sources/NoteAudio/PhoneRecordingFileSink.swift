import Foundation

/// Writes one microphone recording under a caller-selected directory and stem.
@MainActor
public final class PhoneRecordingFileSink: PhoneRecordingSink {
    public private(set) var chunks: [RecordedChunk] = []
    public private(set) var anchors: [PhoneTimingAnchor] = []
    public private(set) var finishError: (any Error)?

    private let directory: URL
    private let stem: String
    private let chunkMs: Int
    private let overlapMs: Int
    private var writer: ChunkedOggRecorder?

    public init(
        directory: URL, stem: String,
        chunkMs: Int = ChunkedOggRecorder.defaultChunkMs,
        overlapMs: Int = ChunkedOggRecorder.defaultOverlapMs
    ) {
        self.directory = directory
        self.stem = stem
        self.chunkMs = chunkMs
        self.overlapMs = overlapMs
    }

    public func phoneRecordingBegan(startedAt: Date, preSkip: Int, channels: Int) {
        chunks = []
        anchors = []
        finishError = nil
        writer = ChunkedOggRecorder(
            directory: directory, stem: stem, format: format(channels),
            options: OggOpusOptions(preSkip: preSkip), chunkMs: chunkMs, overlapMs: overlapMs)
    }

    public func phoneRecordingFormatChanged(preSkip: Int, channels: Int) throws {
        try writer?.changeFormat(format(channels), options: OggOpusOptions(preSkip: preSkip))
    }

    public func phoneRecordingReceived(packet: Data) throws {
        try writer?.append(packet)
    }

    public func phoneRecordingEnded() {
        defer { writer = nil }
        do {
            chunks = try writer?.finish() ?? []
        } catch {
            finishError = error
        }
    }

    public func phoneRecordingAnchor(_ anchor: PhoneTimingAnchor) {
        anchors.append(anchor)
    }

    private func format(_ channels: Int) -> OpusStreamFormat {
        OpusStreamFormat(channels: channels, sampleRate: OpusPacketEncoder.sampleRate)
    }
}
