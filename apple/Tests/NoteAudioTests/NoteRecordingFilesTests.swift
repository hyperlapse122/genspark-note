import Foundation
import Testing

@testable import NoteAudio

@Suite struct NoteRecordingFilesTests {
    /// Under `/var`, as an app's folders are on an iPhone. The system lists its files under `/private/var`.
    private func makeDirectory() throws -> URL {
        let directory = FileManager.default.temporaryDirectory.appending(
            path: "note-files-\(UUID().uuidString)", directoryHint: .isDirectory)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        return directory
    }

    private func write(_ packets: Int, to url: URL) throws -> OggOpusFileWriter {
        let writer = try OggOpusFileWriter(url: url, format: OpusStreamFormat(sampleRate: 32000))
        for _ in 0..<packets { try writer.append(opusPacket()) }
        return writer
    }

    @Test func listingLeavesTheRecordingUnderWayAlone() throws {
        let directory = try makeDirectory()
        defer { try? FileManager.default.removeItem(at: directory) }
        let url = directory.appending(path: "live.app.partial")
        let writer = try write(13 * 50 + 20, to: url)

        #expect(NoteRecordingFiles.finished(in: directory, writing: writer.url) == [])

        for _ in 0..<500 { try writer.append(opusPacket()) }
        try writer.finish()
        let output = try NoteRecordingFiles.finalize(writer.url, durationMs: writer.audioSamples / 48)
        #expect(output.lastPathComponent == "live.app.23400.opus")
        #expect(try OggOpusFileWriter.seal(url: output) == 23400)
    }

    @Test func listingSealsWhatACrashLeftBehind() throws {
        let directory = try makeDirectory()
        defer { try? FileManager.default.removeItem(at: directory) }
        let live = try write(100, to: directory.appending(path: "live.app.partial"))
        let crashed = try write(13 * 50 + 20, to: directory.appending(path: "crashed.device.partial"))
        _ = crashed

        let names = NoteRecordingFiles.finished(in: directory, writing: live.url).map(\.lastPathComponent)
        #expect(names == ["crashed.device.13000.opus"])
        #expect(FileManager.default.fileExists(atPath: live.url.path))
    }
}

#if os(macOS)
extension NoteRecordingFilesTests {
    @Test func auditChecksCaseVariantDeletionBeforeReadingAudio() throws {
        let folder = try makeDirectory()
        defer { try? FileManager.default.removeItem(at: folder) }
        let name = "AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE.app.20.opus"
        let writer = try write(10, to: folder.appending(path: name))
        try writer.finish()
        let queue = folder.appending(path: "UploadQueue")
        let job = queue.appending(path: "note-" + name.lowercased())
        try FileManager.default.createDirectory(at: job, withIntermediateDirectories: true)
        try Data().write(to: job.appending(path: "removed"))
        let rows = try LegacyNoteAudit.report(recordings: folder, queue: queue)
        let resolves = FileManager.default.fileExists(atPath: queue.appending(path: "note-" + name).path)
        let status = resolves ? "removed" : "unknown"
        #expect(rows.last == "\(name)\t20\t-\t\(status)")
    }

    @Test func auditRejectsCRCValidShortHeader() throws {
        let folder = try makeDirectory()
        defer { try? FileManager.default.removeItem(at: folder) }
        let queue = folder.appending(path: "UploadQueue")
        try FileManager.default.createDirectory(at: queue, withIntermediateDirectories: false)
        let name = "\(UUID()).app.20.opus"
        let file = folder.appending(path: name)
        let writer = try write(10, to: file)
        try writer.finish()
        let bytes = try Data(contentsOf: file)
        var header = Array(bytes.prefix(28 + 16))
        header[27] = 16
        putLE(&header, 22, 0, 4)
        let crc = OggCRC.checksum(header)
        putLE(&header, 22, UInt64(crc), 4)
        let truncated = Data(header) + bytes.dropFirst(28 + 19)
        #expect(OggPageReader.pages(in: truncated).validBytes == truncated.count)
        try truncated.write(to: file)
        let rows = try LegacyNoteAudit.report(recordings: folder, queue: queue)
        #expect(rows.last == "\(name)\t20\t-\tunknown")
    }

    @Test func auditReportsAudioWrittenAfterPrematureSealWithoutChangingFiles() throws {
        let folder = try makeDirectory()
        defer { try? FileManager.default.removeItem(at: folder) }
        let queue = folder.appending(path: "UploadQueue")
        try FileManager.default.createDirectory(at: queue, withIntermediateDirectories: false)
        let writer = try write(670, to: folder.appending(path: "\(UUID()).app.partial"))
        let named = try OggOpusFileWriter.seal(url: writer.url)
        #expect(named == 13000)
        let file = try NoteRecordingFiles.finalize(writer.url, durationMs: named)
        for _ in 0..<500 { try writer.append(opusPacket()) }
        try writer.finish()
        let bytes = try Data(contentsOf: file)
        let normal = folder.appending(path: "\(UUID()).device.23400.opus")
        try bytes.write(to: normal)
        let torn = folder.appending(path: "\(UUID()).app.1000.opus")
        try bytes.dropLast().write(to: torn)
        let partial = folder.appending(path: "\(UUID()).app.partial")
        try bytes.dropLast().write(to: partial)
        let job = queue.appending(path: "note-" + file.lastPathComponent)
        try FileManager.default.createDirectory(at: job, withIntermediateDirectories: false)

        let rows = try LegacyNoteAudit.report(recordings: folder, queue: queue)
        #expect(rows.count == 4)
        #expect(rows.contains("\(file.lastPathComponent)\t13000\t23400\tlonger"))
        #expect(rows.contains("\(normal.lastPathComponent)\t23400\t23400\tmatch"))
        #expect(rows.contains("\(torn.lastPathComponent)\t1000\t-\tunknown"))
        #expect(try Data(contentsOf: file) == bytes)
        #expect(try Data(contentsOf: torn) == bytes.dropLast())
        #expect(try Data(contentsOf: partial) == bytes.dropLast())

        try Data().write(to: job.appending(path: "removed"))
        let removed = try LegacyNoteAudit.report(recordings: folder, queue: queue)
        #expect(removed.contains("\(file.lastPathComponent)\t13000\t-\tremoved"))
        #expect(!removed.contains { $0.hasSuffix("longer") })
    }
}
#endif
