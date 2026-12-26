import Foundation
import Testing

@testable import NoteKit

struct FramingTests {
    @Test func buildsAppFrames() {
        #expect(NoteFrame.app("battery").encoded() == Data(ascii: "*APP#battery#"))
        #expect(NoteFrame.app("rtc", 1_800_000_000).encoded() == Data(ascii: "*APP#rtc#1800000000#"))
        #expect(
            RecordCommand.frame(.start, quality: .khz32).encoded() == Data(ascii: "*APP#record#1#2#1#"))
        #expect(
            RecordCommand.frame(.stop, quality: .khz16).encoded() == Data(ascii: "*APP#record#0#1#1#"))
        #expect(
            RecordCommand.frame(.pause, quality: .khz8).encoded() == Data(ascii: "*APP#record#2#0#1#"))
        #expect(
            RecordCommand.frame(.resume, quality: .khz32).encoded() == Data(ascii: "*APP#record#3#2#1#"))
    }

    @Test func parsesDevFrames() throws {
        let frame = try #require(NoteFrame.parse(Data(ascii: "*DEV#devrec#1#2#0#")))
        #expect(frame.direction == .dev)
        #expect(frame.command == "devrec")
        #expect(frame.text == ["1", "2", "0"])
        #expect(frame.int(at: 1) == 2)
        #expect(frame.int(at: 3) == nil)
        #expect(NoteFrame.parse(Data(ascii: "*DEV#battery#"))?.args == [])
        #expect(NoteFrame.parse(Data(ascii: "*DEV#authsn#GSPKHW#"))?.text == ["GSPKHW"])
        #expect(NoteFrame.parse(Data(ascii: "garbage")) == nil)
        #expect(NoteFrame.parse(Data(ascii: "*DEV##")) == nil)
    }

    @Test func roundTripsAppFrames() throws {
        let frame = NoteFrame.app("record", 1, 2, 1)
        #expect(NoteFrame.parse(frame.encoded()) == frame)
    }

    @Test func parsesBinaryArgs() throws {
        let payload = Data([0x01, 0x23, 0xFF, 0x00, 0x23, 0x7F, 0x80, 0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18])
        var raw = Data(ascii: "*DEV#sdkkey#")
        raw.append(payload)
        raw.append(Data(ascii: "#tail#"))

        // Without the length the 0x23 bytes split the payload.
        #expect(NoteFrame.parse(raw)?.args.count != 2)

        let frame = try #require(NoteFrame.parse(raw, binaryArgLengths: ["sdkkey": 16]))
        #expect(frame.args[0] == payload)
        #expect(frame.text[1] == "tail")
        #expect(NoteFrame.parse(raw, binaryArgLengths: ["sdkkey": 15]) == nil)
        #expect(NoteFrame.parse(Data(ascii: "*DEV#sdkkey#short#"), binaryArgLengths: ["sdkkey": 16]) == nil)
    }

    @Test func encodesBinaryAppFrames() {
        let payload = Data([1, 2, 3])
        #expect(NoteFrame.appBinary("algkey", payload).encoded() == Data(ascii: "*APP#algkey#") + payload + Data(ascii: "#"))
    }
}

struct AdParserTests {
    @Test func parsesTheDeviceAdvertisement() throws {
        let ad = try #require(AdParser.parse(manufacturerData: manufacturerData(), localName: "SecondBrain Note"))
        #expect(ad.sku == "602")
        #expect(ad.deviceType == 1)
        #expect(ad.idMark == "GSPKHW")
        #expect(ad.address == "02:CD:9C:F3:2B:01")
        #expect(ad.isBound)
        #expect(ad.protocolVersion == 24)
        #expect(ad.sku2 == "02")
        #expect(ad.color == 3)
        #expect(ad.isSecondBrainNote)
        #expect(ad.hasAbility(.rtc))  // bit 25
        #expect(!ad.hasAbility(.wifi))
    }

    @Test func unboundDeviceHasNoBoundFlag() throws {
        let ad = try #require(AdParser.parse(manufacturerData: manufacturerData(flags: 0x00), localName: "SecondBrain Note"))
        #expect(!ad.isBound)
    }

