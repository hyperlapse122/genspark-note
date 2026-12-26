import AVFoundation
import Foundation
import os

public enum OpusEncodeError: Error, Equatable, Sendable {
    case unavailable
    case failed(String)
}

/// 16 kHz mono or stereo Float32 PCM in, raw Opus packets (20 ms each, TOC byte first) out, using the
/// system's Opus encoder through `AVAudioConverter`. No libopus is bundled: the converter encodes
/// Opus on iOS and macOS.
public final class OpusPacketEncoder {
    public static let sampleRate = 16000
    public static let bitRate = 24000

    private let converter: AVAudioConverter
    private let inputFormat: AVAudioFormat
    private let outputFormat: AVAudioFormat
    private var drained = false

    /// Encoder delay in 48 kHz samples, for the OpusHead `preSkip`.
    public let preSkip: Int
    public let channels: Int

    public init(channels: Int = 1) throws {
        guard (1...2).contains(channels) else { throw OpusEncodeError.unavailable }
        guard
            let input = AVAudioFormat(
                commonFormat: .pcmFormatFloat32, sampleRate: Double(Self.sampleRate), channels: AVAudioChannelCount(channels), interleaved: false)
        else { throw OpusEncodeError.unavailable }
        var description = AudioStreamBasicDescription(
            mSampleRate: Double(Self.sampleRate), mFormatID: kAudioFormatOpus, mFormatFlags: 0,
            mBytesPerPacket: 0, mFramesPerPacket: 320, mBytesPerFrame: 0, mChannelsPerFrame: UInt32(channels),
            mBitsPerChannel: 0, mReserved: 0)
        guard let output = AVAudioFormat(streamDescription: &description),
            let converter = AVAudioConverter(from: input, to: output)
        else { throw OpusEncodeError.unavailable }
        converter.bitRate = Self.bitRate * channels
        self.channels = channels
        inputFormat = input
        outputFormat = output
        self.converter = converter
        preSkip = Int(converter.primeInfo.leadingFrames) * 48000 / Self.sampleRate
    }

    /// Encodes an interleaved PCM block. A partial 20 ms frame waits inside the converter for the next call.
    public func encode(_ samples: [Float]) throws -> [Data] {
        guard !samples.isEmpty else { return [] }
        let count = AVAudioFrameCount(samples.count / channels)
        guard samples.count % channels == 0,
            let buffer = AVAudioPCMBuffer(pcmFormat: inputFormat, frameCapacity: count),
            let planes = buffer.floatChannelData else {
            throw OpusEncodeError.failed("buffer")
        }
        buffer.frameLength = count
        if channels == 1 {
            samples.withUnsafeBufferPointer { planes[0].update(from: $0.baseAddress!, count: samples.count) }
        } else {
            for frame in 0..<Int(count) {
                for channel in 0..<channels {
                    planes[channel][frame] = samples[frame * channels + channel]
                }
            }
        }
        return try encode(buffer)
    }

    public func encode(_ buffer: AVAudioPCMBuffer) throws -> [Data] {
        guard buffer.format == inputFormat else { throw OpusEncodeError.failed("format") }
        // The converter may request input repeatedly. Hand off this block exactly once.
        let pending = OSAllocatedUnfairLock(uncheckedState: Optional(buffer))
        return try run { _, status in
            let next = pending.withLockUnchecked { input in
                defer { input = nil }
                return input
            }
            status.pointee = next == nil ? .noDataNow : .haveData
            return next
        }
    }

    /// Flushes the last partial frame. Call once, after the last `encode`.
    public func finish() throws -> [Data] {
        guard !drained else { return [] }
        drained = true
        return try run { _, status in
            status.pointee = .endOfStream
            return nil
        }
    }

    private func run(_ input: @escaping AVAudioConverterInputBlock) throws -> [Data] {
        var packets: [Data] = []
        let output = AVAudioCompressedBuffer(
            format: outputFormat, packetCapacity: 16, maximumPacketSize: converter.maximumOutputPacketSize)
        while true {
            output.byteLength = 0
            var error: NSError?
            let status = converter.convert(to: output, error: &error, withInputFrom: input)
            if status == .error { throw OpusEncodeError.failed(error?.localizedDescription ?? "convert") }
            if let descriptions = output.packetDescriptions {
                let base = output.data.assumingMemoryBound(to: UInt8.self)
                for i in 0..<Int(output.packetCount) {
                    let d = descriptions[i]
                    packets.append(Data(bytes: base + Int(d.mStartOffset), count: Int(d.mDataByteSize)))
                }
            }
            if status != .haveData || output.packetCount == 0 { return packets }
        }
    }
}
