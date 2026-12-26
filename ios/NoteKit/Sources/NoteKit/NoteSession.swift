import Foundation
import Observation

/// What `NoteSession` needs from a connected peripheral. The app implements it with CoreBluetooth;
/// tests implement it with a fake that replays notify sequences. Everything runs on the main actor,
/// so a notify is handled before the next one is delivered.
@MainActor
public protocol NotePeripheralTransport: AnyObject {
    /// `maximumWriteValueLength(for: .withoutResponse)`; iOS negotiates the MTU itself.
    var maximumWriteLength: Int { get }
    /// `canSendWriteWithoutResponse`. When false, hold writes until `.readyToWrite`.
    var canSendWriteWithoutResponse: Bool { get }
    var onEvent: (@MainActor (PeripheralEvent) -> Void)? { get set }
    /// Discover the service and characteristics, then enable notify. Answers `.notifyEnabled`.
    func discoverAndEnableNotify()
    func writeWithoutResponse(_ data: Data)
    /// Answers `.deviceInfo`.
    func readDeviceInfo()
    /// Answers `.batteryLevel`.
    func readBattery()
    func disconnect()
}

public enum PeripheralEvent: Sendable {
    case notifyEnabled
    case notification(Data)
    case deviceInfo(Data)
    case batteryLevel(Int)
    /// `peripheralIsReady(toSendWriteWithoutResponse:)`.
    case readyToWrite
    case failed(String)
    case disconnected(String?)
}

public enum RecordingOrigin: Equatable, Sendable {
    /// The app asked (A-flow).
    case app
    /// The device button asked (B-flow).
    case device
}

/// Receives the audio of one recording at a time.
@MainActor
public protocol NoteRecordingSink: AnyObject {
    /// The first audio arrived, so the device really is recording.
    func recordingBegan(quality: RecordQuality, origin: RecordingOrigin)
    func recordingReceived(frame: Data)
    func recordingDisconnected(paused: Bool)
    /// Stopped by either side, or the link dropped.
    func recordingEnded()
    func recordingIdentified(name: String, serial: Int, startedAt: Date, origin: RecordingOrigin, continuing: Bool)
    func recordingStopConfirmed(at: Date, durationMs: Int?)
    func recordingInterrupted(_ reason: NoteInterruption)
}

public enum NoteInterruption: String, Sendable {
    case connectionLost, controlUncertain, transportLoss, unknownOwner

    // Packet loss can remain the first interruption even after the link drops.
    public static func allowsOfflineStop(_ fragments: [(reason: String?, disconnectedAt: Int?)]) -> Bool {
        fragments.contains { ($0.disconnectedAt ?? 0) > 0 } && fragments.allSatisfy {
            $0.reason == connectionLost.rawValue || $0.reason == transportLoss.rawValue
        }
    }
}

public extension NoteRecordingSink {
    func recordingDisconnected(paused: Bool) {}
    func recordingIdentified(name: String, serial: Int, startedAt: Date, origin: RecordingOrigin, continuing: Bool) {}
    func recordingStopConfirmed(at: Date, durationMs: Int?) {}
    func recordingInterrupted(_ reason: NoteInterruption) {}
}

/// One connection to a Genspark Note, mirroring `NoteBleClient.kt`: notify, appkey, rtc and ostype,
/// then device info, battery and authsn. Commands go out write-without-response, one at a time as
/// CoreBluetooth allows.
@MainActor
@Observable
public final class NoteSession {
    public enum Link: Equatable, Sendable {
        case connecting
        /// The Note approved the appkey and confirmed binding if needed.
        case ready
        case disconnected(String)
    }

    public enum Auth: Equatable, Sendable {
        case pending
        case binding
        case bindingRejected(code: String)
        case approved
        case rejected(code: String)
        /// The device drops the link about 20 seconds after connect when the appkey is not approved.
        case droppedBeforeApproval

        public var bindingError: String? {
            guard case .bindingRejected = self else { return nil }
            return String(localized: "기기를 등록하지 못했어요. 기기를 다시 검색해 주세요.", bundle: .module,
                          comment: "Shown when a Note rejects registration")
        }
    }

