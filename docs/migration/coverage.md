# Migration coverage

The baseline is commit `157dbeb2a4fee9061fce2f347f4918d91aa6148b`.
[files.tsv](files.tsv) records all 160 files in that tree with their Git mode,
blob ID, disposition, destination and reason. `moved` denotes an unchanged
file at a new location. `rewritten` denotes an adapted file or replacement.
`consolidated` maps an entry point, configuration or component into a shared
replacement. `excluded` identifies retired material. A destination records
where related work lives. It does not assert that every old behavior has been
reproduced or verified. Historical package changelogs remain in the baseline
Git history.

Run `python3 scripts/check-migration.py` to compare the inventory with the
baseline Git tree and check that destination files exist. In a source archive
without the baseline Git object, the checker reports that it checked structure
and destination paths only. The checker does not prove behavioral parity.
See [verification](verification.md) for recorded commands and outcomes.

## Package and feature mapping

| Baseline package or entry point | Current location | Migration and differences |
| --- | --- | --- |
| `packages/protocol` | `crates/note-sdk` | Rust owns advertisement parsing, authentication, framing, session state and file operations. Public bindings are Kotlin and Swift. |
| `packages/node` | `crates/note-desktop` and `crates/note-sdk` | Rust provides Linux, Windows and macOS transports and a desktop example. Actual radio and OS network behavior still require the physical-device checks. |
| `packages/react-native` | `android/sdk`, `apple/NoteSDK`, `apple/NoteAudio` | Native transports and UniFFI replace Expo. Swift audio compatibility covers the native microphone, legacy files and audit tool. Rust owns the device protocol and transfer path. |
| `packages/web` | `crates/note-sdk`, `android/sdk`, `apple/NoteSDK` | Browser and Web Bluetooth support end. Scan bytes come from native adapters. Native SDK transfers do not inherit the web example's 16 MiB storage cap. |
| `apps/example-core`, `apps/example-web`, `apps/example-react-native` | `android/app`, `apple/Example` | Compose and SwiftUI provide device and model flows. Their platform-specific behavior and test results are in [Android](../android.md) and [Apple](../apple.md). |
| `apps/emulator`, fake Note and Wi-Fi modules | `crates/note-emulator`, `crates/note-bridge`, `crates/note-testing` | Host and bridge test packages reproduce a documented model. Model assumptions and actual firmware execution are separate. |
| `scripts/check-audio` and NoteKit fixtures | `scripts/check-audio.sh`, `crates/note-audio` | The original packet and expected-hash fixtures retain their Git blobs. Rust produces the outputs checked against those independent values. |
| npm, pnpm, Changesets and TypeScript build configurations | `Cargo.toml`, `Cargo.lock`, `scripts/android.sh`, `scripts/apple.sh` | Node and JS packaging are retired. Kotlin and Swift are generated from a pinned UniFFI version. |

The former public JavaScript and TypeScript interfaces do not have a
source-compatible replacement. Consumers should select the native SDK or the
Rust desktop crate and migrate stored data and credentials deliberately. SDK
operations are synchronous at the Rust boundary, so call them on a worker and
use the platform's normal UI-thread dispatch. Session polling and event
subscription are explicit. See [usage](../usage.md), [Android](../android.md)
and [Apple](../apple.md) for API and package examples.

The reference device is SKU 602 with protocol 24. Protocol 24 is not a
firmware version. The parser can recognize an advertisement without proving
that every recognized device was physically tested. Zero battery is a valid
reading and is distinct from an unavailable reading. Device seconds and app
milliseconds must be converted before comparing them. Recordings, persisted
session state and checkpoints are scoped by owner and recorder. They must not
be treated as evidence of real radio or firmware operation.

## Test suite correspondence

The old JavaScript baseline ran 208 tests in 13 suites. The table identifies
relevant new test locations by behavior. It is a coverage guide and does not
claim a one-to-one port of the old assertions. Results, execution environments
and remaining failures are recorded separately in [verification](verification.md).

| Baseline test suite | Cases | Related Rust or native tests |
| --- | ---: | --- |
| `apps/emulator/src/emulator.test.ts` | 27 | `crates/note-emulator/tests/interop.rs`, `crates/note-testing/tests/bridge.rs` |
| `packages/node/src/att.test.ts` | 4 | `crates/note-gatt/src/lib.rs` |
| `packages/node/src/session.test.ts` | 40 | `crates/note-sdk/tests/recorder.rs` |
| `packages/node/src/storage.test.ts` | 36 | `crates/note-sdk/src/storage/tests.rs` |
| `packages/node/src/tcp.test.ts` | 4 | `crates/note-sdk/src/storage/tests.rs` |
| `packages/node/src/wifi-linux.test.ts` | 5 | `crates/note-desktop/src/wifi.rs`, `crates/note-desktop/src/wifi/linux.rs` |
| `packages/node/src/wifi-macos.test.ts` | 4 | `crates/note-desktop/src/wifi.rs`, `crates/note-desktop/src/wifi/macos.rs` |
| `packages/node/src/wifi-transfer.test.ts` | 36 | `crates/note-sdk/src/storage/tests.rs` |
| `packages/node/src/wifi-windows.test.ts` | 7 | `crates/note-desktop/src/wifi.rs`, `crates/note-desktop/src/wifi/windows.rs` |
| `packages/node/src/wifi.test.ts` | 7 | `crates/note-desktop/src/wifi.rs` |
| `packages/protocol/src/protocol.test.ts` | 11 | `crates/note-sdk/src/protocol.rs` |
| `packages/react-native/src/mobile-storage.test.ts` | 24 | `crates/note-sdk/src/storage/tests.rs` |
| `packages/web/src/index.test.ts` | 3 | `crates/note-sdk/tests/recorder.rs`, native adapter tests |

The baseline Android `NoteProtocolTest.kt` covers nine cases. Rust protocol
tests and Android consumer tests exercise the new boundary. The baseline
NoteKit Swift suite ran 138 tests with `vendorKeysBuildAValidPacket` excluded
because it requires externally supplied credentials. Native audio tests are in
`apple/NoteAudio/Tests`, while session and protocol coverage moved to Rust.
Host Kotlin and Swift consumer tests exercise installed test packages. Mobile
instrumentation and simulator tests are distinct from host tests.

## Known verification boundaries

- The model exercises synthetic data, public test credentials and loopback
  transport. It cannot establish physical Bluetooth, Wi-Fi association,
  operating-system network restoration or manufacturer firmware behavior.
- Linux, Windows and macOS adapter builds and platform tests need their own
  operating systems. Mock-driver tests establish only their tested contract.
- The manufacturer image boots and records in Renode on the board model of
  `note-firmware`. The Rust `Session` connects to it over a modeled Bluetooth LE
  baseband. Neither app can connect to it, and the power core is not executed.
  The model's limits and the local-only image policy are in
  [the firmware guide](../firmware.md).
- The exact set of passing tests and app runs can change while this migration
  is being completed. Read the verification report before relying on a result.
