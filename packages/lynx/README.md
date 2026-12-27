# SecondBrain Note for Lynx

Install `@hyperlapse122/genspark-note-lynx` from GitHub Packages. The native bridge is built against Lynx 4.3 and includes Android BluetoothGatt and iOS CoreBluetooth implementations.

- On Android, add the package's `android` directory as a Gradle project dependency and register `NoteBleModule.NAME` with `NoteBleModule.class` from `dev.h82.note.lynx`. The library manifest declares nearby-device permissions and location permissions for Android 11 and earlier.
- On iOS, add the local `NoteBle` pod from the installed package and register `NoteBle.class` with the host's `LynxConfig`. Add `NSBluetoothAlwaysUsageDescription` to the host's Info.plist. The minimum deployment target also depends on the host's Lynx version.
- Both hosts expose `NativeModules.NoteBle` to background-thread JavaScript. Use the user-facing Connect action to request Bluetooth access. Supply the recorder's authorized app key and authentication key at runtime.

```ts
import { createLynxNoteTransport } from "@hyperlapse122/genspark-note-lynx";

const transport = createLynxNoteTransport(NativeModules.NoteBle);
const session = transport.createSession({ appKey, authKeyHex });
const scan = new AbortController();

await transport.scan((advertisement) => {
  showRecorderInPicker(advertisement, async () => {
    scan.abort();
    await session.connect(advertisement);
  });
}, scan.signal);
```

Subscribe with `session.onEvent` to receive live Opus packets. Use `start`, `pause`, `resume`, and `stop` to control recording. `session.storage()` lists saved files. `session.download()` streams the bytes through `onPacket` with cancellation and byte-offset resumption. The application chooses a storage destination and manages playback or container conversion. Disconnect when leaving the recorder screen. This bridge supports foreground BLE and does not include native Wi-Fi handoff.

The [native example](../../apps/example-lynx) runs in a custom host on Android and iOS. It can use a physical recorder or a deterministic mock. Simulators can exercise the mock, including host authentication primitives and file saving. Use a phone and recorder to verify BLE radio behavior.

The native bridge includes Apache-2.0 code adapted from Plaud. See `NOTICE` and `LICENSE-APACHE`.
