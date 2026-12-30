import AVFoundation
import Foundation
import NoteAudio
import NoteTesting
import NoteSDK
import XCTest
@testable import NoteExample

final class HostBridgeTests: XCTestCase {
    func testSharedHostRecoveryAndTransfer() throws {
        guard let detailsFile = ProcessInfo.processInfo.environment["NOTE_TEST_BRIDGE_FILE"] else {
            throw XCTSkip("Set NOTE_TEST_BRIDGE_FILE through the host bridge test runner.")
        }
        let details = try BridgeDetails.read(URL(fileURLWithPath: detailsFile))
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: directory) }

        let control = try BridgeTransport(url: details.url, token: details.token)
        let transport = try BridgeTransport(url: details.url, token: details.token)
        let session = try Session(
            transport: transport, owner: "host-test", directory: directory.appendingPathComponent("resumed").path,
            appKey: NoteTestKeys.appKey, authKeyHex: NoteTestKeys.authKeyHex
        )
        session.subscribe()
        defer { session.unsubscribe(); session.disconnect(); control.disconnect() }
        let device = try XCTUnwrap(session.scan(timeoutMs: 500).first)
        XCTAssertTrue(try session.connect(device: device, bind: false).connected)
        try send(control, #"{"press":"start"}"#)
        XCTAssertEqual(try poll(session, until: { $0.phase == "recording" }).phase, "recording")
        XCTAssertTrue(try status(control)["recording"] is [String: Any])
        try send(control, #"{"dropLink":true}"#)
        XCTAssertEqual(try poll(session, until: { !$0.connected }).phase, "interrupted")
        XCTAssertTrue(try session.reconnect().connected)
        XCTAssertEqual(try poll(session, until: { $0.phase == "recording" }).phase, "recording")
        try send(control, #"{"advanceMs":20000}"#)
        XCTAssertEqual(try session.stop().phase, "idle")
        XCTAssertTrue(try status(control)["recording"] is NSNull)
        let recording = try XCTUnwrap(session.inventory().files.first)
        XCTAssertGreaterThan(recording.size, 8192)
        try send(control, #"{"faults":{"disconnectWifiAfterPackets":1}}"#)
        let recovered = try session.download(file: recording, wifi: true)
        XCTAssertTrue(recovered.verified)
        XCTAssertFalse(recovered.restoreFailed)
        let recoveredBytes = try Data(contentsOf: URL(fileURLWithPath: recovered.rawPath))
        XCTAssertEqual(UInt64(recoveredBytes.count), recording.size)
        let data = Data(control.events(since: 0).utf8)
        let events = try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [[String: Any]])
        XCTAssertTrue(events.contains { $0["kind"] as? String == "wifi" && $0["on"] as? Bool == true })
        let requests = events.compactMap { event -> Int? in
            guard event["kind"] as? String == "command", event["handled"] as? Bool == true,
                  let command = event["command"] as? String else { return nil }
            let fields = command.split(separator: "#")
            guard fields.count == 6, fields[0] == "opusfile" else { return nil }
            return Int(fields[3])
        }
        // Probe the BLE width, then resume after the 8,192 bytes saved over Wi-Fi.
        XCTAssertEqual(Array(requests.prefix(2)), [1, 9])

        session.disconnect()
        let referenceTransport = try BridgeTransport(url: details.url, token: details.token)
        let reference = try Session(
            transport: referenceTransport, owner: "host-test", directory: directory.appendingPathComponent("reference").path,
            appKey: NoteTestKeys.appKey, authKeyHex: NoteTestKeys.authKeyHex
        )
        defer { reference.disconnect() }
        let scanned = try XCTUnwrap(reference.scan(timeoutMs: 500).first)
        _ = try reference.connect(device: scanned, bind: false)
        let fresh = try XCTUnwrap(reference.inventory().files.first)
        XCTAssertEqual(fresh.name, recording.name)
        XCTAssertEqual(fresh.size, recording.size)
        XCTAssertEqual(fresh.crc, recording.crc)
        let bluetooth = try reference.download(file: fresh, wifi: false)
        XCTAssertTrue(bluetooth.verified)
        let bluetoothBytes = try Data(contentsOf: URL(fileURLWithPath: bluetooth.rawPath))
        XCTAssertTrue(recoveredBytes == bluetoothBytes)

        let playable = directory.appendingPathComponent("playback.caf")
        try OggOpusRemux.caf(fromOgg: Data(contentsOf: URL(fileURLWithPath: XCTUnwrap(recovered.oggPath))), to: playable)
        let player = try AVAudioPlayer(contentsOf: playable)
        XCTAssertTrue(player.prepareToPlay())
        XCTAssertGreaterThan(player.duration, 0)
        player.stop()
        let marker = try XCTUnwrap(ProcessInfo.processInfo.environment["NOTE_TEST_COMPLETION_FILE"])
        try Data("passed".utf8).write(to: URL(fileURLWithPath: marker), options: .atomic)
    }

    private func send(_ bridge: BridgeTransport, _ command: String) throws {
        let response = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(bridge.control(json: command).utf8)) as? [String: Any])
        XCTAssertNil(response["error"])
    }

    private func status(_ bridge: BridgeTransport) throws -> [String: Any] {
        let response = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(bridge.status().utf8)) as? [String: Any])
        XCTAssertNil(response["error"])
        return response
    }

    private func poll(_ session: Session, until predicate: (Snapshot) -> Bool) throws -> Snapshot {
        let deadline = ContinuousClock.now + .seconds(6)
        repeat {
            let state: Snapshot
            do { state = try session.poll(timeoutMs: 100) }
            catch NoteError.Disconnected { state = session.snapshot() }
            if predicate(state) { return state }
        } while ContinuousClock.now < deadline
        throw NoteError.NoReply
    }
}
