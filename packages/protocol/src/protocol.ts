// The Note's wire format. No Node or Electron imports, so the mobile app can use it.
import type { Advertisement, NoteAddress, NoteKeys } from "./contract.js";

export const NOTE_UUID = {
  service: "06068d0c-6b97-11ef-b864-0240ac120002",
  command: "06068d1c-6b97-11ef-b864-0241ac120002",
  notify: "06068d2c-6b97-11ef-b864-0242ac120002",
  info: "06068d3c-6b97-11ef-b864-0243ac120002",
  batteryService: "180f",
  battery: "2a19",
} as const;

/** A reason to give up on a Note instead of trying again. */
export class NoteError extends Error {
  readonly reason: "rejected-key" | "incompatible";
  constructor(reason: NoteError["reason"]) {
    super(reason === "rejected-key" ? "The Note rejected the key." : "This Note cannot be used.");
    this.reason = reason;
  }
}

const HASH = 0x23;
const encode = (text: string) => new TextEncoder().encode(text);
const latin1 = (bytes: Uint8Array) => String.fromCharCode(...bytes);

/** `manufacturerData` starts with the two company id bytes, as noble and CoreBluetooth hand it over. */
export function parseAdvertisement(
  data: Uint8Array | undefined,
  name: string | undefined,
): Omit<Advertisement, "handle" | "rssi"> | null {
  if (name !== "SecondBrain Note" || !data || data.length < 25) return null;
  const sku = latin1(data.subarray(0, 3));
  const protocol = data[20] as number;
  if (!/^[ -~]{3}$/.test(sku) || latin1(data.subarray(23, 25)) !== "NV" || protocol < 21) {
    return null;
  }
  const address = Array.from(data.subarray(3, 9), (byte) => byte.toString(16).padStart(2, "0"))
    .join(":")
    .toUpperCase() as NoteAddress;
  const abilities = new DataView(data.buffer, data.byteOffset + 16, 4).getUint32(0);
  return { address, sku, protocol, abilities, bound: ((data[15] ?? 0) & 0x40) !== 0 };
}

/**
 * Every command this client can send. A frame can only be built from a name listed here.
 * Only explicit format and targeted deletion erase data.
 */
export const COMMANDS = [
  "switch",
  "appkey",
  "bound",
  "delfile",
  "algkey",
  "rtc",
  "ostype",
  "record",
  "mem",
  "format",
  "getlist",
  "listreq",
  "opusfile",
  "filecmd",
  "wifi",
  "filect",
] as const;
type CommandName = (typeof COMMANDS)[number];

const command = (name: CommandName, ...args: number[]) =>
  encode(`*APP#${[name, ...args].join("#")}#`);

export const RECORD = { stop: 0, start: 1, pause: 2, resume: 3 } as const;

export const recordCommand = (action: number, quality: number) =>
  command("record", action, quality, 1);

export const bindCommand = () => command("bound", 1);
export const capacityCommand = () => command("mem");
export const formatCommand = () => command("format");

export const listCommand = () => command("getlist");

/** Packet 0 says the list has arrived. */
export const listPacketCommand = (status: number, packet: number) =>
  command("listreq", status, packet);

/**
 * The fields are status, serial number, packet, delete and offset. Delete asks the Note to erase the file after
 * sending it, so it is always 0. Packet 0 says the file has arrived.
 */
export const filePacketCommand = (status: number, sn: number, packet: number) =>
  command("opusfile", status, sn, packet, 0, 0);

export const cancelTransferCommand = () => command("filecmd", 0);

/** Turns the Note into a Wi-Fi access point, or off again. */
export const wifiCommand = (on: 0 | 1) => command("wifi", on);

/** `filePacketCommand` for the TCP socket, with the same fields and the same constant 0 for delete. */
export const fileStreamCommand = (status: number, sn: number, packet: number) =>
  command("filect", status, sn, packet, 0, 0);

/** How to reach the Note once it is an access point. Holds a password, so it is never logged or stored. */
export type WifiAccess = { host: string; port: number; ssid: string; password: string };

