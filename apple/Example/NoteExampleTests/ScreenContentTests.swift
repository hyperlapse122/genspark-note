import UIKit
import XCTest
@testable import NoteExample

final class ScreenContentTests: XCTestCase {
    func testRecordingStateReadsAsAStateInEveryLanguage() {
        let expected = [
            "en": ["Recording", "Recording paused"],
            "ja": ["録音中", "録音を一時停止中"],
            "ko": ["녹음 중", "일시 정지됨"],
        ]
        for (language, labels) in expected {
            XCTAssertEqual(["recording", "paused"].map { text(phaseLabel($0), in: language) }, labels)
        }
        for language in ["ja", "ko"] {
            XCTAssertNotEqual(text(phaseLabel("recording"), in: language), text("Recording", in: language))
            XCTAssertNotEqual(text(phaseLabel("paused"), in: language), text("Pause Recording", in: language))
        }
    }

    /// SwiftUI leaves the icon blank, with no error, when a symbol name does not exist.
    func testEverySymbolOnTheScreenExists() throws {
        let source = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
            .appendingPathComponent("../NoteExample/NoteExampleApp.swift")
        let code = try String(contentsOf: source, encoding: .utf8)
        let names = code.matches(of: #/system(?:Image|Name): "([^"]+)"/#).map { String($0.output.1) }
        XCTAssertFalse(names.isEmpty)
        for name in names {
            XCTAssertNotNil(UIImage(systemName: name), "No SF Symbol is named \(name)")
        }
    }

    private func text(_ resource: LocalizedStringResource, in language: String) -> String {
        var resource = resource
        resource.locale = Locale(identifier: language)
        return String(localized: resource)
    }
}
