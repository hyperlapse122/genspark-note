// swift-tools-version: 5.9
import PackageDescription

let package = Package(
    name: "NoteConsumer",
    platforms: [.macOS(.v14)],
    dependencies: [
        .package(path: "../../target/apple/NoteSDK"),
        .package(path: "../../target/apple/NoteBridge"),
        .package(path: "../../target/apple/NoteTesting"),
    ],
    targets: [
        .testTarget(
            name: "NoteConsumerTests",
            dependencies: [
                .product(name: "NoteSDK", package: "NoteSDK"),
                .product(name: "NoteBridge", package: "NoteBridge"),
                .product(name: "NoteTesting", package: "NoteTesting"),
            ]
        ),
    ]
)
