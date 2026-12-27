import { crc32 as zlibCrc32 } from "node:zlib";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DownloadOptions } from "@hyperlapse122/genspark-note-protocol/contract";
import { type FakeNote, pass, ready, recording, trackWebCrypto } from "./fake-note.js";
import { COMMANDS } from "@hyperlapse122/genspark-note-protocol/protocol";
import { crc32, storedPackets } from "@hyperlapse122/genspark-note-protocol/storage";

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "Date"] });
  trackWebCrypto();
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

/** 250 bytes, so three packets of 100. It holds text that a parser could take for a reply. */
const AUDIO = Uint8Array.from({ length: 250 }, (_, i) => (i * 7) & 0xff);
AUDIO.set(new TextEncoder().encode("*DEV#battery#1#"), 40);

const keeps = (note: FakeNote) => {
  note.stored.set("someone-elses.raw", new Uint8Array(80).fill(9));
  note.stored.set("mine.raw", AUDIO);
};

const collect = () => {
  const packets: Uint8Array[] = [];
  const seen: [number, number][] = [];
  const onPacket: DownloadOptions["onPacket"] = (data, packet, total) => {
    packets.push(data);
    seen.push([packet, total]);
  };
  return { onPacket, seen, bytes: () => Uint8Array.from(packets.flatMap((p) => [...p])) };
};

const asked = (note: FakeNote) => note.sent.filter((s) => s.startsWith("opusfile"));

describe("storage", () => {
  it("ignores the placeholder capacity and returns every named entry", async () => {
    const h = await ready(keeps);
    const found = h.session.storage();
    await pass(500);
    expect(await found).toEqual({
      freeKB: 1024,
      totalKB: 2048,
      files: [
        {
          name: "someone-elses.raw",
          size: 80,
          crc: zlibCrc32(new Uint8Array(80).fill(9)),
          start: 1000,
          end: 2000,
        },
        { name: "mine.raw", size: 250, crc: zlibCrc32(AUDIO), start: 1001, end: 2001 },
      ],
    });
    expect(h.note().sent.filter((name) => name === "format")).toEqual([]);
  });

  it("returns an empty inventory when the Note holds no recordings", async () => {
    const h = await ready((note) => {
      note.capacity = { freeKB: 0, totalKB: 2048 };
    });
    const found = h.session.storage();
    await pass(500);
    expect(await found).toEqual({ freeKB: 0, totalKB: 2048, files: [] });
  });

  it("rejects when the placeholder is the only capacity reply", async () => {
    const h = await ready((note) => {
      note.capacity = null;
    });
    const failed = expect(h.session.storage()).rejects.toThrow(
      "did not report its storage capacity",
    );
    await pass(12_000);
    await failed;
    expect(h.note().sent).not.toContain("getlist");
  });
});

describe("formatStorage", () => {
  it("sends once, stays exclusive past the ACK and waits for completion", async () => {
    const h = await ready(keeps);
    const done = vi.fn();
    const formatted = h.session.formatStorage().then(done);
    await pass(500);
    h.note().say("*DEV#format#0#");
    await pass(500);
    expect(done).not.toHaveBeenCalled();
    await expect(h.session.storage()).rejects.toThrow("already sending");
    await expect(h.session.start(2)).rejects.toThrow("formatting");
    h.note().say("*DEV#fmtret#0#1024#2048#1#2#3#");
    await formatted;
    expect(done).toHaveBeenCalledOnce();
    expect(h.note().sent.filter((name) => name === "format")).toEqual(["format"]);
  });

  it("reports failure on a nonzero completion status", async () => {
    const h = await ready(keeps);
    const failed = expect(h.session.formatStorage()).rejects.toThrow("formatting failed");
    await pass(500);
    h.note().say("*DEV#fmtret#1#0#0#");
    await failed;
  });

  it("reports an unknown outcome after silence and never resends", async () => {
    const h = await ready(keeps);
    const failed = expect(h.session.formatStorage()).rejects.toThrow("outcome is unknown");
    await pass(30_001);
    await failed;
    expect(h.note().sent.filter((name) => name === "format" || name === "filecmd")).toEqual([
      "format",
    ]);
  });

  it("does not format during a recording", async () => {
    const h = await recording(keeps);
    await expect(h.session.formatStorage()).rejects.toThrow("idle Note");
    expect(h.note().sent).not.toContain("format");
  });
});

