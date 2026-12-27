import { crc32 } from "node:zlib";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { FastDownloadOptions } from "@hyperlapse122/genspark-note-protocol/contract";
import { type FakeNote, pass, ready, records, streaming, trackWebCrypto } from "./fake-note.js";
import { FakeAp, PASSWORD, WIFI_REPLY } from "./fake-wifi.js";

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "Date"] });
  trackWebCrypto();
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

/** 250 bytes, so three Wi-Fi packets of 100. It holds text that a parser could take for a header. */
const AUDIO = Uint8Array.from({ length: 250 }, (_, i) => (i * 7) & 0xff);
AUDIO.set(new TextEncoder().encode("*DEV#filect#1#9#9#9#9#"), 40);

async function setup(script: (note: FakeNote, attempt: number) => void = () => {}) {
  const ap = new FakeAp(AUDIO);
  const h = await ready((note, attempt) => {
    note.stored.set("someone-elses.raw", new Uint8Array(80).fill(9));
    note.stored.set("mine.raw", AUDIO);
    note.wifiReply = WIFI_REPLY;
    script(note, attempt);
  });
  const parts: Uint8Array[] = [];
  const bytes = () => Uint8Array.from(parts.flatMap((part) => [...part]));
  const onPacket: FastDownloadOptions["onPacket"] = (data) => void parts.push(data.slice());
  const fast = (options: Partial<FastDownloadOptions> = {}) =>
    h.session.downloadFast("mine.raw", {
      network: ap.network,
      openTcp: ap.openTcp,
      onPacket,
      ...options,
    });
  /** The outcome as a value, so that a rejection is never left unhandled while the clock runs. */
  const outcome = <T>(promise: Promise<T>) =>
    promise.then(
      (value) => ({ value, error: null }),
      (error: Error) => ({ value: null, error }),
    );
  const sent = () => h.notes.flatMap((note) => note.sent);
  return { ...h, ap, fast, outcome, onPacket, bytes, sent };
}

type Setup = Awaited<ReturnType<typeof setup>>;

/** The network is as it was, the socket is shut, and the Note is usable over Bluetooth again. */
async function expectSettled(h: Setup) {
  expect(h.ap.joined).toBe(false);
  expect(h.ap.open).toBe(false);
  expect(h.kinds()).not.toContain("lost");
  expect(h.kinds()).not.toContain("failed");
  expect(JSON.stringify([h.events, h.sent()])).not.toContain(PASSWORD);
}

