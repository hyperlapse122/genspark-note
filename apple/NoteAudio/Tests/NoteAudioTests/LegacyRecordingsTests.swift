import Foundation
import Testing

@testable import NoteAudio

struct LegacyRecordingsTests {
    @Test func listsLegacyAudioAndInterruptedCapturesForOneOwner() throws {
        let root = try temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: root) }
        let account = try LegacyRecordings(ownerID: "alice", applicationSupport: root)
        let otherAccount = try LegacyRecordings(ownerID: "bob", applicationSupport: root)
        #expect(account.directory.lastPathComponent == "YWxpY2U")

        let completed = account.directory.appending(path: "saved.app.20.opus")
        let writer = try OggOpusFileWriter(url: completed, format: OpusStreamFormat(sampleRate: 32000))
        try writer.append(opusPacket())
        try writer.finish()
        try Data("connectionLost".utf8).write(to: account.directory.appending(path: "saved.app.status"))

        let marker = account.directory.appending(path: "pending.device.note")
        try capture(owner: "alice").write(to: marker)
        let foreign = account.directory.appending(path: "foreign.device.partial")
        let partial = try OggOpusFileWriter(url: foreign, format: OpusStreamFormat(sampleRate: 32000))
        for _ in 0..<50 { try partial.append(opusPacket()) }
        try capture(owner: "bob").write(to: account.directory.appending(path: "foreign.device.note"))
        let before = try Data(contentsOf: foreign)

        let recordings = account.list()
        #expect(recordings.map { $0.url.lastPathComponent } == ["pending.device.note", "saved.app.20.opus"])
        #expect(recordings.map(\.durationMs) == [0, 20])
        #expect(recordings.first?.capture?.startedAt == 1700000000000)
        #expect(recordings.allSatisfy { $0.interruptionReason == "connectionLost" })
        #expect(otherAccount.list().isEmpty)
        #expect(try Data(contentsOf: foreign) == before)
    }

    @Test func aDuplicateRecordingPathPreservesExistingAudio() throws {
        let root = try temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: root) }
        let file = root.appending(path: "saved.0.opus")
        let format = OpusStreamFormat(sampleRate: 16_000)
        let writer = try OggOpusFileWriter(url: file, format: format)
        try writer.append(opusPacket())
        try writer.finish()
        let before = try Data(contentsOf: file)
        #expect(throws: (any Error).self) { try OggOpusFileWriter(url: file, format: format) }
        #expect(try Data(contentsOf: file) == before)
    }

    private func capture(owner: String) -> Data {
        Data("""
        {"id":"test-capture","ownerId":"\(owner)","deviceId":"test-device","name":"test-file","sn":1,
        "startedAt":1700000000000,"disconnectedAt":1700000001000,"interruptionReason":"connectionLost"}
        """.utf8)
    }
}
