import { describe, expect, it, vi } from "vitest";
import { mobileStorage, type NativeStorage } from "./mobile-storage.js";
import { BluetoothReturnTimeout } from "./mobile-wifi.js";
import { FakeNote } from "@hyperlapse122/genspark-note-node/fake-note";
import { FakeAp, WIFI_REPLY } from "@hyperlapse122/genspark-note-node/fake-wifi";

function bridge(wifi?: Parameters<typeof mobileStorage>[1]) {
  const note = new FakeNote();
  const link = note.link();
  let operation: string | undefined;
  let listener: Parameters<NativeStorage["addListener"]>[1] | undefined;
  const send = async (_id: string, frame: string) => link.write(new TextEncoder().encode(frame));
  const native = {
    addListener: vi.fn((_event, receive) => {
      listener = receive;
      return {
        remove: () => {
          listener = undefined;
        },
      };
    }),
    beginStorage: vi.fn(async (id) => {
      operation = id;
    }),
    manageNote: vi.fn<NativeStorage["manageNote"]>(async (id, _owner, _device, action) => {
      const reply = action === "reset" ? "*DEV#default#0#" : "*DEV#unbound#0#0#";
      listener?.({ id, bytes: Array.from(new TextEncoder().encode(reply)) });
    }),
    sendStorage: vi.fn(send),
    endStorage: vi.fn(async () => {
      operation = undefined;
    }),
    appendStored: vi.fn<NativeStorage["appendStored"]>(),
    finishStored: vi.fn<NativeStorage["finishStored"]>(async () => ({
      uri: "file:///cache/note.opus",
      durationMs: 60,
    })),
  } satisfies NativeStorage;
  link.onNotify((bytes) => {
    if (operation) listener?.({ id: operation, bytes: Array.from(bytes) });
  });
  const interrupt = () => {
    if (operation) listener?.({ id: operation, error: "The link to the Note was lost." });
  };
  return { api: mobileStorage(native, wifi), native, note, send, interrupt };
}

function frames(size: number) {
  return Uint8Array.from({ length: size * 3 }, (_, i) =>
    i % size === 0 ? (size === 40 ? 0xb8 : 0xbc) : 0x55,
  );
}

