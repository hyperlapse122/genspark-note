import AVFoundation
import Testing

@testable import NoteAudio

struct InputConversionTests {
    @Test func resamplesStereoWithoutCollapsingTheChannels() throws {
        let format = try #require(AVAudioFormat(
            commonFormat: .pcmFormatFloat32, sampleRate: 48_000, channels: 2, interleaved: false))
        let input = try #require(AVAudioPCMBuffer(pcmFormat: format, frameCapacity: 4_800))
        input.frameLength = 4_800
        let planes = try #require(input.floatChannelData)
        for frame in 0..<Int(input.frameLength) {
            let sample = Float(sin(Double(frame) * 2 * .pi * 440 / format.sampleRate))
            planes[0][frame] = sample
            planes[1][frame] = -sample
        }
        let conversion = try #require(InputConversion(from: format))
        var output: [Float] = []
        for _ in 0..<5 {
            output += try #require(conversion.interleavedSamples(input))
        }
        #expect(conversion.channels == 2)
        #expect(output.count.isMultiple(of: 2))
        // The streaming converter can retain its filter lookahead between callbacks.
        #expect((7680...8000).contains(output.count / 2))
        #expect(output.contains { abs($0) > 0.5 })
        #expect(stride(from: 0, to: output.count, by: 2).allSatisfy {
            abs(output[$0] + output[$0 + 1]) < 0.0001
        })
    }

    /// The audio engine delivers buffers on its own thread to a tap that main-actor code installed.
    @MainActor
    @Test func buffersFromTheAudioThreadReachTheMainActor() async throws {
        let format = try #require(AVAudioFormat(standardFormatWithSampleRate: 48_000, channels: 1))
        let conversion = try #require(InputConversion(from: format))
        let samples = await withCheckedContinuation { continuation in
            let tap = conversion.tap { block in
                MainActor.assertIsolated()
                continuation.resume(returning: block.count)
            }
            DispatchQueue(label: "audio").async {
                let input = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: 4_800)!
                input.frameLength = 4_800
                tap(input, AVAudioTime(hostTime: 0))
            }
        }
        #expect(samples > 0)
    }
}