    @Test func ignoresOldProtocols() {
        #expect(AdParser.parse(manufacturerData: manufacturerData(proto: 20), localName: "SecondBrain Note") == nil)
        #expect(AdParser.parse(manufacturerData: manufacturerData(proto: 21), localName: "SecondBrain Note") != nil)
    }

    @Test func requiresTheNVMagic() {
        #expect(AdParser.parse(manufacturerData: manufacturerData(magic: "XX"), localName: "SecondBrain Note") == nil)
    }

    @Test func rejectsShortOrUnnamedRecords() {
        #expect(AdParser.parse(manufacturerData: manufacturerData().prefix(15), localName: "SecondBrain Note") == nil)
        #expect(AdParser.parse(manufacturerData: manufacturerData().prefix(24), localName: "SecondBrain Note") == nil)
        #expect(AdParser.parse(manufacturerData: manufacturerData(), localName: nil) == nil)
        #expect(AdParser.parse(manufacturerData: manufacturerData(), localName: "") == nil)
    }

    @Test func rejectsNonPrintableSku() {
        #expect(AdParser.parse(manufacturerData: manufacturerData(sku: "6\u{1}2"), localName: "SecondBrain Note") == nil)
    }

    @Test func otherNamesParseButDoNotMatchTheNote() throws {
        let ad = try #require(AdParser.parse(manufacturerData: manufacturerData(), localName: "Other"))
        #expect(!ad.isSecondBrainNote)
    }

    @Test func mapsSkusToDeviceTypes() throws {
        for (sku, type) in [("601", 0), ("603", 2), ("606", 5), ("699", -1)] {
            let ad = try #require(AdParser.parse(manufacturerData: manufacturerData(sku: sku), localName: "x"))
            #expect(ad.deviceType == type)
        }
    }
}

struct AppKeyAuthTests {
    @Test func packetIsIVThenCBCOfTheAppKey() throws {
        let packet = try #require(AppKeyAuth.packet(credentials: testCredentials))
        #expect(packet.count == 32)
        #expect(AppKeyAuth.appKey(inPacket: packet, credentials: testCredentials) == testCredentials.appKey)
    }

    @Test func packetNeverContainsTheFrameTerminator() throws {
        for _ in 0..<200 {
            let packet = try #require(AppKeyAuth.packet(credentials: testCredentials))
            #expect(!packet.contains(0x23))
        }
    }

