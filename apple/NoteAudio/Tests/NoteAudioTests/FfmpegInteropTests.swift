import Foundation
import Testing

@testable import NoteAudio

#if os(macOS)
    /// Cross-checks with a real demuxer and decoder when ffmpeg is installed, as the core tests do.
    struct FfmpegInteropTests {
        private static let ffmpegAvailable: Bool = {
            let p = Process()
            p.executableURL = URL(fileURLWithPath: "/usr/bin/env")
            p.arguments = ["ffprobe", "-version"]
            p.standardOutput = FileHandle.nullDevice
            p.standardError = FileHandle.nullDevice
            guard (try? p.run()) != nil else { return false }
            p.waitUntilExit()
            return p.terminationStatus == 0
        }()

        private func decodeErrors(_ url: URL) throws -> (status: Int32, stderr: String) {
            let p = Process()
            p.executableURL = URL(fileURLWithPath: "/usr/bin/env")
            p.arguments = ["ffmpeg", "-v", "error", "-xerror", "-i", url.path, "-f", "null", "-"]
            let err = Pipe()
            p.standardError = err
            try p.run()
            let data = err.fileHandleForReading.readDataToEndOfFile()
            p.waitUntilExit()
            return (p.terminationStatus, String(decoding: data, as: UTF8.self))
        }

        @Test(.enabled(if: ffmpegAvailable, "ffmpeg is not installed"))
        func finishedAndSealedFilesDecodeCleanly() throws {
            let dir = try temporaryDirectory()
            defer { try? FileManager.default.removeItem(at: dir) }
            let format = OpusStreamFormat(sampleRate: 16000)
            // The fixture contains 64 seconds of generated pink noise.
            let bytes = [UInt8](try Data(contentsOf: fixtureURL("noise.opuspackets")))
            var packets: [Data] = []
            var at = 0
            while at < bytes.count {
                let n = Int(bytes[at]) | Int(bytes[at + 1]) << 8
                packets.append(Data(bytes[(at + 2)..<(at + 2 + n)]))
                at += 2 + n
            }
            let finished = try OggOpusFileWriter(url: dir.appending(path: "finished.opus"), format: format)
            let crashed = try OggOpusFileWriter(url: dir.appending(path: "crashed.opus"), format: format)
            for p in packets.prefix(600) {
                try finished.append(p)
                try crashed.append(p)
            }
            try finished.finish()  // `crashed` is abandoned without finish()
            try OggOpusFileWriter.seal(url: crashed.url)
            for url in [finished.url, crashed.url] {
                let result = try decodeErrors(url)
                #expect(result.stderr == "", "\(url.lastPathComponent)")
                #expect(result.status == 0)
            }
        }
    }
#endif
