import { createDecipheriv, timingSafeEqual } from "node:crypto";
import type {
  Advertisement,
  LinkClosed,
  NoteAddress,
  NoteKeys,
  NoteLink,
  NoteTransport,
} from "@hyperlapse122/genspark-note-protocol/contract";
import { KEYS } from "@hyperlapse122/genspark-note-protocol/fake-note";
import {
  assertKeys,
  NoteError,
  parseAdvertisement,
  RECORD,
} from "@hyperlapse122/genspark-note-protocol/protocol";
import { crc32, storedPackets } from "@hyperlapse122/genspark-note-protocol/storage";
import { type AccessPoint, openAccessPoint } from "./access-point.js";
import { TONE } from "./tone.js";

export const NOTE_NAME = "SecondBrain Note";
const SKU = "602";
const PROTOCOL = 24;
const ABILITIES = 0xd2460000;
const RSSI = -60;
/** 16 kHz, one channel, 20 ms, 16 kbit/s, as the measured recorder packs it. */
const FORMAT = 1084752896;
const FRAME_BYTES = 40;
const FRAME_MS = 20;
/** The measured recorder sends two packets at a time. */
const BURST_FRAMES = 2;
const ADVERTISE_MS = 500;
const APPROVAL_MS = 20_000;
/** How long a button press waits for the app to repeat it before the Note acts alone. */
const ECHO_MS = 1000;
const SSID = "Note-Emulator";
const PASSWORD = "note-emulator";

const ascii = (text: string) => new TextEncoder().encode(text);
const latin1 = (bytes: Uint8Array) => String.fromCharCode(...bytes);

export type ButtonAction = keyof typeof RECORD;
const ACTIONS: ButtonAction[] = ["stop", "start", "pause", "resume"];

/** A finished recording. `start` and `end` are Unix seconds on the Note's clock. */
export type StoredRecording = { name: string; bytes: Uint8Array; start: number; end: number };

export type EmulatorOptions = {
  /** The credentials the Note accepts. Defaults to the test keys from the protocol package. */
  keys?: NoteKeys;
  address?: string;
  /** Whether the Note is bound to an account. Defaults to true. */
  bound?: boolean;
  battery?: number;
  /** The ATT MTU of a connection, from 100 to 517. The Wi-Fi reply has to fit one notification. */
  mtu?: number;
  capacityKB?: number;
  recordings?: StoredRecording[];
  /** What the microphone hears, repeated: 20 ms mono Opus packets of 40 bytes. Defaults to a 440 Hz tone. */
  audio?: Uint8Array;
  blePacketBytes?: number;
  wifiPacketBytes?: number;
  /** Whether the Note leaves Bluetooth once its access point is on. Defaults to true. */
  wifiDropsLink?: boolean;
};

export type EmulatorEvent = { seq: number; at: number } & (
  | { kind: "connected" }
  | { kind: "authenticated"; approved: boolean }
  /** Binary arguments, such as the encrypted app key, are left out. */
  | { kind: "command"; command: string; handled: boolean }
  | { kind: "button"; action: ButtonAction }
  | { kind: "record"; action: ButtonAction; file: string }
  | { kind: "wifi"; on: boolean }
  | { kind: "disconnected"; reason: LinkClosed }
);

type DistributiveOmit<T, K extends PropertyKey> = T extends unknown ? Omit<T, K> : never;
type EventBody = DistributiveOmit<EmulatorEvent, "seq" | "at">;

export type EmulatorSnapshot = {
  address: string;
  bound: boolean;
  battery: number;
  link: "none" | "unapproved" | "approved";
  recording: { file: string; paused: boolean; durationMs: number } | null;
  wifi: boolean;
  files: { name: string; size: number; crc: number; start: number; end: number }[];
};

type Take = {
  name: string;
  sn: number;
  start: number;
  chunks: Uint8Array[];
  frames: number;
  /** Set while audio is being taken in, and cleared by a pause. */
  running: { since: number; before: number; timer: ReturnType<typeof setInterval> } | null;
};

type Central = {
  approved: boolean;
  notify: ((data: Uint8Array) => void) | null;
  close(reason: LinkClosed): void;
};

/**
 * One SecondBrain Note, SKU 602 with protocol 24, at its GATT boundary. It is a model of the recorded protocol
 * and runs no vendor firmware.
 */
