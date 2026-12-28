# SecondBrain Note emulator

Test code that talks to a Genspark SecondBrain Note without a recorder, a Bluetooth adapter or device credentials. The emulator models SKU 602 with protocol 24 at its GATT boundary. It needs Node.js 24 and access to [GitHub Packages](../../README.md#install).

The emulator follows the protocol as this SDK records it. It runs no vendor firmware, so a passing test does not replace a check on a physical recorder.

## Test a session in one process

```sh
npm install -D @hyperlapse122/genspark-note-emulator @hyperlapse122/genspark-note-node @hyperlapse122/genspark-note-protocol
```

Save this as `note.mjs` and run `node note.mjs`.

```js
import { createNoteSession } from "@hyperlapse122/genspark-note-node";
import { withEmulator } from "@hyperlapse122/genspark-note-emulator";
import { KEYS } from "@hyperlapse122/genspark-note-protocol/fake-note";

await withEmulator({ battery: 40 }, async (note) => {
  const session = createNoteSession(note.transport(), KEYS);
  session.onEvent((event) => console.log(event.kind));
  await session.connect(note.advertisement());
  await session.start(1);
  await session.stop();
  console.log((await session.storage()).files);
  await session.disconnect();
});
```

`KEYS` are public test keys. Pass `keys` to accept others. `withEmulator` closes the Note when the callback ends. With `new NoteEmulator(options)`, call `close()` yourself.

Act as the person holding the recorder with these methods.

| Method | Effect |
| --- | --- |
| `press("start")`, `"pause"`, `"resume"`, `"stop"` | Presses the record button |
| `dropLink()` | Loses the Bluetooth link while a recording goes on |
| `setBattery(percent)` | Changes the level that the next read returns |
| `snapshot()`, `recording(name)` | Reads the state and the bytes of a stored file |
| `onEvent(listener)` | Reports commands, button presses, recordings and links |

Set `faults.ignoredRecordCommands` or `faults.damagedFilePackets` to a count to test how your code recovers. The microphone hears a 440 Hz tone. Supply `audio` as raw 40-byte Opus packets to replace it.

## Download over Wi-Fi

The emulated access point is a TCP server on `127.0.0.1`. Your computer stays on its network. Pass `emulatorNetwork` in place of a real Wi-Fi driver.

```js
import { openTcp } from "@hyperlapse122/genspark-note-node";
import { emulatorNetwork } from "@hyperlapse122/genspark-note-emulator";

await session.downloadFast(name, { network: emulatorNetwork, openTcp, onPacket });
```

## Connect from another process

Start the emulator from an installed package with `npx note-emulator`, or from this repository with `pnpm --filter genspark-note-emulator... build` and `pnpm --filter genspark-note-emulator start`. It prints one JSON line.

```json
{"url":"ws://127.0.0.1:47821/","controlUrl":"http://127.0.0.1:47821/","token":"...","address":"02:00:00:00:00:01","keys":"test"}
```

Give `url` and `token` to the client. It has no Node.js dependencies, so it also runs in a browser.

```js
import { createBridgeTransport } from "@hyperlapse122/genspark-note-emulator/client";

const transport = createBridgeTransport({ url, token });
```

Use the transport with `createNoteSession` as you would a Bluetooth one, and call `transport.close()` at the end. To serve a Note from your own test process, call `startNoteBridge(note)` from the `/bridge` export.

Control the recorder over HTTP with the same token.

```sh
curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:47821/status
curl -H "Authorization: Bearer $TOKEN" "http://127.0.0.1:47821/events?since=0"
curl -H "Authorization: Bearer $TOKEN" -d '{"press":"start"}' http://127.0.0.1:47821/control
```

`/control` accepts `press`, `battery` or `"dropLink":true`. The bridge listens on loopback only. Set `NOTE_APP_KEY` and `NOTE_AUTH_AES_KEY_HEX` to make the emulator accept your own credentials. It never prints them. Run `npx note-emulator --help` for the other options.

## Limits

- The Expo module opens Bluetooth in native code and cannot connect to the emulator. Neither can the browser's Bluetooth chooser.
- Radio range, throughput and timing are not modeled. Notifications arrive as soon as they are sent.
- These parts are assumptions, because the SDK holds no measurement of them. The Note acts alone when an app does not repeat a button press within one second. It stops recording when storage is full. A factory reset also removes the account binding. File names and packet sizes are placeholders.
