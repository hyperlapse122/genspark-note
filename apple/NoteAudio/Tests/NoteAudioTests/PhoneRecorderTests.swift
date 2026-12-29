import AVFoundation
import Foundation
import Testing

@testable import NoteAudio

/// A microphone driven by the test: `push` plays the part of the audio thread.
@MainActor
final class FakeSource: PCMSource {
    var deliver: (@MainActor ([Float]) -> Void)?
    var emit: (@MainActor (CaptureEvent) -> Void)?
    private(set) var starts = 0
    private(set) var stops = 0
    var failNextStart = false
    var channels = 1

    func start(
        samples: @escaping @MainActor ([Float]) -> Void, events: @escaping @MainActor (CaptureEvent) -> Void
    ) throws {
        if failNextStart {
            failNextStart = false
            throw CocoaError(.fileReadUnknown)
        }
        starts += 1
        deliver = samples
        emit = events
    }

    func stop() {
        stops += 1
        deliver = nil
    }

    /// Audio the way the engine delivers it: blocks of 100 ms.
    func push(seconds: Double, frequency: Double = 440) {
        let rate = Double(OpusPacketEncoder.sampleRate)
        let blocks = Int((seconds * 10).rounded())
        for _ in 0..<blocks {
            let block = (0..<1600).map { i in Float(0.3 * sin(2 * .pi * frequency * (Double(pushed + i)) / rate)) }
            pushed += 1600
            deliver?(block)
        }
    }

    private var pushed = 0
}

/// Writes what the recorder emits through `ChunkedOggRecorder`, as the app's `NoteRecorder` does.
@MainActor
final class FileSink: PhoneRecordingSink {
    let directory: URL
    let chunkMs: Int
    let overlapMs: Int
    private(set) var writer: ChunkedOggRecorder?
    private(set) var began: [Date] = []
    private(set) var preSkip = 0
    private(set) var packets = 0
    private(set) var ended = 0
    private(set) var chunks: [RecordedChunk] = []
    private(set) var anchors: [PhoneTimingAnchor] = []
    /// Packets after this many fail, the way a full disk does.
    var failAfterPackets = Int.max

    init(directory: URL, chunkMs: Int = ChunkedOggRecorder.defaultChunkMs, overlapMs: Int = 0) {
        self.directory = directory
        self.chunkMs = chunkMs
        self.overlapMs = overlapMs
    }

    func phoneRecordingBegan(startedAt: Date, preSkip: Int, channels: Int) {
        began.append(startedAt)
        self.preSkip = preSkip
        writer = ChunkedOggRecorder(
            directory: directory, stem: "phone", format: OpusStreamFormat(channels: channels, sampleRate: 16000),
            options: OggOpusOptions(preSkip: preSkip), chunkMs: chunkMs, overlapMs: overlapMs)
    }

    func phoneRecordingFormatChanged(preSkip: Int, channels: Int) throws {
        try writer?.changeFormat(
            OpusStreamFormat(channels: channels, sampleRate: 16000), options: OggOpusOptions(preSkip: preSkip))
    }

    func phoneRecordingReceived(packet: Data) throws {
        guard packets < failAfterPackets else { throw CocoaError(.fileWriteOutOfSpace) }
        packets += 1
        try? writer?.append(packet)
    }

    func phoneRecordingAnchor(_ anchor: PhoneTimingAnchor) { anchors.append(anchor) }

    func phoneRecordingEnded() {
        ended += 1
        chunks = (try? writer?.finish()) ?? []
    }
}

@MainActor
struct PhoneRecorderTests {
    let dir: URL
    let source = FakeSource()
    let sink: FileSink
    let recorder: PhoneRecorder

    init() throws {
        dir = try temporaryDirectory()
        sink = FileSink(directory: dir)
        var clock = Date(timeIntervalSince1970: 1_700_000_000)
        recorder = PhoneRecorder(source: source, sink: sink, now: {
            defer { clock += 1 }
            return clock
        })
    }

