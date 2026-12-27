// A scripted Note behind a fake transport, and a clock that waits for Web Crypto.
import { vi } from "vitest";
import type {
  Advertisement,
  LinkClosed,
  NoteEvent,
  NoteTransport,
  Unfinished,
} from "@hyperlapse122/genspark-note-protocol/contract";
import { createNoteSession } from "./session.js";

import { KEYS, NOTE, ScriptedNote } from "@hyperlapse122/genspark-note-protocol/fake-note";

export { KEYS, NOTE };

/** Retains Buffer frames for existing Node test fixtures. */
export class FakeNote extends ScriptedNote<Buffer> {
  constructor() {
    super((bytes) => Buffer.from(bytes));
  }
}

const encrypting = new Set<Promise<unknown>>();

/** The handshake waits for Web Crypto, which runs off the fake clock, so the clock waits for it. */
export function trackWebCrypto() {
  for (const name of ["importKey", "encrypt"] as const) {
    const real = crypto.subtle[name].bind(crypto.subtle) as (...args: unknown[]) => Promise<never>;
    vi.spyOn(crypto.subtle, name).mockImplementation((...args: unknown[]) => {
      const call = real(...args);
      encrypting.add(call);
      return call.finally(() => encrypting.delete(call));
    });
  }
}

export async function pass(ms: number) {
  for (let elapsed = 0; elapsed < ms; elapsed += 50) {
    while (encrypting.size) await Promise.all(encrypting);
    await vi.advanceTimersByTimeAsync(50);
  }
}

export function harness(script: (note: FakeNote, attempt: number) => void = () => {}) {
  const notes: FakeNote[] = [];
  const connect = vi.fn(async () => {
    const note = new FakeNote();
    script(note, notes.length);
    notes.push(note);
    return note.link();
  });
  const transport: NoteTransport = { adapter: () => "on", scan: async () => {}, connect };
  const session = createNoteSession(transport, KEYS);
  let unfinished: Unfinished | null = null;
  const connectTo = (left: Unfinished | null = null) =>
    session.connect(NOTE, { unfinished: left, onUnfinished: (next) => (unfinished = next) });
  const events: NoteEvent[] = [];
  /** Each command as `what:prompt`. */
  const heard: string[] = [];
  let packets = 0;
  session.onEvent((event) => {
    if (event.kind === "packets") packets += event.packets.length;
    else if (event.kind === "heard") heard.push(`${event.what}:${event.prompt}`);
    else events.push(event);
  });
  return {
    session,
    connect,
    connectTo,
    unfinished: () => unfinished,
    events,
    heard,
    kinds: () => events.map((e) => e.kind),
    packets: () => packets,
    note: () => notes.at(-1) as FakeNote,
    notes,
  };
}

export async function ready(script?: (note: FakeNote, attempt: number) => void) {
  const h = harness(script);
  const connected = h.connectTo();
  await pass(500);
  await connected;
  return h;
}

export async function recording(script?: (note: FakeNote, attempt: number) => void) {
  const h = await ready(script);
  const started = h.session.start(2);
  await pass(500);
  await started;
  return h;
}

/** The Note sends audio every second for `ms`. */
export async function streaming(h: ReturnType<typeof harness>, ms: number) {
  for (let elapsed = 0; elapsed < ms; elapsed += 1000) {
    h.note().audio();
    await pass(1000);
  }
}

export const records = (note: FakeNote) => note.sent.filter((s) => s.startsWith("record"));