describe("downloadFast", () => {
  it("delivers the file over the Note's Wi-Fi, then switches it off and returns", async () => {
    const h = await setup();
    const done = h.outcome(h.fast());
    await pass(5000);
    expect((await done).value).toEqual({
      size: 250,
      crc: crc32(AUDIO),
      start: 1001,
      end: 2001,
    });
    expect(h.bytes()).toEqual(AUDIO);
    expect(h.ap.written).toEqual(["*APP#filect#0#1#1#0#0#", "*APP#wifi#0#"]);
    expect(h.sent().filter((s) => s.startsWith("wifi"))).toEqual(["wifi#1"]);
    expect(h.connect).toHaveBeenCalledTimes(2);
    expect(h.kinds()).toEqual(["ready", "ready"]);
    await expectSettled(h);
  });

  it("reads the stream however the socket splits it", async () => {
    const h = await setup();
    h.ap.chunk = 1;
    const done = h.outcome(h.fast());
    await pass(5000);
    expect((await done).error).toBeNull();
    expect(h.bytes()).toEqual(AUDIO);
  });

  it("reopens a Bluetooth link that did not drop", async () => {
    const h = await setup((note) => (note.wifiDrops = false));
    const first = h.note();
    const done = h.outcome(h.fast());
    await pass(5000);
    expect((await done).error).toBeNull();
    expect(first.closedBy).toBe("local");
    expect(h.kinds()).toEqual(["ready", "ready"]);
  });

  it.each([30, 100, 230])("delivers what follows byte %i", async (fromByte) => {
    const h = await setup();
    const done = h.outcome(h.fast({ fromByte }));
    await pass(5000);
    expect((await done).error).toBeNull();
    expect(h.bytes()).toEqual(AUDIO.subarray(fromByte));
  });

  it("leaves Wi-Fi alone when nothing is left to deliver", async () => {
    const h = await setup();
    const done = h.outcome(h.fast({ fromByte: 250 }));
    await pass(500);
    expect((await done).error).toBeNull();
    expect(h.ap.joins).toBe(0);
    expect(h.sent()).not.toContain("wifi#1");
  });

  it("refuses to continue from more bytes than the recording has", async () => {
    const h = await setup();
    const done = h.outcome(h.fast({ fromByte: 251 }));
    await pass(500);
    expect((await done).error?.message).toContain("not from this recording");
    expect(h.ap.joins).toBe(0);
  });

  it("asks again for a packet that fails its CRC", async () => {
    const h = await setup();
    h.ap.damaged = 1;
    const done = h.outcome(h.fast());
    await pass(5000);
    expect((await done).error).toBeNull();
    expect(h.bytes()).toEqual(AUDIO);
    expect(h.ap.written.slice(0, 2)).toEqual(["*APP#filect#0#1#1#0#0#", "*APP#filect#1#1#1#0#0#"]);
  });

  it("gives up on data that stays damaged, and stops the transfer", async () => {
    const h = await setup();
    h.ap.damaged = 99;
    const done = h.outcome(h.fast());
    await pass(5000);
    expect((await done).error?.message).toContain("damaged");
    expect(h.ap.written.slice(-2)).toEqual(["*APP#filecmd#0#", "*APP#wifi#0#"]);
    await expectSettled(h);
  });

  it("repeats a request that nothing answered within a second", async () => {
    const h = await setup();
    h.ap.deaf = 1;
    const done = h.outcome(h.fast());
    await pass(5000);
    expect((await done).error).toBeNull();
    expect(h.ap.written.filter((f) => f.includes("filect"))).toHaveLength(2);
    expect(h.bytes()).toEqual(AUDIO);
  });

  it("fails after 5 seconds of silence, and BLE continues from the same byte", async () => {
    const h = await setup();
    h.ap.stallAfter = 1;
    const done = h.outcome(h.fast());
    await pass(4500);
    expect(h.ap.joined).toBe(true);
    await pass(5000);
    expect((await done).error?.message).toContain("stopped sending");
    expect(h.ap.written.slice(-2)).toEqual(["*APP#filecmd#0#", "*APP#wifi#0#"]);
    await expectSettled(h);

    const rest = h.outcome(
      h.session.download("mine.raw", { fromByte: h.bytes().length, onPacket: h.onPacket }),
    );
    await pass(500);
    expect((await rest).error).toBeNull();
    expect(h.bytes()).toEqual(AUDIO);
  });

  it("switches Wi-Fi off over Bluetooth after a failed join, and keeps the password out", async () => {
    const h = await setup((note) => (note.wifiDrops = false));
    h.ap.join = "fail";
    const done = h.outcome(h.fast());
    await pass(5000);
    const { error } = await done;
    expect(error?.message).toBe("Could not join the Note's Wi-Fi.");
    expect(`${error?.stack}${error?.cause}`).not.toContain(PASSWORD);
    expect(h.sent().filter((s) => s.startsWith("wifi"))).toEqual(["wifi#1", "wifi#0"]);
    await expectSettled(h);
  });

  it("does not quote an unreadable Wi-Fi reply", async () => {
    const h = await setup((note) => (note.wifiReply = `*DEV#wifi#1#x#1#x#1#net#${PASSWORD}#`));
    const done = h.outcome(h.fast());
    await pass(5000);
    expect((await done).error?.message).toBe("The Note's Wi-Fi reply is unreadable.");
    expect(h.ap.joins).toBe(0);
  });

  it("fails when the socket never opens", async () => {
    const h = await setup();
    h.ap.tcp = "hang";
    const done = h.outcome(h.fast());
    await pass(20_000);
    expect((await done).error?.message).toContain("did not accept");
    await expectSettled(h);
  });

  it("refuses a Note that cannot send over Wi-Fi", async () => {
    const h = await setup();
    h.ap.join = "fail";
    await h.session.disconnect();
    const again = h.session.connect({
      handle: "x",
      address: "x" as never,
      sku: "602",
      protocol: 24,
      abilities: 0x80000000,
      rssi: -60,
    });
    await pass(500);
    await again;
    const done = h.outcome(h.fast());
    await pass(500);
    expect((await done).error?.message).toContain("cannot send over Wi-Fi");
    expect(h.sent()).not.toContain("wifi#1");
  });

  it("reports the former network not coming back, and still succeeds", async () => {
    const h = await setup();
    h.ap.leaveFails = true;
    const onRestoreFailed = vi.fn();
    const done = h.outcome(h.fast({ onRestoreFailed }));
    await pass(5000);
    expect((await done).error).toBeNull();
    expect(onRestoreFailed).toHaveBeenCalledOnce();
  });

  it("reports the link as lost if the Note does not come back", async () => {
    const h = await setup();
    h.connect.mockImplementation(async () => {
      throw new Error("out of range");
    });
    const done = h.outcome(h.fast());
    await pass(29_000);
    expect(h.kinds()).toEqual(["ready"]);
    await pass(5000);
    expect((await done).error).toBeNull();
    expect(h.kinds()).toEqual(["ready", "lost"]);
    expect(h.ap.joined).toBe(false);
  });

  it("is the only storage call while it runs", async () => {
    const h = await setup();
    h.ap.stallAfter = 1;
    const done = h.outcome(h.fast());
    await pass(500);
    await expect(h.session.findStored("mine.raw")).rejects.toThrow("already sending");
    await expect(h.fast()).rejects.toThrow("already sending");
    await pass(10_000);
    await done;
  });
});