describe("mobile Note storage", () => {
  it("returns the inventory over the native event channel", async () => {
    const { api, note } = bridge();
    note.stored.set("mine.opus", frames(40));
    const storage = await api.storage();
    expect(storage).toMatchObject({
      freeKB: 1024,
      totalKB: 2048,
      files: [{ name: "mine.opus", size: 120, start: 1000, end: 2000 }],
    });
  });

  it.each([40, 80])(
    "verifies and writes %i-byte frames across BLE packet boundaries",
    async (size) => {
      const { api, native, note } = bridge();
      const stored = frames(size);
      note.stored.set("mine.opus", stored);
      note.damaged = 1;
      await expect(api.importStored("mine.opus")).resolves.toEqual({
        uri: "file:///cache/note.opus",
        durationMs: 60,
        file: {
          name: "mine.opus",
          size: size * 3,
          crc: expect.any(Number),
          start: 1000,
          end: 2000,
        },
      });
      const writes = native.appendStored.mock.calls;
      expect(writes.flatMap(([, bytes]) => bytes)).toEqual(Array.from(stored));
      expect(
        writes.map(([, , frameSize, name, received, total]) => ({
          frameSize,
          name,
          received,
          total,
        })),
      ).toEqual(
        Array.from({ length: Math.ceil(stored.length / 100) }, (_, index) => ({
          frameSize: size,
          name: "mine.opus",
          received: Math.min((index + 1) * 100, stored.length),
          total: stored.length,
        })),
      );
      expect(note.sent).toContain("opusfile#1#0#1#0#0");
      expect(native.finishStored).toHaveBeenCalledOnce();
      expect(native.endStorage).toHaveBeenCalledWith(expect.any(String), false);
    },
  );

  it("discards staging when the complete file checksum differs from the inventory", async () => {
    const { api, native, note, send } = bridge();
    note.stored.set("mine.opus", frames(80));
    native.sendStorage.mockImplementation(async (id, command) => {
      if (command === "*APP#opusfile#0#0#1#0#0#") {
        const changed = frames(80);
        changed[1] = 0x54;
        note.stored.set("mine.opus", changed);
      }
      await send(id, command);
    });
    await expect(api.importStored("mine.opus")).rejects.toThrow("checksum");
    expect(native.finishStored).not.toHaveBeenCalled();
    expect(native.endStorage).toHaveBeenCalledWith(expect.any(String), true);
  });

  it("discards staging when the file is shorter than listed", async () => {
    const { api, native, note, send } = bridge();
    note.stored.set("mine.opus", frames(80));
    native.sendStorage.mockImplementation(async (id, command) => {
      if (command === "*APP#opusfile#0#0#1#0#0#") {
        note.stored.set("mine.opus", frames(40));
      }
      await send(id, command);
    });
    await expect(api.importStored("mine.opus")).rejects.toThrow("size");
    expect(native.finishStored).not.toHaveBeenCalled();
  });

  it("reports an unknown format outcome if the link drops after the ACK", async () => {
    const { api, native, note, send, interrupt } = bridge();
    native.sendStorage.mockImplementation(async (id, command) => {
      await send(id, command);
      note.say("*DEV#format#0#");
      interrupt();
    });
    await expect(api.formatStorage()).rejects.toThrow("outcome is unknown");
    expect(native.sendStorage).toHaveBeenCalledExactlyOnceWith(expect.any(String), "*APP#format#");
  });

  const candidate = {
    id: "recording-id",
    name: "mine.opus",
    ownerId: "owner",
    deviceId: "note",
    sn: 0,
    startedAt: 1_000_000,
    endedAt: 2_000_000,
  };

  it("only opens recovery for the expected account and device and returns the verified fingerprint", async () => {
    const { api, native, note } = bridge();
    note.stored.set(candidate.name, frames(40));
    await expect(api.recoverStored(candidate, "other")).rejects.toThrow("owner");
    expect(native.beginStorage).not.toHaveBeenCalled();
    await expect(api.recoverStored(candidate, "owner")).resolves.toMatchObject({
      durationMs: 60,
      file: { name: candidate.name, start: 1000, end: 2000, crc: expect.any(Number), size: 120 },
    });
    expect(native.beginStorage).toHaveBeenCalledWith(
      expect.any(String),
      false,
      "owner",
      "note",
      undefined,
    );
  });

  it("does not fetch a same-name file from a different recording time", async () => {
    const { api, note, native } = bridge();
    note.stored.set(candidate.name, frames(40));
    await expect(
      api.recoverStored({ ...candidate, startedAt: 1_010_000 }, "owner"),
    ).rejects.toThrow("metadata");
    expect(note.sent.some((frame) => frame.startsWith("opusfile"))).toBe(false);
    expect(native.finishStored).not.toHaveBeenCalled();
  });

  it("does not open storage without a confirmed end or fetch an overlong Note recording", async () => {
    const { api, native, note } = bridge();
    const { endedAt: _endedAt, ...unfinished } = candidate;
    await expect(api.recoverStored(unfinished, "owner")).rejects.toThrow("confirmed end");
    expect(native.beginStorage).not.toHaveBeenCalled();
    note.stored.set(candidate.name, frames(40));
    await expect(api.recoverStored({ ...candidate, endedAt: 1_900_000 }, "owner")).rejects.toThrow(
      "metadata",
    );
    expect(note.sent.some((frame) => frame.startsWith("opusfile"))).toBe(false);
  });

  it.each([true, false])(
    "resumes only an unchanged verified prefix (same file %s)",
    async (same) => {
      const { api, note, native, interrupt } = bridge();
      const data = frames(80);
      note.stored.set(candidate.name, data);
      native.appendStored.mockImplementationOnce(async () => interrupt());
      await expect(api.recoverStored(candidate, "owner")).rejects.toThrow();
      if (!same) data[1] = 0x33;
      native.appendStored.mockClear();
      note.sent.length = 0;
      await api.recoverStored(candidate, "owner");
      expect(note.sent.find((frame) => frame.startsWith("opusfile"))).toBe(
        same ? "opusfile#0#0#2#0#0" : "opusfile#0#0#1#0#0",
      );
      expect(native.appendStored.mock.calls.flatMap(([, bytes]) => bytes)).toEqual([...data]);
    },
  );

  it("cancels recovery without finalizing when recording takes priority", async () => {
    const { api, note, native } = bridge();
    const stop = new AbortController();
    note.stored.set(candidate.name, frames(80));
    native.appendStored.mockImplementationOnce(async () => stop.abort());
    await expect(api.recoverStored(candidate, "owner", stop.signal)).rejects.toThrow("cancelled");
    expect(native.finishStored).not.toHaveBeenCalled();
    expect(native.endStorage).toHaveBeenCalledWith(expect.any(String), true);
  });

  function fastFixture(
    kind: "complete" | "partial" | "denied" | "join-failed" | "changed" | "corrupt" | "cancel",
  ) {
    const stored = new Uint8Array(1_000_000).fill(0x55);
    for (let index = 0; index < stored.length; index += 40) stored[index] = 0xb8;
    const wifiBytes = stored.slice();
    if (kind === "corrupt") wifiBytes[1] = 0x54;
    const ap = new FakeAp(wifiBytes);
    ap.packetBytes = 50_003;
    ap.chunk = 16_384;
    if (kind === "join-failed") ap.join = "fail";
    if (kind === "partial" || kind === "changed") ap.stallAfter = 1;
    const stop = new AbortController();
    const prepare = vi.fn(async () => kind !== "denied");
    const waitForBluetooth = vi.fn(async () => {
      expect(ap.joined).toBe(false);
      if (kind === "changed") stored[1] = 0x51;
    });
    const fixture = bridge({ prepare, waitForBluetooth, session: () => ap });
    fixture.note.wifiReply = WIFI_REPLY;
    fixture.note.stored.set("other.opus", frames(40));
    fixture.note.stored.set(candidate.name, stored);
    fixture.note.times.set(candidate.name, { start: 1000, end: 2000 });
    fixture.note.packetBytes = 24_480;
    fixture.note.notifyBytes = 1024;
    const scratch = new Uint8Array(stored.length);
    const close = vi.fn();
    let offset = 0;
    const fast = {
      spool: () => ({
        write(bytes: Uint8Array) {
          scratch.set(bytes, offset);
          offset += bytes.length;
        },
        read: (at: number, count: number) => scratch.slice(at, at + count),
        close,
      }),
      handoff: vi.fn(),
      progress: vi.fn(() => {
        if (kind === "cancel") stop.abort();
      }),
    };
    const run = () => fixture.api.recoverStored(candidate, "owner", stop.signal, fast);
    const written = () => {
      const id = fixture.native.finishStored.mock.calls[0]?.[0];
      return Buffer.concat(
        fixture.native.appendStored.mock.calls.flatMap(([writtenId, bytes]) =>
          writtenId === id ? [Buffer.from(bytes)] : [],
        ),
      );
    };
    const ble = () => fixture.note.sent.filter((frame) => frame.startsWith("opusfile"));
    return { ...fixture, ap, ble, close, fast, prepare, run, stored, waitForBluetooth, written };
  }

  it.each(["complete", "partial", "denied", "join-failed", "corrupt"] as const)(
    "recovers byte-identical audio when Wi-Fi is %s",
    async (kind) => {
      vi.useFakeTimers();
      try {
        const f = fastFixture(kind);
        const completed = expect(f.run()).resolves.toMatchObject({
          file: { name: candidate.name, size: f.stored.length },
        });
        await vi.advanceTimersByTimeAsync(7000);
        await completed;
        expect(f.written().equals(f.stored)).toBe(true);
        expect(f.native.finishStored).toHaveBeenCalledOnce();
        expect(f.prepare).toHaveBeenCalledOnce();
        expect(f.ap.joined).toBe(false);
        if (kind === "complete") {
          expect(f.ble()).toEqual([]);
        } else if (kind === "partial") {
          // Packet 1 determines the BLE packet size. The suffix starts inside packet 3.
          expect(f.ble().slice(0, 2)).toEqual(["opusfile#0#1#1#0#0", "opusfile#0#1#3#0#0"]);
        } else {
          expect(f.ble().slice(0, 2)).toEqual(["opusfile#0#1#1#0#0", "opusfile#0#1#2#0#0"]);
        }
        if (kind === "denied") {
          expect(f.note.sent).not.toContain("wifi#1");
          expect(f.waitForBluetooth).not.toHaveBeenCalled();
        } else {
          if (kind === "join-failed") expect(f.note.sent).toContain("wifi#0");
          else expect(f.ap.written).toContain("*APP#wifi#0#");
          expect(f.close).toHaveBeenCalledOnce();
        }
      } finally {
        vi.useRealTimers();
      }
    },
  );

  it.each(["changed", "cancel"] as const)(
    "discards the staged copy if the file is %s",
    async (kind) => {
      vi.useFakeTimers();
      try {
        const f = fastFixture(kind);
        const completed = expect(f.run()).rejects.toThrow(
          kind === "changed" ? "changed" : "cancelled",
        );
        await vi.advanceTimersByTimeAsync(7000);
        await completed;
        expect(f.ap.joined).toBe(false);
        expect(f.close).toHaveBeenCalledOnce();
        expect(f.ble()).toEqual([]);
        expect(f.native.finishStored).not.toHaveBeenCalled();
      } finally {
        vi.useRealTimers();
      }
    },
  );

  it("keeps verified Wi-Fi bytes for a late Bluetooth reconnect in the same recovery", async () => {
    vi.useFakeTimers();
    try {
      const f = fastFixture("partial");
      f.waitForBluetooth.mockRejectedValueOnce(
        new BluetoothReturnTimeout("Bluetooth did not return"),
      );
      const interrupted = expect(f.run()).rejects.toThrow("Bluetooth did not return");
      await vi.advanceTimersByTimeAsync(7000);
      await interrupted;
      expect(f.close).not.toHaveBeenCalled();
      expect(f.ble()).toEqual([]);

      await f.run();
      expect(f.ap.joins).toBe(1);
      expect(f.ble().slice(0, 2)).toEqual(["opusfile#0#1#1#0#0", "opusfile#0#1#3#0#0"]);
      expect(f.written().equals(f.stored)).toBe(true);
      expect(f.close).toHaveBeenCalledOnce();
    } finally {
      vi.useRealTimers();
    }
  });

  it("keeps short recovery and manual imports on Bluetooth", async () => {
    const prepare = vi.fn(async () => true);
    const { api, note } = bridge({
      prepare,
      waitForBluetooth: vi.fn(),
      session: vi.fn(),
    });
    note.stored.set(candidate.name, frames(40));
    const fast = { spool: vi.fn(), progress: vi.fn(), handoff: vi.fn() };
    await api.recoverStored(candidate, "owner", new AbortController().signal, fast);
    await api.importStored(candidate.name);
    expect(prepare).not.toHaveBeenCalled();
    expect(note.sent).not.toContain("wifi#1");
  });
});