const IPV4 = /^((25[0-5]|2[0-4]\d|1?\d?\d)\.){3}(25[0-5]|2[0-4]\d|1?\d?\d)$/;
/** WPA2 takes 8 to 63 printable ASCII characters. */
const PASSPHRASE = /^[ -~]{8,63}$/;

/**
 * `*DEV#wifi#1#<serverIp>#<serverPort>#<clientIp>#<clientPort>#<ssid>#<password>#`, or null for anything else.
 * No error quotes the reply, because it holds the password.
 */
export function parseWifiReply(notification: Uint8Array): WifiAccess | null {
  if (!latin1(notification.subarray(0, 12)).startsWith("*DEV#wifi#1#")) return null;
  const fields = new TextDecoder().decode(notification).split("#");
  const [, , , host = "", port = "", , , ssid = "", password = ""] = fields;
  const valid =
    fields.length === 10 &&
    IPV4.test(host) &&
    /^\d{1,5}$/.test(port) &&
    Number(port) > 0 &&
    Number(port) <= 65535 &&
    ssid.length > 0 &&
    encode(ssid).length <= 32 &&
    !Array.from(ssid).some((char) => {
      const code = char.charCodeAt(0);
      return code < 0x20 || (code >= 0x7f && code <= 0x9f);
    }) &&
    PASSPHRASE.test(password);
  if (!valid) throw new Error("The Note's Wi-Fi reply is unreadable.");
  return { host, port: Number(port), ssid, password };
}

export type NoteFileFrame =
  /** `*DEV#filecmd#1#`, the greeting once the socket is open. */
  | { kind: "ready" }
  | { kind: "packet"; sn: number; total: number; packet: number; crc: number; data: Uint8Array }
  | { kind: "other" };

const MAX_HEAD = 96;
const MAX_FILE_PACKET = 1 << 20;

/**
 * The TCP side of a download: `*DEV#` frames back to back, and after a `filect` header its counted bytes.
 * The stream may be split anywhere. Throws once it cannot tell where the next frame begins.
 */
export class NoteFileStream {
  #head = "";
  #marks = 0;
  #packet: Extract<NoteFileFrame, { kind: "packet" }> | null = null;
  #filled = 0;

