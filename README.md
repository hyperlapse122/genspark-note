# Genspark SecondBrain Note

An unofficial SDK for the Genspark SecondBrain Note recorder. Discover a recorder over Bluetooth LE, control recording, receive Opus packets, and import saved files over Bluetooth or Wi-Fi. The SDK has separate packages for Node.js, Expo, Web Bluetooth, and the shared protocol, and an emulator for tests without a recorder. It does not include vendor credentials or a cloud service.

## Install

Use Node.js 24. Configure your npm user account for GitHub Packages. When npm asks for a password, enter a GitHub personal access token (classic) with `read:packages` and access to the packages. Keep the token out of your project.

```sh
npm config set @hyperlapse122:registry https://npm.pkg.github.com --location=user
npm login --scope=@hyperlapse122 --registry=https://npm.pkg.github.com --auth-type=legacy
```

Existing applications can keep using `@hyperlapse122/genspark-note` and its `/node`, `/device`, `/sync`, `/fake-note` and `/fake-wifi` entry points.

## Node.js

```sh
npm install @hyperlapse122/genspark-note-node
```

Install the desktop transport dependencies in your application. Linux uses BlueZ and NetworkManager, Windows uses WinRT and WLAN, and macOS uses CoreBluetooth and system networking tools. Allow Bluetooth access and enable the adapter before scanning.

```sh
npm install @stoprocent/noble@2.8.0 dbus-next@0.10.2 koffi@3.5.1 --ignore-scripts
```

The Linux D-Bus dependency includes an optional native socket module with outdated build dependencies. This SDK does not use file descriptor passing. Omit that optional module where your package manager supports it. Check your own lockfile with `npm audit`. The [development overrides](pnpm-workspace.yaml) in this repository do not propagate to consumers.

Save this example as `scan.mjs` and run `node scan.mjs`. Scanning does not require device credentials.

```js
import { createNoteTransport } from "@hyperlapse122/genspark-note-node";

const transport = await createNoteTransport();
const stop = AbortSignal.timeout(10_000);
await transport.scan(({ sku, rssi }) => console.log(sku, rssi), stop);
```

For an authorized device, retain the selected advertisement from the scan callback. After scanning stops, pass it to this function.

```js
import { createNoteSession } from "@hyperlapse122/genspark-note-node";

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

Subscribe with `session.onEvent` before starting a recording. Call the returned function to unsubscribe. Read the [integration notes](docs/PROTOCOL.md) and the [session contract](packages/protocol/src/contract.ts) for event payloads, download callbacks and cancellation. Fast downloads temporarily switch Wi-Fi networks. Handle network restoration failures in your application.

**Data loss warning.** `deleteStored` deletes a recording and `formatStorage` erases device storage. Back up recordings and require explicit confirmation before either operation. Treat audio, file names, addresses and Wi-Fi credentials as private.

## Expo

```sh
npm install @hyperlapse122/genspark-note
```

Use an Expo 58 development build with React Native. Expo Go cannot load this native module. The included podspecs target iOS 27.0. Set the app deployment target accordingly. Configure Bluetooth usage descriptions and any microphone, local network and Wi-Fi permissions needed by your features. Review the [Android manifest](packages/react-native/android/src/main/AndroidManifest.xml) before building.

Provide an authorized 16-character ASCII `NOTE_APP_KEY` and 32-hex-digit `NOTE_AUTH_AES_KEY_HEX` in the build environment before pod installation and Android compilation. Rebuild when they change. Native builds embed both values. Anyone with the app binary may recover them. Never commit generated Swift files or share credentialed build output.

```ts
import { deviceNote } from "@hyperlapse122/genspark-note";