it("scopes cleanup to one owner, peripheral and exact filename and honors cancellation", async () => {
  const { api, note, native } = bridge();
  note.stored.set("test.raw", frames(40));
  const [file] = (await api.storage()).files;
  if (!file) throw new Error("Missing test recording");
  await expect(api.deleteStored(file, "me", "peripheral", AbortSignal.abort())).rejects.toThrow();
  expect(note.sent).not.toContain("delfile");
  await api.deleteStored(file, "me", "peripheral");
  expect(native.beginStorage).toHaveBeenLastCalledWith(
    expect.any(String),
    false,
    "me",
    "peripheral",
    "test.raw",
  );
  expect(note.stored.size).toBe(0);
});

it.each(["reset", "unbind"] as const)(
  "only sends a scoped %s once on an empty Note",
  async (action) => {
    const { native, api, note } = bridge();
    const signal = new AbortController().signal;
    note.stored.set("keep.raw", frames(40));
    expect(await api.manage(action, "me", "target", signal)).toBe("notEmpty");
    expect(native.manageNote).not.toHaveBeenCalled();
    note.stored.clear();
    await expect(api.manage(action, "me", "target", AbortSignal.abort())).rejects.toThrow();
    expect(await api.manage(action, "me", "target", signal)).toBe("confirmed");
    expect(native.manageNote).toHaveBeenCalledExactlyOnceWith(
      expect.any(String),
      "me",
      "target",
      action,
    );
  },
);
