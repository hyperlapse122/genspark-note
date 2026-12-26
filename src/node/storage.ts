import { crc32 } from "./note-crc.js";
// The recordings the Note keeps on its own storage: looking one up, downloading it, and reading its bytes.
// No Node or Electron imports, so the mobile app can use it.
import type { DownloadOptions, NoteStorage, ResumeFrom, StoredFile } from "./contract.js";
import {
  capacityCommand,
  filePacketCommand,
  formatCommand,
  listCommand,
  listPacketCommand,
} from "./protocol.js";

const LIST_MS = 3000;
const REPLY_MS = 1500;
/** Silence this long inside a packet means the rest of it will not come. */
const GAP_MS = 3000;
const TRIES = 4;

const BAD_CRC = 1;
const BAD_PACKET = 2;

export { crc32 };

/** Configurations of a 20 ms Opus frame (RFC 6716, table 2). */
const TWENTY_MS = new Set([1, 5, 9, 13, 15, 19, 23, 27, 31]);

/**
 * The Note stores bare packets of one size, 40 bytes in mono and 80 in stereo. The size its list declares is
 * wrong on some firmware, so it is read off the packets' first bytes.
 */
export function storedPackets(bytes: Uint8Array, frameSize?: 40 | 80): Uint8Array[] {
  for (const size of frameSize ? [frameSize] : [40, 80]) {
    if (!bytes.length || bytes.length % size) continue;
    const packets = Array.from({ length: bytes.length / size }, (_, i) =>
      bytes.subarray(i * size, (i + 1) * size),
    );
    const stereo = (bytes[0] as number) & 0b100;
    if (frameSize && stereo !== (frameSize === 80 ? 4 : 0)) continue;
    const fits = packets.every((packet) => {
      const toc = packet[0] as number;
      return TWENTY_MS.has(toc >> 3) && (toc & 0b11) === 0 && (toc & 0b100) === stereo;
    });
    if (fits) return packets;
  }
  throw new Error("The stored recording is not 20 ms Opus packets.");
}

export type Port = {
  send(frame: Uint8Array): void | Promise<void>;
  /** The next notification, or null after `ms` of silence. Rejects once the exchange is cancelled. */
  next(ms: number): Promise<Uint8Array | null>;
};

/** One conversation about storage: the session pushes notifications in, and `port` hands them out. */
export function openExchange(send: (frame: Uint8Array) => void | Promise<void>, stop?: () => void) {
  const inbox: Uint8Array[] = [];
  let cancellation: { reason: unknown } | undefined;
  let wake: (() => void) | null = null;

  const port: Port = {
    send(frame) {
      if (cancellation) throw cancellation.reason;
      return send(frame);
    },
    async next(ms) {
      if (!inbox.length && !cancellation) {
        await new Promise<void>((resolve) => {
          const timer = setTimeout(resolve, ms);
          wake = () => {
            clearTimeout(timer);
            resolve();
          };
        });
      }
      if (cancellation) throw cancellation.reason;
      return inbox.shift() ?? null;
    },
  };

  return {
    port,
    push(notification: Uint8Array) {
      if (cancellation) return;
      inbox.push(notification);
      wake?.();
    },
    /** Tells the Note to stop sending, and fails whatever is waiting on it. */
    cancel(reason: unknown) {
      if (cancellation) return;
      cancellation = { reason: reason ?? new Error("The transfer was aborted.") };
      wake?.();
      stop?.();
    },
  };
}

type Header = { packet: number; total: number; size: number; crc: number; length: number };

const head = (notification: Uint8Array) => String.fromCharCode(...notification.subarray(0, 128));

/** The numbers between the `#`s of a reply that `pattern` matches, and how much of it they take. */
function replyNumbers(notification: Uint8Array, pattern: RegExp) {
  const match = pattern.exec(head(notification));
  return match && { values: match.slice(1).map(Number), length: match[0].length };
}

