// swift-tools-version: 5.9
import PackageDescription

let package = Package(
    name: "NoteBridge",
    platforms: [.iOS(.v17), .macOS(.v14)],
    products: [.library(name: "NoteBridge", targets: ["NoteBridge"])],
    dependencies: [.package(path: "../NoteSDK")],
    targets: [
        .binaryTarget(name: "NoteBridgeFFI", path: "NoteBridgeFFI.xcframework"),
        .target(
            name: "NoteBridge",
            dependencies: ["NoteBridgeFFI", .product(name: "NoteSDK", package: "NoteSDK")]
        ),
    ]
)