    /// What went wrong on the link. The app turns each case into a message for people; the
    /// associated values are diagnostics.
    public enum Problem: Equatable, Sendable {
        /// iOS negotiated writes too short for the appkey frame.
        case linkTooSmall(maximumWrite: Int, required: Int)
        case authPacketUnavailable
        case commandTooLarge(bytes: Int)
        case streamCorrupted(String)
        /// CoreBluetooth reported an error during discovery or a write.
        case transport(String)
        /// A start got no audio within `startTimeout`.
        case startTimedOut
    }

    public enum Recording: Equatable, Sendable {
        case idle
        /// Only audio confirms a recording, even when the Note acknowledges the command.
        case starting(RecordingOrigin, RecordQuality)
        case recording(RecordingOrigin, RecordQuality)
        case paused(RecordingOrigin, RecordQuality)

        public var isActive: Bool { self != .idle }
    }

    public private(set) var link = Link.connecting
    public private(set) var auth = Auth.pending
    public private(set) var recording = Recording.idle
    public private(set) var frameCount = 0
    public private(set) var audioMs = 0
    public private(set) var batteryPercent: Int?
    public private(set) var authSN: String?
    public private(set) var deviceInfo: [String: String] = [:]
    /// True from a button-started recording (`devrec`) until the device stops it.
    public private(set) var deviceRecordingActive = false
    public private(set) var lastError: Problem?
    public private(set) var malformedNotifies = 0

    public private(set) var advertisement: NoteAdvertisement
    public var onBound: (@MainActor () -> Void)?

    /// Bytes one command write can carry, as iOS negotiated it.
    public var maximumWriteLength: Int { transport.maximumWriteLength }

    private let transport: any NotePeripheralTransport
    private let credentials: NoteCredentials
    private weak var sink: (any NoteRecordingSink)?
    private let now: @MainActor () -> Date
    private let approvalTimeout: Duration
    private let startTimeout: Duration
    private let adoptDelay: TimeInterval

    private struct Storage {
        let formatting: Bool
        var deleteName: String?
        let onNotification: (Data) -> Void
        let onInterrupted: (String) -> Void
        var formatSent = false
        var payloadBytes = 0

        mutating func accept(_ data: Data, prefix: String) {
            if payloadBytes > 0 {
                payloadBytes = max(0, payloadBytes - data.count)
            } else if let header = prefix.prefixMatch(of: #/\*DEV#(?:listreq#[0-9]+|opusfile#(?:[0-9]+#){2}[0-9]+)#([0-9]+)#[0-9]+#/#),
                let size = Int(header.1) {
                payloadBytes = max(0, size - (data.count - header.0.utf8.count))
            }
        }
    }

    private var storage: Storage?
    private var queue: [Data] = []
    private var reassembler = StreamReassembler()
    private var readsPending = false
    private var sinkActive = false
    private var lastStopAt: Date?
    private var approvalWatchdog: Task<Void, Never>?
    private var startAcknowledged = false
    private var startWatchdog: Task<Void, Never>?
    private var controlWatchdog: Task<Void, Never>?
    private var pendingControl: RecordAction?
    private var fileName: String?
    private var interruptionReported = false
    private var durationIncludesUnknownPauses = false
    private var startIntentAt: Date?
    private var hasStandardBattery = false

    /// - Parameters:
    ///   - approvalTimeout: how long the Note may take to answer the appkey before the link is dropped.
    ///   - startTimeout: how long a start waits for audio before giving up.
    ///   - adoptDelay: after a stop, audio that keeps arriving for this long is a leftover burst, not
    ///     a new recording.
    public init(
        advertisement: NoteAdvertisement, transport: any NotePeripheralTransport,
        credentials: NoteCredentials, sink: any NoteRecordingSink,
        now: @escaping @MainActor () -> Date = { Date() },
        approvalTimeout: Duration = .seconds(15), startTimeout: Duration = .seconds(5), adoptDelay: TimeInterval = 2
    ) {
        self.advertisement = advertisement
        self.transport = transport
        self.credentials = credentials
        self.sink = sink
        self.now = now
        self.approvalTimeout = approvalTimeout
        self.startTimeout = startTimeout
        self.adoptDelay = adoptDelay
        transport.onEvent = { [weak self] event in self?.handle(event) }
    }

