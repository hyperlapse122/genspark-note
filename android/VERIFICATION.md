# Verify the Android SDK

## Build and test

Run these commands from the repository root after generating the Android and host bindings with [the build commands](README.md#build-the-example-from-source).

```sh
bash tools/check-android.sh
python3 tools/check-sdk.py --android-packages
```

The script publishes the three Maven artifacts locally, runs the app's unit tests, builds the app and its instrumentation APK, and builds both standalone projects from the published coordinates. The host consumer's JUnit cases start loopback models and cover recorder button events, app commands, link recovery, authentication errors, Wi-Fi interruption, cancellation and retry. Its report is under `android/host-consumer/build/reports/tests/test/`.

## Run the instrumentation tests

Start a disposable Android emulator without an existing bridge configuration, then pass its serial.

```sh
cargo build --locked -p note-emulator
python3 tools/test-mobile.py android emulator-5554
```

The runner starts an isolated model, writes its connection details to a private file of the example app, and runs three instrumentation tests. It fails unless all three pass, and it removes the file afterwards. It then runs the instrumentation test of the standalone consumer.

The host test uses a bridge control handle and a separate SDK session connected to the same model. It starts from the modeled button, drops the link, reconnects, ends the recording, interrupts Wi-Fi after one packet, and checks the imported length and CRC. With the model's default packet sizes, `control.events(0u)` must show a BLE probe for packet 1 followed by a request for packet 9, just past the 8,192 bytes saved over Wi-Fi. The test compares the file with a separate BLE download. Start a fresh host per run so the test starts with an empty recorder.

The local test also prepares and starts the verified Ogg in Android's media player. To run this case without a host, select it directly.

```sh
adb shell am instrument -w \
  -e class 'dev.h82.note.example.BridgeTest#localModelImportsAndPreparesVerifiedOggWithoutHost' \
  dev.h82.note.example.test/androidx.test.runner.AndroidJUnitRunner
```

## Migration map

| Previous Android or demo behavior | Implementation |
| --- | --- |
| Expo scan events and manual browser advertisement entry | Android scan supplies the OS handle, RSSI, and exact manufacturer bytes to the Rust parser |
| Expo BLE authentication, capture state, owner changes, and file import | UniFFI session API with an Android byte transport and owner-scoped storage |
| Android AP join and Android-owned TCP socket | Android requests and temporarily binds the local-only network. Rust opens the socket and handles download and recovery. |
| Native Kotlin audio container construction | Rust writes and verifies the recording container. Android plays the verified Ogg with the platform media player. |
| Node and browser test recorder | The host JVM JAR starts the model in process. The device app uses the separate `note-testing` AAR. |
| Browser demo recording and storage controls | Compose provides connection, recording, recovery, import, cancellation, and playback with English, Korean, and Japanese resources. |

The former Android implementation discarded a standard GATT battery reading of zero. The adapter now preserves it and leaves protocol interpretation in Rust. Discovery reconstructs the leading two manufacturer bytes removed by the Android scan API before passing the advertisement to Rust. Binding remains explicit.

The Plaud migration served as a reference for pinned Gradle tooling, native library publication, and a consumer build that resolves Maven coordinates. Note uses its own BLE service, protocol, keys, state, and Compose screens. 

Real Bluetooth radio behavior, Note access-point association, and physical-device route restoration require the physical-device verification lane. A model run demonstrates app and SDK behavior against the test protocol. The [firmware emulator](../docs/firmware.md) runs the manufacturer image, but only a Rust program can connect to it, so it cannot stand in for the device here.