    @Test func `A stereo route retains opposite phase and starts a mono chunk on route change`() throws {
        source.channels = 2
        try recorder.start()
        var seed: UInt32 = 29
        for _ in 0..<10 {
            var block: [Float] = []
            for _ in 0..<1600 {
                seed = seed &* 1_664_525 &+ 1_013_904_223
                let sample = Float(Int(seed >> 17) - 16_384) / 32_768
                block.append(contentsOf: [sample, -sample])
            }
            source.deliver?(block)
        }
        #expect(recorder.audioMs == 1000)
        source.channels = 1
        source.emit?(.routeChanged)
        source.push(seconds: 1)
        recorder.stop()
        #expect(recorder.audioMs == 2000)
        #expect(sink.chunks.count == 2)
        #expect(sink.chunks.map { $0.channels ?? 1 } == [2, 1])
        #expect(sink.chunks.map(\.overlapMs) == [0, 0])
        let recovered = try ChunkedOggRecorder.recover(directory: dir, stem: "phone", overlapMs: 100)
        #expect(recovered.map { $0.channels ?? 1 } == [2, 1])
        #expect(recovered.map(\.overlapMs) == [0, 0])

        let stereo = try #require(sink.chunks.first)
        let caf = dir.appending(path: "stereo.caf")
        try OggOpusRemux.caf(fromOgg: Data(contentsOf: dir.appending(path: stereo.fileName)), to: caf)
        let decoded = try AVAudioFile(forReading: caf)
        #expect(decoded.processingFormat.channelCount == 2)
        let pcm = try #require(AVAudioPCMBuffer(pcmFormat: decoded.processingFormat, frameCapacity: 48_000))
        try decoded.read(into: pcm)
        let channels = try #require(pcm.floatChannelData)
        let cross = (0..<Int(pcm.frameLength)).reduce(Float(0)) { $0 + channels[0][$1] * channels[1][$1] }
        #expect(cross < -100)
    }

    @Test func `A recording runs from start to stop and leaves one chunk of the recorded length`() throws {
        try recorder.start()
        #expect(recorder.state == .recording)
        #expect(recorder.startedAt == Date(timeIntervalSince1970: 1_700_000_000))
        source.push(seconds: 3)
        recorder.stop()

        #expect(recorder.state == .idle)
        #expect(sink.ended == 1)
        #expect(sink.chunks.count == 1)
        #expect(abs(recorder.audioMs - 3000) <= 20)
        #expect(abs(sink.chunks[0].endMs - 3000) <= 40)
        #expect(source.stops == 1)
    }

    @Test func `Paused time is not in the recording`() throws {
        try recorder.start()
        source.push(seconds: 1)
        recorder.pause()
        #expect(recorder.state == .paused)
        source.push(seconds: 5)  // the source keeps running; the blocks are dropped
        recorder.resume()
        source.push(seconds: 1)
        recorder.stop()

        #expect(abs(recorder.audioMs - 2000) <= 20)
        #expect(abs(sink.chunks[0].endMs - 2000) <= 40)
        #expect(source.starts == 1, "pausing keeps the microphone session alive")
    }

    @Test func `Pause and resume retain the same sample boundary`() throws {
        try recorder.start()
        source.push(seconds: 1)
        recorder.pause()
        source.push(seconds: 2)
        recorder.resume()
        source.push(seconds: 1)
        recorder.stop()

        #expect(sink.anchors.map(\.event) == ["start", "pause", "resume"])
        #expect(sink.anchors.map(\.sample) == [0, 48_000, 48_000])
    }

    @Test func `A call interrupts and the recording resumes when the system says it may`() throws {
        try recorder.start()
        source.push(seconds: 1)
        source.emit?(.interruptionBegan)
        #expect(recorder.state == .interrupted)
        source.push(seconds: 2)  // the system stopped delivery; nothing arrives
        source.emit?(.interruptionEnded(shouldResume: true))
        #expect(recorder.state == .recording)
        #expect(source.starts == 2)
        source.push(seconds: 1)
        recorder.stop()

        #expect(abs(recorder.audioMs - 2000) <= 20)
        #expect(sink.chunks.count == 1)
    }

    @Test func `An interruption without a resume hint waits for the user`() throws {
        try recorder.start()
        source.push(seconds: 1)
        source.emit?(.interruptionBegan)
        source.emit?(.interruptionEnded(shouldResume: false))
        #expect(recorder.state == .interrupted)
        recorder.resume()
        #expect(recorder.state == .recording)
        recorder.stop()
    }

    @Test func `A user pause survives an interruption`() throws {
        try recorder.start()
        source.push(seconds: 1)
        recorder.pause()
        source.emit?(.interruptionBegan)
        #expect(recorder.state == .paused)
        source.emit?(.interruptionEnded(shouldResume: true))
        #expect(recorder.state == .paused, "the user did not ask to resume")
        #expect(source.starts == 2, "but the microphone is back, so a later resume works")
        recorder.resume()
        source.push(seconds: 1)
        recorder.stop()
        #expect(abs(recorder.audioMs - 2000) <= 20)
    }

    @Test func `A route change rebuilds the source and keeps recording`() throws {
        try recorder.start()
        source.push(seconds: 1)
        source.emit?(.routeChanged)
        #expect(recorder.state == .recording)
        #expect(source.starts == 2)
        source.push(seconds: 1)
        recorder.stop()
        #expect(abs(recorder.audioMs - 2000) <= 20)
    }

