# Genspark SecondBrain Note

An unofficial SDK for the Genspark SecondBrain Note recorder. Discover a recorder over Bluetooth LE, control recording, receive Opus packets, and import saved files over Bluetooth or Wi-Fi. The SDK has separate entry points for Node.js and Expo. It does not include vendor credentials or a cloud service.

## Install

Use Node.js 24. Configure your npm user account for GitHub Packages. When npm asks for a password, enter a GitHub personal access token (classic) with `read:packages` and access to this package. Keep the token out of your project.

```sh
npm config set @hyperlapse122:registry https://npm.pkg.github.com --location=user
npm login --scope=@hyperlapse122 --registry=https://npm.pkg.github.com --auth-type=legacy
npm install @hyperlapse122/genspark-note
```

## Node.js

Install the desktop transport dependencies in your application. Use npm with its default hoisted layout. With strict dependency isolation, declare these modules as package extensions for the SDK. Linux uses BlueZ and NetworkManager, Windows uses WinRT and WLAN, and macOS uses CoreBluetooth and system networking tools. Allow Bluetooth access and enable the adapter before scanning.

```sh
npm install @stoprocent/noble@2.8.0 dbus-next@0.10.2 koffi@3.5.1 --ignore-scripts
```

The Linux D-Bus dependency includes an optional native socket module with outdated build dependencies. This SDK does not use file descriptor passing. Omit that optional module where your package manager supports it. Check your own lockfile with `npm audit`. The [development overrides](package.json) in this repository do not propagate to consumers.

Save this example as `scan.mjs` and run `node scan.mjs`. Scanning does not require device credentials.

```js
import { createNoteTransport } from "@hyperlapse122/genspark-note/node";

const transport = await createNoteTransport();
const stop = AbortSignal.timeout(10_000);
await transport.scan(({ sku, rssi }) => console.log(sku, rssi), stop);
```

For an authorized device, retain the selected advertisement from the scan callback. After scanning stops, pass it to this function.

```js
import { createNoteSession } from "@hyperlapse122/genspark-note/node";

async function listFiles(transport, advertisement) {
  const { NOTE_APP_KEY: appKey, NOTE_AUTH_AES_KEY_HEX: authKeyHex } = process.env;
  if (!appKey || !authKeyHex) throw new Error("Missing Note credentials");
  const session = createNoteSession(transport, { appKey, authKeyHex });
  try {
    await session.connect(advertisement);
    return (await session.storage()).files;
  } finally {
    await session.disconnect();
  }
}
```

Subscribe with `session.onEvent` before starting a recording. Call the returned function to unsubscribe. Read the [integration notes](PROTOCOL.md) and the [session contract](src/node/contract.ts) for event payloads, download callbacks and cancellation. Fast downloads temporarily switch Wi-Fi networks. Handle network restoration failures in your application.

**Data loss warning.** `deleteStored` deletes a recording and `formatStorage` erases device storage. Back up recordings and require explicit confirmation before either operation. Treat audio, file names, addresses and Wi-Fi credentials as private.

## Expo

Use an Expo 58 development build with React Native. Expo Go cannot load this native module. The included podspecs target iOS 27.0. Set the app deployment target accordingly. Configure Bluetooth usage descriptions and any microphone, local network and Wi-Fi permissions needed by your features. Review the [Android manifest](android/src/main/AndroidManifest.xml) before building.

Provide an authorized 16-character ASCII `NOTE_APP_KEY` and 32-hex-digit `NOTE_AUTH_AES_KEY_HEX` in the build environment before pod installation and Android compilation. Rebuild when they change. Native builds embed both values. Anyone with the app binary may recover them. Never commit generated Swift files or share credentialed build output.

```ts
import { deviceNote } from "@hyperlapse122/genspark-note";

await deviceNote.setOwner("local-user");
await deviceNote.requestPermissions();
await deviceNote.startScan();
// Stop scanning when the user leaves the device picker.
await deviceNote.stopScan();
```

Use [device types](src/device.ts) from `/device` and [file identifiers](src/sync.ts) from `/sync` without importing the Expo bridge. The `/fake-note` and `/fake-wifi` exports support simulated transfers in tests. Install Vitest 4 to use the fake recorder.

## Development

```sh
npm ci --ignore-scripts
npm run typecheck
npm test
npm run build
node scripts/check-pack.mjs
```

On Linux, run `bash scripts/check-audio.sh` with Swift, jq and GNU coreutils to compare the muxer output with reference digests. The full Apple suite runs separately on main and pull requests. On macOS run `swift test --package-path ios/NoteKit`. FFmpeg enables additional decoder checks. The test audio consists of 64 seconds of synthetic pink noise encoded with libopus. The Android tests run in a host Expo Gradle project. Simulators and fake transports cannot verify radio behavior on a physical recorder.

Maintainers publish by pushing a tag matching the package version, such as `v0.1.3`, from a tested main commit. GitHub Actions publishes the checked archive to GitHub Packages. The independent mirror workflow only fast-forwards main.

MIT licensed. This project is independent of Genspark.
