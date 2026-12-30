# Genspark Note

Unofficial Rust SDK for the Genspark SecondBrain Note. Use Rust on Linux, Windows and macOS, Kotlin on Android, or Swift on Apple platforms. The reference recorder advertises SKU 602 and protocol 24. The protocol number does not identify the firmware version.

**Draft migration.** The software model runs locally. The manufacturer firmware boots and records in Renode with [files that you supply](docs/firmware.md). The Rust `Session` can connect to it over a modeled Bluetooth link. The Android and iOS apps cannot. See [verification results](docs/migration/verification.md), including the runs with a real recorder, before relying on a device connection.

## Try a recorder without hardware

The native examples can start a private model. Choose **Try simulated recorder** on Android or **Try Simulated Note** on iOS. Start a recording, simulate link loss, reconnect, stop, refresh the inventory and import the file. Play the verified copy. This route uses public test credentials and synthetic Opus packets. It never switches the computer's Wi-Fi network.

For a separate host process, run the following in a private shell with both device-key variables unset. The startup line contains a bridge credential. Keep it out of logs.

```sh
umask 077
mkdir -p .local
cargo run --locked -p note-emulator -- --port 0 > .local/bridge.json
```

The [model guide](docs/emulator.md) covers the in-process Rust API, HTTP control, WebSocket GATT bridge, TCP transfer, fault injection and virtual clock. Stop the process with Ctrl+C and remove the ready file. To run the manufacturer image instead of the model, follow the [firmware guide](docs/firmware.md).

## Choose an SDK

| Target | Start here | What to install |
| --- | --- | --- |
| Linux, Windows, macOS | [Rust desktop example](docs/desktop.md) | Rust and the platform's Bluetooth and Wi-Fi prerequisites |
| Android 29+ | [Kotlin, Compose and JUnit](docs/android.md) | The `dev.h82.note:note-sdk:0.3.0` AAR from the local Maven repository. Use `note-bridge` for app tests and `note-host-testing` for JVM tests. |
| iOS 17+, macOS 14+ | [Swift, SwiftUI and XCTest](docs/apple.md) | Add the staged `NoteSDK` Swift package in Xcode. Use `NoteBridge` for app tests and `NoteTesting` for macOS host tests. |
| Apple microphone and existing files | [NoteAudio](docs/audio.md) | Add the source Swift package under `apple/NoteAudio`. It includes the macOS `note-audit` tool. |

Use only the owner's authorized credentials with a physical recorder. Supply `NOTE_APP_KEY` as 16 printable ASCII characters and `NOTE_AUTH_AES_KEY_HEX` as 32 hex digits. Desktop reads the environment at runtime. Mobile examples accept keys on the device. Registration requires consent. No vendor account or cloud backend is part of the SDK.

```sh
cargo run --locked -p note-desktop --example note -- scan
cargo run --locked -p note-desktop --example note -- record --seconds 5 --quality 1
cargo run --locked -p note-desktop --example note -- list
cargo run --locked -p note-desktop --example note -- import --file RECORDING_NAME --wifi
```

See [session examples](docs/usage.md), [wire format](docs/PROTOCOL.md) and [file safety](docs/storage.md). Imports retain the source file. Preserve the original until the copy is verified and backed up.

## Set up a checkout

Run the following from the repository root after you clone, and again when `mise.toml`, `agents.toml` or a file in `skills` changes. It needs [mise](https://mise.jdx.dev). It installs the pinned Rust, Node.js and [dotagents](https://github.com/getsentry/dotagents), copies the project skills for Claude Code and Codex, and downloads the crates. T3 Code runs the same command when it creates a worktree.

```sh
mise trust -y && mise install -y && mise exec -- dotagents --project install && cargo fetch --locked
```

The sources of the project skills are in `skills`. Edit them there. The next install overwrites the copies in `.agents/skills`. Keep the `--project` flag, because without it dotagents changes your global skills.

## Build from source

Use Rust 1.99.1 with Clippy and rustfmt, Python 3.11+, jq, FFmpeg with ffprobe, and a native compiler. Linux also needs pkg-config and D-Bus development headers. On macOS use Xcode's Clang and Swift. If a different compiler shadows Apple tools, put `/usr/bin` first for Cargo and Xcode builds. Keep Python 3.11+ available for the package checks.

```sh
cargo fetch --locked
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
bash scripts/check-audio.sh
python3 scripts/check-migration.py
python3 scripts/check-pack.py source
```

The default tests use synthetic inputs. The credential test needs the owner's keys and runs only in CI, on `main` and on pull requests from this repository. The [Android](docs/android.md) and [Apple](docs/apple.md) guides list the extra targets and toolchains. Run `scripts/android.sh` or `scripts/apple.sh all` on a compatible host, then `python3 scripts/check-pack.py android` or `python3 scripts/check-pack.py apple`. Both scripts generate Kotlin and Swift with the workspace's UniFFI 0.33.0 generator. Consumers of the staged packages need no Rust or binding generator.

## Migrate from the JavaScript packages

Node.js, TypeScript, Web Bluetooth, Expo, React Native and the browser demo are retired. The [package and test map](docs/migration/coverage.md) and [160-file inventory](docs/migration/files.tsv) identify replacements and exclusions. Read the [design decisions](docs/migration/design.md) for protocol differences and compatibility limits. The web demo's 16 MiB storage limit was a browser policy. Native imports stream to disk.

[MIT license](LICENSE) · [Third-party notices](THIRD_PARTY_NOTICES.md)