describe("findStored", () => {
  it.each([
    { name: "mine.raw", sn: 2 },
    { name: "other.raw", sn: 1 },
  ])("refuses ambiguous storage addresses before requesting any audio (%j)", async (duplicate) => {
    const h = await ready(keeps);
    vi.spyOn(JSON, "parse").mockReturnValueOnce([
      { name: "mine.raw", sn: 1, size: 250, start_time: 1001, end_time: 2001 },
      duplicate,
    ]);
    const failed = expect(h.session.download("mine.raw", collect())).rejects.toThrow("unreadable");
    await pass(500);
    await failed;
    expect(asked(h.note())).toEqual([]);
  });

  it("does not resume a different file under the same name", async () => {
    const h = await ready(keeps);
    const failed = expect(
      h.session.download("mine.raw", {
        ...collect(),
        fromByte: 100,
        expected: { size: 250, crc: 17, start: 1001, end: 2001 },
      }),
    ).rejects.toThrow("changed");
    await pass(500);
    await failed;
    expect(asked(h.note())).toEqual([]);
  });
  it("returns the one recording asked for, and nothing of the others", async () => {
    const h = await ready(keeps);
    const found = h.session.findStored("mine.raw");
    await pass(500);
    expect(await found).toEqual({ size: 250, crc: zlibCrc32(AUDIO), start: 1001, end: 2001 });
    expect(JSON.stringify(h.events)).not.toContain("someone-elses");
    expect(h.note().sent.at(-1)).toBe("listreq#0#0");
  });

  it("returns null for a name the Note does not have", async () => {
    const h = await ready(keeps);
    const found = h.session.findStored("gone.raw");
    await pass(500);
    expect(await found).toBeNull();
  });

  it("does not quote a list it cannot read", async () => {
    const h = await ready(keeps);
    vi.spyOn(JSON, "parse").mockImplementation(() => {
      throw new SyntaxError("Unexpected token, someone-elses.raw");
    });
    const failed = expect(h.session.findStored("mine.raw")).rejects.toThrow(
      /^The Note's file list is unreadable\.$/,
    );
    await pass(500);
    await failed;
  });

  it("waits its turn: no listing while the Note records", async () => {
    const h = await recording(keeps);
    await expect(h.session.findStored("mine.raw")).rejects.toThrow("idle Note");
    expect(h.note().sent).not.toContain("getlist");
  });
});

