# Genspark Note on Apple platforms

To add the SDK to your own app, follow the [Swift quickstart](../docs/quickstart/swift.md). This page covers Bluetooth integration, the package built from source, and the example app.

The Swift package targets iOS 17 and macOS 14. `NoteSDK` contains the Swift UniFFI API and the CoreBluetooth adapter. On iOS the adapter uses Network Extension to join a Note's access point temporarily. On macOS it connects over CoreBluetooth only. Use the [Rust desktop transport](../docs/desktop.md) for Wi-Fi on macOS. Rust owns authentication, recording state, retries, file verification and TCP transfers.

| Product | Platforms | Contents |
| --- | --- | --- |
| `NoteSDK` | iOS, macOS | Public SDK bindings and the CoreBluetooth adapter |
| `NoteTesting` | iOS, macOS | Test transport for the host bridge or a standalone model, and public test credentials |
| `NoteAudio` and `note-audit` | iOS, macOS | [Microphone capture, existing files, and playback conversion](../docs/audio.md) |
| `NoteHost` in the [host testing package](HostTesting/Package.swift) | macOS | Isolated host test server with status and control bindings |

## Use the SDK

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
The [simulator tests](VERIFICATION.md) exercise this logic with simulated
authorization states. A physical iPhone is required to check the Bluetooth
system prompt on a platform that supports the radio.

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

## Build the package from source

Install the [Apple build tools](../docs/build.md#install-the-build-tools). From the repository root, run `python3 tools/bindings.py apple` to generate the SDK and test companion. Run `python3 tools/bindings.py host` if you also need the macOS host package.

To use the local build, add the `apple` directory as a SwiftPM dependency and select the `NoteSDK` product. See the [SwiftPM consumer](Consumer/Package.swift) for a minimal declaration. In an existing Xcode project, choose **File > Add Package Dependencies > Add Local**. Add `NoteTesting` only to projects that need its test API.

## Build the Apple example

```sh
xcodegen generate --spec apple/Example/project.yml
open apple/Example/NoteExample.xcodeproj
```

Keep Xcode's default local signing for simulator builds. Without signing, the example cannot store keys in the simulator Keychain. Simulator builds need no distribution identity.

## Use the test packages

Host tests import `NoteHost` and `NoteTesting`. Each `TestDevice` owns a
loopback server on a fresh port. Pass its URL and token in memory to a
`BridgeTransport`. Point the public `Session` at that transport with
`NoteTestKeys` and a fresh directory. Shut down the server and remove files
after each test. [Host tests](HostTesting/Tests/NoteHostTests/BridgeTests.swift)

```swift
import NoteTesting
import NoteSDK
import NoteHost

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

Install `target/DerivedData/Build/Products/Debug-iphonesimulator/NoteExample.app`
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

See [Verification](VERIFICATION.md) for the tests and the hardware checks.
