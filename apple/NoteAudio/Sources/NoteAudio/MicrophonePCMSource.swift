import AVFoundation

#if os(iOS)
/// The iOS microphone adapter. Ask for microphone permission before calling PhoneRecorder.start().
@MainActor
public final class MicrophonePCMSource: PCMSource {
    public enum CaptureError: Error, Equatable, Sendable {
        case permissionRequired
        case inputUnavailable
    }

    public private(set) var channels = 1

    private let session = AVAudioSession.sharedInstance()
    private var engine: AVAudioEngine?
    private var observers: SessionObservers?
    private var captureID = UUID()
    private var ownsSession = false

    public init() {}

    public static func requestPermission() async -> Bool {
        await AVAudioApplication.requestRecordPermission()
    }

    public func start(
        samples: @escaping @MainActor ([Float]) -> Void,
        events: @escaping @MainActor (CaptureEvent) -> Void
    ) throws {
        guard engine == nil else { return }
        guard AVAudioApplication.shared.recordPermission == .granted else {
            throw CaptureError.permissionRequired
        }
        let wasActive = ownsSession
        do {
            if !ownsSession {
                #if compiler(>=6.2)
                    try session.setCategory(.playAndRecord, options: [.allowBluetoothHFP])
                #else
                    try session.setCategory(.playAndRecord, options: [.allowBluetooth])
                #endif
            }
            try session.setActive(true)
            ownsSession = true

            let engine = AVAudioEngine()
            let input = engine.inputNode
            let format = input.outputFormat(forBus: 0)
            guard format.sampleRate > 0, format.channelCount > 0,
                let conversion = InputConversion(from: format)
            else { throw CaptureError.inputUnavailable }

            let id = UUID()
            captureID = id
            input.installTap(onBus: 0, bufferSize: 1024, format: format, block: conversion.tap { [weak self] block in
                guard self?.captureID == id else { return }
                samples(block)
            })
            engine.prepare()
            do {
                try engine.start()
            } catch {
                input.removeTap(onBus: 0)
                throw error
            }
            channels = conversion.channels
            self.engine = engine

            if observers == nil {
                observers = SessionObservers(session: session) { [weak self] event in
                    guard let self, self.ownsSession else { return }
                    if event == .interruptionBegan { self.stop() }
                    events(event)
                }
            }
        } catch {
            if !wasActive { release() }
            throw error
        }
    }

    public func stop() {
        captureID = UUID()
        guard let engine else { return }
        engine.inputNode.removeTap(onBus: 0)
        engine.stop()
        self.engine = nil
    }

    public func release() {
        stop()
        observers = nil
        if ownsSession {
            ownsSession = false
            try? session.setActive(false, options: .notifyOthersOnDeactivation)
        }
    }
}

private final class SessionObservers {
    private var tokens: [any NSObjectProtocol] = []

    init(session: AVAudioSession, deliver: @escaping @MainActor (CaptureEvent) -> Void) {
        let center = NotificationCenter.default
        tokens.append(center.addObserver(
            forName: AVAudioSession.interruptionNotification, object: session, queue: nil
        ) { note in
            guard let type = note.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt,
                let interruption = AVAudioSession.InterruptionType(rawValue: type)
            else { return }
            let event: CaptureEvent
            switch interruption {
            case .began: event = .interruptionBegan
            case .ended:
                let raw = note.userInfo?[AVAudioSessionInterruptionOptionKey] as? UInt ?? 0
                event = .interruptionEnded(shouldResume: AVAudioSession.InterruptionOptions(rawValue: raw).contains(.shouldResume))
            @unknown default: return
            }
            DispatchQueue.main.async { deliver(event) }
        })
        tokens.append(center.addObserver(
            forName: AVAudioSession.routeChangeNotification, object: session, queue: nil
        ) { note in
            guard let raw = note.userInfo?[AVAudioSessionRouteChangeReasonKey] as? UInt,
                let reason = AVAudioSession.RouteChangeReason(rawValue: raw)
            else { return }
            switch reason {
            case .newDeviceAvailable, .oldDeviceUnavailable, .override, .noSuitableRouteForCategory, .routeConfigurationChange:
                DispatchQueue.main.async { deliver(.routeChanged) }
            default: break
            }
        })
    }

    deinit {
        for token in tokens { NotificationCenter.default.removeObserver(token) }
    }
}
#endif

/// One converter belongs to one engine tap. The tap serializes calls on the audio thread.
final class InputConversion: @unchecked Sendable {
    let channels: Int
    private let converter: AVAudioConverter
    private let format: AVAudioFormat
    private var scratch: AVAudioPCMBuffer?

    init?(from input: AVAudioFormat) {
        channels = Int(min(input.channelCount, 2))
        guard let output = AVAudioFormat(
            commonFormat: .pcmFormatFloat32,
            sampleRate: Double(OpusPacketEncoder.sampleRate),
            channels: AVAudioChannelCount(channels), interleaved: false
        ), let converter = AVAudioConverter(from: input, to: output) else { return nil }
        if input.channelCount > output.channelCount {
            converter.channelMap = (0..<channels).map { NSNumber(value: $0) }
        }
        self.format = output
        self.converter = converter
    }

    /// The engine calls the block on its audio thread. A closure written in a main-actor method would
    /// inherit that isolation, and Swift stops the process when such a closure runs on another thread.
    func tap(
        deliver: @escaping @MainActor ([Float]) -> Void
    ) -> @Sendable (AVAudioPCMBuffer, AVAudioTime) -> Void {
        { buffer, _ in
            guard let block = self.interleavedSamples(buffer), !block.isEmpty else { return }
            DispatchQueue.main.async { deliver(block) }
        }
    }

    func interleavedSamples(_ input: AVAudioPCMBuffer) -> [Float]? {
        let frames = Double(input.frameLength) * format.sampleRate / input.format.sampleRate
        let capacity = AVAudioFrameCount(frames.rounded(.up)) + 32
        if scratch?.frameCapacity ?? 0 < capacity {
            scratch = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: capacity)
        }
        guard let output = scratch else { return nil }
        output.frameLength = 0
        var error: NSError?
        // AVAudioConverter invokes the input block synchronously within this call.
        nonisolated(unsafe) var nextInput: AVAudioPCMBuffer? = input
        let status = converter.convert(to: output, error: &error) { _, state in
            guard let buffer = nextInput else {
                state.pointee = .noDataNow
                return nil
            }
            nextInput = nil
            state.pointee = .haveData
            return buffer
        }
        guard status != .error, let planes = output.floatChannelData else { return nil }
        let count = Int(output.frameLength)
        if channels == 1 {
            return Array(UnsafeBufferPointer(start: planes[0], count: count))
        }
        var interleaved = [Float](repeating: 0, count: count * channels)
        for frame in 0..<count {
            interleaved[frame * 2] = planes[0][frame]
            interleaved[frame * 2 + 1] = planes[1][frame]
        }
        return interleaved
    }
}
