// swift-tools-version: 5.9
import PackageDescription

let package = Package(
    name: "NoteSDK",
    platforms: [.iOS(.v17), .macOS(.v14)],
    products: [.library(name: "NoteSDK", targets: ["NoteSDK"])],
    targets: [
        .binaryTarget(name: "NoteSDKFFI", path: "NoteSDKFFI.xcframework"),
        .target(name: "NoteSDK", dependencies: ["NoteSDKFFI"]),
    ]
)
