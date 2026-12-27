import AudioToolbox
import Foundation

public enum OggOpusRemuxError: Error, Equatable { case notOpus, noAudio, audioFile(OSStatus) }

/// Rewrites an Ogg Opus file as CAF holding the same Opus packets. Ogg has no seek index, so
/// AVFoundation estimates positions from the bitrate and lands seconds or minutes off on speech;
/// CAF carries a packet table, so every seek is exact. No audio is decoded or re-encoded.
public enum OggOpusRemux {
    public static func caf(fromOgg data: Data, to url: URL) throws {
        let pages = OggPageReader.pages(in: data).pages
        var packets: [Data] = []
        var partial = Data()
        for page in pages {
            var at = page.body.startIndex
            for lace in page.lacing {
                partial.append(page.body[at..<(at + Int(lace))])
                at += Int(lace)
                if lace < 255 { packets.append(partial); partial = Data() }
            }
        }
        guard packets.count > 2, packets[0].starts(with: Array("OpusHead".utf8)) else { throw OggOpusRemuxError.notOpus }
        let head = [UInt8](packets[0])
        let channels = UInt32(head[9])
        let preSkip = Int64(head[10]) | Int64(head[11]) << 8
        let audio = Array(packets.dropFirst(2))
        guard !audio.isEmpty else { throw OggOpusRemuxError.noAudio }

        var format = AudioStreamBasicDescription(
            mSampleRate: 48000, mFormatID: kAudioFormatOpus, mFormatFlags: 0, mBytesPerPacket: 0,
            mFramesPerPacket: 0, mBytesPerFrame: 0, mChannelsPerFrame: channels, mBitsPerChannel: 0, mReserved: 0)
        var file: AudioFileID?
        try check(AudioFileCreateWithURL(url as CFURL, kAudioFileCAFType, &format, .eraseFile, &file))
        guard let file else { throw OggOpusRemuxError.audioFile(-1) }
        defer { AudioFileClose(file) }

        var descriptions: [AudioStreamPacketDescription] = []
        var body = Data()
        var frames: Int64 = 0
        for p in audio {
            let n = try OpusTOC.samples(p)
            descriptions.append(AudioStreamPacketDescription(
                mStartOffset: Int64(body.count), mVariableFramesInPacket: UInt32(n), mDataByteSize: UInt32(p.count)))
            body.append(p)
            frames += Int64(n)
        }
        var count = UInt32(descriptions.count)
        try body.withUnsafeBytes { raw in
            try check(AudioFileWritePackets(file, false, UInt32(body.count), &descriptions, 0, &count, raw.baseAddress!))
        }
        let lastGranule = Int64(pages.last { $0.granule != UInt64.max }?.granule ?? UInt64(frames))
        let valid = max(0, min(frames, lastGranule) - preSkip)
        var table = AudioFilePacketTableInfo(
            mNumberValidFrames: valid, mPrimingFrames: Int32(preSkip), mRemainderFrames: Int32(frames - preSkip - valid))
        try check(AudioFileSetProperty(file, kAudioFilePropertyPacketTableInfo,
                                       UInt32(MemoryLayout<AudioFilePacketTableInfo>.size), &table))
    }

    private static func check(_ status: OSStatus) throws {
        if status != noErr { throw OggOpusRemuxError.audioFile(status) }
    }
}
