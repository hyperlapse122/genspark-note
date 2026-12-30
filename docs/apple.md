# Apple SDK and example

`NoteSDK` contains the Swift UniFFI API and the native CoreBluetooth adapter.
The iOS adapter uses Network Extension to join a Note's access point temporarily.
Rust owns authentication, recording state, retries, file verification and TCP
transfers. Use the Rust desktop transport for Wi-Fi on macOS. The Swift adapter
can scan and connect over CoreBluetooth on macOS. For microphone capture,
existing files, and playback conversion, see the [Apple audio guide](audio.md).

The packages target iOS 17 and macOS 14, matching the previous standalone
NoteKit Swift package. The legacy Expo CocoaPods modules required iOS 27.
The build includes arm64 for iPhoneOS, arm64 and x86_64 for the iOS Simulator,
and arm64 and x86_64 for macOS.

The previous iOS adapter handed notifications to the Swift session and
opened Wi-Fi TCP sockets through Expo. The new adapter keeps the CoreBluetooth
discovery and write limits. It hands notifications to Rust and uses the iOS
hotspot API for network association. Rust opens the TCP socket on the system
route. The Plaud migration's Apple packaging and separate consumer informed
the build layout. The Note implementation uses this recorder's own protocol,
keys, and controls. [Plaud Apple packaging reference](https://github.com/hyperlapse122/plaud/tree/d089e4808b87e9eadd3f61eb54e2d8a9d42a8af2/apple)

## Build and install

Install Xcode, Rust with the repository's locked dependencies, and XcodeGen.
Use Xcode's Swift with `xcrun swift`.

```sh
rustup target add aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios \
    aarch64-apple-darwin x86_64-apple-darwin
scripts/apple.sh all
```

`scripts/apple.sh package` regenerates the pinned UniFFI Swift and Kotlin
bindings and stages the three Swift packages. `scripts/apple.sh test` runs
the macOS consumer and NoteAudio XCTest suites using those packages.
`scripts/apple.sh app` generates the app project and compiles the app and its
unit tests for the iOS Simulator. The resulting Xcode project is
`apple/Example/NoteExample.xcodeproj`. Keep Xcode's default local signing
for this build. Disabling signing prevented the example from storing test
keys in the simulator Keychain. Simulator builds need no distribution identity.

| Package in `target/apple` | Platforms | Contents |
| --- | --- | --- |
| `NoteSDK` | iOS, macOS | Public SDK bindings and real CoreBluetooth adapter |
| `NoteBridge` | iOS, macOS | Test transport for the host bridge or standalone model and public test credentials |
| `NoteTesting` | macOS | Isolated host test server with status and control bindings |

In an existing Xcode project, choose **File → Add Package Dependencies → Add
Local**, then select the staged `NoteSDK` folder. When using a Swift package
manifest, add a local package dependency on the folder and a target
dependency on the `NoteSDK` product. Add `NoteBridge` and `NoteTesting` only
to projects that need their test APIs. Keep the staged `NoteBridge` folder
beside `NoteSDK` because its manifest refers to that sibling. Consumers need
Xcode and the staged folders.

For physical iOS builds, add `NSBluetoothAlwaysUsageDescription` and
`NSLocalNetworkUsageDescription` to the app's Info.plist and enable the Hotspot
Configuration capability for the signed app identifier. The example
includes these declarations. Open it in Xcode, select a signing team on the
`NoteExample` target, and use a physical iPhone with Bluetooth and Wi-Fi
enabled. iOS prompts for hotspot approval on the first access point join. iOS
looks for the network only once and reports success even if it did not join, so
the adapter waits for the recorder's network to start, checks that the Wi-Fi
address changed, and asks iOS again if it did not. This takes at most 60
seconds, including the time to answer the prompt. After that, the import
continues over Bluetooth when the recorder returns. To stop a pending join,
call `Session.cancel()` and `CoreBluetoothTransport.cancelPendingWifiJoin()`.
The adapter removes configurations it created. iOS restores association
through its normal network selection. The callback cannot report which
network iOS selected. [Apple's temporary Wi-Fi configuration guidance](https://developer.apple.com/documentation/networkextension/nehotspotconfiguration/joinonce)

## Use the public SDK

Create one session per owner and device. The generated session API is
synchronous. Call it on a dedicated worker and deliver UI changes on the
main actor. Poll while connected between commands to handle device buttons and
Opus notifications. Drain `nextEvent` in sequence and unsubscribe before
discarding or replacing a session. `cancel()` can run from another queue
while a download is in flight. Disconnect the session before you release it.

```swift
import Foundation
import NoteSDK

let worker = DispatchQueue(label: "note.session")
worker.async {
    do {
        let session = try Session(
            transport: CoreBluetoothTransport(),
            owner: owner,
            directory: privateDirectory.path,
            appKey: appKey,
            authKeyHex: authKeyHex
        )
        session.subscribe()
        defer {
            session.unsubscribe()
            session.disconnect()
        }

        // Choose a Note from the discovered list. Request consent before binding it.
        guard let device = try session.scan(timeoutMs: 2800).first, device.bound else { return }
        _ = try session.connect(device: device, bind: false)
        _ = try session.start(quality: 1)
        _ = try session.poll(timeoutMs: 100)
        while let event = try session.nextEvent(timeoutMs: 0) {
            onEvent(event)
        }
        _ = try session.stop()
        if let file = try session.inventory().files.first {
            let imported = try session.download(file: file, wifi: false)
            onImport(imported)
        }
    } catch let error as NoteError {
        onDeviceError(error)
    } catch {
        onUnexpectedError(error)
    }
}
```

Production apps supply the keys for an authorized owner. The example saves
physical keys in the Keychain and isolates copied recordings by owner and
connection source. CoreBluetooth returns a system UUID for connection and
the advertisement supplies the Note address, SKU, protocol, and ability bits.
Rust parses the advertisement. The adapter waits for GATT notification
subscription, uses the write limit reported by CoreBluetooth, honors its
write-without-response backpressure, and retains battery level zero as a
valid reading. [CoreBluetooth backpressure](https://developer.apple.com/documentation/corebluetooth/cbperipheral/cansendwritewithoutresponse)

The app checks [Bluetooth authorization](https://developer.apple.com/documentation/corebluetooth/cbmanager/authorization-swift.type.property)
before scanning and on return from Settings. The first scan can request
access. If access stays denied, the Settings action remains available.
The [simulator tests](ios-bridge-test.md) exercise this logic with simulated
authorization states. A physical iPhone is required to check the Bluetooth
system prompt on a platform that supports the radio.

## Use the test packages

Host tests import `NoteTesting` and `NoteBridge`. Each `TestDevice` owns a
loopback server on a fresh port. Pass its URL and token in memory to a
`BridgeTransport`. Point the public `Session` at that transport with
`NoteTestKeys` and a fresh directory. Shut down the server and remove files
after each test. [Separate macOS consumer](../apple/Consumer/Tests/NoteConsumerTests/NoteConsumerTests.swift)

```swift
import NoteBridge
import NoteSDK
import NoteTesting

let host = try TestDevice()
defer { host.shutdown() }
let session = try Session(
    transport: BridgeTransport(url: host.url(), token: host.token()),
    owner: "example-test",
    directory: temporaryDirectory.path,
    appKey: NoteTestKeys.appKey,
    authKeyHex: NoteTestKeys.authKeyHex
)
defer { session.disconnect() }
guard let device = try session.scan(timeoutMs: 500).first else { return }
_ = try session.connect(device: device, bind: false)
_ = host.control(json: #"{"press":"start"}"#)
_ = try session.poll(timeoutMs: 100)
```

### iOS Simulator

Install `target/apple/DerivedData/Build/Products/Debug-iphonesimulator/NoteExample.app`
on a booted simulator or run the `NoteExample` scheme in Xcode. The bundle ID
is `dev.h82.note.example`.

- Tap **Try Simulated Note** to start a private in-app model session. This path
  uses public test keys and needs no host setup.
- To use a separate host, run the following on the Simulator's Mac. Start
  it in a terminal you can stop when the session is over.

  ```sh
  mkdir -p .local
  umask 077
  cargo run --locked -p note-emulator -- --port 0 > .local/bridge.json
  ```

  In **Set Up Connection**, select **Host Bridge**. Select **Choose Ready
  JSON** to open the file from Files, or **Load Bridge Details** to read
  `Documents/bridge.json` from the app sandbox. A Simulator test runner can
  copy the ready file into that path after installing the app. Keep the file
  private, and remove it when the host session ends. The app keeps the token
  in memory and displays neither the token nor the endpoint. Tap **Scan for
  Notes**, then tap the Note row.

| Task | iOS | Android |
| --- | --- | --- |
| Choose a connection | Set Up Connection | Connection settings |
| Use public keys with a local model | Try Simulated Note | Standalone simulation |
| Use a host model | Host Bridge and a ready JSON file | Host bridge and ready details |
| Check firmware availability | Host Bridge setup says that the app cannot connect to the firmware emulator | Firmware host says that the app cannot connect to the firmware emulator |
| Approve binding | Bind and Connect | Confirm recorder binding |
| Start, pause, resume, end and monitor | Recording and Opus Packets | Recording and packet count |
| View storage and transfer a file | Refresh Recordings → Import | Refresh recordings → import |
| Recover interrupted communication | Reconnect, then select the same file to resume | Reconnect, then retry the import |
| Play back a verified local copy | Saved on This Device → Play Recording | Saved recordings → playback |

The example retains a verified raw copy and plays the remuxed Opus file through
a temporary CAF. An unverified import retains the original and labels it
accordingly. Cancellation preserves the Rust checkpoint. The app requests
cancellation when backgrounded so the SDK can release the hotspot and close
the transfer. On reopening a physical-owner profile, scan and select the same
Note to recover persisted recording state. On relaunch, a host connection
requires reloading its ready details.

The previous web demo limited browser storage to 16 MiB. The native app uses
the SDK transfer path and its limits. No manually entered advertisement bytes
are required for real BLE scanning.

## Verification

`scripts/apple.sh all` covers binding generation, binaries for the listed
Apple slices, both macOS XCTest suites, and compilation of the Simulator app
and its tests. The macOS consumer uses the staged public products to check
an actual host session, zero-percent battery, event order and subscription
teardown, explicit interruption and reconnect, Bluetooth import, and byte
agreement after Wi-Fi fallback. A separate test starts two standalone models
and verifies that recording on one leaves the other empty. Test fixtures
contain synthetic Opus packets.

Run the generated `NoteExample` scheme's test action on a booted iOS Simulator
to exercise JSON validation and a standalone model session through the same
prebuilt SDK consumed by the example app. To verify the UI, use the matching
simulator session to start a recording, drop and reconnect, refresh the files,
import a recording and play it. The model can set
`{"faults":{"disconnectWifiAfterPackets":1}}` on the host before a large
Wi-Fi transfer to exercise Bluetooth fallback.

An unsigned iPhoneOS build checks that the application and both iOS packages
also link for a device.

```sh
xcodebuild build -project apple/Example/NoteExample.xcodeproj -scheme NoteExample \
    -destination 'generic/platform=iOS' -derivedDataPath target/apple/DeviceBuild \
    CODE_SIGNING_ALLOWED=NO
```

A physical Note and owner-approved keys are needed to verify iOS Bluetooth
and Wi-Fi radio behavior and network restoration. The app
cannot connect to the [firmware emulator](firmware.md).