export class NoteEmulator {
  readonly address: string;
  /** Failures to inject. Each count goes down as the fault occurs. */
  readonly faults = { ignoredRecordCommands: 0, damagedFilePackets: 0 };

  readonly #keys: NoteKeys;
  readonly #maxWrite: number;
  readonly #capacityKB: number;
  readonly #audio: Uint8Array;
  readonly #bleBytes: number;
  readonly #wifiBytes: number;
  readonly #wifiDrops: boolean;
  readonly #listeners = new Set<(event: EmulatorEvent) => void>();
  readonly #closing = new AbortController();
  #seq = 0;
  #bound: boolean;
  #battery = 0;
  #clockOffset = 0;
  #stored: StoredRecording[];
  /** The inventory as last announced, which the serial numbers of later requests refer to. */
  #listed: { files: StoredRecording[]; bytes: Uint8Array } | null = null;
  #serial = 0;
  #take: Take | null = null;
  #central: Central | null = null;
  #pressed: { action: ButtonAction; timer: ReturnType<typeof setTimeout> } | null = null;
  #wifi: Promise<AccessPoint> | null = null;

  constructor(options: EmulatorOptions = {}) {
    const {
      keys = KEYS,
      address = "02:00:00:00:00:01",
      bound = true,
      battery = 87,
      mtu = 517,
      capacityKB = 64_000_000,
      recordings = [],
      audio = TONE,
      blePacketBytes = 1024,
      wifiPacketBytes = 8192,
      wifiDropsLink = true,
    } = options;
    assertKeys(keys);
    if (!/^([0-9a-f]{2}:){5}[0-9a-f]{2}$/i.test(address)) throw new Error("Invalid Note address.");
    if (!Number.isInteger(mtu) || mtu < 100 || mtu > 517) throw new Error("The MTU must be 100 to 517.");
    for (const size of [capacityKB, blePacketBytes, wifiPacketBytes]) {
      if (!Number.isSafeInteger(size) || size < 1) throw new Error("Sizes must be positive integers.");
    }
    storedPackets(audio, FRAME_BYTES);
    const names = new Set<string>();
    for (const { name, bytes, start, end } of recordings) {
      if (!/^[A-Za-z0-9_.-]{1,60}$/.test(name) || names.has(name)) {
        throw new Error("Recordings need unique names of up to 60 letters, digits, dots, dashes or underscores.");
      }
      if (!bytes.length || !Number.isSafeInteger(start) || !Number.isSafeInteger(end) || start <= 0 || end < start) {
        throw new Error(`Recording ${name} needs audio and valid times.`);
      }
      names.add(name);
    }
    this.#keys = keys;
    this.address = address.toUpperCase();
    this.#bound = bound;
    this.setBattery(battery);
    this.#maxWrite = mtu - 3;
    this.#capacityKB = capacityKB;
    this.#stored = recordings.map((file) => ({ ...file, bytes: file.bytes.slice() }));
    this.#audio = audio.slice();
    this.#bleBytes = blePacketBytes;
    this.#wifiBytes = wifiPacketBytes;
    this.#wifiDrops = wifiDropsLink;
  }

  // What a person holding the Note can do or see.

