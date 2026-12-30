# Verification results

This is a record of past runs. Commands, paths and package names are those of the commit that each run used. The repository has since moved the scripts to `tools/` and renamed `note-bridge` to `note-testing` and the earlier `note-testing` to `note-host`. See [verification](verification.md) for the current commands.

Status on 2026-12-30 KST · **Draft**. A pass in one column does not establish results in any other environment. These tests never need real keys, the recorder, or an image except where explicitly identified. [Firmware execution](firmware.md#verify-execution) stays in this change. The runs with a real recorder that [issue #7](https://github.com/hyperlapse122/genspark-note/issues/7) asked for are below.

## Package names and tools of plaud

These runs on 2026-12-30 used the current commands and names.

| Environment and command | Observed |
| --- | --- |
| Linux x86_64, `cargo test --locked --workspace` | 82 passed and 5 ignored, the same as before the packages were renamed. |
| Linux x86_64, release bindings, `tools/check-android.sh`, `tools/check-sdk.py --android-packages` | Passed with four ABIs. |
| Android API 35 x86_64 emulator, `tools/test-mobile.py android` | Three app tests and one consumer test passed. |
| Same emulator, the Kotlin quickstart with the local Maven repository | Imported and verified one recording. |
| macOS arm64, Xcode 27.3, debug and release bindings, `tools/check-sdk.py --apple-packages` | Passed. |
| Same Mac, `tools/check-apple.sh` | Two host tests, one SDK test, 55 audio tests and the consumer passed. The example built for devices and simulators. |
| iOS 27.3, iPhone 17 Simulator, `tools/test-mobile.py ios` | Nine tests passed with none skipped. |
| Same Mac, the root manifest from `tools/package-swift.py` in a local repository with a `v0.3.0` tag | The Swift quickstart and `tools/check-tag.sh` passed. The XCFrameworks came from a local path instead of a download. |

The release workflows have not run.

## Baseline before removal

The original and archived sources came from `157dbeb2a4fee9061fce2f347f4918d91aa6148b`. The [inventory](migration/files.tsv) records the Git blobs. The [coverage map](migration/coverage.md) gives suite-level correspondence and counts.

| Environment and command | Expected | Observed |
| --- | --- | --- |
| macOS arm64, baseline `pnpm build`, `pnpm typecheck`, `pnpm lint` | All packages compile and pass static checks | Passed |
| `pnpm test` and a second Vitest JSON run | Protocol, session, storage, Wi-Fi and model suites | 208 passed across 13 suites |
| `pnpm check:pack` | Build/install smoke test in isolation | One installed consumer test passed |
| `bash scripts/check-audio.sh` with Apple Swift | Compare original packet fixture against independent values | All five outputs matched |
| `xcrun swift test --package-path packages/react-native/ios/NoteKit --skip vendorKeysBuildAValidPacket` | Run non-secret NoteKit tests | 138 tests in 16 suites. Initial run skipped two FFmpeg tests. Repeating on the archived source with ffmpeg and ffprobe on PATH removed both skips. Vendor test excluded. |
| Kotlin 2.2.20 JVM compiler and JUnitCore 4.13.2, baseline NoteAudio, NoteProtocol and NoteProtocolTest sources with a public-test BuildConfig | Original Kotlin vectors | Nine passed. This was a JVM source test, with no Expo app runtime. |

The default non-Apple Swift installation lacked Foundation and PackageDescription. Xcode's Swift resolved the build. A non-Apple `cc` also failed on Apple targets with a missing iconv library and an unsupported target flag. Pointing PATH to Xcode's system tools resolved these errors. Use the [build instructions](build.md).

## Rust and tooling

| Test or artifact | Expected result | Observed result |
| --- | --- | --- |
| macOS 27.4 arm64, rustc 1.99.1. `cargo fmt --all -- --check`, `cargo clippy --locked --workspace --all-targets -- -D warnings`, `cargo test --locked --workspace` | Format clean, zero warnings, deterministic tests | Passed on a clean index export. The initial 65 ordinary tests passed. A fresh archive of `bc7da0b` passed 66 with the additional stale named-stop case. One protected test stayed excluded in both runs. |
| `cargo build --locked -p note-desktop --example note` and `target/debug/examples/note --help` | Link example against OS libraries, show commands without connecting | Passed on macOS. No developer network changes. |
| `cargo test --locked -p note-desktop --all-targets`, corresponding Clippy run and example help | Compile native adapters and exercise driver contracts | macOS arm64 and Linux aarch64 passed 12 tests each. Tests use synthetic ATT packets and fake network drivers. The three ATT tests are now in `note-gatt`. |
| `cargo check --locked --target x86_64-pc-windows-msvc -p note-desktop --all-targets` and Clippy with that target | Compile Windows code paths | Cross-check passed. The [Windows job](https://github.com/hyperlapse122/genspark-note/actions/runs/52563056400/job/162635068381) also built the desktop example and passed 67 workspace tests, including 13 desktop tests, at `b9d01be`. The [macOS job](https://github.com/hyperlapse122/genspark-note/actions/runs/52563056400/job/162635068540) passed 66 tests. Both excluded the protected test. |
| `scripts/generate.sh` | Generate Kotlin and Swift from linked libraries using the locked generator | Passed without edits. A temporary symlinked Cargo cache initially confused Askama. A canonical path fixed it. |
| `python3 scripts/check-migration.py` and `python3 scripts/check-pack.py source` | Exact baseline tree, current paths, package versions, license inventory, production graph | Passed with the baseline Git object present. Source-only exports also passed structural checks. Omitting or duplicating a mapping was rejected. |
| `python3 scripts/notices.py --check`, `actionlint`, `shellcheck scripts/*.sh` | Reproducible notices, valid workflows and shell scripts | Passed locally. The notices cover 264 locked Cargo dependencies and the native library runtimes. |

The first recovery tests reproduced eight packets leaking to another owner and a completed recording stuck in `ending`. The fixed tests require zero foreign packets and resolve the completed file. A second regression reproduced a TCP resume waiting for packet 3 after receiving the wrong request. The fix seeks from the durable checkpoint after probing packet width. See [recorder tests](../crates/note-sdk/tests/recorder.rs) and [storage tests](../crates/note-sdk/src/storage/tests.rs).

At `b9d01be` the [Ubuntu job](https://github.com/hyperlapse122/genspark-note/actions/runs/52563056400/job/162635068642) returned `Busy` from reconnect during a replacement recording. A Linux arm64 container with Rust 1.99.1 reproduced the failure. The old code requested an inventory while a new stream was active. On macOS the list sometimes arrived first, but the command log exposed the same request. The updated test requires no list or stop command during that stream, then restarts the session and requires the deferred lookup once the recorder is quiet. With the fix, `cargo test --offline --locked -p note-sdk -p note-testing` passed 37 tests in the isolated Linux container, with one protected test excluded.

Install both local commands with `cargo install --locked --path crates/note-emulator` and `cargo install --locked --path crates/note-firmware`. The isolated test used `--debug --root` with a temporary installation. The installed model started on an ephemeral port, denied an unauthenticated status request and invalid control, then recorded, advanced virtual time, stopped and served events. SIGTERM exited cleanly. The installed firmware preflight rejected missing, empty, remote and nonempty unsupported inputs without printing a bridge endpoint. Four automated preflight tests also passed.

## CI after the recovery fix

The checks below ran on [ff26505](https://github.com/hyperlapse122/genspark-note/commit/ff265058a56ea807f85856faa295d5d976937e87). All three native jobs formatted and linted the workspace, built the Rust desktop example and ran `cargo test --locked --workspace`. The owner-credential test was excluded on every OS.

| Runner | Expected | Evidence |
| --- | --- | --- |
| [Ubuntu](https://github.com/hyperlapse122/genspark-note/actions/runs/52566863443/job/162648348611) | Reconcile the paused and replacement cases, compare the 160 paths, validate source packaging and decode all reference files | 66 passed. The three offline-stop cases, inventory check, package check and audio checks passed. |
| [Windows](https://github.com/hyperlapse122/genspark-note/actions/runs/52566863443/job/162648348613) | Build the WinRT and WLAN paths and run the workspace | 67 passed, including all three offline-stop cases. |
| [macOS](https://github.com/hyperlapse122/genspark-note/actions/runs/52566863443/job/162648348783) | Build the Apple desktop paths and run the workspace | 66 passed, including all three offline-stop cases. |
| [Android API 35 x86_64](https://github.com/hyperlapse122/genspark-note/actions/runs/52566863443/job/162648348229) | `scripts/test-android-bridge.sh` installs both APKs and runs the standalone playback and shared-host tests | The Android package check passed. AndroidJUnitRunner returned `OK (2 tests)` for `PublishedBridgeTest`. The standalone test started playback. |
| [iOS 26.2, iPhone 16e Simulator](https://github.com/hyperlapse122/genspark-note/actions/runs/52566863156/job/162648347908) | `scripts/test-ios-bridge.sh` runs the selected shared-host test and checks its completion file | The Apple package check and 54 audio tests passed. `testSharedHostRecoveryAndTransfer` ran in 14.324 seconds with zero failures. The test converted the Ogg copy to CAF, prepared playback and checked for positive duration. |

Both mobile runners used the installed SDK and a second bridge handle to the same host model. A device button started recording. The session lost the link, reconnected and stopped the recording. The model interrupted Wi-Fi after one 8,192-byte packet. Each test required a Wi-Fi event, a BLE width probe for packet 1 and then packet 9, followed by a byte-for-byte comparison with a second BLE-only import. See the [Android assertions](../android/app/src/androidTest/kotlin/dev/h82/note/example/BridgeTest.kt) and [iOS assertions](../apple/Example/NoteExampleTests/HostBridgeTests.swift). These are protocol-model results. The firmware and physical-radio gates remain open.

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
| Android API 35 x86_64, `scripts/test-android-bridge.sh` | Exercise standalone playback and the shared host in AndroidJUnitRunner | [Android CI at b9d01be](https://github.com/hyperlapse122/genspark-note/actions/runs/52563056400/job/162635068509) reported `OK (2 tests)`. The host test used a button, dropped and restored the link, interrupted Wi-Fi, checked the CRC and compared bytes with a separate BLE download. This run preceded the stricter packet sequence check. |
| iPhone 18 Pro Simulator, iOS 27.3, SwiftUI example | Same interactive flow in Korean | Passed on the arm64 debug build. The interrupted take retained its filename at 1,612 packets. Reconnect resumed the same take at 1,646 packets. A 163 kB item imported via simulated Wi-Fi showed verification completed and the playback control changed to Stop. |

The interactive builds preceded the final universal repackaging and some subsequent fixes. The iOS app now displays the recorder filename alongside the local item instead of its storage hash. The Android example reports network restoration separately. App evidence above records observed state and controls. It does not establish acoustic quality or independent byte inspection of those sandbox files. The Rust client and both desktop language consumers exercised Wi-Fi interruption and byte comparisons with separate copies.

Initial Apple staging used colliding module maps. Each static framework now owns its module map. Passing both platform deployment variables to Xcode caused a TAPI failure. Scoping them to Cargo resolved it. Overlapping Android Gradle builds caused incremental-cache errors. A serial rebuild passed.

The [Apple job at b9d01be](https://github.com/hyperlapse122/genspark-note/actions/runs/52563056546/job/162635067979) stopped before XCTest. Xcode looked for the iPhone 16e on the latest runtime, but the runner listed that model only on iOS 26.2. The new selector picked the exact 26.2 simulator from 67 anonymized destination rows and rejected a list containing only ineligible phones and other devices. The test now reads command arguments through the authenticated test bridge. Both local consumers passed with rebuilt packages and observed the same packet sequence as the mobile CI jobs.

A separate macOS arm64 diagnostic used an isolated Swift package with the unchanged `ConnectionDetails.swift` in the `NoteExample` target and `HostBridgeTests.swift` in its test target. It linked the staged SDK and bridge with NoteAudio. With a fresh `note-emulator --port 0`, the same private configuration and completion file variables as the iOS runner, `xcrun swift test --filter HostBridgeTests` passed one test in 2.761 seconds and wrote the completion file. This covered the event sequence, byte comparison and CAF playback preparation on macOS.

The source guard rejected the ignored `.local` evidence directory in the development checkout. Keeping that guard unchanged, a clean export of the staged fix passed `python3 scripts/check-pack.py source`, the notice check, formatting, Clippy, all 66 ordinary macOS workspace tests and the FFmpeg checks. The checkout with Git history also passed the original 160-file comparison.

Provisioning on the leased Android device failed with `run-as: unknown package: dev.h82.note.example`. The leased iOS Simulator ran the app, but local Xcode exposed only a generic destination. The successful shared-host results above come from separate CI devices. See the [iOS shared-host runner](../apple/VERIFICATION.md).

## App lifecycle and permissions

The following checks used disposable simulator leases and public synthetic input. Both apps were built from `ff26505`. The app relaunches below took place after saving the recording. The SDK tests for an unfinished recording use a separate host that stays alive through the client restart.

| App | Procedure | Observed |
| --- | --- | --- |
| Android 37, Pixel 9 | Start the embedded model, record, go Home and reopen. Stop, import over BLE, play, relaunch and switch owners. | Pause and Stop were available on return. The playback control changed to Stop playback. On relaunch the original owner saw the saved item. A different owner saw no item. Switching back restored the original list. |
| Android 37, separate Pixel 9 lease | Configure the Bluetooth source with test keys. Deny Nearby devices at the first scan, open app permissions, allow Nearby devices and return. | The denial exposed the settings button. Granting access cleared the message and restored the scan action. No physical recorder was selected. |
| iOS 27.3, iPhone 18 Pro | Start the embedded model, record, go Home and reopen. Stop, import over BLE, relaunch, reselect the model, play and switch owners. | The same filename advanced from 512 to 1,638 Opus packets. The app verified a 71 kB copy. After relaunch the saved item played, disappeared for another owner and reappeared for the original owner. |
| iOS 27.3, iPhone 18 Pro | Enter public test values for the Bluetooth source, relaunch and try scanning. | With simulator signing disabled the setup incorrectly requested both keys again. Rebuilding the same sources with Xcode's local signing allowed setup and restored the Bluetooth owner on relaunch. The simulator reported an unsupported connection at scan time. It showed no Bluetooth permission prompt. |

The simulator build now retains local signing and distinguishes a missing Keychain item from a storage error. The iOS tests use synthetic authorization states to exercise the Settings action and a disposable Keychain entry to check the signed test host. Refer to the [full simulator runner](../apple/VERIFICATION.md) for reproduction. These tests were added after the `ff26505` run above.

## iOS follow-up on a second Mac

These runs used macOS 27.4 arm64, Xcode 27.3 and the iPhone 18 Pro Simulator with iOS 27.3.

| Environment and command | Expected | Observed |
| --- | --- | --- |
| `scripts/test-ios-bridge.sh` with a Simlock lease | Run the full app test bundle locally | At `e5b26cb` Xcode exited 70 because the leased simulator is in a separate device set. At `8c6aee2` the runner passes that set and nine tests passed with none skipped. |
| `scripts/apple.sh all`, `python3 scripts/check-pack.py apple` | Package, build and run host tests | Passed at `8c6aee2`. Three consumer tests and 55 NoteAudio tests passed, including FFmpeg 9.1 interoperability. The unsigned generic arm64 build passed. |
| `MicrophonePCMSource` in a disposable app | Record, interrupt, change route, pause and stop | At `e5b26cb` the app crashed at the first buffer. At `f3456ff` it saved and decoded 29 seconds. Synthetic interruption and route notifications behaved as specified. No real call or route change was tested. |
| SwiftUI example with the host model | Import a new recording over Wi-Fi | Passed at `8c6aee2`. Host events showed Wi-Fi on and off and no BLE file request. |
| SwiftUI example | Relaunch during a recording that the model no longer has | At `3aa694c` the app stayed on Recording interrupted with no action. At `8c6aee2` it offers Stop Recording and explains that the Note's button starts a new recording. |

## Manufacturer firmware in Renode

These runs used Linux x86_64, Renode 1.17.1 and image 1.4.6 with the SHA-256 in the [firmware guide](firmware.md#the-image).

| Procedure | Expected | Observed |
| --- | --- | --- |
| `cargo test -p note-firmware --test record -- --ignored` with the local files | Boot the unmodified image, record a tone, stop, and leave a valid file on the card | Passed in two runs of 70 and 86 seconds, and again in 120 seconds beside the protocol tests with the radio model in the board. The firmware wrote 8,240 bytes, which are 206 Opus packets. The CRC-32 in its index matched the file. |
| Decode an earlier recording of the same tone with `note-audio` and FFmpeg | A 1 kHz tone | 1 kHz dominated. The components at 250, 500, 2,000 and 3,000 Hz were below 1% of it. |
| `fsck.exfat` on the card | A consistent volume | Only the name hashes of the two files were wrong. The [firmware computes them differently](firmware.md#the-image). |
| `note-firmware` with a wrong chip key | Fail | The core stopped at its first instruction and the command exited with status 1. |

The runs below used the owner's SDK keys. `Session` talked to the unmodified firmware over the modeled baseband. All its timeouts used the emulator's time.

| Protocol test | Observed |
| --- | --- |
| Scan, authenticate, record, stream, stop, list, import over BLE, disconnect and connect again | Passed. The import matched the CRC-32 from the firmware, and its first bytes were the streamed audio. After the second connection the list was the same. |
| Lose the link during a recording and reconnect | Passed. The firmware kept recording, announced the recording after the reconnect and resumed live audio without a further command. One file remained. |
| Halt both cores, then ask for the file list | Passed. The request ended with `NoReply`. |
| Press the recorder's key twice | Passed. The session changed to `recording` and back to `idle`, and one file remained. |
| Run all three tests at once on a busy computer | With the system clock, runs at a load average above 100 ended in `NoAudio` or `NoReply`. On the emulator's time all three passed twice, in 204 and 310 seconds, on a computer whose load average was between 25 and 100. |

## Real recorder on Linux

These runs used a SecondBrain Note, SKU 602 with protocol 24, on Linux x86_64 with BlueZ and NetworkManager. The recorder was empty and already usable with the owner's keys. No registration, deletion or format was requested. The recordings are short tests and stay private.

| Procedure | Observed at `5faea77` | Observed after the fix |
| --- | --- | --- |
| `note scan`, both builds twice in turn | No Notes found, although BlueZ reported its advertisements. BlueZ clears the signal strength when a scan stops, and the client read it afterwards. | The recorder was listed both times. |
| `note list` | The process panicked while closing a failed link. With that fixed, the client rejected the recorder's answer to `algkey` as corrupt. | Connected, authenticated and returned an empty list |
| `note record --seconds 5 --quality 1`, then `note import` over BLE | Not reachable | 10,160 bytes, 254 packets. The import matched the size and CRC-32 in the listing. FFmpeg decoded 5.08 seconds. |
| `note record --seconds 6 --quality 2 --pause-seconds 2`, then `note import` over BLE | Not reachable | 301 packets arrived live before the stop. The stored file has 306 packets, and FFmpeg decoded 6.12 seconds of mono audio. |

The software model now sends the same answers as the recorder. With the old decoder, nine of the ten recorder tests fail against it. 
The Wi-Fi runs used the build at `8ae820c` on the same computer. Its internet connection was wired and its Wi-Fi adapter was idle. The adapter state and received bytes were sampled during each import, because a failed Wi-Fi transfer falls back to BLE.

| Procedure | Observed |
| --- | --- |
| `note import --wifi`, three recordings of 9,360 to 12,240 bytes | The adapter joined the recorder's access point, received slightly more than the file size and disconnected. Each import matched the listing. Two recordings also had a BLE copy, and the bytes were identical. The default routes were unchanged afterwards. |
| Ctrl+C while the adapter was joining | The command reported the cancellation after 2.2 seconds. The adapter, the temporary profile and the recovery record were cleared. |
| `SIGKILL` while the adapter was joining, then `note recover-wifi` | The recovery record and profile remained after the kill, and recovery removed both. The next three scans did not find the recorder. A later scan did, and the import completed. |

For the link-loss run, the owner started a recording with the recorder's button, carried it out of range, came back and stopped it with the button. A temporary client polled the session and called `reconnect` after each failure.

| Procedure | Observed at `1a8d972` | Observed after the fix |
| --- | --- | --- |
| Start with the recorder's button | The session changed to `recording` within a second and received 915 packets before the link was lost. | Same code |
| Carry the recorder away | The session reported the lost link and changed to `interrupted`. The recorder kept recording. The stored file has 129.4 seconds of audio and decodes to the end. | Same code |
| Come back and call `reconnect` | All attempts failed for more than three minutes. BlueZ had removed the unpaired device, and the client kept its old handle. After another program scanned, the next attempt connected and the session resolved the stopped recording to `idle`. | With the device removed from BlueZ during a connection, the first attempt connected after 6.3 seconds. The owner then repeated the walk. The session reconnected 92 seconds after the loss, while the recorder was still recording, and live audio resumed. The button stopped the recording 1.6 seconds later. |
| Import the 258,760 byte file over BLE at about -80 dBm | `Corrupt` before the first packet was complete. The recorder sent packets of 24,480 bytes with pauses of up to 1.6 seconds, and the client allowed 1.5 seconds for a whole packet. | The client kept receiving through the pauses, but the link itself ended before a packet was complete. The 206,800 byte file of the second walk was imported with the recorder near the computer. It took 22 seconds, matched the listing and has 103.4 seconds of audio. |
| Import the same file over Wi-Fi | Not run | Completed in 17 seconds and matched the listing |

In the second walk, all 316 live packets are in the stored file. The 243 packets before the loss are not consecutive there, so some live packets did not arrive on the weak link. The file is the complete copy.

Two storage tests pause a file packet for 2 and 5.5 seconds. Both fail with the old code.

For the runs below, the computer's Wi-Fi adapter was connected to a network, and the changes after `63de92f` were present unless the table says otherwise. A second saved profile for the same access point stood in for a network that the user picks.

| Procedure | Observed |
| --- | --- |
| `note import --wifi`, 39,400 bytes | The adapter was back on the earlier network about 2.5 seconds after it joined the Note. The temporary profile and the recovery record were gone. |
| Pick another network during the import | At `63de92f` the computer returned to the earlier network, because the picked one was still connecting when the Note was released. After the fix the picked network stayed. The transfer finished over BLE, and the file is identical to the other copies. |
| `SIGKILL` on the Note's network, then `note recover-wifi` | The computer returned to the earlier network. When another network was picked before the recovery, that network stayed. Both runs removed the record. |
| Drop the Wi-Fi link after 36,047 of 88,160 bytes | The transfer finished over BLE. The file is identical to an uninterrupted Wi-Fi import, and the earlier network was restored. |

## Real recorder on macOS

The desktop example ran on macOS 27.4 arm64 with the same recorder, as an ad-hoc signed app bundle. The Bluetooth rows are from `93790eb`. The other rows are from `83f5b92` unless the table says otherwise, with an uncommitted hook that printed timestamps. The recorder was already registered and was not bound again.

| Procedure | Observed |
| --- | --- |
| Scan, list, record, pause and resume, import three recordings over BLE | All worked. The recording that Linux had also imported is identical. |
| Import over Wi-Fi at `93790eb` | Failed three times, and the BLE fallback failed too. The driver scanned once, and macOS had hidden the network names because the executable was started from a terminal. `btleplug` had also forgotten the recorder when its link ended. |
| Start `import --wifi` from a terminal | The example stopped with instructions before it used Bluetooth or Wi-Fi. |
| Import 39,400 bytes over Wi-Fi, bundle started with `open` | Completed in 30 seconds. The file is identical to the BLE copy. The interface left the Note, and no recovery record or Note profile remained. An earlier build with the same join code also imported an 88,160 byte file, which needed a second scan. |
| Return to the earlier network, before `bce37a5` | The driver read the saved password, and macOS opened a keychain prompt that nobody approved. The SDK now only leaves the Note, and macOS chooses the next network. |
| `SIGKILL` on the Note's network, then `recover-wifi` twice | The first run left the Note and removed the record and the profile in 0.6 seconds. The second changed nothing. |
| `SIGINT` during the network scan | The process ended 12.9 seconds later, because CoreWLAN cannot interrupt a scan. The interface was not on the Note, and no record remained. The recorder advertised again 102 seconds after the Wi-Fi request. |
| `SIGINT` just after the transfer started | The process ended 0.6 seconds later with the same clean state. |
| Connect, disconnect and connect again in one process | The second connection took 5 seconds, including the new scan. |

At `1da4050`, the first scan of a new app bundle continued after Bluetooth was allowed about 13 seconds into the prompt. Without an answer it ended after 60 seconds with `Permission or consent required`. Before that change it gave up after 8 seconds and said that the recorder did not reply.

An import that starts on another Wi-Fi network was not repeated with the final code, and the BLE fallback after a failed Wi-Fi join was not repeated on macOS.

Windows was not tested with a real recorder.

## Real recorder on Android

The Compose example ran on a Samsung SM-A366N with Android 17, connected to a Wi-Fi network. It was a debug build with the changes after `63de92f`. An uncommitted launch hook passed the owner's keys to the app, which stored them in the Android Keystore. The recorder was already registered and was not bound again. The app was removed from the phone afterwards.

| Procedure | Observed |
| --- | --- |
| Refuse and then allow Bluetooth, scan, connect, record, pause, resume and stop | All steps worked. Relaunching the app opened the session with the stored keys. |
| Record for 45 seconds | At `63de92f` the app read about 10 of the 50 packets per second. After about 30 seconds its queue overflowed, the link closed and the stop failed. After the fix it read about 49 packets per second, and the stop succeeded at once. |
| Turn Bluetooth off and on during a recording, then reconnect | The session found the same recording. |
| Import 39,400 bytes over BLE | Identical to the Linux copy |
| Import over Wi-Fi at `63de92f` | Failed twice. Android's first scan ran before the recorder's network was on. The second one found it 29 seconds after the request, and the SDK gave up at 30 seconds. |
| Import 93,320 bytes over Wi-Fi after the fix | Android asked for consent after 10 seconds. After consent the file arrived within 9 seconds and was verified. The phone returned to its earlier network, and the session reconnected over BLE. The next import needed no consent and took 12 seconds in all. |
| Decline Android's prompt | The recorder drops BLE while its network is on, and turns an unused network off after about 90 seconds. The SDK waited for it and finished over BLE 89 seconds after the refusal. The file is identical to the Linux copy. The old limit of about 36 seconds was too short. |
| Leave the prompt unanswered for 60 seconds | The transfer finished over BLE. The 88,160 byte file is identical to the Linux copy. |
| Cancel in the app 1.5 seconds after the start | No system prompt appeared, and the session stayed connected. |
| Play an imported file | Playback started. Nobody checked the sound by ear. |

On Android 13 and later, Nearby devices covers both Bluetooth and Wi-Fi, so Android did not ask a second time.

## Real recorder on an iPhone

The SwiftUI example ran at `055d026` on a physical iPhone with iOS 27.4 and connected to the same recorder over BLE. It was a debug build signed by a personal team. Such a team cannot use the Hotspot Configuration capability, so Wi-Fi import was left out. An uncommitted launch hook passed the owner's keys to the app, which stored them in the Keychain. The recorder was already registered and was not bound again.

| Procedure | Observed |
| --- | --- |
| Import seven recordings of 10,160 to 258,760 bytes over BLE | The app marked all seven as verified, and FFmpeg decoded each to the end. The three that Linux had also imported have the same size and CRC-32 there. One of them is the 258,760 byte file with packets of 24,480 bytes. |
| Look for leftovers after the test | No partial files and no crash report. The app process was still the one started before the manual test, and its recording state was idle. |
| Scan, record, pause, resume, stop, play, use the recorder's button, carry the recorder away and reconnect | The owner did this by hand and reported that everything seemed to work. No log of these steps exists. |

Wi-Fi import was tested later on an iPhone with iOS 27.4, with a development profile that has the Hotspot Configuration capability. The debug build had an uncommitted hook that started each import and logged times and byte counts. The iPhone was not connected to another Wi-Fi network. Except in the first run after the fix, a temporary UI test answered the dialogs.

| Procedure | Observed |
| --- | --- |
| Import 88,160 bytes over Wi-Fi at `1da4050` | iOS reported success after 4 seconds, but the iPhone got no address on the recorder's network and showed that it could not join. The import finished over BLE after 99.5 seconds. Another run at this commit also got no address, but the recorder was reset during it. |
| The same import three times after the fix | Each needed one request to iOS, received about 95 KB over Wi-Fi and took 12 to 15 seconds. All three files are identical to the copies from the other computers. |
| Press Cancel in the dialog of iOS | The import finished over BLE after 99 seconds with the same file. |
| Cancel in the app before the dialog | The import ended at once, no dialog appeared, and the next import worked. |
| Look for leftovers | No Wi-Fi configuration of the app remained after any run. |

The fix waits 3 seconds for the recorder's network before it asks iOS to join, and checks that the Wi-Fi address changed. No run needed the second request that follows after 8 seconds without an address. Moving from another Wi-Fi network to the recorder and cancelling in the app while the dialog is open were not tested. If iOS never answers a request, further Wi-Fi joins return `Busy` until the app restarts.

## Outstanding gates

- The iOS Bluetooth dialog after a refusal and the transition to Settings were not checked on the iPhone. The Apple microphone adapter has host tests and device compilation. Live interruptions and route changes on a real phone remain unverified. The protected credential test did not run.
- Only the Rust `Session` has talked to the manufacturer firmware in Renode. The Android and iOS apps have no transport to it. Wi-Fi import and a restart of the recorder are also open in [gates 3 and 4](firmware.md#verify-execution). The power core is not executed. No firmware, ROM, key or derived data was committed.
- Only the runs on Linux, macOS, Android and the iPhone above used a real recorder. Windows is not a first-tier platform, and no physical test is planned for it. These cases were not tested with a real recorder: a Wi-Fi import on an iPhone that starts on another Wi-Fi network, a cancel in the app while the iPhone's join dialog is open, and the change to Bluetooth on macOS after a failed Wi-Fi join.

For the clean-source repeat, extract `git archive bc7da0b` to an empty directory. Run the root build and package commands there. The first clean export used an empty target directory. The archive repeat reused a local Cargo compilation cache, regenerated the bindings and created fresh native consumer projects from versioned sources. No previous JavaScript dependency tree, generated application project, private credentials or firmware was used.
