// swift-tools-version: 6.0
import PackageDescription

/// Pure logic for the Genspark Note BLE recorder: framing, advertisement parsing, appkey auth,
/// stream reassembly, the Ogg Opus muxer, and the session state machine over an injected transport.
/// No UI and no CoreBluetooth; the app target supplies the transport.
let package = Package(
    name: "NoteKit",
    defaultLocalization: "ko",
    platforms: [.iOS(.v17), .macOS(.v14)],
    products: [.library(name: "NoteKit", targets: ["NoteKit"])],
    targets: [
        .target(name: "NoteKit", resources: [.process("Localizable.xcstrings")]),
        .executableTarget(name: "note-audit", dependencies: ["NoteKit"]),
        .testTarget(name: "NoteKitTests", dependencies: ["NoteKit"]),
    ]
)
