# Genspark Note

> [!IMPORTANT]
> All code from this repository has moved to [hyperlapse122/recorders](https://github.com/hyperlapse122/recorders). This repository is archived.

Genspark Note is an unofficial SDK for the Genspark SecondBrain Note recorder, for Kotlin, Swift, and Rust. It connects over Bluetooth LE, controls recordings, streams live audio, and imports and verifies local copies over Bluetooth or the recorder's Wi-Fi network. Genspark does not endorse or support this project.

## Install the SDK

Each quickstart starts from an empty project, installs a published release, and runs one small example. You do not need to clone this repository or own a recorder.

> [!IMPORTANT]
> The quickstarts need a published release. If version 0.3.0 is not on the [releases page](https://github.com/hyperlapse122/genspark-note/releases), [build the packages from source](docs/build.md).

| Language | Start here | What you run |
| --- | --- | --- |
| Kotlin | [Kotlin quickstart](docs/quickstart/kotlin.md) | An Android app |
| Swift | [Swift quickstart](docs/quickstart/swift.md) | A macOS command-line program, with steps for an iOS or macOS app |
| Rust | [Rust quickstart](docs/quickstart/rust.md) | A command-line program |

### Supported platforms

| SDK | Platform | Architectures | Bluetooth adapter |
| --- | --- | --- | --- |
| Kotlin | Android 10 (API 29) or later | arm64-v8a, armeabi-v7a, x86, x86_64 | Included, with Wi-Fi imports |
| Swift | iOS 17 or later | arm64 devices, arm64 and x86_64 simulators | Included, with Wi-Fi imports |
| Swift | macOS 14 or later | arm64 and x86_64 | Included, without Wi-Fi imports |
| Rust | Linux, macOS, and Windows | Built from source | Included in [`note-desktop`](docs/desktop.md), with Wi-Fi imports |

The reference recorder advertises SKU 602 and protocol 24. The protocol number does not identify the firmware version. The Rust desktop SDK has run with a real recorder on Linux. The manufacturer firmware boots and records in Renode with [files that you supply](docs/firmware.md). The Android and iOS apps have run only against the software model. Read the [verification results](docs/verification-results.md) before you rely on a device connection.

### Production and testing packages

An app that you ship needs only the production SDK. The testing packages are optional.

| Purpose | Kotlin | Swift |
| --- | --- | --- |
| Production SDK | `dev.h82.note:note-sdk` | `NoteSDK` |
| Connect an app to a simulated recorder | `dev.h82.note:note-testing` | `NoteTesting` |
| Start a simulated recorder from a test on your computer | `dev.h82.note:note-host-testing` | `NoteHost`, [built from source](apple/HostTesting) |
| Record with the phone's microphone and read earlier files | Not included | [`NoteAudio`](docs/audio.md) and the `note-audit` tool |

In Rust, `note-sdk` and `note-desktop` are the public crates.

## Connect a recorder

You need a physical Note and the owner's authorized credentials only to connect to a real recorder. You do not need them to install the SDK, build an app, or test against a simulated recorder.

Supply `NOTE_APP_KEY` as 16 printable ASCII characters and `NOTE_AUTH_AES_KEY_HEX` as 32 hexadecimal digits. The desktop example reads them from the environment. The mobile examples accept them on the device. Ask the owner before you register an unbound recorder. The SDK uses no vendor account or cloud service.

```sh
cargo run --locked -p note-desktop --example note -- scan
cargo run --locked -p note-desktop --example note -- record --seconds 5 --quality 1
cargo run --locked -p note-desktop --example note -- list
cargo run --locked -p note-desktop --example note -- import --file RECORDING_NAME --wifi
```

An import keeps the source file on the recorder. Preserve it until the copy is verified and backed up. Continue with the [desktop](docs/desktop.md), [Android](android/README.md#connect-over-bluetooth) or [Apple](apple/README.md#use-the-sdk) guide and the [session examples](docs/architecture.md).

## Work on this repository

You need these guides only to change the SDK or to run its tools.

| Task | Guide |
| --- | --- |
| Set up a checkout, build the libraries and packages, and release them | [Build guide](docs/build.md) |
| Run the example apps | [Android](android/README.md) and [Apple](apple/README.md) |
| Run a simulated recorder | [Emulator guide](docs/emulator.md) |
| Boot a local firmware file | [Firmware guide](docs/firmware.md) |
| Run the tests and check hardware | [Verification](docs/verification.md) |
| Learn how the code is organized | [Architecture](docs/architecture.md), [wire format](docs/protocol.md), and [recording files](docs/recordings.md) |
| Contribute a change | [Contributing](CONTRIBUTING.md) |

The JavaScript and TypeScript packages, Web Bluetooth, the Expo module, and the browser demo are retired. The [migration inventory](docs/migration/coverage.md) names their replacements.

Code uses [Apache-2.0](LICENSE) and documentation uses [CC BY 4.0](LICENSE-DOCS). See [NOTICE](NOTICE) and [third-party software](THIRD_PARTY_NOTICES.md).
