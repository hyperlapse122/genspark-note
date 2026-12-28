#!/usr/bin/env node
import { readFile, stat } from "node:fs/promises";
import { basename } from "node:path";
import { parseArgs } from "node:util";
import { startNoteBridge } from "./bridge.js";
import { NoteEmulator, type StoredRecording } from "./note.js";

const HELP = `Usage: note-emulator [options]

Emulates a Genspark SecondBrain Note and serves it on 127.0.0.1.

  --port <number>   Port to listen on (default 47821, 0 for any free port)
  --token <text>    Access token of at least 16 characters (default random)
  --file <path>     Recording to store on the Note, raw 40-byte Opus packets (repeatable)
  --audio <path>    What the microphone hears, repeated, in the same format
  --battery <1-100> Battery level (default 87)
  --unbound         Start without an account binding
  --help            Show this help

NOTE_APP_KEY and NOTE_AUTH_AES_KEY_HEX set the credentials the Note accepts.
Without them it accepts the public test keys.
`;

async function main() {
  const { values } = parseArgs({
    options: {
      port: { type: "string", default: "47821" },
      token: { type: "string" },
      file: { type: "string", multiple: true, default: [] },
      audio: { type: "string" },
      battery: { type: "string", default: "87" },
      unbound: { type: "boolean", default: false },
      help: { type: "boolean", default: false },
    },
  });
  if (values.help) return void process.stdout.write(HELP);

  const { NOTE_APP_KEY: appKey, NOTE_AUTH_AES_KEY_HEX: authKeyHex } = process.env;
  if (Boolean(appKey) !== Boolean(authKeyHex)) {
    throw new Error("Set both NOTE_APP_KEY and NOTE_AUTH_AES_KEY_HEX, or neither.");
  }
  const recordings = await Promise.all(
    values.file.map(async (path): Promise<StoredRecording> => {
      const [bytes, { mtimeMs }] = await Promise.all([readFile(path), stat(path)]);
      const end = Math.floor(mtimeMs / 1000);
      return { name: basename(path), bytes, start: end - Math.ceil(bytes.length / 2000), end };
    }),
  );
  const note = new NoteEmulator({
    ...(appKey && authKeyHex ? { keys: { appKey, authKeyHex } } : {}),
    ...(values.audio ? { audio: await readFile(values.audio) } : {}),
    battery: Number(values.battery),
    bound: !values.unbound,
    recordings,
  });
  const bridge = await startNoteBridge(note, {
    port: Number(values.port),
    ...(values.token ? { token: values.token } : {}),
  });
  const { url, controlUrl, token } = bridge;
  const keys = appKey ? "environment" : "test";
  process.stdout.write(`${JSON.stringify({ url, controlUrl, token, address: note.address, keys })}\n`);

  const stop = () => {
    note.close();
    void bridge.close();
  };
  process.once("SIGINT", stop);
  process.once("SIGTERM", stop);
}

main().catch((error: unknown) => {
  process.stderr.write(`${error instanceof Error ? error.message : String(error)}\n`);
  process.exitCode = 1;
});