    @Test func `A source that cannot restart after a route change leaves the recording interrupted, not lost`() throws {
        try recorder.start()
        source.push(seconds: 1)
        source.failNextStart = true
        source.emit?(.routeChanged)
        #expect(recorder.state == .interrupted)
        recorder.stop()
        #expect(sink.chunks.count == 1)
    }

    @Test func `A packet the sink cannot keep stops the recording at the time last saved`() throws {
        try recorder.start()
        source.push(seconds: 1)
        let saved = recorder.audioMs
        sink.failAfterPackets = sink.packets
        source.push(seconds: 1)

        #expect(recorder.state == .idle)
        #expect(recorder.audioMs == saved, "the clock never counts audio that was not saved")
        #expect(recorder.lastError == PhoneRecorderMessage.saveFailed)
        #expect(sink.ended == 1)
        source.push(seconds: 1)
        #expect(recorder.audioMs == saved)
    }

    @Test func `Stopping while idle does nothing`() {
        recorder.stop()
        recorder.pause()
        recorder.resume()
        #expect(recorder.state == .idle)
        #expect(sink.ended == 0)
    }

    @Test func `Loudness reads zero for silence and near one for a loud tone`() {
        #expect(PhoneRecorder.level(of: [Float](repeating: 0, count: 1600)) == 0)
        #expect(PhoneRecorder.level(of: [Float](repeating: 0.9, count: 1600)) > 0.9)
    }
}

struct ChunkOverlapTests {
    /// Real chunk and overlap lengths: a 61 minute recording needs two chunks.
    @Test func `At 60 minutes the next chunk opens 30 seconds early`() throws {
        let dir = try temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: dir) }
        let recorder = ChunkedOggRecorder(
            directory: dir, stem: "long", format: OpusStreamFormat(sampleRate: 16000),
            chunkMs: ChunkedOggRecorder.defaultChunkMs, overlapMs: ChunkedOggRecorder.defaultOverlapMs)
        let packet = opusPacket(size: 20)  // 20 ms
        for _ in 0..<(61 * 60 * 50) { try recorder.append(packet) }
        let chunks = try recorder.finish()

        #expect(chunks.count == 2)
        #expect(chunks[0].startMs == 0 && chunks[0].endMs == 3_600_000 && chunks[0].overlapMs == 0)
        #expect(chunks[1].overlapMs == 30_000)
        #expect(chunks[1].startMs == 3_570_000)
        #expect(chunks[1].endMs == 3_660_000)
        // The 30 s that both files hold is one stretch of the same audio.
        #expect(chunks[0].endMs - chunks[1].startMs == chunks[1].overlapMs)
    }

    @Test func `A recording shorter than a chunk is one chunk with no overlap`() throws {
        let dir = try temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: dir) }
        let recorder = ChunkedOggRecorder(
            directory: dir, stem: "short", format: OpusStreamFormat(sampleRate: 16000), chunkMs: 2000, overlapMs: 500)
        for _ in 0..<50 { try recorder.append(opusPacket()) }
        let chunks = try recorder.finish()
        #expect(chunks.map(\.overlapMs) == [0])
        #expect(chunks.map(\.endMs) == [1000])
    }

    @Test func `Overlapping chunks cover the recording with no gap and recover after a crash`() throws {
        let dir = try temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: dir) }
        let format = OpusStreamFormat(sampleRate: 16000)
        let recorder = ChunkedOggRecorder(directory: dir, stem: "r", format: format, chunkMs: 2000, overlapMs: 500)
        for _ in 0..<275 { try recorder.append(opusPacket()) }  // 5.5 s
        let chunks = try recorder.finish()

        #expect(chunks.count == 3)
        for (a, b) in zip(chunks, chunks.dropFirst()) {
            #expect(b.startMs <= a.endMs, "no gap between chunk \(a.index) and \(b.index)")
            #expect(a.endMs - b.startMs == b.overlapMs)
        }
        #expect(chunks.last?.endMs == 5500)

        let recovered = try ChunkedOggRecorder.recover(directory: dir, stem: "r", overlapMs: 500)
        #expect(recovered.map(\.endMs) == chunks.map(\.endMs))
        #expect(recovered.map(\.startMs) == chunks.map(\.startMs))
    }
}