    /// Starts discovery. `.notifyEnabled` continues with the handshake.
    public func begin() {
        transport.discoverAndEnableNotify()
    }

    // MARK: Commands

    public var storageInProgress: Bool { storage != nil }
    public var storageFormatting: Bool { storage?.formatting == true }
    public var supportsWifiTransfer: Bool {
        advertisement.hasAbility(.wifi) && advertisement.abilities & (1 << 22) != 0
    }

    public func beginStorage(
        formatting: Bool, deleteName: String? = nil, onNotification: @escaping (Data) -> Void, onInterrupted: @escaping (String) -> Void
    ) -> Bool {
        guard link == .ready, recording == .idle, !deviceRecordingActive, storage == nil else { return false }
        storage = Storage(formatting: formatting, deleteName: deleteName, onNotification: onNotification, onInterrupted: onInterrupted)
        return true
    }

    public func manageNote(_ action: String) -> Bool {
        guard let active = storage, !active.formatting, !active.formatSent, active.deleteName == nil,
              advertisement.sku == "602", advertisement.protocolVersion == 24, advertisement.isBound,
              recording == .idle, !deviceRecordingActive else { return false }
        let command: String
        switch action {
        case "reset": command = "*APP#default#"
        case "unbind": command = "*APP#unbound#1#"
        default: return false
        }
        storage?.formatSent = true
        enqueue(Data(command.utf8))
        return true
    }

    public func sendStorage(_ command: String) -> Bool {
        guard let active = storage, command.utf8.count <= maximumWriteLength else { return false }
        if active.formatting {
            guard !active.formatSent, command == "*APP#format#" else { return false }
            storage?.formatSent = true
        } else if let match = command.wholeMatch(of: #/\*APP#delfile#[0-9]+#([A-Za-z0-9_.-]{1,60})#/#) {
            guard active.deleteName == String(match.1), recording == .idle, !deviceRecordingActive else { return false }
            storage?.deleteName = nil
        } else {
            guard Self.isStorageRead(command) else { return false }
            if command == "*APP#wifi#1#", !supportsWifiTransfer { return false }
        }
        storage?.payloadBytes = 0
        enqueue(Data(command.utf8))
        return true
    }

    public func endStorage(cancel: Bool, canWrite: Bool = true) {
        guard let active = storage else { return }
        storage = nil
        if cancel {
            queue.removeAll {
                let command = String(decoding: $0, as: UTF8.self)
                return Self.isStorageRead(command) || ["*APP#format#", "*APP#default#", "*APP#unbound#1#"].contains(command) || command.hasPrefix("*APP#delfile#")
            }
            if canWrite, !active.formatting { send(.app("filecmd", 0), urgent: true) }
        }
    }

