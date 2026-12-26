import Foundation

/// Constants fixed by the device firmware (proto 24).
public enum NoteProtocol {
    public static let advertisedName = "SecondBrain Note"
    public static let minimumProtocolVersion = 21

    public static let primaryService = "06068d0c-6b97-11ef-b864-0240ac120002"
    /// Write-without-response only. A default write answers `GATT_WRITE_NOT_PERMITTED`.
    public static let commandCharacteristic = "06068d1c-6b97-11ef-b864-0241ac120002"
    public static let notifyCharacteristic = "06068d2c-6b97-11ef-b864-0242ac120002"
    public static let deviceInfoCharacteristic = "06068d3c-6b97-11ef-b864-0243ac120002"
    public static let batteryService = "180F"
    public static let batteryLevelCharacteristic = "2A19"

    /// Bit positions in the advertised abilities bitmap.
    public enum Ability: Int, Sendable {
        case localStorage = 31, wifi = 30, meetingRecording = 29, callRecording = 28
        case meetingNoiseReduction = 27, classicBluetooth = 26, rtc = 25, mediaRecording = 24
        case flashNote = 19, recordMark = 18, pauseResume = 17
    }
}

/// One `*APP#cmd#args#` or `*DEV#cmd#args#` frame. Args are raw bytes because a few commands
/// carry binary payloads (the appkey packet, algkey).
public struct NoteFrame: Equatable, Sendable {
    public enum Direction: String, Sendable { case app = "APP", dev = "DEV" }

    public var direction: Direction
    public var command: String
    public var args: [Data]

    private static let hash = UInt8(ascii: "#")

    public init(_ direction: Direction, _ command: String, args: [Data] = []) {
        self.direction = direction
        self.command = command
        self.args = args
    }

    /// `*APP#command#a#b#`.
    public static func app(_ command: String, _ args: any CustomStringConvertible...) -> NoteFrame {
        NoteFrame(.app, command, args: args.map { Data($0.description.utf8) })
    }

    /// `*APP#command#<payload>#`. The payload is raw bytes and must not contain `#`.
    public static func appBinary(_ command: String, _ payload: Data) -> NoteFrame {
        NoteFrame(.app, command, args: [payload])
    }

    public func encoded() -> Data {
        var out = Data("*\(direction.rawValue)#\(command)#".utf8)
        for arg in args {
            out.append(arg)
            out.append(Self.hash)
        }
        return out
    }

    public var text: [String] { args.map { String(decoding: $0, as: UTF8.self) } }

    public func int(at index: Int) -> Int? {
        guard args.indices.contains(index) else { return nil }
        return Int(String(decoding: args[index], as: UTF8.self))
    }

    /// Parses a frame. `#` ends an arg, so a binary arg that may contain `#` is only parseable when
    /// its length is known: `binaryArgLengths[command]` is the byte length of the first arg.
    public static func parse(_ data: Data, binaryArgLengths: [String: Int] = [:]) -> NoteFrame? {
        let bytes = [UInt8](data)
        let direction: Direction
        if bytes.starts(with: Array("*DEV#".utf8)) {
            direction = .dev
        } else if bytes.starts(with: Array("*APP#".utf8)) {
            direction = .app
        } else {
            return nil
        }
        let nameStart = 5
        let nameEnd = bytes[nameStart...].firstIndex(of: hash) ?? bytes.count
        guard nameEnd > nameStart else { return nil }
        let command = String(decoding: bytes[nameStart..<nameEnd], as: UTF8.self)
        var at = min(nameEnd + 1, bytes.count)
        var args: [Data] = []

        if let length = binaryArgLengths[command] {
            let end = at + length
            guard end <= bytes.count, end == bytes.count || bytes[end] == hash else { return nil }
            args.append(Data(bytes[at..<end]))
            at = min(end + 1, bytes.count)
        }
        if at < bytes.count {
            var tokens = bytes[at...].split(separator: hash, omittingEmptySubsequences: false)
            if tokens.last?.isEmpty == true { tokens.removeLast() }
            args += tokens.map { Data($0) }
        }
        return NoteFrame(direction, command, args: args)
    }
}