#if os(macOS)
    /// Real encoder, real muxer, decoded by ffmpeg.
    struct OpusEncodingTests {
        private static let ffmpegAvailable: Bool = {
            let p = Process()
            p.executableURL = URL(fileURLWithPath: "/usr/bin/env")
            p.arguments = ["ffprobe", "-version"]
            p.standardOutput = FileHandle.nullDevice
            p.standardError = FileHandle.nullDevice
            guard (try? p.run()) != nil else { return false }
            p.waitUntilExit()
            return p.terminationStatus == 0
        }()

        private func run(_ tool: String, _ args: [String]) throws -> (status: Int32, out: String, err: String) {
            let p = Process()
            p.executableURL = URL(fileURLWithPath: "/usr/bin/env")
            p.arguments = [tool] + args
            let out = Pipe()
            let err = Pipe()
            p.standardOutput = out
            p.standardError = err
            try p.run()
            let o = out.fileHandleForReading.readDataToEndOfFile()
            let e = err.fileHandleForReading.readDataToEndOfFile()
            p.waitUntilExit()
            return (p.terminationStatus, String(decoding: o, as: UTF8.self), String(decoding: e, as: UTF8.self))
        }

        @Test func `The system encoder makes 20 ms Opus packets at about 24 kbps`() throws {
            let encoder = try OpusPacketEncoder()
            let rate = Double(OpusPacketEncoder.sampleRate)
            var packets: [Data] = []
            for block in 0..<50 {  // 5 s
                let pcm = (0..<1600).map { Float(0.3 * sin(2 * .pi * 440 * Double(block * 1600 + $0) / rate)) }
                packets += try encoder.encode(pcm)
            }
            packets += try encoder.finish()
            #expect(abs(packets.count - 250) <= 2)
            #expect(try packets.allSatisfy { try OpusTOC.samples($0) == 960 })
            #expect(encoder.preSkip == 312)
            let kbps = Double(packets.reduce(0) { $0 + $1.count }) * 8 / 5 / 1000
            #expect(kbps < 30)
        }

        @MainActor
        @Test(.enabled(if: ffmpegAvailable, "ffmpeg is not installed"))
        func `A recording with a pause decodes cleanly and is as long as the audio recorded`() throws {
            let dir = try temporaryDirectory()
            defer { try? FileManager.default.removeItem(at: dir) }
            let source = FakeSource()
            let sink = FileSink(directory: dir)
            let recorder = PhoneRecorder(source: source, sink: sink)
            try recorder.start()
            source.push(seconds: 2, frequency: 440)
            recorder.pause()
            source.push(seconds: 3)
            recorder.resume()
            source.push(seconds: 2, frequency: 880)
            recorder.stop()

            let chunk = try #require(sink.chunks.first)
            let url = dir.appending(path: chunk.fileName)
            let probe = try run(
                "ffprobe",
                ["-v", "error", "-show_entries", "format=duration:stream=codec_name,channels", "-of", "default=nw=1", url.path])
            #expect(probe.out.contains("codec_name=opus"))
            #expect(probe.out.contains("channels=1"))
            let duration = try #require(
                probe.out.split(separator: "\n").first { $0.hasPrefix("duration=") }
                    .flatMap { Double($0.dropFirst("duration=".count)) })
            #expect(abs(duration - 4.0) < 0.05, "decoded \(duration) s")

            let decode = try run("ffmpeg", ["-v", "error", "-xerror", "-i", url.path, "-f", "null", "-"])
            #expect(decode.status == 0)
            #expect(decode.err == "")

            // The tone survived the encoder: loud, not silence.
            let volume = try run("ffmpeg", ["-i", url.path, "-af", "volumedetect", "-f", "null", "-"])
            let meanLine = volume.err.split(separator: "\n").first { $0.contains("mean_volume") }
            let mean = try #require(
                meanLine.flatMap { $0.split(separator: " ").dropLast().last.flatMap { Double($0) } })
            #expect(mean > -30, "mean volume \(mean) dB")
        }
    }
#endif

extension PhoneRecorderTests {
    @Test func pausedCaptureStaysPausedWhenTheRouteCannotRestart() throws {
        try recorder.start()
        source.push(seconds: 1)
        recorder.pause()
        source.failNextStart = true
        source.emit?(.routeChanged)
        #expect(recorder.state == .paused)
        source.push(seconds: 1)
        #expect(recorder.audioMs == 1000)
        recorder.resume()
        #expect(recorder.state == .recording)
        source.push(seconds: 1)
        recorder.stop()
        #expect(recorder.audioMs == 2000)
    }

    @Test func fileSinkWritesChunksAndTimingAnchors() throws {
        defer { try? FileManager.default.removeItem(at: dir) }
        let sink = PhoneRecordingFileSink(directory: dir, stem: "file-sink", chunkMs: 1000, overlapMs: 200)
        let recorder = PhoneRecorder(source: source, sink: sink)
        try recorder.start()
        source.push(seconds: 1.5)
        recorder.stop()
        #expect(sink.finishError == nil)
        #expect(sink.chunks.map(\.fileName) == ["file-sink.0.opus", "file-sink.1.opus"])
        #expect(sink.chunks[1].overlapMs == 200)
        #expect(sink.anchors.map(\.event) == ["start"])
        #expect(sink.anchors.first?.sample == 0)
    }
}