/** Each leaves `downloadFast` waiting at one step. */
const STAGES: [string, (h: Setup) => Partial<FastDownloadOptions>][] = [
  ["listing", () => ({})],
  [
    "waiting for the Wi-Fi reply",
    (h) => {
      h.note().wifiReply = null;
      return {};
    },
  ],
  [
    "joining",
    (h) => {
      h.ap.join = "hang";
      return {};
    },
  ],
  [
    "opening the socket",
    (h) => {
      h.ap.tcp = "hang";
      return {};
    },
  ],
  [
    "transferring",
    (h) => {
      h.ap.stallAfter = 1;
      return {};
    },
  ],
  ["writing a packet out", () => ({ onPacket: () => new Promise<void>(() => {}) })],
];

describe.each(STAGES)("cancelled while %s", (stage, arrange) => {
  /** Listing is over within microtasks, so it is cancelled before the clock moves. */
  const reach = () => (stage === "listing" ? Promise.resolve() : pass(500));

  it("by abort: rejects and puts everything back", async () => {
    const h = await setup();
    const abort = new AbortController();
    const done = h.outcome(h.fast({ ...arrange(h), signal: abort.signal }));
    await reach();
    abort.abort();
    await pass(8000);
    expect((await done).error?.name).toBe("AbortError");
    await expectSettled(h);
  });

  it("by a new recording: rejects, puts everything back, then records", async () => {
    const h = await setup();
    const done = h.outcome(h.fast(arrange(h)));
    await reach();
    const started = h.outcome(h.session.start(2));
    await pass(4000);
    await streaming(h, 4000);
    expect((await done).error?.message).toBe("A recording started.");
    expect((await started).error).toBeNull();
    expect(records(h.note())).toEqual(["record#1#2#1"]);
    expect(h.kinds().at(-1)).toBe("recording");
    await expectSettled(h);
  });
});

describe("a transfer and the rest of the session", () => {
  it("does not fail a download that is already complete", async () => {
    const h = await setup();
    const abort = new AbortController();
    const onPacket = vi.fn((_: Uint8Array, packet: number, total: number) => {
      if (packet === total) abort.abort();
    });
    const done = h.outcome(h.fast({ onPacket, signal: abort.signal }));
    await pass(5000);
    expect((await done).value?.size).toBe(250);
    await expectSettled(h);
  });

  it("says why it was cancelled, whatever the adapter threw", async () => {
    const h = await setup();
    h.ap.network.join = (_, __, signal) =>
      new Promise((_resolve, reject) =>
        signal.addEventListener("abort", () => reject(new Error("osascript failed."))),
      );
    const abort = new AbortController();
    const done = h.outcome(h.fast({ signal: abort.signal }));
    await pass(500);
    abort.abort();
    await pass(8000);
    expect((await done).error?.name).toBe("AbortError");
  });

  it("gives way to the Note's button, and keeps that link", async () => {
    const h = await setup((note) => (note.wifiDrops = false));
    h.ap.stallAfter = 1;
    const note = h.note();
    const done = h.outcome(h.fast());
    await pass(500);
    note.say("*DEV#devrec#1#0#0#");
    await pass(1000);
    expect((await done).error?.message).toBe("The Note started recording.");
    expect(records(note)).toEqual(["record#1#0#1"]);
    expect(note.closedBy).toBeNull();
    expect(h.ap.joined).toBe(false);
    expect(h.kinds()).toEqual(["ready", "recording"]);
    // A loss later on that link is a real one.
    note.drop();
    await pass(100);
    expect(h.kinds().at(-1)).toBe("lost");
  });

  it("does not start a recording that was stopped while Wi-Fi was being left", async () => {
    const h = await setup();
    h.ap.stallAfter = 1;
    const done = h.outcome(h.fast());
    await pass(500);
    const started = h.outcome(h.session.start(2));
    await h.session.stop();
    await pass(8000);
    await done;
    expect((await started).error?.message).toBe("The recording was stopped.");
    expect(h.sent().filter((s) => s.startsWith("record"))).toEqual([]);
  });

  it("restores the network before a disconnect resolves", async () => {
    const h = await setup();
    h.ap.stallAfter = 1;
    const done = h.outcome(h.fast());
    await pass(500);
    const disconnected = h.session.disconnect();
    await pass(1000);
    await disconnected;
    expect(h.ap.joined).toBe(false);
    expect((await done).error?.message).toBe("Disconnected.");
    await pass(60_000);
    expect(h.connect).toHaveBeenCalledTimes(1);
  });
});
