import Foundation
import NoteSDK
import NoteTesting
import XCTest

final class LocalRecorderTests: XCTestCase {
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

    private func status(_ transport: BridgeTransport) throws -> [String: Any] {
        let json = try JSONSerialization.jsonObject(with: Data(transport.status().utf8))
        let status = try XCTUnwrap(json as? [String: Any])
        XCTAssertNil(status["error"])
        return status
    }
}