  push(bytes: Uint8Array): NoteFileFrame[] {
    const frames: NoteFileFrame[] = [];
    let at = 0;
    while (at < bytes.length) {
      const packet = this.#packet;
      if (packet) {
        const part = bytes.subarray(at, at + packet.data.length - this.#filled);
        packet.data.set(part, this.#filled);
        this.#filled += part.length;
        at += part.length;
        if (this.#filled < packet.data.length) continue;
        this.#packet = null;
        frames.push(packet);
        continue;
      }
      const byte = bytes[at++] as number;
      this.#head += String.fromCharCode(byte);
      if (!"*DEV#".startsWith(this.#head.slice(0, 5)) || this.#head.length > MAX_HEAD) {
        throw new Error("The Note's Wi-Fi stream is garbled.");
      }
      if (byte !== HASH) continue;
      const transfer = this.#head.startsWith("*DEV#filect#");
      // A `filect` header has 7 `#`, every other frame here 3.
      if (++this.#marks < (transfer ? 7 : 3)) continue;
      const head = this.#head;
      this.#head = "";
      this.#marks = 0;
      if (!transfer) {
        frames.push({ kind: head === "*DEV#filecmd#1#" ? "ready" : "other" });
        continue;
      }
      const fields = /^\*DEV#filect#(\d+)#(\d+)#(\d+)#(\d+)#(\d+)#$/.exec(head);
      const [sn = 0, total = 0, number = 0, size = 0, crc = 0] = fields?.slice(1).map(Number) ?? [];
      if (!fields || size < 1 || size > MAX_FILE_PACKET) {
        throw new Error("The Note's Wi-Fi stream is garbled.");
      }
      this.#packet = {
        kind: "packet",
        sn,
        total,
        packet: number,
        crc,
        data: new Uint8Array(size),
      };
      this.#filled = 0;
    }
    return frames;
  }
}

function binaryCommand(name: CommandName, payload: Uint8Array): Uint8Array<ArrayBuffer> {
  const head = encode(`*APP#${name}#`);
  const frame = new Uint8Array(head.length + payload.length + 1);
  frame.set(head);
  frame.set(payload, head.length);
  frame[frame.length - 1] = HASH;
  return frame;
}

export function assertKeys({ appKey, authKeyHex }: NoteKeys) {
  if (!/^[ -~]{16}$/.test(appKey) || !/^[0-9a-fA-F]{32}$/.test(authKeyHex)) {
    throw new Error("The Note keys are missing or malformed.");
  }
}

export interface NoteCrypto {
  randomBlock(): Uint8Array<ArrayBuffer> | Promise<Uint8Array<ArrayBuffer>>;
  prepareCipher(key: Uint8Array<ArrayBuffer>): Promise<(
    iv: Uint8Array<ArrayBuffer>, plain: Uint8Array<ArrayBuffer>,
  ) => Promise<Uint8Array>>;
}

const webCrypto: NoteCrypto = {
  randomBlock: () => crypto.getRandomValues(new Uint8Array(16)),
  async prepareCipher(raw) {
    const key = await crypto.subtle.importKey("raw", raw, "AES-CBC", false, ["encrypt"]);
    return async (iv, plain) => new Uint8Array(
      await crypto.subtle.encrypt({ name: "AES-CBC", iv }, key, plain),
    );
  },
};

/** The device ends a frame at the first `#`, so a random payload must not contain one. */
async function randomPayload(randomBlock: NoteCrypto["randomBlock"]) {
  for (;;) {
    const bytes = await randomBlock();
    if (!bytes.includes(HASH)) return bytes;
  }
}

async function appKeyCommand({ appKey, authKeyHex }: NoteKeys, provider: NoteCrypto) {
  const raw = Uint8Array.from({ length: 16 }, (_, i) =>
    Number.parseInt(authKeyHex.slice(i * 2, i * 2 + 2), 16),
  );
  const encrypt = await provider.prepareCipher(raw);
  const plain = encode(appKey);
  for (let attempt = 0; attempt < 64; attempt++) {
    const iv = await randomPayload(provider.randomBlock);
    // Web Crypto always pads. The first block of its output is the unpadded CBC ciphertext.
    const cipher = await encrypt(iv, plain);
    const packet = new Uint8Array(32);
    packet.set(iv);
    packet.set(cipher.subarray(0, 16), 16);
    if (!packet.includes(HASH)) return binaryCommand("appkey", packet);
  }
  throw new Error("Could not create the Note authentication frame.");
}

/** The longest frame of the handshake, `*APP#appkey#<32 bytes>#`. */
export const APPKEY_FRAME_BYTES = 45;

export async function handshake(
  { sku, abilities }: Pick<Advertisement, "sku" | "abilities">,
  keys: NoteKeys,
  unixSeconds: number,
  provider: NoteCrypto = webCrypto,
): Promise<Uint8Array[]> {
  const earbud = sku === "602";
  const supports = (bit: number) => ((abilities >>> bit) & 1) === 1;
  return [
    ...(earbud ? [command("switch")] : []),
    await appKeyCommand(keys, provider),
    ...(earbud || supports(27) ? [binaryCommand("algkey", await randomPayload(provider.randomBlock))] : []),
    ...(earbud || supports(25) ? [command("rtc", unixSeconds)] : []),
    command("ostype", 0),
  ];
}

export type Notification =
  | { kind: "appkey" | "bound"; approved: boolean }
  /** The device button. The device expects the same action and mode back as a record command. */
  | { kind: "devrec"; action: number; mode: number }
  /**
   * The answer to a record command the Note took, or its word after a reconnect that it is still recording. A
   * command it ignores gets none. `file` is the stored copy it names, except in the answer to a stop.
   */
  | { kind: "record"; action: number; file: string | null; sn?: number }
  | { kind: "other" }
  | { kind: "audio"; packets: Uint8Array[] };

/** A notification that ends inside the stream header, so the rest of it is still to come. */
const CUT_HEADER = /^\*DEV#stream#\d{0,7}(#\d{0,4})?$/;

/** Audio arrives as `*DEV#stream#<bytes>#<frameBytes>#` followed by that many bytes over several notifications. */
export class NoteStream {
  #chunks: Uint8Array[] = [];
  #received = 0;
  #total = 0;
  #frame = 0;
  #head = "";

  reset() {
    this.#head = "";
    this.#chunks = [];
    this.#received = 0;
    this.#total = 0;
  }

  accept(notified: Uint8Array): Notification {
    let bytes = notified;
    let prefix = latin1(bytes.subarray(0, 12));
    if (this.#head && !prefix.startsWith("*DEV#")) {
      bytes = Uint8Array.from([...encode(this.#head), ...notified]);
      prefix = "*DEV#stream#";
    }
    this.#head = "";
    // The pattern is shorter than 26 characters, so a match is the whole notification.
    if (CUT_HEADER.test(latin1(bytes.subarray(0, 26)))) {
      this.reset();
      this.#head = latin1(bytes);
      return { kind: "other" };
    }
    if (prefix === "*DEV#stream#") return this.#begin(bytes);
    if (!prefix.startsWith("*DEV#")) return this.#append(bytes);
    const [, name, first, second] = latin1(bytes).split("#");
    if (name === "bound") return { kind: "bound", approved: first === "0" && second === "1" };
    if (name === "appkey") return { kind: "appkey", approved: first === "0" };
    if (name === "record") {
      // `*DEV#record#action#mode#format#type#duration#serial#name#`, the name in UTF-8.
      const fields = new TextDecoder().decode(bytes).split("#");
      const file = fields[8] || null;
      const raw = fields[7];
      if (file && raw && /^\d+$/.test(raw) && Number.isSafeInteger(Number(raw))) {
        return { kind: "record", action: Number(first), file, sn: Number(raw) };
      }
      return { kind: "record", action: Number(first), file };
    }
    if (name === "devrec" && /^[0-3]$/.test(first ?? "") && /^\d+$/.test(second ?? "")) {
      return { kind: "devrec", action: Number(first), mode: Number(second) };
    }
    return { kind: "other" };
  }

  #begin(bytes: Uint8Array): Notification {
    this.reset();
    const header = /^\*DEV#stream#(\d{1,7})#(\d{1,4})#/.exec(latin1(bytes.subarray(0, 26)));
    const total = Number(header?.[1]);
    const frame = Number(header?.[2]);
    if (!header || total < 1 || total > 1_048_576 || frame < 1 || frame > 1275 || total % frame) {
      return { kind: "other" };
    }
    this.#total = total;
    this.#frame = frame;
    return this.#append(bytes.subarray(header[0].length, header[0].length + total));
  }

  #append(bytes: Uint8Array): Notification {
    if (this.#total === 0) return { kind: "other" };
    if (this.#received + bytes.length > this.#total) {
      this.reset();
      return { kind: "other" };
    }
    this.#chunks.push(bytes.slice());
    this.#received += bytes.length;
    if (this.#received < this.#total) return { kind: "audio", packets: [] };
    const burst = new Uint8Array(this.#total);
    let at = 0;
    for (const chunk of this.#chunks) {
      burst.set(chunk, at);
      at += chunk.length;
    }
    const size = this.#frame;
    this.reset();
    const packets = Array.from({ length: burst.length / size }, (_, i) =>
      burst.slice(i * size, (i + 1) * size),
    );
    return { kind: "audio", packets };
  }
}

/** `role,leftMac,rightMac,caseMac,authSN,labelSN,wifiMac`; the label serial is printed on the device. */
export function labelOf(info: string): string | null {
  const fields = info.split("\0").join("").split(",");
  return (fields.length >= 7 && fields[5]?.trim()) || null;
}
