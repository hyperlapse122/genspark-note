// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "NoteAudio",
    defaultLocalization: "ko",
    platforms: [.iOS(.v17), .macOS(.v14)],
    products: [
        .library(name: "NoteAudio", targets: ["NoteAudio"]),
        .executable(name: "note-audit", targets: ["note-audit"]),
    ],
    targets: [
        .target(name: "NoteAudio", resources: [.process("Localizable.xcstrings")]),
        .executableTarget(name: "note-audit", dependencies: ["NoteAudio"]),
        .testTarget(name: "NoteAudioTests", dependencies: ["NoteAudio"]),
    ]
)