function listHeader(notification: Uint8Array): Header | null {
  const reply = replyNumbers(notification, /^\*DEV#listreq#(\d+)#(\d+)#(\d+)#/);
  if (!reply) return null;
  const [packet = 0, size = 0, crc = 0] = reply.values;
  return { packet, total: 0, size, crc, length: reply.length };
}

const fileHeader = (sn: number) => (notification: Uint8Array) => {
  const reply = replyNumbers(notification, /^\*DEV#opusfile#(\d+)#(\d+)#(\d+)#(\d+)#(\d+)#/);
  if (!reply) return null;
  const [of = 0, total = 0, packet = 0, size = 0, crc = 0] = reply.values;
  return of === sn ? { packet, total, size, crc, length: reply.length } : null;
};

function join(parts: Uint8Array[]) {
  const out = new Uint8Array(parts.reduce((sum, part) => sum + part.length, 0));
  let at = 0;
  for (const part of parts) {
    out.set(part, at);
    at += part.length;
  }
  return out;
}

/** Asks for one numbered packet until it arrives whole. A packet may run over many notifications. */
async function receivePacket(
  port: Port,
  wanted: number,
  request: (status: number) => Uint8Array,
  parse: (notification: Uint8Array) => Header | null,
) {
  let status = 0;
  for (let attempt = 0; attempt < TRIES; attempt++) {
    await port.send(request(status));
    let header: Header | null = null;
    const parts: Uint8Array[] = [];
    let received = 0;
    for (;;) {
      let bytes = await port.next(header ? GAP_MS : REPLY_MS);
      if (!bytes) {
        if (header) status = BAD_PACKET;
        break;
      }
      if (!header) {
        header = parse(bytes);
        // Anything else here is a late copy of an earlier packet, or an answer to something else.
        if (header?.packet !== wanted) {
          header = null;
          continue;
        }
        bytes = bytes.subarray(header.length);
      }
      parts.push(bytes);
      received += bytes.length;
      if (received < header.size) continue;
      const data = join(parts);
      if (received === header.size && crc32(data) === header.crc) return { header, data };
      status = received === header.size ? BAD_CRC : BAD_PACKET;
      break;
    }
  }
  throw new Error("The Note stopped sending.");
}

async function readList(port: Port): Promise<Uint8Array> {
  let announced: RegExpExecArray | null = null;
  for (let attempt = 0; attempt < TRIES && !announced; attempt++) {
    await port.send(listCommand());
    for (let bytes = await port.next(LIST_MS); bytes; bytes = await port.next(LIST_MS)) {
      announced = /^\*DEV#flist#(\d+)#(\d+)#/.exec(head(bytes));
      if (announced) break;
    }
  }
  if (!announced) throw new Error("The Note did not list its recordings.");
  const size = Number(announced[1]);
  const total = Number(announced[2]);
  if (
    !Number.isSafeInteger(size) ||
    !Number.isSafeInteger(total) ||
    total > size ||
    (!total && size)
  ) {
    throw new Error("The Note's file list is unreadable.");
  }
  if (!size) return new Uint8Array();

  const parts: Uint8Array[] = [];
  for (let packet = 1; packet <= total; packet++) {
    const request = (status: number) => listPacketCommand(status, packet);
    parts.push((await receivePacket(port, packet, request, listHeader)).data);
  }
  await port.send(listPacketCommand(0, 0));
  const list = join(parts);
  if (list.length !== size) throw new Error("The Note's file list is incomplete.");
  return list;
}

async function parseList(port: Port): Promise<Record<string, unknown>[]> {
  const list = await readList(port);
  if (!list.length) return [];
  try {
    const entries: unknown = JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(list));
    if (Array.isArray(entries) && entries.every((entry) => entry && typeof entry === "object")) {
      return entries;
    }
  } catch {
    // JSON errors can quote the contents of the list.
  }
  throw new Error("The Note's file list is unreadable.");
}

const capacityPattern = /^\*DEV#mem#(\d+)#(\d+)#$/;

async function waitFor<T>(port: Port, ms: number, parse: (text: string) => T | undefined) {
  const until = Date.now() + ms;
  for (let remaining = ms; remaining > 0; remaining = until - Date.now()) {
    const bytes = await port.next(remaining);
    if (!bytes) return;
    const result = parse(head(bytes));
    if (result !== undefined) return result;
  }
}

async function readCapacity(port: Port) {
  for (let attempt = 0; attempt < TRIES; attempt++) {
    await port.send(capacityCommand());
    const capacity = await waitFor(port, LIST_MS, (text) => {
      const match = capacityPattern.exec(text);
      if (!match) return;
      const freeKB = Number(match[1]);
      const totalKB = Number(match[2]);
      if (totalKB > 0 && freeKB <= totalKB && Number.isSafeInteger(totalKB)) {
        return { freeKB, totalKB };
      }
    });
    if (capacity) return capacity;
  }
  throw new Error("The Note did not report its storage capacity.");
}

const uint = (value: unknown) =>
  (typeof value === "number" || (typeof value === "string" && /^\d+$/.test(value))) &&
  Number.isSafeInteger(Number(value)) &&
  Number(value) >= 0
    ? Number(value)
    : NaN;

function metadata(entry: Record<string, unknown>) {
  return {
    size: uint(entry.size),
    crc: entry.crc == null ? null : uint(entry.crc),
    start: uint(entry.start_time),
    end: uint(entry.end_time),
  };
}

export async function inventory(port: Port): Promise<NoteStorage> {
  const capacity = await readCapacity(port);
  const files = (await parseList(port)).map((entry) => {
    const { name } = entry;
    const { size, crc, start, end } = metadata(entry);
    if (typeof name !== "string" || !name) throw new Error("The Note's file list is unreadable.");
    if (
      ![size, start, end].every(Number.isSafeInteger) ||
      (crc !== null && (!Number.isSafeInteger(crc) || crc > 0xffffffff))
    ) {
      // Keep the entry visible as unsupported. Never give it a transferable fingerprint.
      return { name, size: 0, crc: null, start: 0, end: 0 };
    }
    return { name, size, crc, start, end };
  });
  return { ...capacity, files };
}

export async function formatStorage(port: Port): Promise<void> {
  let status: number | undefined;
  try {
    await port.send(formatCommand());
    status = await waitFor(port, 30_000, (text) => {
      const match = /^\*DEV#fmtret#(\d+)#(?:(\d+)#(\d+)#(?:(?:\d+#){3})?)?$/.exec(text);
      if (match && (match[1] !== "0" || match[3] !== undefined)) return Number(match[1]);
    });
  } catch {
    // A failed write or lost connection can leave the format running on the device.
  }
  if (status === undefined)
    throw new Error("The Note did not confirm formatting. Its outcome is unknown.");
  if (status !== 0) throw new Error("The Note reported that formatting failed.");
}

/**
 * The list also holds other people's recordings. Only the entry named here leaves this function, and no error
 * quotes the list. The serial number can change, so it is read afresh each time.
 */
export async function lookUp(
  port: Port,
  name: string,
  expected?: StoredFile,
): Promise<(StoredFile & { sn: number }) | null> {
  const entries = await parseList(port);
  const matches = entries.filter((entry) => entry.name === name);
  const entry = matches[0];
  if (!entry) return null;
  const sn = uint(entry.sn);
  const found = { sn, ...metadata(entry) };
  if (
    matches.length !== 1 ||
    entries.some((other) => other !== entry && uint(other.sn) === sn) ||
    ![sn, found.size, found.start, found.end].every(Number.isSafeInteger) ||
    (found.crc !== null && (!Number.isSafeInteger(found.crc) || found.crc > 0xffffffff))
  ) {
    throw new Error("The Note's file list is unreadable.");
  }
  if (
    expected &&
    (expected.size !== found.size ||
      expected.crc !== found.crc ||
      expected.start !== found.start ||
      expected.end !== found.end)
  ) {
    throw new Error("The Note recording changed before transfer.");
  }
  return found;
}

/**
 * Stop and wait: the next packet is asked for once `onPacket` is done with this one. `fromByte` must lie
 * inside the file.
 */
export async function fetchFile(
  port: Port,
  sn: number,
  { fromPacket = 1, fromByte = 0 }: ResumeFrom,
  onPacket: DownloadOptions["onPacket"],
): Promise<void> {
  const get = (packet: number) =>
    receivePacket(port, packet, (status) => filePacketCommand(status, sn, packet), fileHeader(sn));
  let packet = fromPacket;
  let skip = 0;
  let held: Awaited<ReturnType<typeof get>> | null = null;
  if (fromByte > 0) {
    // The Note counts packets, and all but the last are the size of the first, so ask for that one to learn it.
    const first = await get(1);
    packet = Math.floor(fromByte / first.header.size) + 1;
    skip = fromByte % first.header.size;
    if (packet === 1) held = first;
  }
  for (let total = packet; packet <= total; packet++) {
    const { header, data } = held ?? (await get(packet));
    held = null;
    total = header.total;
    // Said before the last `onPacket`, so that nothing can fail a download that is complete.
    if (packet === total) await port.send(filePacketCommand(0, sn, 0));
    await onPacket(data.subarray(skip), packet, total);
    skip = 0;
  }
}

export async function deleteStored(port: Port, expected: NoteStorage["files"][number]) {
  const { name, crc, start, end, size } = expected;
  if (
    !/^[A-Za-z0-9_.-]{1,60}$/.test(name) ||
    crc === null ||
    start <= 0 ||
    end < start ||
    size <= 0
  )
    throw new Error("Unverifiable Note file");
  const file = await lookUp(port, name, expected);
  if (!file) return;
  const target = `${file.sn}#${name}#`;
  await port.send(new TextEncoder().encode(`*APP#delfile#${target}`));
  const confirmed = await waitFor(port, LIST_MS, (text) =>
    text === `*DEV#delfile#0#${target}` ? true : undefined,
  );
  if (!confirmed || (await lookUp(port, name))) throw new Error("Note deletion is unconfirmed.");
}
