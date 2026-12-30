// swift-tools-version: 5.9
import PackageDescription

let package = Package(
    name: "NoteHost",
    platforms: [.macOS(.v14)],
    products: [.library(name: "NoteHost", targets: ["NoteHost"])],
    dependencies: [.package(path: "..")],
    targets: [
        .binaryTarget(name: "NoteHostFFI", path: "Generated/NoteHostFFI.xcframework"),
        .target(
            name: "NoteHost",
            dependencies: ["NoteHostFFI"],
            path: "Generated",
            exclude: ["NoteHostFFI.xcframework"],
            sources: ["NoteHost.swift"]
        ),
        .testTarget(name: "NoteHostTests", dependencies: [
            "NoteHost",
            .product(name: "NoteSDK", package: "apple"),
            .product(name: "NoteTesting", package: "apple"),
        ]),
    ]
)
