import Foundation
import NoteBridge
import NoteSDK
import NoteTesting
import XCTest

final class NoteConsumerTests: XCTestCase {
    private static let packet = Data(base64Encoded: "uFOlx9CkdYGhFauHehWMtgGIkLBGyC7Y7VlBLy1mhElq9ZP0wACbzQ==")!

    func testPublicSessionRecordsAndDownloadsOverBluetooth() throws {
        try withDevice { host, transport, session in
            try control(host, #"{"battery":0}"#)
            XCTAssertThrowsError(try session.start(quality: 3)) { error in
                XCTAssertEqual(error as? NoteError, .InvalidInput)
            }

            let devices = try session.scan(timeoutMs: 500)
            let device = try XCTUnwrap(devices.first)
            XCTAssertEqual(device.sku, "602")
            XCTAssertEqual(device.protocol, 24)
            XCTAssertEqual(try session.connect(device: device, bind: false).battery, 0)

            XCTAssertEqual(try session.start(quality: 1).phase, "recording")
            XCTAssertTrue(try status(transport)["recording"] is [String: Any])
            XCTAssertEqual(try session.pause().phase, "paused")
            XCTAssertEqual(try session.resume().phase, "recording")
            XCTAssertEqual(try session.stop().phase, "idle")

            let events = try drain(session)
            XCTAssertEqual(events.map(\.sequence), events.map(\.sequence).sorted())
            XCTAssertEqual(Set(events.map(\.sequence)).count, events.count)
            XCTAssertTrue(events.contains { $0.kind == "recording" })
            XCTAssertTrue(events.contains { !$0.audio.isEmpty })
            session.unsubscribe()
            XCTAssertNil(try session.nextEvent(timeoutMs: 0))

            let file = try XCTUnwrap(session.inventory().files.first)
            let result = try session.download(file: file, wifi: false)
            try assertImport(result, matches: file)
            XCTAssertEqual(try session.inventory().files.count, 1)
        }
    }

    func testHostButtonAndInterruptedWifiRecoverThroughPublicSession() throws {
        try withDevice { host, transport, session in
            let device = try XCTUnwrap(session.scan(timeoutMs: 500).first)
            _ = try session.connect(device: device, bind: false)
            try control(host, #"{"press":"start"}"#)
            XCTAssertEqual(try poll(session, until: { $0.phase == "recording" }).phase, "recording")

            try control(host, #"{"dropLink":true}"#)
            XCTAssertEqual(try poll(session, until: { !$0.connected }).phase, "interrupted")
            XCTAssertTrue(try session.reconnect().connected)
            XCTAssertEqual(try poll(session, until: { $0.phase == "recording" }).phase, "recording")
            XCTAssertTrue(try drain(session).contains { $0.kind == "deviceRecording" })

            try control(host, #"{"advanceMs":20000}"#)
            _ = try poll(session, until: { $0.packets >= 400 })
            XCTAssertEqual(try session.stop().phase, "idle")
            let file = try XCTUnwrap(session.inventory().files.first)
            XCTAssertGreaterThan(file.size, 8_192)
            try control(host, #"{"faults":{"disconnectWifiAfterPackets":1}}"#)
            let result = try session.download(file: file, wifi: true)
            try assertImport(result, matches: file)
            XCTAssertFalse(result.restoreFailed)
            XCTAssertEqual(try status(transport)["wifi"] as? Bool, false)
            let data = Data(transport.events(since: 0).utf8)
            let log = try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [[String: Any]])
            let requests = log.compactMap { $0["command"] as? String }.filter { $0.hasPrefix("opusfile#") }
            XCTAssertEqual(Array(requests.prefix(2)), ["opusfile#0#0#1#0#0", "opusfile#0#0#9#0#0"])
        }
    }

    func testStandaloneBridgeHasItsOwnRecorder() throws {
        let first = try BridgeTransport(url: "mock://local", token: "")
        let second = try BridgeTransport(url: "mock://local", token: "")
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: directory) }

        let session = try Session(
            transport: first, owner: "standalone", directory: directory.path,
            appKey: NoteTestKeys.appKey, authKeyHex: NoteTestKeys.authKeyHex
        )
        defer { session.disconnect() }
        let device = try XCTUnwrap(session.scan(timeoutMs: 250).first)
        XCTAssertTrue(try session.connect(device: device, bind: false).connected)
        XCTAssertEqual(try session.start(quality: 1).phase, "recording")
        XCTAssertEqual(try session.stop().phase, "idle")
        XCTAssertEqual(try session.inventory().files.count, 1)
        XCTAssertEqual(try (status(first)["files"] as? [[String: Any]])?.count, 1)
        XCTAssertEqual(try (status(second)["files"] as? [[String: Any]])?.count, 0)
    }

    private func withDevice(_ test: (TestDevice, BridgeTransport, Session) throws -> Void) throws {
        let host = try TestDevice()
        defer { host.shutdown() }
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let transport = try BridgeTransport(url: host.url(), token: host.token())
        let session = try Session(
            transport: transport, owner: "apple-consumer", directory: directory.path,
            appKey: NoteTestKeys.appKey, authKeyHex: NoteTestKeys.authKeyHex
        )
        session.subscribe()
        defer {
            session.unsubscribe()
            session.disconnect()
        }
        try control(host, #"{"audio":"\#(Self.packet.base64EncodedString())"}"#)
        try test(host, transport, session)
    }

    private func status(_ transport: BridgeTransport) throws -> [String: Any] {
        let json = try JSONSerialization.jsonObject(with: Data(transport.status().utf8))
        let status = try XCTUnwrap(json as? [String: Any])
        XCTAssertNil(status["error"])
        return status
    }

    private func control(_ host: TestDevice, _ json: String) throws {
        let response = try JSONSerialization.jsonObject(with: Data(host.control(json: json).utf8))
        let status = try XCTUnwrap(response as? [String: Any])
        XCTAssertNil(status["error"])
    }

    private func poll(_ session: Session, until condition: (Snapshot) -> Bool) throws -> Snapshot {
        let clock = ContinuousClock()
        let deadline = clock.now + .seconds(5)
        repeat {
            let snapshot: Snapshot
            do { snapshot = try session.poll(timeoutMs: 100) }
            catch NoteError.Disconnected { snapshot = session.snapshot() }
            if condition(snapshot) { return snapshot }
        } while clock.now < deadline
        XCTFail("Session did not reach the expected state")
        return session.snapshot()
    }

    private func drain(_ session: Session) throws -> [NoteEvent] {
        var events: [NoteEvent] = []
        while let event = try session.nextEvent(timeoutMs: 0) { events.append(event) }
        return events
    }

    private func assertImport(_ result: ImportResult, matches file: Recording) throws {
        XCTAssertTrue(result.verified)
        XCTAssertEqual(result.size, file.size)
        let raw = try Data(contentsOf: URL(fileURLWithPath: result.rawPath))
        let expected = Data(repeating: Self.packet, count: Int(file.size) / Self.packet.count)
        XCTAssertEqual(raw, expected)
        let ogg = try Data(contentsOf: URL(fileURLWithPath: XCTUnwrap(result.oggPath)))
        XCTAssertTrue(ogg.starts(with: Data("OggS".utf8)))
    }
}

private extension Data {
    init(repeating bytes: Data, count: Int) {
        self.init(capacity: bytes.count * count)
        for _ in 0..<count { append(bytes) }
    }
}
