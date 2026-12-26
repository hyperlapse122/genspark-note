import Foundation
import Testing

@testable import NoteKit

@MainActor
final class FakeTransport: NotePeripheralTransport {
    var maximumWriteLength = 185
    var canSendWriteWithoutResponse = true
    var onEvent: (@MainActor (PeripheralEvent) -> Void)?
    private(set) var writes: [Data] = []
    private(set) var calls: [String] = []

    func discoverAndEnableNotify() { calls.append("discover") }
    func writeWithoutResponse(_ data: Data) {
        writes.append(data)
        calls.append("write")
    }
    func readDeviceInfo() { calls.append("readInfo") }
    func readBattery() { calls.append("readBattery") }
    func disconnect() { calls.append("disconnect") }

    var writeTexts: [String] { writes.map(\.text) }

    func notify(_ data: Data) { onEvent?(.notification(data)) }
    func notify(_ text: String) { notify(Data(ascii: text)) }
    func send(_ event: PeripheralEvent) { onEvent?(event) }
}

@MainActor
final class RecordingSink: NoteRecordingSink {
    private(set) var disconnectedPaused = false
    func recordingDisconnected(paused: Bool) { disconnectedPaused = paused }
    private(set) var events: [String] = []
    private(set) var frames: [Data] = []
    private(set) var files: [(String, Date, RecordingOrigin, Bool)] = []
    private(set) var interruptions: [NoteInterruption] = []
    func recordingBegan(quality: RecordQuality, origin: RecordingOrigin) {
        events.append("began \(quality.rawValue) \(origin)")
    }
    /// Runs inside each delivery, the way the app's recorder reacts to a failed write.
    var onFrame: (() -> Void)?
    func recordingReceived(frame: Data) {
        frames.append(frame)
        events.append("frame")
        onFrame?()
    }
    func recordingEnded() { events.append("ended") }
    func recordingIdentified(name: String, serial: Int, startedAt: Date, origin: RecordingOrigin, continuing: Bool) {
        files.append((name, startedAt, origin, continuing))
    }
    func recordingInterrupted(_ reason: NoteInterruption) { interruptions.append(reason) }
}

@MainActor
struct NoteSessionTests {
    let transport = FakeTransport()
    let sink = RecordingSink()
    let session: NoteSession
    private let fixedNow = Date(timeIntervalSince1970: 1_800_000_000)

