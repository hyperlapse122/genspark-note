// A GATT client for the Note over a bare ATT bearer. BlueZ's own connect dials this dual-mode device over
// classic Bluetooth, so Linux opens the LE ATT channel itself (l2cap.ts) and speaks ATT here.
import type { LinkClosed, NoteLink } from "@hyperlapse122/genspark-note-protocol/contract";
import { NOTE_UUID, NoteError } from "@hyperlapse122/genspark-note-protocol/protocol";

export interface AttChannel {
  /** Throws once the link is gone. */
  send(pdu: Uint8Array): void;
  receive(listener: (pdu: Uint8Array) => void): void;
  readonly closed: Promise<LinkClosed>;
  close(): Promise<void>;
}

const OUR_MTU = 517;
const REPLY_MS = 5000;

const ERROR = 0x01;
const MTU_REQUEST = 0x02;
const MTU_RESPONSE = 0x03;
const FIND_INFORMATION = 0x04;
const READ_BY_TYPE = 0x08;
const READ = 0x0a;
const READ_BY_GROUP = 0x10;
const WRITE = 0x12;
const NOTIFICATION = 0x1b;
const WRITE_COMMAND = 0x52;
const ATTRIBUTE_NOT_FOUND = 0x0a;

const PRIMARY_SERVICE = 0x2800;
const CHARACTERISTIC = 0x2803;
const CCCD = 0x2902;
const WRITE_WITHOUT_RESPONSE = 0x04;

const u16 = (bytes: Uint8Array, at: number) => (bytes[at] as number) | ((bytes[at + 1] ?? 0) << 8);

function pdu(opcode: number, ...words: number[]) {
  const out = new Uint8Array(1 + words.length * 2);
  out[0] = opcode;
  for (const [i, word] of words.entries()) {
    out[1 + i * 2] = word & 0xff;
    out[2 + i * 2] = word >> 8;
  }
  return out;
}

function withValue(opcode: number, handle: number, value: Uint8Array) {
  const out = new Uint8Array(3 + value.length);
  out.set(pdu(opcode, handle));
  out.set(value, 3);
  return out;
}

/** 16-bit UUIDs as four hex digits, 128-bit ones in the usual dashed form. */
function uuidOf(bytes: Uint8Array) {
  const hex = Array.from(bytes, (b) => b.toString(16).padStart(2, "0"))
    .reverse()
    .join("");
  return hex.length === 4
    ? hex
    : hex.replace(/^(.{8})(.{4})(.{4})(.{4})(.{12})$/, "$1-$2-$3-$4-$5");
}

class AttError extends Error {
  readonly code: number;
  constructor(code: number) {
    super(`ATT error ${code}`);
    this.code = code;
  }
}

