// A scripted Note behind a fake transport, and a clock that waits for Web Crypto.
import { crc32 } from "node:zlib";
import { vi } from "vitest";
import type {
  Advertisement,
  LinkClosed,
  NoteEvent,
  NoteTransport,
  Unfinished,
} from "@hyperlapse122/genspark-note-protocol/contract";
import { createNoteSession } from "./session.js";

export const KEYS = { appKey: "0123456789abcdef", authKeyHex: "000102030405060708090a0b0c0d0e0f" };
export const NOTE = {
  handle: "02:00:00:00:00:01",
  address: "02:00:00:00:00:01",
  sku: "602",
  protocol: 24,
  abilities: 0xd2460000,
  rssi: -60,
} as Advertisement;

const FRAME = 40;
const ascii = (text: string) => new TextEncoder().encode(text);

/** One link to a scripted Note that answers as the real one was measured to. */
export class FakeNote {
  /** Command frames as sent, those that carry values in full and the others by name. */
  sent: string[] = [];
  raw: Buffer[] = [];
  closedBy: LinkClosed | null = null;
  approve = true;
  answers = true;
  /** How many record commands are dropped in silence before the Note listens. */
  deaf = 0;
  /** Whether a start or resume produces audio. */
  speaks = true;
  /** Still recording, so audio flows before the handshake is through. */
  streaming = false;
  maxWrite = 514;
  /** The name the Note gives the file it records into. */
  file: string | null = "take.raw";
  /** Says it is recording before the handshake is through. */
  announces = false;
  /** What the Note has stored, by name. */
  stored = new Map<string, Uint8Array>();
  capacity: { freeKB: number; totalKB: number } | null = { freeKB: 1024, totalKB: 2048 };
  /** When it opened and closed them, in epoch seconds. */
  times = new Map<string, { start: number; end: number }>();
  /** Bytes in one packet of a download, and in one notification of a packet. */
  packetBytes = 100;
  notifyBytes = 40;
  /** How many file packets arrive damaged. */
  damaged = 0;
  /** Whether it answers a request for a file packet at all. */
  sendsFiles = true;
  /** Sends the previous packet once more before the one asked for. */
  repeats = false;
  /** The answer to switching Wi-Fi on, or null to give none. */
  wifiReply: string | null = null;
  /** Whether it drops the link once it is an access point, as the real one did. */
  wifiDrops = true;
  #listener: (data: Uint8Array) => void = () => {};
  #close!: (reason: LinkClosed) => void;
  closed = new Promise<LinkClosed>((resolve) => {
    this.#close = (reason) => {
      this.closedBy ??= reason;
      resolve(reason);
    };
  });

  link = () => ({
    maxWrite: this.maxWrite,
    write: async (frame: Uint8Array) => this.#receive(Buffer.from(frame)),
    onNotify: (listener: (data: Uint8Array) => void) => {
      this.#listener = listener;
    },
    readInfo: async () => "r,l,r,c,AUTH,LABEL-1,w",
    readBattery: async () => 87,
    closed: this.closed,
    close: async () => this.#close("local"),
  });

  say(text: string) {
    this.#listener(ascii(text));
  }

  audio(packets = 1) {
    for (let i = 0; i < packets; i++) {
      const header = ascii(`*DEV#stream#${FRAME}#${FRAME}#`);
      this.#listener(Uint8Array.from([...header, ...new Uint8Array(FRAME).fill(i)]));
    }
  }

  drop(reason: LinkClosed = "timeout") {
    this.#close(reason);
  }

  #receive(frame: Buffer) {
    this.raw.push(frame);
    const [, name = "", action = "", ...rest] = frame.toString("latin1").split("#");
    const full = ["record", "opusfile", "listreq", "wifi"].includes(name);
    this.sent.push(full ? [name, action, ...rest].join("#").slice(0, -1) : name);
    if (name === "appkey" && this.streaming) queueMicrotask(() => this.audio(2));
    if (name === "appkey" && this.announces) {
      this.#reply(`*DEV#record#1#0#1084752896#0#900#7#${this.file}#`);
    }
    if (name === "appkey" && this.answers) this.#reply(`*DEV#appkey#${this.approve ? 0 : 1}#`);
    if (name === "wifi" && action === "1" && this.wifiReply) {
      this.#reply(this.wifiReply);
      if (this.wifiDrops) queueMicrotask(() => this.drop("timeout"));
    }
    if (name === "mem") {
      this.#reply("*DEV#mem#0#0#");
      if (this.capacity) this.#reply(`*DEV#mem#${this.capacity.freeKB}#${this.capacity.totalKB}#`);
    }
    if (name === "delfile" && [...this.stored.keys()][Number(action)] === rest[0] && rest[0]) {
      this.stored.delete(rest[0]);
      this.#reply(`*DEV#delfile#0#${action}#${rest[0]}#`);
    }
    if (name === "getlist") this.#announceList();
    if (name === "listreq") this.#sendListPacket(Number(rest[0]));
    if (name === "opusfile") this.#sendFilePacket(Number(rest[0]), Number(rest[1]));
    if (name !== "record" || this.deaf-- > 0) return;
    const named = action !== "0" && this.file ? `7#${this.file}#` : "";
    this.#reply(`*DEV#record#${action}#0#1084752896#1#0#${named}`);
    if (this.speaks && (action === "1" || action === "3")) queueMicrotask(() => this.audio());
  }

  /** The list as the real firmware writes it: `crc` as text, and a wrong `frame_size`. */
  #list() {
    const entries = [...this.stored].map(([name, bytes], sn) => ({
      sn,
      name,
      size: bytes.length,
      crc: String(crc32(bytes)),
      start_time: this.times.get(name)?.start ?? 1000 + sn,
      end_time: this.times.get(name)?.end ?? 2000 + sn,
      frame_size: 80,
    }));
    return ascii(JSON.stringify(entries));
  }

  #announceList() {
    const list = this.#list();
    this.#reply("*DEV#getlist#0#");
    this.#reply(`*DEV#flist#${list.length}#${Math.ceil(list.length / this.packetBytes)}#`);
  }

  #sendListPacket(packet: number) {
    if (packet === 0) return;
    const at = (packet - 1) * this.packetBytes;
    const body = this.#list().subarray(at, at + this.packetBytes);
    const header = ascii(`*DEV#listreq#${packet}#${body.length}#${crc32(body)}#`);
    queueMicrotask(() => this.#listener(Uint8Array.from([...header, ...body])));
  }

  #sendFilePacket(sn: number, packet: number) {
    if (this.repeats && packet > 1) this.#sendPacketOf(sn, packet - 1);
    this.#sendPacketOf(sn, packet);
  }

  #sendPacketOf(sn: number, packet: number) {
    const file = [...this.stored.values()][sn];
    if (packet === 0 || !file || !this.sendsFiles) return;
    const at = (packet - 1) * this.packetBytes;
    const body = file.slice(at, at + this.packetBytes);
    const total = Math.ceil(file.length / this.packetBytes);
    const header = ascii(`*DEV#opusfile#${sn}#${total}#${packet}#${body.length}#${crc32(body)}#`);
    if (this.damaged-- > 0) body[0] = (body[0] as number) ^ 0xff;
    queueMicrotask(() => {
      this.#listener(Uint8Array.from([...header, ...body.subarray(0, this.notifyBytes)]));
      for (let i = this.notifyBytes; i < body.length; i += this.notifyBytes) {
        this.#listener(body.slice(i, i + this.notifyBytes));
      }
    });
  }

  /** A peripheral's answer arrives after the write returned, never inside it. */
  #reply(text: string) {
    queueMicrotask(() => this.say(text));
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
