# Swift quickstart

Build a macOS command-line program that records with a simulated Note, imports the recording, and verifies it. The program works offline. It needs no credentials and no recorder.

> [!IMPORTANT]
> These steps need a published release. If `v0.3.0` is not on the [releases page](https://github.com/hyperlapse122/genspark-note/releases), [build from source](../build.md) instead.

## Prerequisites

- A Mac with macOS 14 or later.
- Xcode, selected with `xcode-select`. `swift --version` must report Swift 6.0 or later.

SwiftPM downloads the compiled SDK. You do not need Rust or a binding generator.

## Create the project

<!-- run -->
```sh
mkdir -p NoteQuickstart/Sources/NoteQuickstart
cd NoteQuickstart
```

Create `Package.swift`. It names the repository, the exact release, and the products.

<!-- file: Package.swift -->
```swift
// swift-tools-version: 5.9
import PackageDescription

let package = Package(
    name: "NoteQuickstart",
    platforms: [.macOS(.v14)],
    dependencies: [
        .package(url: "https://github.com/hyperlapse122/genspark-note", exact: "0.3.0"),
    ],
    targets: [
        .executableTarget(
            name: "NoteQuickstart",
            dependencies: [
                .product(name: "NoteSDK", package: "genspark-note"),
                .product(name: "NoteTesting", package: "genspark-note"),
            ]
        ),
    ]
)
```

Create `Sources/NoteQuickstart/main.swift`. The address `mock://local` starts a private simulated recorder inside the program.

<!-- file: Sources/NoteQuickstart/main.swift -->
```swift
import Foundation
import NoteSDK
import NoteTesting

let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)

let session = try Session(
    transport: BridgeTransport(url: "mock://local", token: ""),
    owner: "quickstart",
    directory: directory.path,
    appKey: NoteTestKeys.appKey,
    authKeyHex: NoteTestKeys.authKeyHex
)
guard let device = try session.scan(timeoutMs: 500).first else { fatalError("No simulated Note") }
_ = try session.connect(device: device, bind: !device.bound)
_ = try session.start(quality: 1)
_ = try session.stop()

var verified = 0
for file in try session.inventory().files where try session.download(file: file, wifi: false).verified {
    verified += 1
}
session.disconnect()
try FileManager.default.removeItem(at: directory)
print("Note SDK loaded. Verified recordings: \(verified)")
```

## Run it

<!-- run -->
```sh
swift run
```

The last line of the output confirms that the SDK loaded:

<!-- output -->
```text
Note SDK loaded. Verified recordings: 1
```

To update the SDK, change `exact` to a [published release](https://github.com/hyperlapse122/genspark-note/releases) and build again.

## Add the SDK to an app

In Xcode, choose **File > Add Package Dependencies**, enter `https://github.com/hyperlapse122/genspark-note`, select **Exact Version**, and add the `NoteSDK` product to your app target. The app needs iOS 17 or macOS 14 as its minimum deployment target.

Add the `NoteTesting` product only when you want to run the app against a simulated recorder. Keep it out of an app that you ship. Add `NoteAudio` to [record with the microphone or read earlier files](../audio.md).

## Connect a recorder

You need a physical Note and the owner's credentials. Follow [Use the SDK](../../apple/README.md#use-the-sdk) for the permissions, the credentials, and the connection.
