# SecondBrain Note for Web Bluetooth

Install `@hyperlapse122/genspark-note-web` from GitHub Packages. Use a browser and operating system that support Web Bluetooth over HTTPS or localhost. Use a physical recorder with an authorized app key and authentication key.

```ts
import { createNoteSession, createWebNoteTransport } from "@hyperlapse122/genspark-note-web";

const transport = createWebNoteTransport();
const session = createNoteSession(transport, { appKey, authKeyHex });

chooseButton.addEventListener("click", async () => {
  const target = await transport.selectDevice(manufacturerData);
  await session.connect(target);
});

const unsubscribe = session.onEvent((event) => {
  if (event.kind === "packets") consumeOpusPackets(event.packets);
});
```

Pass the selected recorder's complete manufacturer data as a `Uint8Array`, including the two company ID bytes. The browser chooser exposes a browser-local ID and name. The Note protocol uses the SKU and capability bits from its advertisement. Export the bytes in a native BLE scanner or supply them from your application's device inventory. Repeat the chooser when the page reloads. `scan` replays selections already made on this transport, with RSSI set to zero because the browser chooser returns no signal measurement. `adapter` reports whether the API is present.

Use `start`, `pause`, `resume` and `stop` for recording controls. `storage` lists the recorder's files and `download` delivers stored bytes incrementally over BLE. Save or mux those bytes in your application. Call `unsubscribe()` and `session.disconnect()` when the recorder is no longer needed.

The browser negotiates the ATT MTU. A recorder needs to accept at least a 45-byte write. BLE access ends when the page closes, and tab suspension can interrupt a session. Browser Wi-Fi handoff, native audio playback, and background recording capture are outside this package.

From the SDK repository, build with `pnpm --filter example-web... build`, then start `pnpm --filter example-web dev`. Use **Connect mock recorder** for a credentials-free walkthrough. The example counts live packets and saves raw recordings up to 16 MiB.
