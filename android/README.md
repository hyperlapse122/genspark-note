# Genspark Note for Android

To add the SDK to your own app, follow the [Kotlin quickstart](../docs/quickstart/kotlin.md). This page covers the Compose example app, the packages built from source, and Bluetooth integration.

The SDK targets API 29 and later because it uses the [local-only Wi-Fi network request API](https://developer.android.com/reference/android/net/wifi/WifiNetworkSpecifier). It uses Java 17 bytecode and JNA with the UniFFI bindings.

## Build the example from source

Install the [Android build tools](../docs/build.md#install-the-build-tools). From the repository root, run:

```sh
python3 tools/bindings.py android
python3 tools/bindings.py host
android/gradlew -p android :app:assembleDebug :app:testDebugUnitTest
```

For a smaller local build on an ARM64 emulator, use `python3 tools/bindings.py android --debug --arm64-only` and add `-PnoteAbi=arm64-v8a` to the APK build. Build all supported ABIs before publishing Android AARs. The generated Kotlin and native outputs under `target/dist` are build inputs. The app APK is `android/app/build/outputs/apk/debug/app-debug.apk`.

## Build the packages from source

The SDK AAR, test AAR, and host JAR use group `dev.h82.note`. The example app includes the test AAR to offer the simulated recorder. If your app only connects to physical recorders, depend on `note-sdk` alone.

| Artifact | Type | Main API |
| --- | --- | --- |
| `note-sdk` | Android AAR | `Session`, `Transport`, `AndroidTransport` |
| `note-testing` | Android AAR | `BridgeTransport`, `TestKeys` |
| `note-host-testing` | JVM JAR with the native libraries of the build host | `TestDevice`, `BridgeTransport`, `Session` |

Run `android/gradlew -p android :sdk:publish :testing:publish :host-testing:publish` to write the local Maven repository to `android/build/maven`. Both standalone consumers use this repository by default and accept `-PnoteRepository=/absolute/path` for a different local Maven repository. To use it in your own project, add it to the consumer's repositories with a content filter for `dev.h82.note`, along with Google Maven and Maven Central.

To test a published release with the same consumers, set `GITHUB_ACTOR` to your GitHub username and `GITHUB_TOKEN` to a [classic token](../docs/quickstart/kotlin.md#store-a-github-token), then run:

```sh
repository=https://maven.pkg.github.com/hyperlapse122/genspark-note
android/gradlew -p android/consumer assembleDebug assembleDebugAndroidTest -PnoteRepository="$repository"
android/gradlew -p android/host-consumer test -PnoteRepository="$repository"
```

## Connect over Bluetooth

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

## Connect the example to a model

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

Launch **SecondBrain Note**. The app loads the private JSON and shows **Host details loaded**. This is an explicit provisioning file. Remove it with `adb shell run-as dev.h82.note.example rm -f files/note-bridge.json` when finished. The **Firmware host** choice explains that the app cannot connect to the [firmware emulator](../docs/firmware.md).

1. Open the session, choose **Scan for Note**, and select the recorder. Enable registration only for the test recorder or a device you are authorized to register.
2. Select a recording quality and use **Start recording** or **Simulate start button**. Check the recording phase and the Opus packet count. Pause, resume, and stop with the recorder controls.
3. To check recovery, select **Simulate link loss** while recording and choose **Reconnect** once the app reports a disconnect. Stop the recording, then refresh the recorder list.
4. Import with **Import via Bluetooth** or **Import via Wi-Fi**. The progress shows committed bytes. Cancelled transfers can be retried for the same owner, recorder, and file. Verified and playable imports appear under **On this phone**.
5. To check isolation, change the connection and enter a different owner. The previous owner's local imports remain under their original owner. Returning to that owner makes them available again.

The app runs foreground polling and stops playback when backgrounded. A transfer started from the screen may continue while Android handles its network consent dialog. Android may kill the app while backgrounded. The next session reuses Rust's durable state. The browser demo's former 16 MiB cap does not apply to the Android adapter. The Android example uses its own app ID and private storage. Android keeps the old Expo app's private files under its original app ID.

## Test SDK examples

Run `android/gradlew -p android/host-consumer test` after publishing to the local Maven repository. Each JUnit case uses its own host model and temporary directory. It uses the same SDK API as the app.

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

See [Verification](VERIFICATION.md) for the emulator tests, the behavior mapping, and the hardware checks.
