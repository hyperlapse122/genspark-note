# Migration verification

Status on 2026-12-30 KST · **Draft**. A pass in one column does not establish results in any other environment. These tests never need real keys, the recorder, or an image except where explicitly identified. [Execution evidence still needed for firmware](../firmware.md#verify-execution) stays in this change. The only separate task is [physical radio verification #7](https://github.com/hyperlapse122/genspark-note/issues/7).

## Baseline before removal

The original and archived sources came from `157dbeb2a4fee9061fce2f347f4918d91aa6148b`. The [inventory](files.tsv) records the Git blobs. The [coverage map](coverage.md) gives suite-level correspondence and counts.

| Environment and command | Expected | Observed |
| --- | --- | --- |
| macOS arm64, baseline `pnpm build`, `pnpm typecheck`, `pnpm lint` | All packages compile and pass static checks | Passed |
| `pnpm test` and a second Vitest JSON run | Protocol, session, storage, Wi-Fi and model suites | 208 passed across 13 suites |
| `pnpm check:pack` | Build/install smoke test in isolation | One installed consumer test passed |
| `bash scripts/check-audio.sh` with Apple Swift | Compare original packet fixture against independent values | All five outputs matched |
| `xcrun swift test --package-path packages/react-native/ios/NoteKit --skip vendorKeysBuildAValidPacket` | Run non-secret NoteKit tests | 138 tests in 16 suites. Initial run skipped two FFmpeg tests. Repeating on the archived source with ffmpeg and ffprobe on PATH removed both skips. Vendor test excluded. |
| Kotlin 2.2.20 JVM compiler and JUnitCore 4.13.2, baseline NoteAudio, NoteProtocol and NoteProtocolTest sources with a public-test BuildConfig | Original Kotlin vectors | Nine passed. This was a JVM source test, with no Expo app runtime. |

The default non-Apple Swift installation lacked Foundation and PackageDescription. Xcode's Swift resolved the build. A non-Apple `cc` also failed on Apple targets with a missing iconv library and an unsupported target flag. Pointing PATH to Xcode's system tools resolved these errors. Use the [build instructions](../../README.md#build-from-source).

## Rust and tooling

| Test or artifact | Expected result | Observed result |
| --- | --- | --- |
| macOS 27.4 arm64, rustc 1.99.1. `cargo fmt --all -- --check`, `cargo clippy --locked --workspace --all-targets -- -D warnings`, `cargo test --locked --workspace` | Format clean, zero warnings, deterministic tests | Passed on a clean index export. The initial 65 ordinary tests passed. A fresh archive of `bc7da0b` passed 66 with the additional stale named-stop case. One protected test stayed excluded in both runs. |
| `cargo build --locked -p note-desktop --example note` and `target/debug/examples/note --help` | Link example against OS libraries, show commands without connecting | Passed on macOS. No developer network changes. |
| `cargo test --locked -p note-desktop --all-targets`, corresponding Clippy run and example help | Compile native adapters and exercise driver contracts | macOS arm64 and Linux aarch64 passed 12 tests each. Tests use synthetic ATT packets and fake network drivers. |
| `cargo check --locked --target x86_64-pc-windows-msvc -p note-desktop --all-targets` and Clippy with that target | Compile Windows code paths | Cross-check passed. A native Windows run is still required. |
| `scripts/generate.sh` | Generate Kotlin and Swift from linked libraries using the locked generator | Passed without edits. A temporary symlinked Cargo cache initially confused Askama. A canonical path fixed it. |
| `python3 scripts/check-migration.py` and `python3 scripts/check-pack.py source` | Exact baseline tree, current paths, package versions, license inventory, production graph | Passed with the baseline Git object present. Source-only exports also passed structural checks. Omitting or duplicating a mapping was rejected. |
| `python3 scripts/notices.py --check`, `actionlint`, `shellcheck scripts/*.sh` | Reproducible notices, valid workflows and shell scripts | Passed locally. The notices cover 264 locked Cargo dependencies and the native library runtimes. |

The first recovery tests reproduced eight packets leaking to another owner and a completed recording stuck in `ending`. The fixed tests require zero foreign packets and resolve the completed file. A second regression reproduced a TCP resume waiting for packet 3 after receiving the wrong request. The fix seeks from the durable checkpoint after probing packet width. See [recorder tests](../../crates/note-sdk/tests/recorder.rs) and [storage tests](../../crates/note-sdk/src/storage/tests.rs).

Install both local commands with `cargo install --locked --path crates/note-emulator` and `cargo install --locked --path crates/note-firmware`. The isolated test used `--debug --root` with a temporary installation. The installed model started on an ephemeral port, denied an unauthenticated status request and invalid control, then recorded, advanced virtual time, stopped and served events. SIGTERM exited cleanly. The installed firmware preflight rejected missing, empty, remote and nonempty unsupported inputs without printing a bridge endpoint. Four automated preflight tests also passed.

## Audio reference

`bash scripts/check-audio.sh` with FFmpeg 9.1 passed. Both original fixtures are byte-identical to the baseline. The script uses the independent expected JSON to check lengths, SHA-256 values, expected packet ranges and decoded sample counts. A torn partial file recovered to 50 packets and decoded to one second.

| File | Bytes | Decoded ms | SHA-256 |
| --- | ---: | ---: | --- |
| Full, 3,201 packets | 105427 | 64020 | `32cd78ff76896376a863bd4eee59371b1083a2376d5c779d2291d93d2b22f9bf` |
| 1 | 33236 | 20000 | `dbfefedb0e9952484f32d4a6a73428d48c4b3498e8af74d4e14574b47eefa2fe` |
| 2 | 32951 | 20000 | `eb6c68cac19d434e14ba36feb19c2a33279dda3790aa74b5bb0a2ed546d0b9f3` |
| 3 | 32958 | 20000 | `1095210f27456587cb4973b80d6021ff73ecad4f921747475823b8cef23dbde3` |
| 4 | 6669 | 4020 | `895d18dfe3c7126e7f37fd213f324bbc8c82e3020eb7037f49effea22546fff0` |

## Packages and app evidence

| Environment and command | Expected | Observed |
| --- | --- | --- |
| JDK 21, Android SDK 36, Gradle 8.13, `scripts/android.sh` and `python3 scripts/check-pack.py android` | Publish locally, install in isolated projects, compile both APKs and inspect packaged ABIs | Passed with four ABIs, five JVM host tests and two app unit tests. Built with NDK 29 and repeated with 28.2.13676358. APK signing and 16 KiB ZIP alignment verified on the first universal build. |
| Xcode 27.3, `scripts/apple.sh all`, `python3 scripts/check-pack.py apple` | Package and install, compile Simulator app/tests and run host tests | Passed. Three macOS consumer tests and 54 NoteAudio tests passed. SDK and bridge include device arm64, Simulator arm64/x86_64 and macOS arm64/x86_64. Host testing includes macOS only. Separate unsigned generic iPhoneOS build passed. |
| Pixel 9 emulator, Android 37, Compose example | Start using modeled button, interrupt, reconnect, stop, import via simulated Wi-Fi and play | Passed the interactive path on an arm64 debug build. The app showed 87% battery, recording and 876 received packets. Link loss exposed Reconnect. Reconnecting restored Pause and Stop. After refresh and import, Play recording changed to Stop playback. |
| iPhone 18 Pro Simulator, iOS 27.3, SwiftUI example | Same interactive flow in Korean | Passed on the arm64 debug build. The interrupted take retained its filename at 1,612 packets. Reconnect resumed the same take at 1,646 packets. A 163 kB item imported via simulated Wi-Fi showed verification completed and the playback control changed to Stop. |

The interactive builds preceded the final universal repackaging and some subsequent fixes. The iOS app now displays the recorder filename alongside the local item instead of its storage hash. The Android example reports network restoration separately. App evidence above records observed state and controls. It does not establish acoustic quality or independent byte inspection of those sandbox files. The Rust client and both desktop language consumers exercised Wi-Fi interruption and byte comparisons with separate copies.

Initial Apple staging used colliding module maps. Each static framework now owns its module map. Passing both platform deployment variables to Xcode caused a TAPI failure. Scoping them to Cargo resolved it. Overlapping Android Gradle builds caused incremental-cache errors. A serial rebuild passed.

## Outstanding gates

- The leased Android Emulator supported application installation and interactive tests. ADB provisioning of the separate host file failed twice with `run-as: unknown package: dev.h82.note.example`. Run `scripts/test-android-bridge.sh` on a fresh test emulator with both APKs built. It installs the APKs, starts a private model, runs AndroidJUnitRunner and requires both instrumentation cases to pass.
- The leased iOS Simulator ran the app. The local Xcode scheme exposed only a generic simulator destination. The [iOS shared-host test](../ios-bridge-test.md) builds, but running it requires an addressable simulator with host loopback and private file access. Both mobile host tests are CI jobs. Require their actual test results before marking them passed.
- Check native Windows tests, both mobile host flows, process restart and background transitions, denial recovery and owner switching in the latest packaged apps. The Apple microphone adapter has host tests and device compilation. Live interruptions and route changes on a real phone remain unverified. The protected credential test did not run.
- No authorized bootable SKU 602 firmware image, version, digest, CPU or board description was found. [Official update instructions](https://shop.genspark.ai/blogs/secondbrain-note/how-do-i-update-my-device-firmware) apply to the phone and paired recorder. There is no verified host acquisition route. All five [firmware gates](../firmware.md#verify-execution) remain open on this Draft. No firmware or derived data was committed.
- No actual radio pass is claimed. [Issue #7](https://github.com/hyperlapse122/genspark-note/issues/7) covers only the physical SecondBrain Note tests.

For the clean-source repeat, extract `git archive bc7da0b` to an empty directory. Run the root build and package commands there. The first clean export used an empty target directory. The archive repeat reused a local Cargo compilation cache, regenerated the bindings and created fresh native consumer projects from versioned sources. No previous JavaScript dependency tree, generated application project, private credentials or firmware was used.
