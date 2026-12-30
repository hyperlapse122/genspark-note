import CoreBluetooth
import Foundation
import NoteTesting
import NoteSDK
import Security
import XCTest
@testable import NoteExample

final class ConnectionDetailsTests: XCTestCase {
    func testKeychainRoundTripIsScopedToTheOwner() throws {
        let owner = "keychain-test-" + UUID().uuidString
        let original = OwnerKeys(appKey: NoteTestKeys.appKey, authKeyHex: NoteTestKeys.authKeyHex)
        try original.save(for: owner)
        defer {
            XCTAssertEqual(SecItemDelete(OwnerKeys.query(for: owner) as CFDictionary), errSecSuccess)
        }
        let loaded = try OwnerKeys.load(for: owner)
        XCTAssertTrue(loaded.appKey == original.appKey && loaded.authKeyHex == original.authKeyHex)
        XCTAssertThrowsError(try OwnerKeys.load(for: owner + "-other")) {
            guard case AppIssue.missingKeys = $0 else { return XCTFail("Expected a missing entry") }
        }
        let updated = OwnerKeys(appKey: String(original.appKey.reversed()), authKeyHex: original.authKeyHex)
        try updated.save(for: owner)
        XCTAssertTrue(try OwnerKeys.load(for: owner).appKey == updated.appKey)
    }

    @MainActor
    func testBluetoothSettingsRemainAvailableUntilAccessIsRestored() async {
        let model = NoteModel()
        XCTAssertTrue(model.checkBluetoothAccess(.notDetermined))
        for state in [CBManagerAuthorization.denied, .denied, .restricted] {
            XCTAssertFalse(model.checkBluetoothAccess(state))
            XCTAssertTrue(model.bluetoothIssue)
            XCTAssertNotNil(model.notice)
        }
        XCTAssertTrue(model.checkBluetoothAccess(.allowedAlways))
        XCTAssertFalse(model.bluetoothIssue)
        XCTAssertNil(model.notice)
    }

    func testReadyFileLoadsItsCredentialsWithoutPuttingThemInTheAddress() throws {
        let payload = Data(#"{"url":"ws://127.0.0.1:47821/","token":"synthetic-test-token"}"#.utf8)
        let details = try BridgeDetails(data: payload)
        XCTAssertEqual(details.url, "ws://127.0.0.1:47821/")
        XCTAssertEqual(details.token, "synthetic-test-token")
    }

    func testRemoteURLAndOversizeReadyFilesAreRejected() {
        for value in [
            Data(#"{"url":"ws://192.0.2.1:47821/","token":"synthetic-test-token"}"#.utf8),
            Data(repeating: 0, count: 16_385),
        ] {
            XCTAssertThrowsError(try BridgeDetails(data: value))
        }
    }
}

final class StandaloneNoteTests: XCTestCase {
    func testLocalModelUsesPublicSessionAndStoresValidatedRecording() throws {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }

        let transport = try BridgeTransport(url: "mock://local", token: "")
        let session = try Session(
            transport: transport, owner: "ios-test", directory: folder.path,
            appKey: NoteTestKeys.appKey, authKeyHex: NoteTestKeys.authKeyHex
        )
        defer { session.disconnect() }
        let device = try XCTUnwrap(session.scan(timeoutMs: 250).first)
        XCTAssertTrue(try session.connect(device: device, bind: false).connected)
        XCTAssertEqual(try session.start(quality: 1).phase, "recording")
        XCTAssertEqual(try session.stop().phase, "idle")
        let recording = try XCTUnwrap(session.inventory().files.first)
        let imported = try session.download(file: recording, wifi: false)
        XCTAssertTrue(imported.verified)
        let file = URL(fileURLWithPath: imported.rawPath).resolvingSymlinksInPath()
        XCTAssertTrue(file.path.hasPrefix(folder.resolvingSymlinksInPath().path + "/"))
    }
}