describe("download", () => {
  it("delivers every packet, and never asks the Note to delete", async () => {
    const h = await ready(keeps);
    const got = collect();
    const done = h.session.download("mine.raw", { onPacket: got.onPacket });
    await pass(500);
    await done;
    expect(got.bytes()).toEqual(AUDIO);
    expect(got.seen).toEqual([
      [1, 3],
      [2, 3],
      [3, 3],
    ]);
    expect(asked(h.note())).toEqual([
      "opusfile#0#1#1#0#0",
      "opusfile#0#1#2#0#0",
      "opusfile#0#1#3#0#0",
      "opusfile#0#1#0#0#0",
    ]);
    const names = h.note().raw.map((f) => f.toString("latin1").split("#")[1]);
    expect(names.filter((name) => !(COMMANDS as readonly string[]).includes(name ?? ""))).toEqual(
      [],
    );
  });

  it("asks again for a packet that fails its CRC", async () => {
    const h = await ready((note) => {
      keeps(note);
      note.damaged = 1;
    });
    const got = collect();
    const done = h.session.download("mine.raw", { onPacket: got.onPacket });
    await pass(500);
    await done;
    expect(got.bytes()).toEqual(AUDIO);
    expect(asked(h.note()).slice(0, 2)).toEqual(["opusfile#0#1#1#0#0", "opusfile#1#1#1#0#0"]);
  });

  it("ignores a late copy of an earlier packet", async () => {
    const h = await ready((note) => {
      keeps(note);
      note.repeats = true;
    });
    const got = collect();
    const done = h.session.download("mine.raw", { onPacket: got.onPacket });
    await pass(500);
    await done;
    expect(got.bytes()).toEqual(AUDIO);
  });

  it("continues from a packet number", async () => {
    const h = await ready(keeps);
    const got = collect();
    const done = h.session.download("mine.raw", { fromPacket: 2, onPacket: got.onPacket });
    await pass(500);
    await done;
    expect(got.bytes()).toEqual(AUDIO.subarray(100));
    expect(asked(h.note())[0]).toBe("opusfile#0#1#2#0#0");
  });

  it.each([
    // In the first packet, at a packet's edge, inside a later one, and with nothing left.
    { fromByte: 30, packets: ["1", "2", "3", "0"] },
    { fromByte: 100, packets: ["1", "2", "3", "0"] },
    { fromByte: 230, packets: ["1", "3", "0"] },
    { fromByte: 250, packets: [] },
  ])("continues after $fromByte bytes", async ({ fromByte, packets }) => {
    const h = await ready(keeps);
    const got = collect();
    const done = h.session.download("mine.raw", { fromByte, onPacket: got.onPacket });
    await pass(500);
    await done;
    expect(got.bytes()).toEqual(AUDIO.subarray(fromByte));
    expect(asked(h.note()).map((request) => request.split("#")[3])).toEqual(packets);
  });

  it("refuses to continue from more bytes than the recording has", async () => {
    const h = await ready(keeps);
    const done = expect(
      h.session.download("mine.raw", { fromByte: 251, onPacket: collect().onPacket }),
    ).rejects.toThrow("not from this recording");
    await pass(500);
    await done;
  });

  it("gives up on a Note that stops sending, and tells it to stop", async () => {
    const h = await ready((note) => {
      keeps(note);
      note.sendsFiles = false;
    });
    const failed = expect(h.session.download("mine.raw", { onPacket: () => {} })).rejects.toThrow(
      "stopped sending",
    );
    await pass(10_000);
    await failed;
    expect(asked(h.note())).toHaveLength(4);
    expect(h.note().sent.at(-1)).toBe("filecmd");
  });

  it("stops on abort", async () => {
    const h = await ready(keeps);
    const abort = new AbortController();
    const onPacket = vi.fn(() => abort.abort());
    const failed = expect(
      h.session.download("mine.raw", { onPacket, signal: abort.signal }),
    ).rejects.toThrow("aborted");
    await pass(500);
    await failed;
    expect(onPacket).toHaveBeenCalledTimes(1);
    expect(asked(h.note())).toEqual(["opusfile#0#1#1#0#0"]);
    expect(h.note().sent.at(-1)).toBe("filecmd");
  });

  it("stops for a button press, before answering it", async () => {
    const h = await ready(keeps);
    const onPacket = vi.fn(() => {
      h.note().say("*DEV#devrec#1#0#0#");
    });
    const failed = expect(h.session.download("mine.raw", { onPacket })).rejects.toThrow(
      "started recording",
    );
    await pass(500);
    await failed;
    expect(h.note().sent.slice(-2)).toEqual(["filecmd", "record#1#0#1"]);
    expect(h.kinds()).toEqual(["ready", "recording"]);
  });

  it("stops for a recording started from the app", async () => {
    const h = await ready(keeps);
    let started: Promise<void> | undefined;
    const onPacket = vi.fn(() => {
      started = h.session.start(2);
    });
    const failed = expect(h.session.download("mine.raw", { onPacket })).rejects.toThrow(
      "A recording started",
    );
    await pass(500);
    await failed;
    await started;
    expect(h.note().sent.slice(-2)).toEqual(["filecmd", "record#1#2#1"]);
  });

  it("takes audio arriving unannounced as a recording, and gives way to it", async () => {
    const h = await ready((note) => {
      keeps(note);
      note.sendsFiles = false;
    });
    const failed = expect(h.session.download("mine.raw", { onPacket: () => {} })).rejects.toThrow(
      "started recording",
    );
    await pass(500);
    h.note().audio(2);
    await failed;
    expect(h.packets()).toBe(2);
    expect(h.note().sent).toContain("filecmd");
  });

  it("fails when the link drops, without ending the session", async () => {
    const h = await ready((note, attempt) => {
      keeps(note);
      note.sendsFiles = attempt > 0;
    });
    const failed = expect(h.session.download("mine.raw", { onPacket: () => {} })).rejects.toThrow(
      "lost",
    );
    await pass(500);
    h.note().drop();
    await failed;
    await pass(3000);
    expect(h.kinds()).toEqual(["ready", "lost", "ready"]);
  });

  it("refuses a second transfer at the same time", async () => {
    const h = await ready(keeps);
    const first = h.session.findStored("mine.raw");
    await expect(h.session.findStored("mine.raw")).rejects.toThrow("already sending");
    await pass(500);
    await first;
  });
});

