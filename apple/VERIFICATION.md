# Verify the Apple SDK

## Build and test

Run these commands from the repository root after generating the Apple and host bindings with [the build commands](README.md#build-the-package-from-source).

```sh
bash tools/check-apple.sh
python3 tools/check-sdk.py --apple-packages
```

The script runs the host tests, the SDK and audio tests and the standalone consumer on macOS. It then builds the example app for iOS devices without signing, and the app with its tests for the simulator. The host tests cover an actual host session, zero-percent battery, event order and subscription teardown, explicit interruption and reconnect, Bluetooth import, and byte agreement after Wi-Fi fallback. The SDK test starts two standalone models and verifies that recording on one leaves the other empty.

## Run the shared-host test on iOS

Pass the UDID of an iOS simulator. `xcodebuild -project apple/Example/NoteExample.xcodeproj -scheme NoteExample -showdestinations` lists them.

```sh
cargo build --locked -p note-emulator
python3 tools/test-mobile.py ios SIMULATOR_UDID
```

A [Simlock](https://incubator.callstack.com/simlock/docs/introduction) lease
keeps its simulators in a separate device set, so Xcode cannot find the leased
one by ID alone. With Xcode 27 or later, export the lease's
`SIMLOCK_IOS_DEVICE_SET`. The runner gives Xcode that set through
`-DVTSimulatorSetLocation`.

The runner starts `note-emulator --port 0` with its public test keys and a
fresh model. It reads the ready line, writes it to a private temporary file and
gives the test host its path through a `TEST_RUNNER_` environment variable. The
token is never passed as a command-line argument. The model binds only to the
host loopback interface. The test host must be able to read the temporary file
and reach the model's loopback TCP ports. The runner stops the model and removes
the file on exit. The test deletes its own recording directories even
if an assertion fails. Each invocation has its own model and port.

Running the ordinary Xcode test suite without the runner skips the shared-host test because
it lacks host connection details. The runner checks a completion marker so a
skipped or missing test cannot be reported as a pass. Review the Xcode test
result for the test name and a passing status. A simulator that cannot access
the temporary file or host loopback reports a failure. Record that result and
the environment rather than substituting a host-only result.

## What the shared-host test covers

The `HostBridgeTests` XCTest runs inside the iOS example's test host. It uses the
Swift SDK and the separate `NoteTesting` product. A second bridge handle
presses the modeled device button and inspects the same host state.

The test starts a recording with the modeled button, observes audio, drops the
connection, reconnects, and stops the recording. It interrupts Wi-Fi after one
packet and reads the host events with `BridgeTransport.events(since: 0)`.
With the model's default packet sizes, BLE requests packet 1 to check its
width, then packet 9 to continue after the 8,192 bytes saved over Wi-Fi.
The test compares the result with a separate Bluetooth-only download. It
then converts the verified Ogg file to CAF and prepares an `AVAudioPlayer`.
A passing test establishes these results for the software model. It does not
establish physical radio behavior or manufacturer firmware execution.

The runner executes the full `NoteExampleTests` bundle. Besides the shared
host, it covers ready-file validation, a standalone import, Bluetooth access
decisions and Keychain save, load, update and owner isolation. It also checks
the recording labels in each language, the icon names, and the way out of a
recording that the Note no longer has after an app restart. The Keychain
test uses public test values with a fresh account name and
[deletes only that entry](https://developer.apple.com/documentation/security/secitemdelete(_:))
on completion. Build for the simulator with Xcode's default local signing.

## Check the app by hand

Use a simulator session to start a recording, drop and reconnect, refresh the files, import a recording and play it. The model can set `{"faults":{"disconnectWifiAfterPackets":1}}` on the host before a large Wi-Fi transfer to exercise Bluetooth fallback.

A physical Note and owner-approved keys are needed to verify iOS Bluetooth and Wi-Fi radio behavior and network restoration. The app cannot connect to the [firmware emulator](../docs/firmware.md).

## Migration notes

The previous iOS adapter handed notifications to the Swift session and
opened Wi-Fi TCP sockets through Expo. The new adapter keeps the CoreBluetooth
discovery and write limits. It hands notifications to Rust and uses the iOS
hotspot API for network association. Rust opens the TCP socket on the system
route. The Plaud migration's Apple packaging and separate consumer informed
the build layout. The Note implementation uses this recorder's own protocol,
keys, and controls. [Plaud Apple packaging reference](https://github.com/hyperlapse122/plaud/tree/d089e4808b87e9eadd3f61eb54e2d8a9d42a8af2/apple)
The legacy Expo CocoaPods modules required iOS 27.