export async function openAttLink(channel: AttChannel): Promise<NoteLink> {
  let mtu = 23;
  let waiting: {
    opcode: number;
    resolve(reply: Uint8Array): void;
    reject(error: Error): void;
  } | null = null;
  let notifyHandle = 0;
  let listener: ((data: Uint8Array) => void) | null = null;
  const early: Uint8Array[] = [];

  channel.receive((data) => {
    const opcode = data[0] as number;
    if (opcode === NOTIFICATION) {
      if (u16(data, 1) !== notifyHandle) return;
      const value = data.slice(3);
      if (listener) listener(value);
      else early.push(value);
    } else if (opcode === MTU_REQUEST) {
      // The Note asks too. Everything else it might ask is left to bluetoothd, which shares the link.
      mtu = Math.max(23, Math.min(OUR_MTU, u16(data, 1)));
      channel.send(pdu(MTU_RESPONSE, OUR_MTU));
    } else if (
      waiting &&
      (opcode === waiting.opcode + 1 || (opcode === ERROR && data[1] === waiting.opcode))
    ) {
      const { resolve, reject } = waiting;
      waiting = null;
      if (opcode === ERROR) reject(new AttError(data[4] as number));
      else resolve(data);
    }
  });
  let gone = false;
  channel.closed.then(() => {
    gone = true;
    waiting?.reject(new Error("The link closed."));
    waiting = null;
  });

  /** ATT allows one request at a time, and none after one went unanswered. */
  let turn: Promise<unknown> = Promise.resolve();
  function request(out: Uint8Array): Promise<Uint8Array> {
    const reply = turn.then(
      () =>
        new Promise<Uint8Array>((resolve, reject) => {
          const timer = setTimeout(() => {
            waiting = null;
            reject(new Error("The Note did not answer."));
            channel.close();
          }, REPLY_MS);
          waiting = {
            opcode: out[0] as number,
            resolve: (data) => {
              clearTimeout(timer);
              resolve(data);
            },
            reject: (error) => {
              clearTimeout(timer);
              reject(error);
            },
          };
          channel.send(out);
        }),
    );
    turn = reply.catch(() => {});
    return reply;
  }

  /** Repeats a discovery request over a handle range until the server says there is nothing more. */
  async function discover<T>(
    from: number,
    to: number,
    build: (from: number) => Uint8Array,
    entries: (reply: Uint8Array) => Uint8Array[],
    read: (entry: Uint8Array) => T & { last: number },
  ) {
    const found: (T & { last: number })[] = [];
    for (let next = from; next <= to; ) {
      let reply: Uint8Array;
      try {
        reply = await request(build(next));
      } catch (error) {
        if (error instanceof AttError && error.code === ATTRIBUTE_NOT_FOUND) break;
        throw error;
      }
      const batch = entries(reply).map(read);
      found.push(...batch);
      const last = batch.at(-1)?.last ?? 0xffff;
      if (last < next) break;
      next = last + 1;
    }
    return found;
  }

  const split = (reply: Uint8Array, start: number, size: number) =>
    size > 0
      ? Array.from({ length: Math.floor((reply.length - start) / size) }, (_, i) =>
          reply.subarray(start + i * size, start + (i + 1) * size),
        )
      : [];

  try {
    const offered = await request(pdu(MTU_REQUEST, OUR_MTU));
    mtu = Math.max(23, Math.min(OUR_MTU, u16(offered, 1)));

    const services = await discover(
      1,
      0xffff,
      (from) => pdu(READ_BY_GROUP, from, 0xffff, PRIMARY_SERVICE),
      (reply) => split(reply, 2, reply[1] as number),
      (entry) => ({ start: u16(entry, 0), last: u16(entry, 2), uuid: uuidOf(entry.subarray(4)) }),
    );
    const service = services.find((s) => s.uuid === NOTE_UUID.service);
    if (!service) throw new NoteError("incompatible");

    const characteristics = await discover(
      service.start,
      service.last,
      (from) => pdu(READ_BY_TYPE, from, service.last, CHARACTERISTIC),
      (reply) => split(reply, 2, reply[1] as number),
      (entry) => ({
        last: u16(entry, 0),
        properties: entry[2] as number,
        value: u16(entry, 3),
        uuid: uuidOf(entry.subarray(5)),
      }),
    );
    const find = (uuid: string) => characteristics.find((c) => c.uuid === uuid);
    const write = find(NOTE_UUID.command);
    const notify = find(NOTE_UUID.notify);
    const info = find(NOTE_UUID.info);
    if (!write || !notify || !info || !(write.properties & WRITE_WITHOUT_RESPONSE)) {
      throw new NoteError("incompatible");
    }

    const end = (characteristics.find((c) => c.last > notify.last)?.last ?? service.last + 1) - 1;
    const descriptors = await discover(
      notify.value + 1,
      end,
      (from) => pdu(FIND_INFORMATION, from, end),
      // Format 1 lists 16-bit UUIDs, format 2 128-bit ones.
      (reply) => split(reply, 2, reply[1] === 1 ? 4 : 18),
      (entry) => ({ last: u16(entry, 0), uuid: uuidOf(entry.subarray(2)) }),
    );
    const cccd = descriptors.find((d) => Number.parseInt(d.uuid, 16) === CCCD);
    if (!cccd) throw new NoteError("incompatible");

    notifyHandle = notify.value;
    await request(withValue(WRITE, cccd.last, Uint8Array.of(1, 0)));

    return {
      get maxWrite() {
        return mtu - 3;
      },
      async write(frame) {
        if (gone) throw new Error("The link closed.");
        channel.send(withValue(WRITE_COMMAND, write.value, frame));
      },
      onNotify(next) {
        listener = next;
        for (const value of early.splice(0)) next(value);
      },
      async readInfo() {
        const reply = await request(pdu(READ, info.value));
        return new TextDecoder().decode(reply.subarray(1));
      },
      async readBattery() {
        const type = Number.parseInt(NOTE_UUID.battery, 16);
        const reply = await request(pdu(READ_BY_TYPE, 1, 0xffff, type));
        const level = reply[4];
        return level !== undefined && level >= 1 && level <= 100 ? level : null;
      },
      closed: channel.closed,
      close: () => channel.close(),
    };
  } catch (error) {
    await channel.close();
    throw error;
  }
}