    init(
        sku: String = "602", flags: UInt8 = 0x40, proto: UInt8 = 24, approvalTimeout: Duration = .seconds(30),
        startTimeout: Duration = .seconds(30),
        clock: Date? = nil
    ) throws {
        let ad = try #require(
            AdParser.parse(manufacturerData: manufacturerData(sku: sku, flags: flags, proto: proto), localName: "SecondBrain Note"))
        let when = clock ?? Date(timeIntervalSince1970: 1_800_000_000)
        session = NoteSession(
            advertisement: ad, transport: transport, credentials: testCredentials, sink: sink,
            now: { when }, approvalTimeout: approvalTimeout, startTimeout: startTimeout)
    }

    /// The link is up and the handshake is sent, but the Note has not answered it.
    private func openLink() {
        session.begin()
        transport.send(.notifyEnabled)
    }

    private func connect() {
        openLink()
        transport.notify("*DEV#appkey#0#")
    }

    @Test func storageReceivesBinaryContinuationsAndYieldsToTheDeviceButton() {
        connect()
        var notifications: [Data] = []
        var interrupted = false
        #expect(session.beginStorage(
            formatting: false, onNotification: { notifications.append($0) },
            onInterrupted: { _ in interrupted = true }))
        #expect(!session.sendStorage("*APP#format#"))
        #expect(!session.sendStorage("*APP#opusfile#0#1#1#1#0#"))
        #expect(session.sendStorage("*APP#opusfile#0#1#1#0#0#"))
        let payload = Data(ascii: "*DEV#stream#40#40#")
        transport.notify("*DEV#opusfile#1#1#1#\(payload.count)#0#")
        transport.notify(payload)
        #expect(notifications.last == payload)
        #expect(session.storageInProgress)
        transport.notify("*DEV#devrec#1#0#0#")
        #expect(interrupted)
        #expect(!session.storageInProgress)
        #expect(session.recording == .starting(.device, .khz8))
    }

    @Test(arguments: ["reset", "unbind"])
    func managementIsSingleUseAndCannotBeSentAsARead(action: String) {
        connect()
        let frame = action == "reset" ? "*APP#default#" : "*APP#unbound#1#"
        #expect(!session.manageNote(action))
        #expect(session.beginStorage(formatting: false, onNotification: { _ in }, onInterrupted: { _ in }))
        #expect(!session.sendStorage(frame))
        #expect(!session.manageNote("unsupported"))
        #expect(session.manageNote(action))
        #expect(!session.manageNote(action))
        #expect(transport.writeTexts.filter { $0 == frame }.count == 1)
    }

    @Test func deleteRequiresExactGrantAndCannotRepeat() {
        connect()
        let command = "*APP#delfile#2#file.raw#"
        #expect(session.beginStorage(formatting: false, onNotification: { _ in }, onInterrupted: { _ in }))
        #expect(!session.sendStorage(command))
        session.endStorage(cancel: false)
        #expect(session.beginStorage(formatting: false, deleteName: "file.raw", onNotification: { _ in }, onInterrupted: { _ in }))
        #expect(!session.sendStorage("*APP#delfile#2#other.raw#"))
        #expect(session.sendStorage(command))
        #expect(!session.sendStorage(command))
    }

    @Test func formatSendsAtMostOnceAndQueuedFormatIsDroppedOnDisconnect() {
        connect()
        #expect(session.beginStorage(formatting: true, onNotification: { _ in }, onInterrupted: { _ in }))
        #expect(session.sendStorage("*APP#format#"))
        #expect(!session.sendStorage("*APP#format#"))
        session.endStorage(cancel: false)
        #expect(transport.writeTexts.filter { $0 == "*APP#format#" }.count == 1)

        transport.canSendWriteWithoutResponse = false
        #expect(session.beginStorage(formatting: true, onNotification: { _ in }, onInterrupted: { _ in }))
        #expect(session.sendStorage("*APP#format#"))
        session.disconnect()
        transport.canSendWriteWithoutResponse = true
        transport.send(.readyToWrite)
        #expect(transport.writeTexts.filter { $0 == "*APP#format#" }.count == 1)
    }

    // MARK: Handshake

    @Test func handshakeFollowsTheKotlinOrderForAnEarbud() throws {
        connect()
        #expect(transport.calls.first == "discover")
        let w = transport.writes
        #expect(w[0] == Data(ascii: "*APP#switch#"))
        #expect(w[1].starts(with: Data(ascii: "*APP#appkey#")) && w[1].count == 45)
        #expect(w[2].starts(with: Data(ascii: "*APP#algkey#")) && w[2].count == 12 + 16 + 1)
        #expect(w[3] == Data(ascii: "*APP#rtc#1800000000#"))
        #expect(w[4] == Data(ascii: "*APP#ostype#0#"))
        #expect(Array(transport.writeTexts.suffix(2)) == ["*APP#battery#", "*APP#authsn#"])
        // The info and battery reads follow the setup writes and precede the status queries.
        let afterSetup = transport.calls.drop { $0 != "readInfo" }
        #expect(Array(afterSetup.prefix(2)) == ["readInfo", "readBattery"])
        #expect(w.count == 7)
        #expect(session.link == .ready)
        #expect(session.auth == .approved)
    }

    @Test func aFreshNoteNeedsBindingAfterAppKeyApproval() throws {
        let fresh = try NoteSessionTests(flags: 0)
        var saved = manufacturerData(flags: 0x81)
        fresh.session.onBound = { AdParser.markBound(&saved) }
        fresh.openLink()
        fresh.transport.notify("*DEV#bound#0#1#")
        #expect(fresh.session.auth == .pending)
        fresh.transport.notify("*DEV#appkey#0#")
        fresh.transport.notify("*DEV#appkey#0#")
        #expect(fresh.transport.writeTexts.filter { $0 == "*APP#bound#1#" }.count == 1)
        #expect(fresh.session.link == .connecting)
        fresh.session.startRecording()
        #expect(fresh.session.recording == .idle)
        #expect(saved == manufacturerData(flags: 0x81))
        fresh.transport.notify("*DEV#bound#0#1#")
        #expect(fresh.session.link == .ready)
        #expect(fresh.session.auth == .approved)
        #expect(fresh.session.advertisement.isBound)
        #expect(saved == manufacturerData(flags: 0xc1))
    }

    @Test(arguments: ["*DEV#bound#1#1#", "*DEV#bound#0#0#", "*DEV#bound#0#"])
    func failedBindingDropsTheLink(reply: String) throws {
        let fresh = try NoteSessionTests(flags: 0)
        fresh.connect()
        fresh.transport.notify(reply)
        fresh.transport.notify("*DEV#bound#0#1#")
        #expect(fresh.transport.calls.last == "disconnect")
        #expect(fresh.session.link != .ready)
        #expect(!fresh.session.advertisement.isBound)
        #expect(fresh.session.auth.bindingError != nil)
    }

    @Test func unansweredBindingStillTimesOut() async throws {
        let fresh = try NoteSessionTests(flags: 0, approvalTimeout: .milliseconds(20))
        fresh.connect()
        let deadline = ContinuousClock.now + .seconds(2)
        while fresh.transport.calls.last != "disconnect", ContinuousClock.now < deadline {
            try await Task.sleep(for: .milliseconds(10))
        }
        #expect(fresh.transport.calls.last == "disconnect")
    }

    @Test func theAppKeyFrameCarriesAValidPacketWithoutHashBytes() throws {
        connect()
        let appkey = transport.writes[1]
        let payload = appkey.dropFirst(12).dropLast()
        #expect(payload.count == 32)
        #expect(!payload.contains(0x23))
        #expect(AppKeyAuth.appKey(inPacket: Data(payload), credentials: testCredentials) == testCredentials.appKey)
        #expect(!transport.writes[2].dropFirst(12).dropLast().contains(0x23))
    }

    @Test func otherSkusSkipEarbudOnlySetup() throws {
        let other = try NoteSessionTests(sku: "601")
        other.session.begin()
        other.transport.send(.notifyEnabled)
        let writes = other.transport.writeTexts
        #expect(!writes.contains("*APP#switch#"))
        #expect(!writes.contains { $0.hasPrefix("*APP#algkey#") })
        #expect(writes[0].hasPrefix("*APP#appkey#"))
        // Ability bit 25 (rtc) is set in the synthetic advertisement.
        #expect(writes.contains("*APP#rtc#1800000000#"))
    }

    @Test func writesWaitForCoreBluetoothToBeReady() {
        transport.canSendWriteWithoutResponse = false
        connect()
        #expect(transport.writes.isEmpty)
        transport.canSendWriteWithoutResponse = true
        transport.send(.readyToWrite)
        #expect(transport.writes.count == 7)
        #expect(transport.writeTexts.first == "*APP#switch#")
    }

    @Test func writesResumeInOrderAfterBackpressureMidQueue() {
        connect()
        transport.canSendWriteWithoutResponse = false
        session.startRecording()
        session.stopRecording()
        #expect(!transport.writeTexts.contains("*APP#record#1#2#1#"))
        transport.canSendWriteWithoutResponse = true
        transport.send(.readyToWrite)
        #expect(Array(transport.writeTexts.suffix(2)) == ["*APP#record#1#2#1#", "*APP#record#0#2#1#"])
    }

    @Test func refusesALinkThatCannotCarryTheAppKeyFrame() {
        transport.maximumWriteLength = 20
        connect()
        #expect(transport.writes.isEmpty)
        #expect(transport.calls.contains("disconnect"))
        #expect(session.lastError == .linkTooSmall(maximumWrite: 20, required: "*APP#appkey#".utf8.count + AppKeyAuth.packetLength + 1))
    }

    @Test func `A Note that takes the link but answers nothing is not ready`() {
        openLink()
        transport.send(.batteryLevel(100))
        #expect(session.link == .connecting)
        session.startRecording()
        #expect(session.recording == .idle)
        transport.notify("*DEV#appkey#0#")
        #expect(session.link == .ready)
    }

    @Test func `An unanswered handshake drops the link`() async throws {
        let quick = try NoteSessionTests(approvalTimeout: .milliseconds(20))
        quick.openLink()
        let clock = ContinuousClock()
        let deadline = clock.now + .seconds(2)
        while quick.transport.calls.last != "disconnect", clock.now < deadline {
            try await Task.sleep(for: .milliseconds(10))
        }
        #expect(quick.transport.calls.last == "disconnect")
        quick.transport.send(.disconnected(nil))
        #expect(quick.session.auth == .droppedBeforeApproval)
    }

    @Test func `A recording that arrives before the approval is not cut short`() async throws {
        let quick = try NoteSessionTests(approvalTimeout: .milliseconds(20))
        quick.openLink()
        for packet in quick.burst(frames: 1) { quick.transport.notify(packet) }
        #expect(quick.session.recording.isActive)
        try await Task.sleep(for: .milliseconds(100))
        #expect(!quick.transport.calls.contains("disconnect"))
    }

    @Test func `An approved Note does not time out, even after a second handshake`() async throws {
        let quick = try NoteSessionTests(approvalTimeout: .milliseconds(20))
        quick.openLink()
        quick.transport.onEvent?(.notifyEnabled)
        quick.transport.notify("*DEV#appkey#0#")
        try await Task.sleep(for: .milliseconds(100))
        #expect(!quick.transport.calls.contains("disconnect"))
        #expect(quick.session.link == .ready)
    }

    @Test func `A Note that rejects the appkey is not ready`() {
        openLink()
        transport.notify("*DEV#appkey#5#")
        #expect(session.link == .connecting)
    }

    @Test func approvalAndRejectionAreReportedFromTheAppKeyAck() {
        openLink()
        transport.notify("*DEV#appkey#0#")
        #expect(session.auth == .approved)
        transport.notify("*DEV#appkey#5#")
        #expect(session.auth == .rejected(code: "5"))
    }

    @Test func aDropBeforeApprovalIsTheTwentySecondRule() {
        openLink()
        transport.send(.disconnected("status 19"))
        #expect(session.auth == .droppedBeforeApproval)
        #expect(session.link == .disconnected("status 19"))
    }

    @Test func aDropAfterApprovalKeepsTheApproval() {
        connect()
        transport.notify("*DEV#appkey#0#")
        transport.send(.disconnected(nil))
        #expect(session.auth == .approved)
    }

    @Test func collectsDeviceStatus() {
        connect()
        transport.send(.deviceInfo(Data(ascii: "1,aa,bb,cc,SN123,LBL,ww\0")))
        transport.send(.batteryLevel(87))
        transport.notify("*DEV#authsn#SN123#")
        #expect(session.deviceInfo["authSN"] == "SN123")
        #expect(session.deviceInfo["wifiMac"] == "ww")
        #expect(session.batteryPercent == 87)
        #expect(session.authSN == "SN123")
        // The standard Battery Service reading wins over the undocumented DEV frame.
        transport.notify("*DEV#battery#64#")
        #expect(session.batteryPercent == 87)
        transport.send(.batteryLevel(85))
        #expect(session.batteryPercent == 85)
    }

    @Test func aZeroBatteryReadingIsNotAReading() {
        connect()
        transport.notify("*DEV#battery#0#")
        #expect(session.batteryPercent == nil)
        transport.send(.batteryLevel(0))
        #expect(session.batteryPercent == nil)
        transport.send(.batteryLevel(101))
        #expect(session.batteryPercent == nil)
    }

    @Test func theDevBatteryFrameFillsInUntilTheStandardReadingArrives() {
        connect()
        transport.notify("*DEV#battery#64#")
        #expect(session.batteryPercent == 64)
        transport.send(.batteryLevel(87))
        #expect(session.batteryPercent == 87)
        transport.notify("*DEV#battery#0#")
        #expect(session.batteryPercent == 87)
    }

    // MARK: A-flow

    private func burst(frames: Int, header: Bool = true) -> [Data] {
        let packets = (0..<frames).map { opusPacket(fill: UInt8($0 + 1)) }
        return [Data(ascii: "*DEV#stream#\(frames * 40)#40#")] + packets
    }

    @Test func appStartIsConfirmedByTheFirstStreamNotNotAnAck() {
        connect()
        session.startRecording(quality: .khz32)
        #expect(transport.writeTexts.last == "*APP#record#1#2#1#")
        #expect(session.recording == .starting(.app, .khz32))
        #expect(sink.events.isEmpty)

        for notify in burst(frames: 2) { transport.notify(notify) }
        #expect(session.recording == .recording(.app, .khz32))
        #expect(sink.events == ["began 2 app", "frame", "frame"])
        #expect(session.frameCount == 2)
        #expect(session.audioMs == 40)
        #expect(sink.frames == (0..<2).map { opusPacket(fill: UInt8($0 + 1)) })
    }

    @Test func aFreshNoteMayIgnoreTwoStartsBeforeSendingAudio() async throws {
        let fresh = try NoteSessionTests(flags: 0)
        fresh.connect()
        fresh.transport.notify("*DEV#bound#0#1#")
        fresh.session.startRecording(quality: .khz16)
        let deadline = ContinuousClock.now + .seconds(4)
        let start = "*APP#record#1#1#1#"
        while fresh.transport.writeTexts.filter({ $0 == start }).count < 3, ContinuousClock.now < deadline {
            try await Task.sleep(for: .milliseconds(20))
        }
        #expect(Array(fresh.transport.writeTexts.suffix(3)) == [start, start, start])
        for packet in fresh.burst(frames: 1) { fresh.transport.notify(packet) }
        #expect(fresh.session.recording == .recording(.app, .khz16))
        let count = fresh.transport.writes.count
        try await Task.sleep(for: .milliseconds(1100))
        #expect(fresh.transport.writes.count == count)
    }

    @Test(arguments: ["ack", "stop", "disconnect", "lost", "backpressure"])
    func startRetriesStopWhenNoLongerNeeded(event: String) async throws {
        connect()
        session.startRecording()
        switch event {
        case "ack": transport.notify("*DEV#record#1#0#1084752896#1#0#9#test.raw#")
        case "stop": session.stopRecording()
        case "disconnect": session.disconnect()
        case "lost": transport.send(.disconnected("lost"))
        default: transport.canSendWriteWithoutResponse = false
        }
        let count = transport.writes.count
        try await Task.sleep(for: .milliseconds(1100))
        transport.canSendWriteWithoutResponse = true
        transport.send(.readyToWrite)
        #expect(transport.writes.count == count)
        #expect(sink.events.isEmpty)
    }

    @Test func aHeaderOnlyFirstNotifyStillStartsTheRecording() {
        connect()
        session.startRecording()
        transport.notify("*DEV#stream#80#40#")
        #expect(session.recording == .starting(.app, .khz32))
        transport.notify(opusPacket(fill: 1))
        #expect(session.recording == .starting(.app, .khz32))
        transport.notify(opusPacket(fill: 2))
        #expect(session.recording == .recording(.app, .khz32))
        #expect(session.frameCount == 2)
    }

    @Test func appStopSendsTheStopCommandAndClosesTheSink() {
        connect()
        session.startRecording(quality: .khz16)
        for notify in burst(frames: 1) { transport.notify(notify) }
        session.stopRecording()
        #expect(transport.writeTexts.last == "*APP#record#0#1#1#")
        #expect(session.recording == .idle)
        #expect(sink.events.last == "ended")
    }

    @Test func pauseAndResumeSendTheirCodesAndDropPausedAudio() {
        connect()
        session.startRecording()
        for notify in burst(frames: 1) { transport.notify(notify) }
        session.pauseRecording()
        #expect(transport.writeTexts.last == "*APP#record#2#2#1#")
        for notify in burst(frames: 1) { transport.notify(notify) }
        #expect(session.frameCount == 1)
        session.resumeRecording()
        #expect(transport.writeTexts.last == "*APP#record#3#2#1#")
        for notify in burst(frames: 1) { transport.notify(notify) }
        #expect(session.frameCount == 2)
    }

    @Test func startGivesUpWhenNoAudioArrives() async throws {
        let quick = try NoteSessionTests(startTimeout: .milliseconds(20))
        quick.connect()
        quick.session.startRecording()
        #expect(quick.session.recording == .starting(.app, .khz32))
        // The watchdog fires after 20 ms, but parallel suites can delay the main actor; wait up to 2 s.
        let clock = ContinuousClock()
        let deadline = clock.now + .seconds(2)
        while quick.session.recording != .idle, clock.now < deadline {
            try await Task.sleep(for: .milliseconds(10))
        }
        #expect(quick.session.recording == .idle)
        #expect(quick.session.lastError == .startTimedOut)
    }

    @Test func audioCancelsTheStartTimeout() async throws {
        let quick = try NoteSessionTests(startTimeout: .milliseconds(50))
        quick.connect()
        quick.session.startRecording()
        for notify in burst(frames: 1) { quick.transport.notify(notify) }
        try await Task.sleep(for: .milliseconds(200))
        #expect(quick.session.recording == .recording(.app, .khz32))
    }

    @Test func aDroppedLinkClosesTheRecording() {
        connect()
        session.startRecording()
        for notify in burst(frames: 1) { transport.notify(notify) }
        transport.send(.disconnected("lost"))
        #expect(session.recording == .idle)
        #expect(sink.events.last == "ended")
    }

    @Test func anAcknowledgedFileIsKnownBeforeAudioAndRecoverableAfterLinkLoss() throws {
        connect()
        session.startRecording()
        transport.notify("*DEV#record#1#0#1084752896#1#0#9#test.raw#")
        let file = try #require(sink.files.first)
        #expect(file.0 == "test.raw")
        #expect(file.1 == fixedNow)
        #expect(file.2 == .app)
        #expect(file.3 == false)
        #expect(sink.frames.isEmpty)
        transport.send(.disconnected("lost"))
        #expect(sink.interruptions == [.connectionLost])
        #expect(sink.events == ["ended"])
    }

    @Test func reconnectAdoptsTheSameFileAndPreemptsStorageBeforeAudio() throws {
        connect()
        var interrupted = false
        #expect(session.beginStorage(formatting: false, onNotification: { _ in }, onInterrupted: { _ in interrupted = true }))
        transport.notify("*DEV#record#1#0#1084752896#1#12500#9#test.raw#")
        let file = try #require(sink.files.first)
        #expect(interrupted)
        #expect(file.3)
        #expect(file.1 == fixedNow.addingTimeInterval(-12.5))
        #expect(session.recording.isActive)
        #expect(!transport.writeTexts.contains(where: { $0.hasPrefix("*APP#record#1") }))
    }

    @Test func offlineStopNeedsADisconnectEvenAfterPacketLoss() {
        let loss = ("transportLoss", 123)
        #expect(NoteInterruption.allowsOfflineStop([loss]))
        #expect(NoteInterruption.allowsOfflineStop([loss, ("connectionLost", nil)]))
        #expect(!NoteInterruption.allowsOfflineStop([("transportLoss", nil)]))
        #expect(!NoteInterruption.allowsOfflineStop([("connectionLost", nil)]))
        for reason in ["unknownOwner", "controlUncertain", "other"] {
            #expect(!NoteInterruption.allowsOfflineStop([loss, (reason, 124)]))
        }
    }

    @Test func disconnectWhilePausedKeepsThePauseAndSendsNoStop() {
        connect()
        session.startRecording()
        transport.notify("*DEV#record#1#0#1084752896#1#0#9#test.raw#")
        for notify in burst(frames: 1) { transport.notify(notify) }
        session.pauseRecording()
        transport.notify("*DEV#record#2#0#1084752896#1#20#9#test.raw#")
        transport.send(.disconnected("lost"))
        #expect(sink.disconnectedPaused)
        #expect(sink.interruptions == [.connectionLost])
        #expect(!transport.writeTexts.contains("*APP#record#0#2#1#"))
    }

    @Test func resumeAfterReconnectIdentifiesTheFileWithoutStartingAnother() throws {
        connect()
        transport.notify("*DEV#record#3#0#1084752896#1#12000#9#test.raw#")
        let file = try #require(sink.files.first)
        #expect(file.0 == "test.raw")
        #expect(file.3)
        #expect(!transport.writeTexts.contains(where: { $0.hasPrefix("*APP#record#1") }))
    }

    @Test func audioBeforeItsNameDoesNotEstablishAStartIntent() throws {
        connect()
        for notify in burst(frames: 1) { transport.notify(notify) }
        transport.notify("*DEV#record#1#0#1084752896#1#12500#9#test.raw#")
        #expect(try #require(sink.files.first).3)
        #expect(session.recording == .recording(.device, .khz32))
    }

    @Test func aStatusThatPredatesAnAppStartStillRequiresPriorOwnership() throws {
        connect()
        session.startRecording()
        transport.notify("*DEV#record#1#0#1084752896#1#12500#9#test.raw#")
        #expect(try #require(sink.files.first).3)
    }

    @Test func identifiedStopNeedsMatchingAcknowledgementAndReportsUncertaintyOnDisconnect() {
        connect()
        session.startRecording()
        transport.notify("*DEV#record#1#0#1084752896#1#0#9#test.raw#")
        for notify in burst(frames: 1) { transport.notify(notify) }
        session.stopRecording()
        transport.notify("*DEV#record#0#0#1084752896#1#20#10#other.raw#")
        #expect(session.recording.isActive)
        transport.send(.disconnected("lost"))
        #expect(sink.interruptions == [.controlUncertain])
        #expect(sink.events.last == "ended")
    }

    @Test func newAppRecordingAbortsAStorageRead() {
        connect()
        var interrupted = false
        #expect(session.beginStorage(formatting: false, onNotification: { _ in }, onInterrupted: { _ in interrupted = true }))
        session.startRecording()
        #expect(interrupted)
        #expect(transport.writeTexts.suffix(2) == ["*APP#filecmd#0#", "*APP#record#1#2#1#"])
    }

    @Test func malformedStreamHeadersAreCountedNotFatal() {
        connect()
        session.startRecording()
        transport.notify("*DEV#stream#x#y#")
        #expect(session.malformedNotifies == 1)
        for notify in burst(frames: 1) { transport.notify(notify) }
        #expect(session.recording == .recording(.app, .khz32))
    }

    // MARK: B-flow

    @Test func deviceButtonStartIsAckedImmediatelyWithTheSameValues() {
        connect()
        let before = transport.writes.count
        transport.notify("*DEV#devrec#1#2#0#")
        #expect(transport.writes.count == before + 1)
        #expect(transport.writeTexts.last == "*APP#record#1#2#1#")
        #expect(session.deviceRecordingActive)
        #expect(session.recording == .starting(.device, .khz32))
        // Still unconfirmed until audio arrives.
        #expect(sink.events.isEmpty)
        for notify in burst(frames: 3) { transport.notify(notify) }
        #expect(session.recording == .recording(.device, .khz32))
        #expect(sink.events.first == "began 2 device")
    }

    @Test func theAckJumpsTheQueueWhenWritesWereBlocked() {
        connect()
        transport.canSendWriteWithoutResponse = false
        session.startRecording()  // queued, then pre-empted by the ack below
        transport.notify("*DEV#devrec#1#1#0#")
        transport.canSendWriteWithoutResponse = true
        transport.send(.readyToWrite)
        #expect(Array(transport.writeTexts.suffix(2)) == ["*APP#record#1#1#1#", "*APP#record#1#2#1#"])
    }

    @Test func deviceButtonStopAcksAndClosesTheSink() {
        connect()
        transport.notify("*DEV#devrec#1#2#0#")
        for notify in burst(frames: 2) { transport.notify(notify) }
        transport.notify("*DEV#devrec#0#2#0#")
        #expect(transport.writeTexts.last == "*APP#record#0#2#1#")
        #expect(!session.deviceRecordingActive)
        #expect(session.recording == .idle)
        #expect(sink.events == ["began 2 device", "frame", "frame", "ended"])
    }

    // MARK: App exit

    @Test func appExitStopsARecordingTheAppStartedAndDropsTheLink() {
        connect()
        session.startRecording()
        for notify in burst(frames: 2) { transport.notify(notify) }
        session.appWillTerminate()
        #expect(transport.writeTexts.last == "*APP#record#0#2#1#")
        #expect(transport.calls.last == "disconnect")
        #expect(session.recording == .idle)
        #expect(sink.events == ["began 2 app", "frame", "frame", "ended"])
    }

    @Test func appExitLeavesADeviceButtonRecordingRunningOnTheDevice() {
        connect()
        transport.notify("*DEV#devrec#1#2#0#")
        for notify in burst(frames: 2) { transport.notify(notify) }
        let writes = transport.writes.count
        session.appWillTerminate()
        #expect(transport.writes.count == writes)  // no stop: the device keeps its own recording
        #expect(transport.calls.last == "disconnect")
        #expect(sink.events == ["began 2 device", "frame", "frame", "ended"])
    }

    @Test func appExitWhileIdleOnlyDropsTheLink() {
        connect()
        let writes = transport.writes.count
        session.appWillTerminate()
        #expect(transport.writes.count == writes)
        #expect(transport.calls.last == "disconnect")
        #expect(sink.events.isEmpty)
    }

    @Test func tailAudioAfterAStopDoesNotStartANewRecording() {
        connect()
        session.startRecording()
        for notify in burst(frames: 1) { transport.notify(notify) }
        session.stopRecording()
        for notify in burst(frames: 5) { transport.notify(notify) }
        #expect(session.recording == .idle)
        #expect(sink.events == ["began 2 app", "frame", "ended"])
    }

    @Test func `A stop asked for from inside a frame ends the recording once and drops the rest`() {
        connect()
        session.startRecording()
        sink.onFrame = { [session] in session.stopRecording() }
        for notify in burst(frames: 3) { transport.notify(notify) }
        #expect(session.recording == .idle)
        #expect(transport.writeTexts.last == "*APP#record#0#2#1#")
        #expect(sink.events == ["began 2 app", "frame", "ended"])
    }

    @Test func audioFromAnUnseenButtonRecordingIsAdoptedLongAfterAnyStop() {
        connect()
        for notify in burst(frames: 1) { transport.notify(notify) }
        #expect(session.recording == .recording(.device, .khz32))
        #expect(sink.events.first == "began 2 device")
    }

    @Test func unknownDeviceFramesAreIgnored() {
        connect()
        transport.notify("*DEV#whatever#1#")
        transport.notify(Data([0xFF, 0x00]))  // continuation with no burst in flight
        #expect(session.recording == .idle)
        #expect(session.malformedNotifies == 0)
    }
}
