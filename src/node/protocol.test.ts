import { describe, expect, it } from "vitest";
import {
  fileStreamCommand,
  NoteFileStream,
  NoteStream,
  parseAdvertisement,
  parseWifiReply,
  wifiCommand,
} from "./protocol.js";

const ascii = (text: string) => new TextEncoder().encode(text);
const join = (...parts: Uint8Array[]) => Uint8Array.from(parts.flatMap((part) => [...part]));
const hex = (text: string) =>
  Uint8Array.from(text.match(/../g) ?? [], (b) => Number.parseInt(b, 16));

/** The manufacturer data of a real Note, company id first. */
const ADVERTISEMENT = hex("3630320200000000014753504b485740d24600001841314e56");

describe("parseAdvertisement", () => {
  it("reads the address, which macOS does not otherwise show", () => {
    expect(parseAdvertisement(ADVERTISEMENT, "SecondBrain Note")).toEqual({
      address: "02:00:00:00:00:01",
      sku: "602",
      protocol: 24,
      abilities: 0xd2460000,
      bound: true,
    });
  });

  it("ignores other devices", () => {
    expect(parseAdvertisement(ADVERTISEMENT, "Headphones")).toBeNull();
    expect(parseAdvertisement(ADVERTISEMENT, undefined)).toBeNull();
    expect(parseAdvertisement(undefined, "SecondBrain Note")).toBeNull();
    expect(parseAdvertisement(ADVERTISEMENT.subarray(0, 24), "SecondBrain Note")).toBeNull();
    expect(parseAdvertisement(ADVERTISEMENT.with(20, 20), "SecondBrain Note")).toBeNull();
    expect(parseAdvertisement(ADVERTISEMENT.with(23, 0), "SecondBrain Note")).toBeNull();
  });
});

describe("NoteStream", () => {
  const frames = [new Uint8Array(40).fill(1), new Uint8Array(40).fill(2)];
  const header = ascii("*DEV#stream#80#40#");
  const payload = join(...frames);
  const packets = (stream: NoteStream, ...notifications: Uint8Array[]) =>
    notifications.flatMap((n) => {
      const message = stream.accept(n);
      return message.kind === "audio" ? message.packets : [];
    });

  it("cuts a burst into packets however the notifications split it", () => {
    for (const notifications of [
      [join(header, payload)],
      [header, payload],
      [join(header, payload.subarray(0, 17)), payload.subarray(17, 63), payload.subarray(63)],
    ]) {
      expect(packets(new NoteStream(), ...notifications)).toEqual(frames);
    }
  });

  it("joins a header that is cut anywhere after its name", () => {
    const burst = join(header, payload);
    for (let at = 12; at < header.length; at++) {
      const split = [burst.subarray(0, at), burst.subarray(at)];
      expect(packets(new NoteStream(), ...split), `cut at ${at}`).toEqual(frames);
    }
  });

  it("drops a burst that overflows or has impossible lengths, and reads the next one", () => {
    const stream = new NoteStream();
    const bad = [
      join(header, payload.subarray(0, 40)),
      new Uint8Array(41),
      ascii("*DEV#stream#41#40#"),
      new Uint8Array(41),
    ];
    expect(packets(stream, ...bad)).toEqual([]);
    expect(packets(stream, join(header, payload))).toEqual(frames);
  });
});

describe("the Wi-Fi commands", () => {
  const text = (frame: Uint8Array) => new TextDecoder().decode(frame);

  it("switches the access point, and never asks filect to delete", () => {
    expect(text(wifiCommand(1))).toBe("*APP#wifi#1#");
    expect(text(wifiCommand(0))).toBe("*APP#wifi#0#");
    expect(text(fileStreamCommand(1, 7, 3))).toBe("*APP#filect#1#7#3#0#0#");
  });
});

describe("parseWifiReply", () => {
  const reply = "*DEV#wifi#1#192.168.4.1#9527#192.168.4.2#9528#Note-1234#hunter2hunter2#";

  it("reads where to connect", () => {
    expect(parseWifiReply(ascii(reply))).toEqual({
      host: "192.168.4.1",
      port: 9527,
      ssid: "Note-1234",
      password: "hunter2hunter2",
    });
  });

  it("ignores other frames", () => {
    expect(parseWifiReply(ascii("*DEV#wifi#0#"))).toBeNull();
    expect(parseWifiReply(ascii("*DEV#battery#1#"))).toBeNull();
  });

  it("rejects a malformed reply without quoting it", () => {
    for (const bad of [
      reply.replace("192.168.4.1", "note.local"),
      reply.replace("9527", "0"),
      reply.replace("Note-1234", ""),
      reply.replace("hunter2hunter2", "short"),
      reply.replace("hunter2hunter2", "hunter2#hunter2"),
      "*DEV#wifi#1#192.168.4.1#9527#",
    ]) {
      expect(() => parseWifiReply(ascii(bad))).toThrow(/^The Note's Wi-Fi reply is unreadable\.$/);
    }
  });
});

describe("NoteFileStream", () => {
  /** Data that looks like frames, so that only the counted length can find its end. */
  const first = ascii("*DEV#filect#9#9#9#9#9####");
  const second = new Uint8Array(7).fill(0x23);
  const stream = join(
    ascii("*DEV#filecmd#1#"),
    ascii(`*DEV#filect#4#2#1#${first.length}#11#`),
    first,
    ascii(`*DEV#filect#4#2#2#${second.length}#12#`),
    second,
    ascii("*DEV#wifi#0#"),
  );
  const expected = [
    { kind: "ready" },
    { kind: "packet", sn: 4, total: 2, packet: 1, crc: 11, data: first },
    { kind: "packet", sn: 4, total: 2, packet: 2, crc: 12, data: second },
    { kind: "other" },
  ];

  it("reads the same frames however the bytes are split", () => {
    expect(new NoteFileStream().push(stream)).toEqual(expected);
    for (let at = 1; at < stream.length; at++) {
      const parser = new NoteFileStream();
      const frames = [...parser.push(stream.subarray(0, at)), ...parser.push(stream.subarray(at))];
      expect(frames, `cut at ${at}`).toEqual(expected);
    }
    const parser = new NoteFileStream();
    expect([...stream].flatMap((byte) => parser.push(Uint8Array.of(byte)))).toEqual(expected);
  });

  it("throws once the next frame cannot be found", () => {
    for (const bad of [
      "noise#",
      "*DEV#filect#4#2#1#0#11#",
      "*DEV#filect#4#2#1#99999999#11#",
      "*DEV#filect#4#two#1#4#11#",
      `*DEV#${"x".repeat(200)}`,
    ]) {
      expect(() => new NoteFileStream().push(ascii(bad)), bad).toThrow("garbled");
    }
  });
});
