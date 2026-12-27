import Foundation

/// What the phone recorder tells the person when it stops or cannot restart the microphone.
/// Looked up in NoteKit's own String Catalog (`Localizable.xcstrings`), not the app's.
enum PhoneRecorderMessage {
    static var microphoneRestartFailed: String {
        String(localized: "마이크를 다시 켜지 못했어요.", bundle: .module,
            comment: "Shown when the microphone cannot be switched back on after an interruption or a route change")
    }

    static var tailSaveFailed: String {
        String(localized: "녹음 끝부분을 저장하지 못했어요.", bundle: .module,
            comment: "Shown when the last part of a recording could not be written as the recording stopped")
    }

    static var encodeFailed: String {
        String(localized: "녹음을 변환하지 못해 멈췄어요.", bundle: .module,
            comment: "Shown when audio could not be encoded to Opus and the recording stopped")
    }

    static var saveFailed: String {
        String(localized: "녹음을 저장하지 못해 멈췄어요.", bundle: .module,
            comment: "Shown when audio could not be written to disk and the recording stopped")
    }
}
