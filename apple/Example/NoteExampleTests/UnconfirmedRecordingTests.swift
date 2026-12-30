import XCTest
@testable import NoteExample

@MainActor
final class UnconfirmedRecordingTests: XCTestCase {
    /// The embedded model ends with the app, so a recording left running is gone on the next launch.
    func testARecordingTheNoteNoLongerHasOffersAWayForward() async throws {
        let owner = "unconfirmed-" + UUID().uuidString
        let directory = try LocalRecordings(owner: owner, source: "mock").directory
        defer { try? FileManager.default.removeItem(at: directory) }

        let first = NoteModel()
        first.useMock(owner: owner)
        try await wait(for: "the model") { first.connected && first.work == nil }
        XCTAssertFalse(first.canStop)
        first.start()
        try await wait(for: "the recording") { first.phase == "recording" && first.work == nil }
        XCTAssertTrue(first.canStop)
        XCTAssertFalse(first.isUnconfirmed)

        let relaunched = NoteModel()
        relaunched.useMock(owner: owner)
        try await wait(for: "the relaunch") { relaunched.connected && relaunched.work == nil }
        XCTAssertTrue(relaunched.isUnconfirmed)
        XCTAssertTrue(relaunched.canStop)

        let polling = Task { await relaunched.pollWhileVisible() }
        defer { polling.cancel() }
        relaunched.pressDeviceButton()
        try await wait(for: "the new recording") { relaunched.phase == "recording" }
        XCTAssertFalse(relaunched.isUnconfirmed)
    }

    private func wait(for what: String, until condition: () -> Bool) async throws {
        let deadline = ContinuousClock.now + .seconds(10)
        while !condition() {
            guard ContinuousClock.now < deadline else { return XCTFail("Timed out waiting for \(what)") }
            try await Task.sleep(for: .milliseconds(20))
        }
    }
}