await deviceNote.setOwner("local-user");
await deviceNote.requestPermissions();
await deviceNote.startScan();
// Stop scanning when the user leaves the device picker.
await deviceNote.stopScan();
```

Install `@hyperlapse122/genspark-note-protocol` to use the shared [device types](packages/protocol/src/device.ts) from its `/device` export and [file identifiers](packages/protocol/src/sync.ts) from its `/sync` export without importing the Expo bridge. The Node.js package exports `/fake-note` and `/fake-wifi` for simulated transfers in tests. Install Vitest 4 to use the fake recorder.

## Web Bluetooth

Install `@hyperlapse122/genspark-note-web` for [supported browsers](packages/web/README.md). It uses the shared Note session for recording controls, live Opus packets and Bluetooth file downloads. Real connections require authorized Note credentials. The browser chooser also needs the recorder's manufacturer data from a BLE scan or device inventory.

Build the example with `pnpm --filter example-web... build` and start `pnpm --filter example-web dev`. It has a mock recorder.

## Emulator

Install `@hyperlapse122/genspark-note-emulator` to [run your session code without a recorder](apps/emulator/README.md). It checks the encrypted app key, records, keeps files, and sends them over Bluetooth frames or TCP as the recorder does. Use it in the same process, or start `note-emulator` and connect over a local WebSocket.

## Development

| Directory | Package | Contents |
| --- | --- | --- |
| `packages/react-native` | `@hyperlapse122/genspark-note` | Expo module and iOS and Android sources |
| `packages/node` | `@hyperlapse122/genspark-note-node` | Node.js session, transports, and test fakes |
| `packages/protocol` | `@hyperlapse122/genspark-note-protocol` | Shared types, wire codec, session, and portable fake |
| `packages/web` | `@hyperlapse122/genspark-note-web` | Browser chooser and Web Bluetooth transport |
| `apps/emulator` | `@hyperlapse122/genspark-note-emulator` | Protocol emulator, local GATT bridge, and command line |

Use Node.js 24 and pnpm 12.31.0. With mise, run `mise trust` and `mise install` to install both and the dependencies. If the dependency installation fails, mise prints only a warning. [t3.json](t3.json) makes T3 Code run this setup when it creates a worktree.

Run these commands from the repository root.

```sh
pnpm install --frozen-lockfile
pnpm run build
pnpm run typecheck
pnpm run lint
pnpm run test
pnpm run check:pack
```

On Linux, run `bash scripts/check-audio.sh` with Swift, jq and GNU coreutils to compare the muxer output with reference digests. The full Apple suite runs separately on main and pull requests. On macOS run `swift test --package-path packages/react-native/ios/NoteKit`. FFmpeg enables additional decoder checks. The test audio consists of 64 seconds of synthetic pink noise encoded with libopus. The Android tests run in a host Expo Gradle project. Simulators and fake transports cannot verify radio behavior on a physical recorder.

Run `pnpm --filter example-core start` to decode a sample advertisement. The headless Expo example logs the native recorder state on launch. Build and install it with `pnpm --filter example-react-native exec expo run:ios` or `pnpm --filter example-react-native exec expo run:android`. The screen stays blank. Read the result in the Metro console. On subsequent runs, start Metro with `pnpm --filter example-react-native start`.

`pnpm install` also links the Expo agent skills into `.agents/skills` for Codex and `.claude/skills` for Claude Code. A `skills.dirs` list in your global pnpm configuration replaces these directories. [package.json](package.json) pins the skill repository to a full commit SHA, and `permissions` in [pnpm-workspace.yaml](pnpm-workspace.yaml) lists the skills to link. To change either, edit the file, run `pnpm install`, and commit the result with `pnpm-lock.yaml`. See [Agent Skills](https://pnpm.io/agent-skills) in the pnpm documentation.

Run `pnpm changeset` to describe a release and `pnpm changeset version` to advance all five packages together. Maintainers publish by pushing a tag matching the workspace package versions, from a tested main commit. GitHub Actions publishes the checked archives to GitHub Packages. The independent mirror workflow only fast-forwards main.

MIT licensed. This project is independent of Genspark.
