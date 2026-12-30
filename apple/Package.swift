// swift-tools-version: 6.0
import Foundation
import PackageDescription

let packageDirectory = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
let exclusions = [
    "Consumer", "Example", "HostTesting", "Tests", "README.md", "VERIFICATION.md",
    "Sources/NoteAudio", "Sources/note-audit",
    "Generated/NoteSDKFFI.xcframework", "Generated/NoteTestingFFI.xcframework",
    "Generated/NoteHost", "Generated/NoteHostFFI.xcframework",
].filter {
    FileManager.default.fileExists(atPath: packageDirectory.appendingPathComponent($0).path)
}

let package = Package(
    name: "Note",
    defaultLocalization: "ko",
    platforms: [.iOS(.v17), .macOS(.v14)],
    products: [
        .library(name: "NoteSDK", targets: ["NoteSDK"]),
        .library(name: "NoteTesting", targets: ["NoteTesting"]),
        .library(name: "NoteAudio", targets: ["NoteAudio"]),
        .executable(name: "note-audit", targets: ["note-audit"]),
    ],
    targets: [
        .binaryTarget(name: "NoteSDKFFI", path: "Generated/NoteSDKFFI.xcframework"),
        .binaryTarget(name: "NoteTestingFFI", path: "Generated/NoteTestingFFI.xcframework"),
        .target(
            name: "NoteSDK",
            dependencies: ["NoteSDKFFI"],
            path: ".",
            exclude: exclusions + ["Sources/NoteTesting", "Generated/NoteTesting"],
            sources: ["Sources/NoteSDK", "Generated/NoteSDK/NoteSDK.swift"],
            swiftSettings: [.swiftLanguageMode(.v5)]
        ),
        .target(
            name: "NoteTesting",
            dependencies: ["NoteSDK", "NoteTestingFFI"],
            path: ".",
            exclude: exclusions + ["Sources/NoteSDK", "Generated/NoteSDK"],
            sources: ["Sources/NoteTesting", "Generated/NoteTesting/NoteTesting.swift"],
            swiftSettings: [.swiftLanguageMode(.v5)]
        ),
        .target(name: "NoteAudio", resources: [.process("Localizable.xcstrings")]),
        .executableTarget(name: "note-audit", dependencies: ["NoteAudio"]),
        .testTarget(name: "NoteAudioTests", dependencies: ["NoteAudio"]),
        .testTarget(
            name: "NoteSDKTests",
            dependencies: ["NoteSDK", "NoteTesting"],
            swiftSettings: [.swiftLanguageMode(.v5)]
        ),
    ]
)
