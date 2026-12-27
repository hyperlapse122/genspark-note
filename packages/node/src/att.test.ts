import { afterEach, describe, expect, it, vi } from "vitest";
import { type AttChannel, openAttLink } from "./att.js";
import type { LinkClosed } from "@hyperlapse122/genspark-note-protocol/contract";
import { NOTE_UUID } from "@hyperlapse122/genspark-note-protocol/protocol";

const le = (value: number) => [value & 0xff, value >> 8];
const uuid = (text: string) =>
  text.length === 4
    ? le(Number.parseInt(text, 16))
    : (text.replaceAll("-", "").match(/../g) ?? []).map((b) => Number.parseInt(b, 16)).reverse();

const SERVICES = [
  { start: 1, end: 3, uuid: "1800" },
  { start: 4, end: 11, uuid: NOTE_UUID.service },
  { start: 12, end: 15, uuid: NOTE_UUID.batteryService },
];
const CHARACTERISTICS = [
  { handle: 5, properties: 0x04, value: 6, uuid: NOTE_UUID.command },
  { handle: 7, properties: 0x10, value: 8, uuid: NOTE_UUID.notify },
  { handle: 10, properties: 0x02, value: 11, uuid: NOTE_UUID.info },
];
const CCCD_HANDLE = 9;

/** An ATT server shaped like the Note's. */
function fakeSocket({ services = SERVICES, silent = false } = {}) {
  const sent: number[][] = [];
  let listener: (pdu: Uint8Array) => void = () => {};
  let close!: (reason: LinkClosed) => void;
  const closed = new Promise<LinkClosed>((resolve) => {
    close = resolve;
  });
  const reply = (...bytes: number[]) => queueMicrotask(() => listener(Uint8Array.from(bytes)));
  const notFound = (opcode: number) => reply(0x01, opcode, 0, 0, 0x0a);
  const word = (pdu: number[], at: number) => (pdu[at] as number) | ((pdu[at + 1] as number) << 8);

  function answer(pdu: number[]) {
    const opcode = pdu[0];
    const [from, to] = [word(pdu, 1), word(pdu, 3)];
    if (opcode === 0x02) {
      // The device asks for its own MTU first, and a reply to bluetoothd's request arrives too.
      reply(0x02, ...le(247));
      reply(0x09, 4, ...le(9), ...le(9));
      reply(0x03, ...le(517));
    } else if (opcode === 0x10) {
      const next = services.find((s) => s.start >= from);
      if (!next) return notFound(opcode);
      const id = uuid(next.uuid);
      reply(0x11, 4 + id.length, ...le(next.start), ...le(next.end), ...id);
    } else if (opcode === 0x08 && word(pdu, 5) === 0x2803) {
      const next = CHARACTERISTICS.find((c) => c.handle >= from && c.handle <= to);
      if (!next) return notFound(opcode);
      const id = uuid(next.uuid);
      reply(0x09, 5 + id.length, ...le(next.handle), next.properties, ...le(next.value), ...id);
    } else if (opcode === 0x08) {
      reply(0x09, 3, ...le(14), 93);
    } else if (opcode === 0x04) {
      if (from > CCCD_HANDLE || to < CCCD_HANDLE) return notFound(opcode);
      reply(0x05, 1, ...le(CCCD_HANDLE), ...le(0x2902));
    } else if (opcode === 0x12) {
      reply(0x13);
      reply(0x1b, ...le(8), 0x41);
    } else if (opcode === 0x0a) {
      // Replies to bluetoothd's requests on the same link: another answer and another request's error.
      reply(0x11, 6, ...le(1), ...le(3), ...le(0x1800));
      reply(0x01, 0x10, 0, 0, 0x0a);
      reply(0x0b, ...new TextEncoder().encode("info"));
    }
  }

  const channel: AttChannel = {
    send(data) {
      const pdu = [...data];
      sent.push(pdu);
      if (!silent) answer(pdu);
    },
    receive(next) {
      listener = next;
    },
    closed,
    close: vi.fn(async () => close("local")),
  };
  return { channel, sent, push: (...bytes: number[]) => listener(Uint8Array.from(bytes)) };
}

afterEach(() => {
  vi.useRealTimers();
});

describe("openAttLink", () => {
  it("answers the Note's MTU request, finds the characteristics and subscribes", async () => {
    const socket = fakeSocket();
    const link = await openAttLink(socket.channel);

    expect(socket.sent).toContainEqual([0x03, ...le(517)]);
    expect(socket.sent).toContainEqual([0x12, ...le(CCCD_HANDLE), 1, 0]);
    expect(link.maxWrite).toBe(514);
    expect(await link.readInfo()).toBe("info");
    expect(await link.readBattery()).toBe(93);
  });

  it("writes commands without a response, and delivers only the Note's notifications", async () => {
    const socket = fakeSocket();
    const link = await openAttLink(socket.channel);
    const got: number[][] = [];
    // One arrived right after subscribing, before anyone listened.
    link.onNotify((data) => got.push([...data]));
    socket.push(0x1b, ...le(8), 1, 2);
    socket.push(0x1b, ...le(14), 50);
    expect(got).toEqual([[0x41], [1, 2]]);

    await link.write(Uint8Array.of(9, 8, 7));
    expect(socket.sent.at(-1)).toEqual([0x52, ...le(6), 9, 8, 7]);

    await link.close();
    await expect(link.closed).resolves.toBe("local");
    await expect(link.write(Uint8Array.of(1))).rejects.toThrow();
  });

  it("refuses a device without the Note service", async () => {
    const socket = fakeSocket({ services: SERVICES.filter((s) => s.uuid !== NOTE_UUID.service) });
    await expect(openAttLink(socket.channel)).rejects.toMatchObject({ reason: "incompatible" });
    expect(socket.channel.close).toHaveBeenCalled();
  });

  it("closes a link that stops answering", async () => {
    vi.useFakeTimers();
    const socket = fakeSocket({ silent: true });
    const opened = expect(openAttLink(socket.channel)).rejects.toThrow("did not answer");
    await vi.advanceTimersByTimeAsync(6000);
    await opened;
    expect(socket.channel.close).toHaveBeenCalled();
  });
});