  /** Presses the record button. The Note reports the press, and acts once the app repeats it. */
  press(action: ButtonAction) {
    this.#assertOpen();
    if (!this.#can(action)) throw new Error(`The Note cannot ${action} now.`);
    this.#release();
    this.#emit({ kind: "button", action });
    if (!this.#central?.approved || !this.#central.notify) {
      this.#record(action);
      return;
    }
    const timer = setTimeout(() => {
      this.#pressed = null;
      if (this.#can(action)) this.#record(action);
    }, ECHO_MS);
    this.#pressed = { action, timer };
    this.#say(`*DEV#devrec#${RECORD[action]}#0#0#`);
  }

  setBattery(percent: number) {
    if (!Number.isInteger(percent) || percent < 1 || percent > 100) {
      throw new Error("The battery level must be 1 to 100.");
    }
    this.#battery = percent;
  }

  /** Loses the Bluetooth link, as when the recorder is carried out of range. A recording goes on. */
  dropLink(reason: LinkClosed = "timeout") {
    this.#central?.close(reason);
  }

  snapshot(): EmulatorSnapshot {
    const take = this.#take;
    return {
      address: this.address,
      bound: this.#bound,
      battery: this.#battery,
      link: this.#central ? (this.#central.approved ? "approved" : "unapproved") : "none",
      recording: take && {
        file: take.name,
        paused: !take.running,
        durationMs: take.frames * FRAME_MS,
      },
      wifi: this.#wifi !== null,
      files: this.#stored.map(({ name, bytes, start, end }) => ({
        name,
        size: bytes.length,
        crc: crc32(bytes),
        start,
        end,
      })),
    };
  }

  /** A copy of the bytes of a finished recording. */
  recording(name: string): Uint8Array | null {
    return this.#stored.find((file) => file.name === name)?.bytes.slice() ?? null;
  }

  onEvent(listener: (event: EmulatorEvent) => void): () => void {
    this.#listeners.add(listener);
    return () => void this.#listeners.delete(listener);
  }

  /** Switches the Note off and releases its timers and sockets. */
  close() {
    if (this.#closing.signal.aborted) return;
    this.#closing.abort();
    this.#release();
    this.#central?.close("peer");
    if (this.#take?.running) clearInterval(this.#take.running.timer);
    this.#take = null;
    this.#switchWifiOff();
  }

  // The radio.

  /** The bytes a scanner sees after AD type 0xFF. */
  manufacturerData(): Uint8Array {
    const data = new Uint8Array(25);
    data.set(ascii(SKU));
    data.set(this.address.split(":").map((byte) => Number.parseInt(byte, 16)), 3);
    data.set(ascii("GSPKHW"), 9);
    data[15] = this.#bound ? 0x40 : 0;
    new DataView(data.buffer).setUint32(16, ABILITIES);
    data[20] = PROTOCOL;
    data.set(ascii("A1NV"), 21);
    return data;
  }

  /** Advertises until `stop` aborts. A connected Note is not discoverable. */
  async advertise(found: (data: Uint8Array, rssi: number) => void, stop: AbortSignal): Promise<void> {
    const over = AbortSignal.any([stop, this.#closing.signal]);
    if (over.aborted) return;
    const tell = () => {
      if (!this.#central) found(this.manufacturerData(), RSSI);
    };
    await new Promise<void>((resolve) => {
      const timer = setInterval(tell, ADVERTISE_MS);
      over.addEventListener("abort", () => {
        clearInterval(timer);
        resolve();
      }, { once: true });
      tell();
    });
  }

  /** Opens the only connection the Note takes at a time. Frames are the raw GATT values. */
  connect(): NoteLink {
    this.#assertOpen();
    if (this.#central) throw new Error("The Note already has a connection.");
    let resolveClosed!: (reason: LinkClosed) => void;
    const closed = new Promise<LinkClosed>((resolve) => {
      resolveClosed = resolve;
    });
    const approval = setTimeout(() => central.close("peer"), APPROVAL_MS);
    const central: Central = {
      approved: false,
      notify: null,
      close: (reason) => {
        if (this.#central !== central) return;
        this.#central = null;
        clearTimeout(approval);
        resolveClosed(reason);
        this.#emit({ kind: "disconnected", reason });
      },
    };
    this.#central = central;
    this.#emit({ kind: "connected" });
    const assertLinked = () => {
      if (this.#central !== central) throw new Error("The link to the Note is closed.");
    };
    return {
      maxWrite: this.#maxWrite,
      write: async (frame) => {
        assertLinked();
        if (frame.length > this.#maxWrite) throw new Error("The write exceeds the MTU.");
        const copy = frame.slice();
        // The answer to a write without response comes after the write returned.
        setTimeout(() => {
          if (this.#central !== central) return;
          this.#receive(central, copy);
          if (central.approved) clearTimeout(approval);
        }, 0);
      },
      onNotify: (listener) => {
        central.notify = listener;
      },
      readInfo: async () => {
        assertLinked();
        const mac = this.address.replaceAll(":", "");
        return `0,${mac},${mac},${mac},EMULATOR,EMU-${mac.slice(-4)},${mac}`;
      },
      readBattery: async () => {
        assertLinked();
        return this.#battery;
      },
      closed,
      close: async () => central.close("local"),
    };
  }

  /** This Note for a session in the same process. */
  transport(): NoteTransport {
    return {
      adapter: () => "on",
      scan: (found, stop) =>
        this.advertise((data, rssi) => {
          const parsed = parseAdvertisement(data, NOTE_NAME);
          if (parsed) found({ ...parsed, handle: this.address, rssi });
        }, stop),
      connect: async (target, stop) => {
        stop.throwIfAborted();
        if (target.handle !== this.address) throw new Error("The Note is out of range.");
        const link = this.connect();
        const abort = () => void link.close();
        stop.addEventListener("abort", abort, { once: true });
        void link.closed.then(() => stop.removeEventListener("abort", abort));
        return link;
      },
    };
  }

  /** The advertisement as the SDK reads it, for a connection without a scan. */
  advertisement(): Advertisement {
    const parsed = parseAdvertisement(this.manufacturerData(), NOTE_NAME);
    if (!parsed) throw new NoteError("incompatible");
    return { ...parsed, address: parsed.address as NoteAddress, handle: this.address, rssi: RSSI };
  }

  #assertOpen() {
    if (this.#closing.signal.aborted) throw new Error("The emulator is closed.");
  }

  #emit(body: EventBody) {
    const event = { ...body, seq: ++this.#seq, at: Date.now() } as EmulatorEvent;
    for (const listener of this.#listeners) listener(event);
  }

  #send(message: Uint8Array) {
    const notify = this.#central?.notify;
    if (!notify) return;
    for (let at = 0; at < message.length; at += this.#maxWrite) {
      notify(message.slice(at, at + this.#maxWrite));
    }
  }

  #say(text: string) {
    this.#send(ascii(text));
  }

  #sayWith(header: string, body: Uint8Array) {
    const head = ascii(header);
    const message = new Uint8Array(head.length + body.length);
    message.set(head);
    message.set(body, head.length);
    this.#send(message);
  }

  #receive(central: Central, frame: Uint8Array) {
    const text = latin1(frame);
    const [, name = ""] = text.split("#");
    if (!text.startsWith("*APP#") || !text.endsWith("#")) {
      this.#emit({ kind: "command", command: "malformed", handled: false });
      return;
    }
    const binary = name === "appkey" || name === "algkey";
    const args = binary ? [] : text.split("#").slice(2, -1);
    const handled =
      name === "appkey"
        ? this.#authenticate(central, frame)
        : name === "switch" || (central.approved && this.#command(name, args));
    this.#emit({ kind: "command", command: [name, ...args].join("#"), handled });
  }

  #authenticate(central: Central, frame: Uint8Array) {
    const packet = frame.subarray("*APP#appkey#".length, -1);
    let approved = false;
    if (packet.length === 32) {
      const key = Buffer.from(this.#keys.authKeyHex, "hex");
      const cipher = createDecipheriv("aes-128-cbc", key, packet.subarray(0, 16)).setAutoPadding(false);
      const plain = Buffer.concat([cipher.update(packet.subarray(16)), cipher.final()]);
      approved = timingSafeEqual(plain, Buffer.from(this.#keys.appKey, "latin1"));
    }
    central.approved = approved;
    this.#emit({ kind: "authenticated", approved });
    this.#say(`*DEV#appkey#${approved ? 0 : 1}#`);
    const take = this.#take;
    if (approved && take?.running) this.#sayRecord("start", take, 0);
    return true;
  }

  /** Whether the Note took the command. One it does not know or cannot follow gets no answer. */
  #command(name: string, args: string[]): boolean {
    const [first = "", second = "", third = ""] = args;
    switch (name) {
      case "algkey":
      case "ostype":
        return true;
      case "rtc":
        if (!/^\d+$/.test(first)) return false;
        this.#clockOffset = Number(first) * 1000 - Date.now();
        return true;
      case "bound":
        this.#bound = true;
        this.#say("*DEV#bound#0#1#");
        return true;
      case "unbound":
        this.#bound = false;
        this.#say("*DEV#unbound#0#0#");
        return true;
      case "record":
        return this.#recordCommand(ACTIONS[Number(first)]);
      case "mem":
        // The measured recorder answers with zeros before the real figures.
        this.#say("*DEV#mem#0#0#");
        this.#say(`*DEV#mem#${this.#freeKB()}#${this.#capacityKB}#`);
        return true;
      case "getlist":
        this.#announceList();
        return true;
      case "listreq":
        return this.#sendListPacket(Number(second));
      case "opusfile":
        return this.#sendFilePacket(Number(second), Number(third));
      case "filecmd":
        return first === "0";
      case "delfile": {
        const file = this.#fileAt(Number(first));
        if (!file || file.name !== second || !this.#stored.includes(file)) return false;
        this.#stored = this.#stored.filter((other) => other !== file);
        this.#say(`*DEV#delfile#0#${first}#${second}#`);
        return true;
      }
      case "format":
        if (this.#take) {
          this.#say("*DEV#fmtret#1#");
          return true;
        }
        this.#erase();
        this.#say(`*DEV#fmtret#0#${this.#freeKB()}#${this.#capacityKB}#`);
        return true;
      case "default":
        if (this.#take) return false;
        this.#erase();
        this.#bound = false;
        this.#say("*DEV#default#0#");
        return true;
      case "wifi":
        if (first === "1") void this.#switchWifiOn();
        else if (first === "0") {
          this.#switchWifiOff();
          this.#say("*DEV#wifi#0#");
        } else return false;
        return true;
      default:
        return false;
    }
  }

  // Recording.

  #can(action: ButtonAction) {
    const take = this.#take;
    if (action === "start") return !take && this.#freeKB() > 0;
    if (action === "pause") return Boolean(take?.running);
    if (action === "resume") return Boolean(take && !take.running);
    return Boolean(take);
  }

  /** Forgets a press that still waits for the app. */
  #release() {
    clearTimeout(this.#pressed?.timer);
    this.#pressed = null;
  }

  #recordCommand(action: ButtonAction | undefined) {
    if (!action) return false;
    if (this.faults.ignoredRecordCommands > 0) {
      this.faults.ignoredRecordCommands--;
      return false;
    }
    if (this.#pressed?.action === action) this.#release();
    // A command that asks for the present state is answered again, since its first answer may have been lost.
    const take = this.#can(action) ? this.#record(action) : action === "stop" ? null : this.#take;
    if (!take) return false;
    this.#sayRecord(action, take, 1);
    return true;
  }

  #sayRecord(action: ButtonAction, take: Take, type: 0 | 1) {
    const elapsed = type === 0 ? take.frames * FRAME_MS : 0;
    const file = action === "stop" ? "" : `${take.sn}#${take.name}#`;
    this.#say(`*DEV#record#${RECORD[action]}#0#${FORMAT}#${type}#${elapsed}#${file}`);
  }

  #record(action: ButtonAction): Take | null {
    const take = action === "start" ? this.#newTake() : this.#take;
    if (!take) return null;
    if (action === "start" || action === "resume") this.#run(take);
    else this.#halt(take);
    if (action === "stop") this.#keep(take);
    this.#emit({ kind: "record", action, file: take.name });
    return take;
  }

  #newTake(): Take {
    let name: string;
    do {
      name = `REC${String(++this.#serial).padStart(5, "0")}.raw`;
    } while (this.#stored.some((file) => file.name === name));
    return (this.#take = {
      name,
      sn: this.#serial,
      start: this.#now(),
      chunks: [],
      frames: 0,
      running: null,
    });
  }

  #run(take: Take) {
    const timer = setInterval(() => this.#hear(take, BURST_FRAMES), BURST_FRAMES * FRAME_MS);
    take.running = { since: Date.now(), before: take.frames, timer };
  }

  #halt(take: Take) {
    this.#hear(take, 1);
    if (!take.running) return;
    clearInterval(take.running.timer);
    take.running = null;
  }

  /** Takes in the audio due by now, in whole bursts, so a late timer loses none. */
  #hear(take: Take, burst: number) {
    if (!take.running) return;
    const { since, before } = take.running;
    const due = before + Math.floor((Date.now() - since) / FRAME_MS);
    while (take.running && take.frames + burst <= due) {
      const frames = Math.min(BURST_FRAMES, due - take.frames);
      if (this.#freeBytes() < frames * FRAME_BYTES) return this.#fill();
      const chunk = new Uint8Array(frames * FRAME_BYTES);
      for (let i = 0; i < frames; i++) {
        const at = ((take.frames + i) * FRAME_BYTES) % this.#audio.length;
        chunk.set(this.#audio.subarray(at, at + FRAME_BYTES), i * FRAME_BYTES);
      }
      take.chunks.push(chunk);
      take.frames += frames;
      if (this.#central?.approved) this.#sayWith(`*DEV#stream#${chunk.length}#${FRAME_BYTES}#`, chunk);
    }
  }

  /** The storage is full, so the Note ends the recording as its button would. */
  #fill() {
    const take = this.#take;
    if (!take?.running) return;
    clearInterval(take.running.timer);
    take.running = null;
    this.#keep(take);
    this.#emit({ kind: "record", action: "stop", file: take.name });
    if (this.#central?.approved) this.#say(`*DEV#devrec#${RECORD.stop}#0#0#`);
  }

  #keep(take: Take) {
    this.#take = null;
    if (!take.frames) return;
    const bytes = new Uint8Array(take.frames * FRAME_BYTES);
    let at = 0;
    for (const chunk of take.chunks) {
      bytes.set(chunk, at);
      at += chunk.length;
    }
    this.#stored.push({ name: take.name, bytes, start: take.start, end: Math.max(take.start, this.#now()) });
  }

  // Storage.

  #now() {
    return Math.floor((Date.now() + this.#clockOffset) / 1000);
  }

  #freeBytes() {
    const used = this.#stored.reduce((sum, file) => sum + file.bytes.length, 0);
    const live = (this.#take?.frames ?? 0) * FRAME_BYTES;
    return Math.max(0, this.#capacityKB * 1024 - used - live);
  }

  #freeKB() {
    return Math.floor(this.#freeBytes() / 1024);
  }

  #erase() {
    this.#stored = [];
    this.#listed = null;
  }

  #fileAt(sn: number) {
    return (this.#listed?.files ?? this.#stored)[sn];
  }

  /** As the firmware writes it: `crc` as text, and a wrong `frame_size`. */
  #announceList() {
    const files = [...this.#stored];
    const entries = files.map(({ name, bytes, start, end }, sn) => ({
      sn,
      name,
      size: bytes.length,
      crc: String(crc32(bytes)),
      start_time: start,
      end_time: end,
      frame_size: 80,
    }));
    const bytes = ascii(JSON.stringify(entries));
    this.#listed = { files, bytes };
    this.#say("*DEV#getlist#0#");
    this.#say(`*DEV#flist#${bytes.length}#${Math.ceil(bytes.length / this.#bleBytes)}#`);
  }

  #sendListPacket(packet: number) {
    if (packet === 0) return true;
    const body = this.#listed?.bytes.slice((packet - 1) * this.#bleBytes, packet * this.#bleBytes);
    if (!body?.length) return false;
    this.#sayWith(`*DEV#listreq#${packet}#${body.length}#${crc32(body)}#`, body);
    return true;
  }

  #sendFilePacket(sn: number, packet: number) {
    if (packet === 0) return true;
    const bytes = this.#fileAt(sn)?.bytes;
    const body = bytes?.slice((packet - 1) * this.#bleBytes, packet * this.#bleBytes);
    if (!bytes || !body?.length) return false;
    const total = Math.ceil(bytes.length / this.#bleBytes);
    const header = `*DEV#opusfile#${sn}#${total}#${packet}#${body.length}#${crc32(body)}#`;
    if (this.faults.damagedFilePackets > 0) {
      this.faults.damagedFilePackets--;
      body[0] = (body[0] as number) ^ 0xff;
    }
    this.#sayWith(header, body);
    return true;
  }

  // The access point.

  async #switchWifiOn() {
    const asker = this.#central;
    if (!this.#wifi) {
      this.#wifi = openAccessPoint({
        packetBytes: this.#wifiBytes,
        file: (sn) => this.#fileAt(sn)?.bytes,
        switchOff: () => this.#switchWifiOff(),
      });
      this.#emit({ kind: "wifi", on: true });
    }
    const opening = this.#wifi;
    let point: AccessPoint;
    try {
      point = await opening;
    } catch {
      if (this.#wifi === opening) this.#switchWifiOff();
      return;
    }
    if (this.#wifi !== opening || !asker || this.#central !== asker) return;
    const { host, port } = point;
    this.#say(`*DEV#wifi#1#${host}#${port}#${host}#${port}#${SSID}#${PASSWORD}#`);
    if (this.#wifiDrops) asker.close("timeout");
  }

  #switchWifiOff() {
    const point = this.#wifi;
    if (!point) return;
    this.#wifi = null;
    this.#emit({ kind: "wifi", on: false });
    point.then((open) => open.close(), () => {});
  }
}

/** Runs `work` with a Note and always closes it afterwards. */
export async function withEmulator<T>(
  options: EmulatorOptions,
  work: (note: NoteEmulator) => T | Promise<T>,
): Promise<T> {
  const note = new NoteEmulator(options);
  try {
    return await work(note);
  } finally {
    note.close();
  }
}