    @Test func redrawsTheIVWhenItContainsAHash() throws {
        var attempts = 0
        let dirty = [UInt8](repeating: 0x23, count: 16)
        let packet = try #require(
            AppKeyAuth.packet(credentials: testCredentials) {
                attempts += 1
                // Three bad IVs, then distinct clean ones until the ciphertext is clean too.
                return attempts <= 3 ? dirty : (0..<16).map { UInt8((attempts * 7 + $0) % 200) }
            })
        #expect(attempts >= 4)
        #expect(!packet.contains(0x23))
        #expect(Array(packet.prefix(16)) != dirty)
    }

    @Test func redrawsWhenTheCiphertextContainsAHash() throws {
        // An IV without 0x23 whose ciphertext has one: drawing it forever never succeeds.
        func candidate(_ seed: Int) -> [UInt8] {
            (0..<16).map { (i: Int) -> UInt8 in
                let byte = UInt8(truncatingIfNeeded: seed &* 31 &+ i &* 17)
                return byte == 0x23 ? 0x24 : byte
            }
        }
        let badIV = try #require(
            (0..<5000).lazy.map(candidate).first { iv in
                AppKeyAuth.packet(credentials: testCredentials, randomIV: { iv }) == nil
            })
        var calls = 0
        let packet = try #require(
            AppKeyAuth.packet(credentials: testCredentials) {
                calls += 1
                return calls == 1 ? badIV : (0..<16).map { UInt8((calls * 11 + $0) % 200) }
            })
        #expect(calls >= 2)
        #expect(Array(packet.prefix(16)) != badIV)
        #expect(!packet.contains(0x23))
    }

    @Test func givesUpAfterSixtyFourAttempts() {
        var attempts = 0
        let packet = AppKeyAuth.packet(credentials: testCredentials) {
            attempts += 1
            return [UInt8](repeating: 0x23, count: 16)
        }
        #expect(packet == nil)
        #expect(attempts == 64)
    }

    @Test func rejectsMalformedCredentials() {
        #expect(NoteCredentials(appKey: "short", aesKeyHex: "000102030405060708090a0b0c0d0e0f") == nil)
        #expect(NoteCredentials(appKey: "TESTAPPKEY000001", aesKeyHex: "zz") == nil)
        #expect(NoteCredentials(appKey: "TESTAPPKEY000001", aesKeyHex: "0001") == nil)
    }

    /// Runs with the vendor keys when supplied by the environment.
    @Test(
        .enabled(
            if: ProcessInfo.processInfo.environment["NOTE_APP_KEY"] != nil
                && ProcessInfo.processInfo.environment["NOTE_AUTH_AES_KEY_HEX"] != nil,
            "NOTE_APP_KEY / NOTE_AUTH_AES_KEY_HEX not set."))
    func vendorKeysBuildAValidPacket() throws {
        let env = ProcessInfo.processInfo.environment
        // Keep credentials and packet bytes out of assertion diagnostics.
        guard let credentials = NoteCredentials(
            appKey: env["NOTE_APP_KEY"] ?? "", aesKeyHex: env["NOTE_AUTH_AES_KEY_HEX"] ?? ""),
            let packet = AppKeyAuth.packet(credentials: credentials)
        else {
            Issue.record("Could not build a packet with the supplied credentials")
            return
        }
        let valid = packet.count == 32 && !packet.contains(0x23)
            && AppKeyAuth.appKey(inPacket: packet, credentials: credentials) == credentials.appKey
        #expect(valid)
    }
}

struct StreamReassemblerTests {
    private func burst(frames: Int, size: Int = 40) -> (header: Data, payload: Data, frames: [Data]) {
        let list = (0..<frames).map { opusPacket(size: size, fill: UInt8($0 + 1)) }
        return (Data(ascii: "*DEV#stream#\(frames * size)#\(size)#"), list.reduce(Data(), +), list)
    }

    @Test func headerIsEighteenBytesForTheMeasuredStream() {
        #expect(Data(ascii: "*DEV#stream#40#40#").count == 18)
    }

    @Test func singleNotifyCarriesWholeBurst() throws {
        let b = burst(frames: 1)
        var r = StreamReassembler()
        #expect(try r.begin(b.header + b.payload) == b.frames)
        #expect(!r.isAssembling)
    }

    @Test func headerOnlyFirstPacketThenContinuations() throws {
        let b = burst(frames: 4)
        var r = StreamReassembler()
        #expect(try r.begin(b.header).isEmpty)
        #expect(r.isAssembling)
        #expect(try r.append(b.payload.prefix(50)).isEmpty)
        #expect(try r.append(b.payload.dropFirst(50).prefix(70)).isEmpty)
        #expect(try r.append(b.payload.dropFirst(120)) == b.frames)
    }

    @Test func burstSplitAcrossNotifiesMidFrame() throws {
        let b = burst(frames: 3)
        var r = StreamReassembler()
        #expect(try r.begin(b.header + b.payload.prefix(17)).isEmpty)
        #expect(try r.append(b.payload.dropFirst(17)) == b.frames)
    }

    @Test func payloadMayContainHashBytes() throws {
        var frame = opusPacket()
        frame[5] = 0x23
        frame[6] = 0x23
        var r = StreamReassembler()
        #expect(try r.begin(Data(ascii: "*DEV#stream#40#40#") + frame) == [frame])
    }

    @Test func consecutiveBurstsReuseTheReassembler() throws {
        let b = burst(frames: 2)
        var r = StreamReassembler()
        #expect(try r.begin(b.header + b.payload) == b.frames)
        #expect(try r.begin(b.header + b.payload) == b.frames)
    }