    private static func isStorageRead(_ command: String) -> Bool {
        command.wholeMatch(of: #/\*APP#(mem|getlist|wifi#[01]|listreq#[012]#[0-9]+|opusfile#[012]#[0-9]+#[0-9]+#0#0)#/#) != nil
    }

    private func interruptStorage(_ message: String, canWrite: Bool = true) {
        let active = storage
        endStorage(cancel: true, canWrite: canWrite)
        active?.onInterrupted(message)
    }

    public func startRecording(quality: RecordQuality = .khz32) {
        guard link == .ready, recording == .idle else { return }
        if storage?.formatting == true { return }
        interruptStorage("The Note started recording.")
        startIntentAt = now()
        recording = .starting(.app, quality)
        let command = RecordCommand.frame(.start, quality: quality)
        startAcknowledged = false
        let clock = ContinuousClock()
        let deadline = clock.now + startTimeout
        startWatchdog = Task {
            // A freshly bound Note can ignore the first few starts.
            while !Task.isCancelled {
                let next = self.startAcknowledged ? deadline : min(deadline, clock.now + .seconds(1))
                try? await clock.sleep(until: next)
                guard !Task.isCancelled else { return }
                if clock.now >= deadline {
                    self.startTimedOut()
                    return
                }
                if !self.startAcknowledged, self.transport.canSendWriteWithoutResponse, self.queue.isEmpty {
                    self.send(command)
                }
            }
        }
        send(command)
    }

    public func stopRecording() {
        guard let quality = recording.quality else { return }
        guard pendingControl != .stop else { return }
        let identified = fileName != nil
        if identified { awaitControl(.stop) }
        send(RecordCommand.frame(.stop, quality: quality))
        if !identified { finishRecording() }
    }

    public func pauseRecording() {
        guard pendingControl != .stop, case .recording(let origin, let quality) = recording else { return }
        recording = .paused(origin, quality)
        durationIncludesUnknownPauses = true
        if fileName != nil { awaitControl(.pause) }
        send(RecordCommand.frame(.pause, quality: quality))
    }

    public func resumeRecording() {
        guard pendingControl != .stop, case .paused(let origin, let quality) = recording else { return }
        recording = .recording(origin, quality)
        if fileName != nil { awaitControl(.resume) }
        send(RecordCommand.frame(.resume, quality: quality))
    }

    public func disconnect() {
        interruptStorage("Disconnected.", canWrite: false)
        if recording.isActive {
            if recording.origin == .app { stopRecording() }
            finishRecording(interrupted: .controlUncertain)
        }
        transport.disconnect()
    }

    /// The app is exiting and nothing will receive audio. A recording the app started is stopped,
    /// since the app was its only receiver. One the device button started stays running on the
    /// device, which keeps it and saves it when the button stops it. Either way the local file is
    /// sealed now, then the link is dropped.
    public func appWillTerminate() {
        interruptStorage("Disconnected.", canWrite: false)
        if recording.origin == .app {
            stopRecording()
            finishRecording(interrupted: .controlUncertain)
        } else {
            finishRecording(interrupted: .connectionLost)
        }
        transport.disconnect()
    }

    // MARK: Events

    public func handle(_ event: PeripheralEvent) {
        switch event {
        case .notifyEnabled:
            handshake()
        case .notification(let data):
            handleNotification(data)
        case .deviceInfo(let data):
            handleDeviceInfo(data)
        case .batteryLevel(let level):
            if let valid = Self.validBattery(level) {
                batteryPercent = valid
                hasStandardBattery = true
            }
        case .readyToWrite:
            flush()
        case .failed(let message):
            interruptStorage(message, canWrite: false)
            startWatchdog?.cancel()
            lastError = .transport(message)
            transport.disconnect()
        case .disconnected(let reason):
            interruptStorage("The link to the Note was lost.", canWrite: false)
            if recording.isActive {
                if case .paused = recording { sink?.recordingDisconnected(paused: true) }
                else { sink?.recordingDisconnected(paused: false) }
            }
            finishRecording(interrupted: pendingControl == nil ? .connectionLost : .controlUncertain)
            queue.removeAll()
            if approvalWatchdog != nil { auth = .droppedBeforeApproval }
            approvalWatchdog?.cancel()
            approvalWatchdog = nil
            link = .disconnected(reason ?? String(localized: "연결이 끊어졌어요.", bundle: .module, comment: "Why the Note device link ended when the transport gave no reason"))
        }
    }

    /// A device that is recording has charge, so 0 means "not reported", and anything over 100 is
    /// not a percentage.
    static func validBattery(_ level: Int) -> Int? { (1...100).contains(level) ? level : nil }

    // MARK: Handshake

    private func handshake() {
        link = .connecting
        auth = .pending
        // The largest command is the appkey frame, so a link that cannot carry it cannot authenticate.
        let largest = "*APP#appkey#".utf8.count + AppKeyAuth.packetLength + 1
        guard transport.maximumWriteLength >= largest else {
            lastError = .linkTooSmall(maximumWrite: transport.maximumWriteLength, required: largest)
            transport.disconnect()
            return
        }
        let ad = advertisement
        if ad.deviceType == 1 { send(.app("switch")) }
        if let packet = AppKeyAuth.packet(credentials: credentials) {
            send(.appBinary("appkey", packet))
        } else {
            lastError = .authPacketUnavailable
        }
        // algkey is 16 random bytes with no `#`, so the device's frame parser cannot split it.
        if ad.deviceType == 1 || ad.hasAbility(.meetingNoiseReduction) {
            var key = (0..<16).map { _ in UInt8.random(in: 0...255) }
            while key.contains(0x23) { key = (0..<16).map { _ in UInt8.random(in: 0...255) } }
            send(.appBinary("algkey", Data(key)))
        }
        if ad.deviceType == 1 || ad.hasAbility(.rtc) {
            send(.app("rtc", Int(now().timeIntervalSince1970)))
        }
        if ad.protocolVersion >= 17 { send(.app("ostype", 0)) }
        // The info read and the status queries wait until the write queue is empty, so GATT
        // operations do not overlap.
        readsPending = true
        flush()
        approvalWatchdog?.cancel()
        approvalWatchdog = Task { [approvalTimeout] in
            // Audio shows the Note is alive, so a recording is not cut short.
            repeat { try? await Task.sleep(for: approvalTimeout) } while !Task.isCancelled && self.sinkActive
            guard !Task.isCancelled else { return }
            // A silent Note does not drop the link itself, and a new link can make it answer again.
            self.transport.disconnect()
        }
    }

    private func handleApproval(code: String) {
        if case .disconnected = link { return }
        if code == "0", !advertisement.isBound {
            guard auth == .pending else { return }
            auth = .binding
            send(.app("bound", 1))
            return
        }
        finishApproval(code == "0" ? .approved : .rejected(code: code))
    }

    private func finishApproval(_ result: Auth) {
        approvalWatchdog?.cancel()
        approvalWatchdog = nil
        auth = result
        link = result == .approved ? .ready : .connecting
    }

    private func handleDeviceInfo(_ data: Data) {
        let csv = String(decoding: data, as: UTF8.self).trimmingCharacters(in: CharacterSet(charactersIn: "\0"))
        let fields = csv.split(separator: ",", omittingEmptySubsequences: false).map(String.init)
        guard fields.count >= 7 else { return }
        let names = ["role", "leftMac", "rightMac", "caseMac", "authSN", "labelSN", "wifiMac"]
        deviceInfo = Dictionary(uniqueKeysWithValues: zip(names, fields))
    }

    // MARK: Writes

    private func send(_ frame: NoteFrame, urgent: Bool = false) {
        enqueue(frame.encoded(), urgent: urgent)
    }

    private func enqueue(_ data: Data, urgent: Bool = false) {
        if urgent { queue.insert(data, at: 0) } else { queue.append(data) }
        flush()
    }

    private func flush() {
        while let next = queue.first, transport.canSendWriteWithoutResponse {
            queue.removeFirst()
            guard next.count <= transport.maximumWriteLength else {
                lastError = .commandTooLarge(bytes: next.count)
                continue
            }
            transport.writeWithoutResponse(next)
        }
        if queue.isEmpty, readsPending {
            readsPending = false
            transport.readDeviceInfo()
            transport.readBattery()
            send(.app("battery"))
            send(.app("authsn"))
        }
    }

    // MARK: Notifications

    private func handleNotification(_ data: Data) {
        if let storage {
            let prefix = String(decoding: data.prefix(80), as: UTF8.self)
            let deviceIntent = data.count <= 80 &&
                prefix.wholeMatch(of: #/\*DEV#devrec#[0-3]#[0-9]+#(?:[0-9]+#)?/#) != nil
            let liveStream = storage.payloadBytes == 0 && StreamReassembler.isStreamHeader(data) &&
                (lastStopAt.map { now().timeIntervalSince($0) >= adoptDelay } ?? true)
            let activeRecording = storage.payloadBytes == 0 && (prefix.hasPrefix("*DEV#record#1#") || prefix.hasPrefix("*DEV#record#3#"))
            if deviceIntent || liveStream || activeRecording {
                interruptStorage("The Note started recording.")
            } else {
                self.storage?.accept(data, prefix: prefix)
                storage.onNotification(data)
                return
            }
        }
        if !data.starts(with: Array("*DEV#".utf8)) {
            // Raw continuation of a stream burst.
            deliver(reassemble { try reassembler.append(data) })
        } else if StreamReassembler.isStreamHeader(data) {
            if reassembler.isAssembling { reportInterruption(.transportLoss) }
            deliver(reassemble { try reassembler.begin(data) })
        } else if let frame = NoteFrame.parse(data) {
            handleDevFrame(frame)
        } else {
            malformedNotifies += 1
        }
    }

    private func reassemble(_ step: () throws -> [Data]) -> [Data] {
        do {
            return try step()
        } catch {
            malformedNotifies += 1
            lastError = .streamCorrupted(String(describing: error))
            reportInterruption(.transportLoss)
            return []
        }
    }

    private func handleDevFrame(_ frame: NoteFrame) {
        switch frame.command {
        case "appkey":
            handleApproval(code: frame.text.first ?? "")
        case "bound":
            guard auth == .binding else { return }
            guard frame.text == ["0", "1"] else {
                finishApproval(.bindingRejected(code: frame.text.joined(separator: "#")))
                transport.disconnect()
                return
            }
            advertisement.flags |= 0x40
            onBound?()
            finishApproval(.approved)
        case "record":
            handleRecordAcknowledgement(frame)
        case "devrec":
            guard let intent = DeviceRecordIntent(frame) else {
                malformedNotifies += 1
                return
            }
            handleDeviceIntent(intent)
        case "battery":
            // The standard Battery Service is the reading to trust. This frame's arguments are not
            // documented (a first argument of 0 would read as "0%"), so it only fills in until the
            // standard reading arrives, and only when it is a plausible percentage.
            if !hasStandardBattery, let level = frame.int(at: 0), let valid = Self.validBattery(level) {
                batteryPercent = valid
            }
        case "authsn":
            authSN = frame.text.first
        default:
            break
        }
    }

    /// B-flow. The device waits for its own values echoed back as a record command, so the ACK goes
    /// to the front of the queue before anything else is decided.
    private func handleDeviceIntent(_ intent: DeviceRecordIntent) {
        send(intent.autoAck, urgent: true)
        switch intent.action {
        case .start:
            deviceRecordingActive = true
            if recording == .idle {
                startIntentAt = now()
                recording = .starting(.device, intent.quality)
                startWatchdog = Task {
                    try? await Task.sleep(for: startTimeout)
                    if !Task.isCancelled { self.startTimedOut() }
                }
            }
        case .stop:
            deviceRecordingActive = false
            if pendingControl != nil, pendingControl != .stop { reportInterruption(.controlUncertain) }
            if fileName != nil { sink?.recordingStopConfirmed(at: now(), durationMs: nil) }
            finishRecording()
        case .pause:
            durationIncludesUnknownPauses = true
            if case .recording(let origin, let quality) = recording { recording = .paused(origin, quality) }
        case .resume:
            if case .paused(let origin, let quality) = recording { recording = .recording(origin, quality) }
        }
    }

    // MARK: Recording

    private func handleRecordAcknowledgement(_ frame: NoteFrame) {
        guard let code = frame.int(at: 0), let action = RecordAction(rawValue: code) else { return }
        let fields = frame.text
        if fields.count == 7, let elapsed = frame.int(at: 4), elapsed >= 0,
            let serial = frame.int(at: 5), serial >= 0,
            fields[6].wholeMatch(of: #/[A-Za-z0-9_-]+\.[A-Za-z0-9]+/#) != nil,
            fileName == nil, action == .start || action == .resume {
            let startedAt = now().addingTimeInterval(-Double(elapsed) / 1000)
            let continuing = action == .resume || (startIntentAt.map { startedAt.timeIntervalSince($0) < -1 } ?? true)
            durationIncludesUnknownPauses = durationIncludesUnknownPauses || continuing
            if recording == .idle {
                if let stopped = lastStopAt, now().timeIntervalSince(stopped) < adoptDelay { return }
                let mode = frame.int(at: 1).flatMap(RecordQuality.init(rawValue:)) ?? .khz32
                recording = .starting(.device, mode)
                deviceRecordingActive = true
                startWatchdog = Task {
                    try? await Task.sleep(for: startTimeout)
                    if !Task.isCancelled { self.startTimedOut() }
                }
            }
            fileName = fields[6]
            sink?.recordingIdentified(
                name: fields[6], serial: serial, startedAt: startedAt,
                origin: recording.origin ?? .device, continuing: continuing)
        }
        if action == .start { startAcknowledged = true }
        if action == pendingControl, fields.count < 7 || fields[6] == fileName {
            controlWatchdog?.cancel()
            pendingControl = nil
        }
        if action == .stop, recording.isActive, fileName == nil || fields.count < 7 || fields[6] == fileName {
            deviceRecordingActive = false
            if pendingControl != nil || fileName != nil && fields.count < 7 {
                reportInterruption(.controlUncertain)
            }
            if fileName != nil {
                let elapsed = durationIncludesUnknownPauses ? nil : frame.int(at: 4).flatMap { $0 > 0 ? $0 : nil }
                sink?.recordingStopConfirmed(at: now(), durationMs: elapsed)
            }
            finishRecording()
        }
    }

    private func awaitControl(_ action: RecordAction) {
        if pendingControl != nil { reportInterruption(.controlUncertain) }
        controlWatchdog?.cancel()
        pendingControl = action
        controlWatchdog = Task {
            try? await Task.sleep(for: .seconds(3))
            guard !Task.isCancelled else { return }
            self.pendingControl = nil
            if action == .stop {
                self.deviceRecordingActive = false
                self.finishRecording(interrupted: .controlUncertain)
            } else {
                self.reportInterruption(.controlUncertain)
            }
        }
    }

    private func reportInterruption(_ reason: NoteInterruption) {
        guard recording.isActive, sinkActive || fileName != nil,
            !interruptionReported || reason == .controlUncertain else { return }
        interruptionReported = true
        sink?.recordingInterrupted(reason)
    }

    private func deliver(_ frames: [Data]) {
        for frame in frames {
            guard confirmRecording() else { continue }
            guard case .recording = recording else { continue }  // paused
            frameCount += 1
            audioMs += ((try? OpusTOC.samples(frame)) ?? 0) / 48
            sink?.recordingReceived(frame: frame)
        }
    }

    /// Audio proves the recording started. Returns false for audio that belongs to nothing.
    private func confirmRecording() -> Bool {
        switch recording {
        case .recording, .paused:
            return true
        case .starting(let origin, let quality):
            startWatchdog?.cancel()
            recording = .recording(origin, quality)
        case .idle:
            // A button recording the app did not hear start (for instance after the app was
            // relaunched into a live connection), but not the tail of one just stopped.
            if let stopped = lastStopAt, now().timeIntervalSince(stopped) < adoptDelay { return false }
            recording = .recording(.device, .khz32)
            deviceRecordingActive = true
        }
        frameCount = 0
        audioMs = 0
        sinkActive = true
        if case .recording(let origin, let quality) = recording {
            sink?.recordingBegan(quality: quality, origin: origin)
        }
        return true
    }

    private func finishRecording(interrupted: NoteInterruption? = nil) {
        startWatchdog?.cancel()
        reassembler = StreamReassembler()
        controlWatchdog?.cancel()
        pendingControl = nil
        if recording.isActive { lastStopAt = now() }
        if let interrupted { reportInterruption(interrupted) }
        recording = .idle
        if sinkActive || fileName != nil {
            sinkActive = false
            sink?.recordingEnded()
        }
        fileName = nil
        interruptionReported = false
        durationIncludesUnknownPauses = false
        startIntentAt = nil
    }

    private func startTimedOut() {
        guard case .starting = recording else { return }
        deviceRecordingActive = false
        finishRecording(interrupted: .controlUncertain)
        lastError = .startTimedOut
    }
}

extension NoteSession.Recording {
    var quality: RecordQuality? {
        switch self {
        case .idle: nil
        case .starting(_, let q), .recording(_, let q), .paused(_, let q): q
        }
    }

    var origin: RecordingOrigin? {
        switch self {
        case .idle: nil
        case .starting(let o, _), .recording(let o, _), .paused(let o, _): o
        }
    }
}
