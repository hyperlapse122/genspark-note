// swift-tools-version: 5.9
import PackageDescription

let package = Package(
    name: "NoteTesting",
    platforms: [.macOS(.v14)],
    products: [.library(name: "NoteTesting", targets: ["NoteTesting"])],
    targets: [
        .binaryTarget(name: "NoteTestingFFI", path: "NoteTestingFFI.xcframework"),
        .target(name: "NoteTesting", dependencies: ["NoteTestingFFI"]),
    ]
)