    @Test func newHeaderDropsAnUnfinishedBurst() throws {
        let b = burst(frames: 2)
        var r = StreamReassembler()
        _ = try r.begin(b.header + b.payload.prefix(30))
        #expect(try r.begin(b.header + b.payload) == b.frames)
    }

    @Test func extraBytesInAContinuationFailTheBurst() throws {
        let b = burst(frames: 2)
        var r = StreamReassembler()
        _ = try r.begin(b.header)
        #expect(throws: StreamReassembler.Failure.overflow(expected: 80, got: 90)) {
            try r.append(Data(repeating: 1, count: 90))
        }
        #expect(!r.isAssembling)
    }

    @Test func firstNotifyPayloadPastTotalIsCut() throws {
        let b = burst(frames: 1)
        var r = StreamReassembler()
        #expect(try r.begin(b.header + b.payload + Data([9, 9, 9])) == b.frames)
    }

    @Test func rejectsMalformedHeaders() {
        var r = StreamReassembler()
        for bad in ["*DEV#stream#", "*DEV#stream#x#40#", "*DEV#stream#40#0#", "*DEV#stream#0#40#", "*DEV#stream#40#"] {
            #expect(throws: StreamReassembler.Failure.malformedHeader) { try r.begin(Data(ascii: bad)) }
        }
    }

    @Test func continuationWithoutABurstIsIgnored() throws {
        var r = StreamReassembler()
        #expect(try r.append(Data(repeating: 1, count: 40)).isEmpty)
    }

    @Test func trailingBytesThatDoNotFillAFrameAreDropped() throws {
        var r = StreamReassembler()
        let frames = try r.begin(Data(ascii: "*DEV#stream#90#40#") + Data(repeating: 0xF8, count: 90))
        #expect(frames.count == 2)
    }
}

struct RecordProtocolTests {
    private func intent(_ raw: String) -> DeviceRecordIntent? {
        NoteFrame.parse(Data(ascii: raw)).flatMap(DeviceRecordIntent.init)
    }

    @Test func unpacksPackedFormat() {
        // 16 kHz, mono, frame ms x 2 = 40, 32 kbps.
        let packed = (UInt64(16) << 26) | (UInt64(1) << 23) | (UInt64(40) << 16) | (UInt64(32) << 6)
        let f = PackedFormat(unpacking: packed)
        #expect(f.sampleRate == 16000)
        #expect(f.channels == 1)
        #expect(f.frameMsTimesTwo == 40)
        #expect(f.frameMs == 20)
        #expect(f.bitrate == 32000)
        #expect(f.frameSizeSamples == 320)
        #expect(f.packetSize == 80)
    }

    @Test func unpacksFieldBoundaries() {
        let f = PackedFormat(unpacking: (UInt64(63) << 26) | (UInt64(7) << 23) | (UInt64(127) << 16) | (UInt64(1023) << 6))
        #expect(f.sampleRate == 63000)
        #expect(f.channels == 7)
        #expect(f.frameMsTimesTwo == 127)
        #expect(f.bitrate == 1_023_000)
    }

    @Test func autoAcksDeviceRecordIntentWithTheSameValues() throws {
        let frame = try #require(NoteFrame.parse(Data(ascii: "*DEV#devrec#1#2#0#")))
        let start = try #require(DeviceRecordIntent(frame))
        #expect(start.action == .start)
        #expect(start.mode == 2)
        #expect(start.aiMode == 0)
        #expect(start.quality == .khz32)
        #expect(start.autoAck.encoded() == Data(ascii: "*APP#record#1#2#1#"))

        let stop = try #require(intent("*DEV#devrec#0#1#0#"))
        #expect(stop.autoAck.encoded() == Data(ascii: "*APP#record#0#1#1#"))
    }

    @Test func rejectsIncompleteDeviceIntents() throws {
        for raw in ["*DEV#devrec#1#2#", "*DEV#devrec#9#2#0#", "*DEV#devrec#x#2#0#", "*DEV#record#1#2#0#"] {
            #expect(intent(raw) == nil)
        }
    }

    @Test func qualitySampleRates() {
        #expect(RecordQuality.allCases.map(\.sampleRate) == [8000, 16000, 32000])
    }
}
