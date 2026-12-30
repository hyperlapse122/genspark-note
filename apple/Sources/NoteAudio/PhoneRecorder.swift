import Foundation
import Observation

/// Things that happen to the microphone that the recorder did not ask for.
public enum CaptureEvent: Equatable, Sendable {
    /// A call, Siri or an alarm took the audio session. The source has stopped delivering.
    case interruptionBegan
    /// `shouldResume` is the system's hint that the interrupter is done and recording may go on.
    case interruptionEnded(shouldResume: Bool)
    /// The input route changed (a wired mic unplugged, a call ending), so the capture graph must be rebuilt.
    case routeChanged
}

/// A microphone that delivers interleaved 16 kHz Float32 PCM. The app implements it with AVAudioEngine;
/// tests implement it with a fake that pushes blocks by hand. Both callbacks run on the main actor.
@MainActor
public protocol PCMSource: AnyObject {
    var channels: Int { get }
    func start(
        samples: @escaping @MainActor ([Float]) -> Void, events: @escaping @MainActor (CaptureEvent) -> Void
    ) throws
    /// Stops capture but keeps the audio session, so `start` can run again from the background.
    func stop()
    /// The recording is over: give the audio session back.
    func release()
}

extension PCMSource {
    public var channels: Int { 1 }
    public func release() {}
}

public struct PhoneTimingAnchor: Codable, Sendable {
    public let sample: Int
    public let wallMs: Double
    public let monoMs: Double
    public let event: String
}

/// Receives the Opus packets of one phone recording. Packets are 20 ms each, in order, with no gaps:
/// time the recorder was paused or interrupted is not in them.
@MainActor
public protocol PhoneRecordingSink: AnyObject {
    func phoneRecordingBegan(startedAt: Date, preSkip: Int, channels: Int)
    func phoneRecordingFormatChanged(preSkip: Int, channels: Int) throws
    /// Throws when the packet could not be kept, such as on a full disk. The recorder then stops,
    /// so it never counts time that is not saved.
    func phoneRecordingReceived(packet: Data) throws
    func phoneRecordingEnded()
    func phoneRecordingAnchor(_ anchor: PhoneTimingAnchor)
}

extension PhoneRecordingSink {
    public func phoneRecordingFormatChanged(preSkip: Int, channels: Int) throws {}
    public func phoneRecordingAnchor(_ anchor: PhoneTimingAnchor) {}
}

/// Hears the same audio the sink keeps, as PCM, for work that needs the samples themselves (the
/// on-device transcript). `firstSample` counts 16 kHz samples on the recording's own clock, so paused
/// and interrupted time is not in it, the same as the Opus packets.
@MainActor
public protocol PhoneAudioListener: AnyObject {
    func phoneAudioBegan()
    func phoneAudio(_ block: [Float], firstSample: Int)
    func phoneAudioEnded()
}

/// The phone-microphone recording state machine: start, pause, resume, interruptions, stop.
///
/// `audioMs` counts only audio that reached the sink, so it is the recording's own clock and stays
/// right across pauses and interruptions; `startedAt` is the only wall-clock time. While paused the
/// source keeps running and its blocks are dropped. That keeps the audio session active, which is
/// what lets a Live Activity button resume the recording from the lock screen: iOS refuses to start
/// microphone capture from the background but lets running capture continue.
@MainActor
@Observable
public final class PhoneRecorder {
    public enum State: Equatable, Sendable {
        case idle
        case recording
        case paused
        /// The system took the microphone. Resumes by itself when it hands it back and says it may.
        case interrupted
    }

    public private(set) var state = State.idle
    public private(set) var audioMs = 0
    /// 0 to 1, from the latest block's loudness.
    public private(set) var level: Float = 0
    public private(set) var startedAt: Date?
    public private(set) var lastError: String?
    /// Told after the sink, so it only hears audio the sink kept.
    public weak var listener: (any PhoneAudioListener)?

    private let source: any PCMSource
    private let sink: any PhoneRecordingSink
    private let now: @MainActor () -> Date
    private var encoder: OpusPacketEncoder?
    private var sourceRunning = false
    private var samples = 0
    private var nextAnchor: String?
    private var lastAnchorSample = 0

    public init(
        source: any PCMSource, sink: any PhoneRecordingSink,
        now: @escaping @MainActor () -> Date = { Date() }
    ) {
        self.source = source
        self.sink = sink
        self.now = now
    }

    public var isActive: Bool { state != .idle }

    public func start() throws {
        guard state == .idle else { return }
        let encoder: OpusPacketEncoder
        do {
            try startSource()
            encoder = try OpusPacketEncoder(channels: source.channels)
        } catch {
            stopSource()
            source.release()
            throw error
        }
        self.encoder = encoder
        let began = now()
        startedAt = began
        samples = 0
        audioMs = 0
        level = 0
        lastError = nil
        state = .recording
        nextAnchor = "start"
        lastAnchorSample = 0
        sink.phoneRecordingBegan(startedAt: began, preSkip: encoder.preSkip, channels: encoder.channels)
        listener?.phoneAudioBegan()
    }

    public func pause() {
        guard state == .recording else { return }
        recordAnchor("pause")
        state = .paused
        level = 0
    }

