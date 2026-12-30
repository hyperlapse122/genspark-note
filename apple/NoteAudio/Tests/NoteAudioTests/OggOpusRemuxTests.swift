import AVFoundation
import Foundation
import Testing

@testable import NoteAudio

/// The app plays CAF made from the server's Ogg, because AVFoundation seeks Ogg by bitrate estimate.
struct OggOpusRemuxTests {
    private func fixtureOgg() throws -> (ogg: Data, samples: Int) {
        let bytes = [UInt8](try Data(contentsOf: fixtureURL("noise.opuspackets")))
        var muxer = OggOpusMuxer(format: OpusStreamFormat(channels: 1, sampleRate: 16000))
        var out = muxer.headers()
        var samples = 0
        var at = 0
        while at < bytes.count {
            let n = Int(bytes[at]) | Int(bytes[at + 1]) << 8
            let packet = Data(bytes[(at + 2)..<(at + 2 + n)])
            samples += try OpusTOC.samples(packet)
            out += try muxer.push(packet)
            at += 2 + n
        }
        out += muxer.finish()
        return (out.reduce(Data(), +), samples)
    }

    /// 16 kHz mono PCM of `asset` from `start` for `seconds`, decoded by AVFoundation.
    private func decode(_ asset: AVURLAsset, from start: Double, seconds: Double) async throws -> [Float] {
        let track = try await asset.loadTracks(withMediaType: .audio)[0]
        let reader = try AVAssetReader(asset: asset)
        reader.timeRange = CMTimeRange(
            start: CMTime(seconds: start, preferredTimescale: 48000),
            duration: CMTime(seconds: seconds, preferredTimescale: 48000))
        let output = AVAssetReaderTrackOutput(track: track, outputSettings: [
            AVFormatIDKey: kAudioFormatLinearPCM, AVLinearPCMBitDepthKey: 32, AVLinearPCMIsFloatKey: true,
            AVLinearPCMIsBigEndianKey: false, AVLinearPCMIsNonInterleaved: false,
            AVSampleRateKey: 16000, AVNumberOfChannelsKey: 1,
        ])
        reader.add(output)
        reader.startReading()
        var samples: [Float] = []
        while let buffer = output.copyNextSampleBuffer(), let block = CMSampleBufferGetDataBuffer(buffer) {
            var data = Data(count: CMBlockBufferGetDataLength(block))
            data.withUnsafeMutableBytes { _ = CMBlockBufferCopyDataBytes(block, atOffset: 0, dataLength: $0.count, destination: $0.baseAddress!) }
            data.withUnsafeBytes { samples += $0.bindMemory(to: Float.self) }
        }
        return samples
    }

    @Test func cafKeepsTheExactDuration() async throws {
        let (ogg, samples) = try fixtureOgg()
        let caf = try temporaryDirectory().appending(path: "a.caf")
        try OggOpusRemux.caf(fromOgg: ogg, to: caf)
        let duration = try await AVURLAsset(url: caf).load(.duration).seconds
        let expected = Double(samples - OggOpusOptions().preSkip) / 48000
        #expect(abs(duration - expected) < 0.001)
    }

    /// A seek into the middle hears the same sound as decoding from the start and skipping ahead.
    @Test func seekLandsOnTheSameSoundAsADecodeFromTheStart() async throws {
        let (ogg, _) = try fixtureOgg()
        let caf = try temporaryDirectory().appending(path: "b.caf")
        try OggOpusRemux.caf(fromOgg: ogg, to: caf)
        let asset = AVURLAsset(url: caf)
        let whole = try await decode(asset, from: 0, seconds: 62)
        let seeked = try await decode(asset, from: 60, seconds: 1)
        let reference = Array(whole[(60 * 16000)..<(61 * 16000)])
        let n = min(reference.count, seeked.count)
        #expect(n > 15000)
        // Pearson correlation at zero lag. A landing off by even 10 ms drops it far below this.
        let a = reference[..<n], b = seeked[..<n]
        let ma = a.reduce(0, +) / Float(n), mb = b.reduce(0, +) / Float(n)
        var num: Float = 0, da: Float = 0, db: Float = 0
        for i in 0..<n {
            num += (a[a.startIndex + i] - ma) * (b[b.startIndex + i] - mb)
            da += (a[a.startIndex + i] - ma) * (a[a.startIndex + i] - ma)
            db += (b[b.startIndex + i] - mb) * (b[b.startIndex + i] - mb)
        }
        #expect(num / (da * db).squareRoot() > 0.95)
    }

    @Test func refusesSomethingThatIsNotOpus() throws {
        let caf = try temporaryDirectory().appending(path: "c.caf")
        #expect(throws: OggOpusRemuxError.notOpus) { try OggOpusRemux.caf(fromOgg: Data("nope".utf8), to: caf) }
    }
}