describe("storedPackets", () => {
  const packet = (size: number, toc: number) => {
    const out = new Uint8Array(size).fill(0x55);
    out[0] = toc;
    return out;
  };
  const file = (...packets: Uint8Array[]) => Uint8Array.from(packets.flatMap((p) => [...p]));

  it("cuts mono files at 40 bytes and stereo files at 80", () => {
    const mono = [packet(40, 0xb8), packet(40, 0xb8), packet(40, 0xb8), packet(40, 0xb8)];
    const stereo = [packet(80, 0xbc), packet(80, 0xbc)];
    expect(storedPackets(file(...mono))).toEqual(mono);
    expect(storedPackets(file(...stereo))).toEqual(stereo);
  });

  it("rejects bytes that are not 20 ms packets", () => {
    for (const bytes of [new Uint8Array(0), packet(41, 0xb8), packet(80, 0xb0)]) {
      expect(() => storedPackets(bytes)).toThrow("20 ms");
    }
  });
});

describe("crc32", () => {
  it("is the CRC-32 of zlib", () => {
    expect(crc32(new TextEncoder().encode("123456789"))).toBe(3421780262);
    expect(crc32(AUDIO)).toBe(zlibCrc32(AUDIO));
  });
});

it("deletes only the verified version and confirms absence", async () => {
  const h = await ready(keeps);
  const file = {
    name: "mine.raw",
    size: AUDIO.length,
    crc: zlibCrc32(AUDIO),
    start: 1001,
    end: 2001,
  };
  const changed = expect(h.session.deleteStored({ ...file, crc: 0 })).rejects.toThrow("changed");
  await pass(1000);
  await changed;
  expect(h.note().sent).not.toContain("delfile");
  const result = h.session.deleteStored(file);
  await pass(2000);
  await result;
  expect([...h.note().stored.keys()]).toEqual(["someone-elses.raw"]);
});

it("quarantines malformed metadata without hiding other recordings", async () => {
  const h = await ready((note) => {
    keeps(note);
    note.times.set("mine.raw", { start: -1, end: 0 });
  });
  const reading = h.session.storage();
  await pass(500);
  const { files } = await reading;
  expect(files).toMatchObject([
    { name: "someone-elses.raw", size: 80 },
    { name: "mine.raw", crc: null },
  ]);
});

it("reconciles a lost delete acknowledgement without sending a second command", async () => {
  const h = await ready(keeps);
  const file = {
    name: "mine.raw",
    size: AUDIO.length,
    crc: zlibCrc32(AUDIO),
    start: 1001,
    end: 2001,
  };
  const original = h.note().say.bind(h.note());
  vi.spyOn(h.note(), "say").mockImplementation((text) => {
    if (!text.startsWith("*DEV#delfile#")) original(text);
  });
  const failure = expect(h.session.deleteStored(file)).rejects.toThrow("unconfirmed");
  await pass(5000);
  await failure;
  const retried = h.session.deleteStored(file);
  await pass(600);
  await retried;
  expect(h.note().sent.filter((cmd) => cmd === "delfile")).toHaveLength(1);
});