    public func resume() {
        switch state {
        case .paused:
            if !sourceRunning {
                do {
                    try restartSource()
                } catch {
                    lastError = PhoneRecorderMessage.microphoneRestartFailed
                    return
                }
            }
            nextAnchor = "resume"
            state = .recording
        case .interrupted:
            // The system gave the microphone back, or the user asks for it while still interrupted.
            do {
                try restartSource()
                nextAnchor = "reconnect"
                state = .recording
            } catch {
                lastError = PhoneRecorderMessage.microphoneRestartFailed
            }
        case .idle, .recording:
            break
        }
    }

    public func stop() {
        guard state != .idle, let encoder else { return }
        stopSource()
        source.release()
        self.encoder = nil
        state = .idle
        level = 0
        do {
            // Flushing an encoder that took no audio still yields a packet of silence.
            let tail = samples == 0 ? [] : try encoder.finish()
            for packet in tail { try sink.phoneRecordingReceived(packet: packet) }
        } catch {
            lastError = PhoneRecorderMessage.tailSaveFailed
        }
        sink.phoneRecordingEnded()
        listener?.phoneAudioEnded()
    }

    func handle(_ event: CaptureEvent) {
        switch (event, state) {
        case (.interruptionBegan, .recording):
            sourceRunning = false
            recordAnchor("pause")
            state = .interrupted
            level = 0
        case (.interruptionBegan, .paused):
            // The user's pause stands. Coming back from the interruption must not start recording.
            sourceRunning = false
        case (.interruptionEnded(let shouldResume), .interrupted):
            if shouldResume { resume() }
        case (.interruptionEnded, .paused):
            // The source stopped with the interruption; bring it back, but stay paused.
            if !sourceRunning, (try? restartSource()) == nil { lastError = PhoneRecorderMessage.microphoneRestartFailed }
        case (.routeChanged, .recording), (.routeChanged, .paused):
            if state == .recording {
                recordAnchor("pause")
                nextAnchor = "reconnect"
            }
            if (try? restartSource()) == nil {
                lastError = PhoneRecorderMessage.microphoneRestartFailed
                if state == .recording { state = .interrupted }
            }
        case (.routeChanged, .interrupted), (_, .idle), (.interruptionBegan, .interrupted),
            (.interruptionEnded, .recording):
            break
        }
    }

    func ingest(_ block: [Float]) {
        guard state == .recording, let encoder else { return }
        let observedWall = now().timeIntervalSince1970 * 1000
        let observedMono = ProcessInfo.processInfo.systemUptime * 1000
        level = Self.level(of: block)
        let packets: [Data]
        do {
            packets = try encoder.encode(block)
        } catch {
            stop()
            lastError = PhoneRecorderMessage.encodeFailed
            return
        }
        do {
            for packet in packets { try sink.phoneRecordingReceived(packet: packet) }
        } catch {
            stop()
            lastError = PhoneRecorderMessage.saveFailed
            return
        }
        if let event = nextAnchor {
            recordAnchor(event, wall: observedWall, mono: observedMono)
            nextAnchor = nil
        } else if samples - lastAnchorSample >= 30 * OpusPacketEncoder.sampleRate {
            recordAnchor("observe", wall: observedWall, mono: observedMono)
        }
        if let listener {
            let mono = encoder.channels == 1 ? block : stride(from: 0, to: block.count, by: encoder.channels).map { block[$0] }
            listener.phoneAudio(mono, firstSample: samples)
        }
        samples += block.count / encoder.channels
        audioMs = samples * 1000 / OpusPacketEncoder.sampleRate
    }

    private func recordAnchor(_ event: String, wall: Double? = nil, mono: Double? = nil) {
        sink.phoneRecordingAnchor(PhoneTimingAnchor(
            sample: samples * 3, wallMs: wall ?? now().timeIntervalSince1970 * 1000,
            monoMs: mono ?? ProcessInfo.processInfo.systemUptime * 1000, event: event))
        lastAnchorSample = samples
    }

    // MARK: Source

    private func startSource() throws {
        try source.start(
            samples: { [weak self] block in self?.ingest(block) },
            events: { [weak self] event in self?.handle(event) })
        sourceRunning = true
    }

    private func stopSource() {
        source.stop()
        sourceRunning = false
    }

    private func restartSource() throws {
        stopSource()
        try startSource()
        guard let encoder, encoder.channels != source.channels else { return }
        do {
            let replacement = try OpusPacketEncoder(channels: source.channels)
            for packet in try encoder.finish() { try sink.phoneRecordingReceived(packet: packet) }
            try sink.phoneRecordingFormatChanged(preSkip: replacement.preSkip, channels: replacement.channels)
            self.encoder = replacement
        } catch {
            stopSource()
            throw error
        }
    }

    /// Loudness on a 60 dB scale, so speech reads about 0.5 to 0.9 and a quiet room near 0.
    static func level(of block: [Float]) -> Float {
        guard !block.isEmpty else { return 0 }
        let meanSquare = block.reduce(Float(0)) { $0 + $1 * $1 } / Float(block.count)
        let decibels = 10 * log10(max(meanSquare, 1e-9))
        return min(1, max(0, (decibels + 60) / 60))
    }
}
