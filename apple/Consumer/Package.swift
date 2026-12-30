// swift-tools-version: 5.9
import PackageDescription

let package = Package(
    name: "NoteConsumer",
    platforms: [.macOS(.v14)],
    dependencies: [.package(path: "..")],
    targets: [.executableTarget(name: "Consumer", dependencies: [
        .product(name: "NoteSDK", package: "apple"),
        .product(name: "NoteTesting", package: "apple"),
    ])]
)
