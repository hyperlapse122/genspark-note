import Foundation
import Testing

@testable import NoteAudio

/// Writes down what the recorder tells it, with the sink's progress at each moment.
@MainActor
final class RecordingListener: PhoneAudioListener {
    private let sink: FileSink
    private(set) var beganAfterSinkBegan: [Int] = []
    private(set) var blocks: [(firstSample: Int, count: Int)] = []
    private(set) var endedAfterSinkEnded: [Int] = []

    init(sink: FileSink) { self.sink = sink }

    func phoneAudioBegan() { beganAfterSinkBegan.append(sink.began.count) }
    func phoneAudio(_ block: [Float], firstSample: Int) { blocks.append((firstSample, block.count)) }
    func phoneAudioEnded() { endedAfterSinkEnded.append(sink.ended) }

    var samplesHeard: Int { blocks.reduce(0) { $0 + $1.count } }
}

@MainActor
struct PhoneAudioListenerTests {
    let source = FakeSource()
    let sink: FileSink
    let recorder: PhoneRecorder
    let listener: RecordingListener

    init() throws {
        sink = FileSink(directory: try temporaryDirectory())
        recorder = PhoneRecorder(source: source, sink: sink)
        listener = RecordingListener(sink: sink)
        recorder.listener = listener
    }

    @Test func `The listener hears the recording begin, every block, and the end, each after the sink`() throws {
        try recorder.start()
        source.push(seconds: 0.3)
        recorder.stop()

        #expect(listener.beganAfterSinkBegan == [1], "began is told after the sink has begun")
        #expect(listener.blocks.map(\.count) == [1600, 1600, 1600])
        #expect(listener.endedAfterSinkEnded == [1], "ended is told after the sink has ended")
    }

    @Test func `Blocks arrive on the recording's own clock, so paused time leaves no gap`() throws {
        try recorder.start()
        source.push(seconds: 1)
        recorder.pause()
        source.push(seconds: 5)  // the microphone keeps running; the recorder drops these blocks
        recorder.resume()
        source.push(seconds: 1)
        recorder.stop()

        #expect(listener.samplesHeard == 32_000, "only the 2 s that were recorded")
        var next = 0
        for block in listener.blocks {
            #expect(block.firstSample == next)
            next += block.count
        }
    }

    @Test func `Audio the sink could not keep never reaches the listener`() throws {
        try recorder.start()
        source.push(seconds: 1)
        sink.failAfterPackets = sink.packets
        source.push(seconds: 1)

        #expect(recorder.state == .idle)
        #expect(listener.samplesHeard == recorder.audioMs * 16, "the listener heard what the clock counted")
        #expect(listener.endedAfterSinkEnded == [1])
    }

    @Test func `A recorder with no listener records as before`() throws {
        recorder.listener = nil
        try recorder.start()
        source.push(seconds: 1)
        recorder.stop()
        #expect(sink.chunks.count == 1)
        #expect(listener.blocks.isEmpty && listener.endedAfterSinkEnded.isEmpty)
    }
}
