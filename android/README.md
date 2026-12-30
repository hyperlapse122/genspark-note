# Android and Kotlin

The Android SDK targets API 29 and later because it uses the local-only Wi-Fi network request API. The previous Expo module inherited the minimum SDK from its consumer. See the [Android Wi-Fi network request API](https://developer.android.com/reference/android/net/wifi/WifiNetworkSpecifier). Build with JDK 17 or 21, Android SDK 36, build tools 36.0.0, NDK 28.2.13676358, and the checked-in Gradle 8.13 wrapper. The NDK build uses API 29 and includes arm64-v8a, armeabi-v7a, x86_64, and x86. Gradle compiles Kotlin with 2.2.20 and uses JNA 5.18.1 with the UniFFI 0.33.0 bindings. The SDK uses Java 17 bytecode. The local JVM test JAR contains native binaries for the build host's OS and architecture.

## Build and verify

Run these commands on macOS or Linux with the Android SDK and Rust installed.

```sh
export ANDROID_HOME=/path/to/android/sdk
export JAVA_HOME=/path/to/jdk
cargo install cargo-ndk --version 4.1.2 --locked
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android i686-linux-android
scripts/android.sh
```

The script runs `scripts/generate.sh`, cross-compiles the SDK and bridge with cargo-ndk, builds the host SDK, publishes the local Maven artifacts, runs JUnit in the isolated JVM consumer, and builds the app and Android test APKs. `NOTE_ANDROID_ABIS="arm64-v8a x86_64"` limits a local build to the named ABIs. `scripts/android.sh --reuse-native` rebuilds the Kotlin projects from the already staged native libraries and bindings. Rebuild the native inputs after editing Rust or changing UniFFI versions.

The repository is at `android/build/maven`. Add it to the consumer's repositories with a content filter for `dev.h82.note`, along with Google Maven and Maven Central. Both Gradle consumers under `android/` use these coordinates and resolve the published artifacts without including the producer as a subproject. Consumers need Gradle and a JDK. The Android consumer also needs the Android SDK.

| Artifact | Use |
| --- | --- |
| `dev.h82.note:note-sdk:0.3.0` | Production Android SDK with the Rust session, native transport adapters, and transitive JNA runtime |
| `dev.h82.note:note-testing:0.3.0` | Android test bridge with a local model, host connections, and public test keys |
| `dev.h82.note:note-host-testing:0.3.0` | Host JVM test SDK with the software model, Kotlin SDK, and bridge bindings |

The Gradle packager checks that the production AAR contains only its corresponding native library and that the app APK includes the SDK, bridge, and JNA for each staged ABI. The app APK is `android/app/build/outputs/apk/debug/app-debug.apk`. The instrumentation APK is `android/app/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk`. The JVM test report is under `android/host-consumer/build/reports/tests/test/`.

## Kotlin API

Use `dev.h82.note.android.AndroidTransport(context)` on Android. Request the permissions returned by `AndroidTransport.bluetoothPermissions` before scanning, and `AndroidTransport.wifiPermissions` before enabling an import over Wi-Fi. Android prompts the user to join the recorder's local network and the SDK waits up to 60 seconds for the answer. The recorder drops Bluetooth while its network is on. If the user declines, the import continues over Bluetooth when the recorder returns, which takes about 90 seconds. During the transfer, the adapter routes newly created sockets in the process over that network and then restores the previous process binding. Serialize Wi-Fi imports across sessions in the same process.

Create a session per owner. Run blocking operations on a worker. Pump `poll` between commands to receive recorder button and link events. A separate worker may drain `nextEvent` during a command, and another may call `cancel` during import. Release the session after stopping the worker that consumes events. The snippet expects the application to have granted runtime permissions and selected a recorder.

```kotlin
val transport = AndroidTransport(context)
withContext(Dispatchers.IO) {
    Session(transport, owner, context.filesDir.absolutePath, appKey, authKeyHex).use { note ->
        note.subscribe()
        try {
            val device = note.scan(3_000u).first()
            // Obtain the user's consent before passing true for an unregistered Note.
            note.connect(device, bind = false)
            note.start(2u)
            note.poll(250u)
            note.stop()
            val file = note.inventory().files.first()
            val saved = note.download(file, wifi = false)
            val playbackPath = saved.oggPath?.takeIf { saved.verified }
            // Pass playbackPath to the Android audio player when available.
        } finally {
            note.unsubscribe()
            note.disconnect()
        }
    }
}
```

Handle typed `NoteException` subclasses in Kotlin. The transport distinguishes a missing permission, a GATT timeout, an incompatible service or write limit, and a lost link. The session also distinguishes rejected keys, missing audio, cancellation, changed files, corrupt bytes, and unknown command outcomes. A battery value of 0% is valid.

The physical key form takes a 16-character printable ASCII app key and a 32-character hexadecimal authentication key. The optional **Save keys on this device** setting encrypts them under the Android Keystore and scopes the encrypted file to the owner. Clearing the checkbox and opening a session with keys removes that saved copy. Real keys are entered on the device. Keep the owner stable when recovering a recording or a partial transfer. After a process restart, open that owner's session, scan, and select the same recorder to reconcile its state.

## Model and firmware connections

Select **Try simulated recorder** for a fresh model inside the app. This path opens and connects a recorder in one step with no host details.

For a shared host session, run the host model and redirect its startup JSON to a private file. The file contains the bridge credential.

```sh
umask 077
launch_details=$(mktemp)
cargo run -p note-emulator -- > "$launch_details"
```

On the Android Emulator, select **Device model**, then **Load host details**, and select a copy of the startup JSON from the system file picker. The app rewrites a host loopback address to `10.0.2.2`. The test bridge translates the host model’s TCP endpoint as well. The token remains masked if entered manually and is omitted from app diagnostics. Remove any copies of startup JSON from shared storage after use.

For a debug install, the same JSON can go directly into app-private files. In a second terminal on the same host, set `launch_details` to the path created above, then run the following commands.

```sh
adb install -r android/app/build/outputs/apk/debug/app-debug.apk
adb shell run-as dev.h82.note.example mkdir -p files
adb shell -T 'run-as dev.h82.note.example sh -c "cat > files/note-bridge.json"' < "$launch_details"
```

Launch **SecondBrain Note**. The app loads the private JSON and shows **Host details loaded**. This is an explicit provisioning file. Remove it with `adb shell run-as dev.h82.note.example rm -f files/note-bridge.json` when finished. The **Firmware host** choice explains that the app cannot connect to the [firmware emulator](firmware.md).

1. Open the session, choose **Scan for Note**, and select the recorder. Enable registration only for the test recorder or a device you are authorized to register.
2. Select a recording quality and use **Start recording** or **Simulate start button**. Check the recording phase and the Opus packet count. Pause, resume, and stop with the recorder controls.
3. To check recovery, select **Simulate link loss** while recording and choose **Reconnect** once the app reports a disconnect. Stop the recording, then refresh the recorder list.
4. Import with **Import via Bluetooth** or **Import via Wi-Fi**. The progress shows committed bytes. Cancelled transfers can be retried for the same owner, recorder, and file. Verified and playable imports appear under **On this phone**.
5. To check isolation, change the connection and enter a different owner. The previous owner's local imports remain under their original owner. Returning to that owner makes them available again.

The app runs foreground polling and stops playback when backgrounded. A transfer started from the screen may continue while Android handles its network consent dialog. Android may kill the app while backgrounded. The next session reuses Rust's durable state. The browser demo's former 16 MiB cap does not apply to the Android adapter. The Android example uses its own app ID and private storage. Android keeps the old Expo app's private files under its original app ID.

## Test SDK examples

Run `android/gradlew -p android/host-consumer test` after publishing. Each JUnit case uses its own host model and temporary directory. It uses the same SDK API as the app.

```kotlin
TestDevice().use { device ->
    BridgeTransport(device.url(), device.token()).use { transport ->
        Session(transport, "junit", directory, TestKeys.APP_KEY, TestKeys.AUTH_KEY_HEX).use { note ->
            val recorder = note.scan(400u).single()
            note.connect(recorder, bind = !recorder.bound)
            device.control("""{"press":"start"}""")
            note.poll(500u)
            note.disconnect()
        }
    }
    device.shutdown()
}
```

For the mobile integration case, provision a fresh model using the private JSON steps above, install both APKs, then run the instrumentation test.

```sh
adb install -r android/app/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk
adb shell am instrument -w dev.h82.note.example.test/androidx.test.runner.AndroidJUnitRunner
```

The test uses a bridge control handle and a separate SDK session connected to the same model. It starts from the modeled button, drops the link, reconnects, ends the recording, interrupts Wi-Fi after one packet, and checks the imported length and CRC. With the model's default packet sizes, `control.events(0u)` must show a BLE probe for packet 1 followed by a request for packet 9, just past the 8,192 bytes saved over Wi-Fi. The test compares the file with a separate BLE download. Start a fresh host per run so the test starts with an empty recorder.

The local test also prepares and starts the verified Ogg in Android's media player. To run this case without a host, select it directly.

```sh
adb shell am instrument -w \
  -e class 'dev.h82.note.example.PublishedBridgeTest#localModelImportsAndPreparesVerifiedOggWithoutHost' \
  dev.h82.note.example.test/androidx.test.runner.AndroidJUnitRunner
```


## Migration map

| Previous Android or demo behavior | Implementation |
| --- | --- |
| Expo scan events and manual browser advertisement entry | Android scan supplies the OS handle, RSSI, and exact manufacturer bytes to the Rust parser |
| Expo BLE authentication, capture state, owner changes, and file import | UniFFI session API with an Android byte transport and owner-scoped storage |
| Android AP join and Android-owned TCP socket | Android requests and temporarily binds the local-only network. Rust opens the socket and handles download and recovery. |
| Native Kotlin audio container construction | Rust writes and verifies the recording container. Android plays the verified Ogg with the platform media player. |
| Node and browser test recorder | The host JVM JAR starts the model in process. The device app uses the separate Android bridge AAR. |
| Browser demo recording and storage controls | Compose provides connection, recording, recovery, import, cancellation, and playback with English, Korean, and Japanese resources. |

The former Android implementation discarded a standard GATT battery reading of zero. The adapter now preserves it and leaves protocol interpretation in Rust. Discovery reconstructs the leading two manufacturer bytes removed by the Android scan API before passing the advertisement to Rust. Binding remains explicit.

The Plaud migration served as a reference for pinned Gradle tooling, native library publication, and a consumer build that resolves Maven coordinates. Note uses its own BLE service, protocol, keys, state, and Compose screens. Its Compose app itself exercises the published artifacts, so a second Android sample project is unnecessary.

Real Bluetooth radio behavior, Note access-point association, and physical-device route restoration require the physical-device verification lane. A model run demonstrates app and SDK behavior against the test protocol. The [firmware emulator](firmware.md) runs the manufacturer image, but only a Rust program can connect to it, so it cannot stand in for the device here.

## Local verification

On macOS arm64 with Temurin 21.0.13.1 and `ANDROID_NDK_HOME` set to NDK 29.0.14206865, `CARGO_NET_OFFLINE=true scripts/android.sh` published all three Maven artifacts and built both APKs. The native artifacts were checked for all four ABIs. APK signatures and 16 KiB ZIP alignment passed.

The five published-host JUnit cases covered recorder button events, app commands, link recovery, authentication errors, Wi-Fi interruption with a byte-for-byte Bluetooth comparison, cancellation and retry, and startup of an embedded model. Two app unit tests covered localhost URL translation, token redaction, and rejecting addresses outside the allowed loopback scope. The Android instrumentation APK was built for the local model and separate host model cases.

Run `scripts/test-android-bridge.sh` after building both APKs on a host with a fresh Android Emulator. The script starts an isolated model, provisions a private ready file, runs the three instrumentation tests, and checks the runner summary. The recovery test compares the imported bytes to a separate BLE download. Running this script requires a disposable test emulator with no existing bridge configuration.
