import Foundation

/// The live audio stream. A burst starts with `*DEV#stream#<total>#<frameBytes>#` (18 bytes for
/// `*DEV#stream#40#40#`) and raw payload right after the fourth `#`; later notifies carry raw bytes
/// until `total` bytes have arrived. The completed buffer is cut into `frameBytes` slices, and each
/// slice is one Opus packet. The first notify can hold only the header.
public struct StreamReassembler: Sendable {
    public enum Failure: Error, Equatable, Sendable {
        case malformedHeader
        case overflow(expected: Int, got: Int)
    }

    private var buffer: [UInt8] = []
    private var total = 0
    private var frameBytes = 0
    private var active = false

    public init() {}

    public static func isStreamHeader(_ data: Data) -> Bool {
        data.starts(with: Array("*DEV#stream#".utf8))
    }

    public var isAssembling: Bool { active }

    /// Starts a burst from the first notify. A burst already in progress is dropped.
    public mutating func begin(_ data: Data) throws -> [Data] {
        active = false
        buffer.removeAll(keepingCapacity: true)
        let bytes = [UInt8](data)
        var hashes = 0
        var payloadStart = bytes.count
        for (i, byte) in bytes.enumerated() where byte == UInt8(ascii: "#") {
            hashes += 1
            if hashes == 4 {
                payloadStart = i + 1
                break
            }
        }
        guard hashes == 4,
            let header = NoteFrame.parse(Data(bytes[0..<payloadStart])), header.command == "stream",
            let total = header.int(at: 0), let frameBytes = header.int(at: 1),
            total > 0, frameBytes > 0
        else { throw Failure.malformedHeader }
        self.total = total
        self.frameBytes = frameBytes
        active = true
        // Payload past `total` in the first notify is cut, as the PoC does.
        return try append(Data(bytes[payloadStart...].prefix(total)))
    }

    /// Adds raw continuation bytes. Returns the frames once the burst is complete. Extra bytes
    /// past `total` fail the burst.
    public mutating func append(_ data: Data) throws -> [Data] {
        guard active else { return [] }
        if buffer.count + data.count > total {
            let got = buffer.count + data.count
            active = false
            buffer.removeAll()
            throw Failure.overflow(expected: total, got: got)
        }
        buffer += data
        guard buffer.count == total else { return [] }
        defer {
            active = false
            buffer.removeAll(keepingCapacity: true)
        }
        return stride(from: 0, to: total - frameBytes + 1, by: frameBytes).map {
            Data(buffer[$0..<($0 + frameBytes)])
        }
    }
}
