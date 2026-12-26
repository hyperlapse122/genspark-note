import Foundation

/// `record#<action>#...` action codes.
public enum RecordAction: Int, Sendable {
    case stop = 0, start = 1, pause = 2, resume = 3
}

/// Record quality as the device numbers it. It sets the OpusHead input sample rate only; the
/// stream's frame size is whatever the device encodes.
public enum RecordQuality: Int, Sendable, CaseIterable {
    case khz8 = 0, khz16 = 1, khz32 = 2

    public var sampleRate: Int {
        switch self {
        case .khz8: 8000
        case .khz16: 16000
        case .khz32: 32000
        }
    }
}

public enum RecordCommand {
    /// A-flow: `*APP#record#<action>#<quality>#1#`. Start is `1`, stop `0`, pause `2`, resume `3`.
    public static func frame(_ action: RecordAction, quality: RecordQuality) -> NoteFrame {
        .app("record", action.rawValue, quality.rawValue, 1)
    }
}

/// B-flow: the device button pushes `*DEV#devrec#<action>#<mode>#<aiMode>#`.
public struct DeviceRecordIntent: Equatable, Sendable {
    public var action: RecordAction
    public var mode: Int
    public var aiMode: Int

    public init?(_ frame: NoteFrame) {
        guard frame.direction == .dev, frame.command == "devrec",
            let rawAction = frame.int(at: 0), let action = RecordAction(rawValue: rawAction),
            let mode = frame.int(at: 1), let ai = frame.int(at: 2)
        else { return nil }
        self.action = action
        self.mode = mode
        self.aiMode = ai
    }

    /// The device waits for the app to repeat the same values: `*APP#record#<action>#<mode>#1#`,
    /// within a few milliseconds.
    public var autoAck: NoteFrame { .app("record", action.rawValue, mode, 1) }

    /// The mode field numbers qualities the same way A-flow does.
    public var quality: RecordQuality { RecordQuality(rawValue: mode) ?? .khz32 }
}

/// The `packedFmt` field of `*DEV#record#...` (proto 24 and later):
/// `[31:26]` sample rate in kHz, `[25:23]` channels, `[22:16]` frame ms times two,
/// `[15:6]` bitrate in kbps.
public struct PackedFormat: Equatable, Sendable {
    public var sampleRate: Int
    public var channels: Int
    public var frameMsTimesTwo: Int
    public var bitrate: Int

    public init(unpacking packed: UInt64) {
        sampleRate = Int((packed >> 26) & 63) * 1000
        channels = Int((packed >> 23) & 7)
        frameMsTimesTwo = Int((packed >> 16) & 127)
        bitrate = Int((packed >> 6) & 1023) * 1000
    }

    public var frameMs: Int { frameMsTimesTwo / 2 }
    public var frameSizeSamples: Int { (sampleRate / 1000) * frameMsTimesTwo / 2 }
    public var packetSize: Int { (bitrate / 1000 / 8) * frameMsTimesTwo / 2 }
}
