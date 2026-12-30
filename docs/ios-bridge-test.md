# Shared-host iOS bridge test

The `HostBridgeTests` XCTest runs inside the iOS example's test host. It uses the
installed Swift SDK and separate test bridge package. A second bridge handle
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

## Run

Build the packages and the example test bundle on a Mac with Xcode, XcodeGen,
the Rust targets and the prerequisites in [Apple SDK and example](apple.md).

```sh
scripts/apple.sh package
scripts/apple.sh app
cargo build --locked -p note-emulator
scripts/test-ios-bridge.sh \
  target/apple/DerivedData/Build/Products/NoteExample_iphonesimulator27.3-arm64-x86_64.xctestrun \
  'platform=iOS Simulator,name=iPhone 18 Pro,OS=27.3'
```

Use the actual `.xctestrun` filename produced by Xcode for the installed SDK
and architecture. Select a matching device and OS from
`xcodebuild -project apple/Example/NoteExample.xcodeproj -scheme NoteExample -showdestinations`.
CI uses the ID of a listed iPhone simulator so Xcode cannot pair an older
model name with a different runtime. `scripts/apple.sh app` must run after changing the test
source so the generated Xcode project includes it.

A [Simlock](https://incubator.callstack.com/simlock/docs/introduction) lease
keeps its simulators in a separate device set, so `-showdestinations` lists
only the generic simulator and Xcode cannot find the leased one by ID. With
Xcode 27 or later, export the lease's `SIMLOCK_IOS_DEVICE_SET` and pass
`platform=iOS Simulator,id=<device.address>`. The runner gives Xcode that set
through `-DVTSimulatorSetLocation`.

The runner starts `note-emulator --port 0` with its public test keys and a
fresh model. It reads the ready line into a private temporary file and injects
its path into an ephemeral copy of the `.xctestrun` file. The token is never
passed as a command-line argument. The model binds only to the host loopback
interface. The test host must be able to read the temporary file and reach the
model's loopback TCP ports. The runner terminates the model and removes both
temporary files on exit. The test deletes its own recording directories even
if an assertion fails. Each invocation has its own model and port.

Running the ordinary Xcode test suite without the runner skips the shared-host test because
it lacks host connection details. The runner checks a completion marker so a
skipped or missing test cannot be reported as a pass. Review the Xcode test
result for the test name and a passing status. A simulator that cannot access
the temporary file or host loopback reports a failure. Record that result and
the environment rather than substituting a host-only result.
