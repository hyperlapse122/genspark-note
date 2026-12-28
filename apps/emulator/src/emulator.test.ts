import { connect } from "node:net";
import type { NoteEvent, NoteTransport } from "@hyperlapse122/genspark-note-protocol/contract";
import { KEYS } from "@hyperlapse122/genspark-note-protocol/fake-note";
import { storedPackets } from "@hyperlapse122/genspark-note-protocol/storage";
import { createNoteSession, openTcp } from "@hyperlapse122/genspark-note-node";
import { afterAll, afterEach, describe, expect, it, vi } from "vitest";
import { startNoteBridge } from "./bridge.js";
import { createBridgeTransport } from "./client.js";
import { emulatorNetwork, type EmulatorEvent, type EmulatorOptions, NoteEmulator, withEmulator } from "./index.js";
import { TONE } from "./tone.js";

const cleanups: (() => unknown)[] = [];
async function cleanUp() {
  vi.useRealTimers();
  for (const cleanup of cleanups.splice(0).reverse()) await cleanup();
}

const recordings = [
  { name: "first.raw", bytes: new Uint8Array(5000).map((_, i) => i % 251), start: 1000, end: 1010 },
  { name: "second.raw", bytes: new Uint8Array(70_000).map((_, i) => i % 241), start: 2000, end: 2035 },
];

function create(options: EmulatorOptions = {}) {
  const note = new NoteEmulator(options);
  cleanups.push(() => note.close());
  return note;
}

async function discover(transport: NoteTransport) {
  const stop = new AbortController();
  return new Promise<Parameters<Parameters<NoteTransport["scan"]>[0]>[0]>((resolve, reject) => {
    transport.scan((found) => {
      stop.abort();
      resolve(found);
    }, stop.signal).catch(reject);
  });
}

const reach = {
  "in process": async (note: NoteEmulator) => note.transport(),
  "over the bridge": async (note: NoteEmulator) => {
    const bridge = await startNoteBridge(note);
    cleanups.push(bridge.close);
    return createBridgeTransport(bridge);
  },
};

describe("the SDK", () => {
  afterAll(cleanUp);

  // Reconnects take seconds, so these run side by side and clean up together.
  describe.concurrent.each(Object.entries(reach))("an SDK session %s", (_, transportTo) => {
    async function connected(options: EmulatorOptions = {}, bind = false) {
      const note = create(options);
      const transport = await transportTo(note);
      const session = createNoteSession(transport, KEYS);
      cleanups.push(() => session.disconnect());
      const events: NoteEvent[] = [];
      session.onEvent((event) => events.push(event));
      const target = await discover(transport);
      await session.connect(target, { bind });
      const seen = (kind: NoteEvent["kind"]) => events.filter((event) => event.kind === kind);
      const live = () =>
        Buffer.concat(events.flatMap((event) => (event.kind === "packets" ? event.packets : [])));
      return { note, session, events, seen, live };
    }

    it("records what the microphone hears, and stores the same bytes", async () => {
      const { note, session, seen, live } = await connected();
      expect(seen("ready")).toEqual([{ kind: "ready", battery: 87, label: "EMU-0001" }]);
      await session.start(1);
      await vi.waitFor(() => expect(live().length).toBeGreaterThan(400));
      await session.pause();
      await vi.waitFor(() => expect(note.snapshot().recording?.paused).toBe(true));
      const paused = note.snapshot().recording?.durationMs;
      await new Promise((resolve) => setTimeout(resolve, 100));
      expect(note.snapshot().recording?.durationMs).toBe(paused);
      await session.resume();
      await vi.waitFor(() => expect(note.snapshot().recording?.durationMs).toBeGreaterThan(paused as number));
      await session.stop();

      const { files } = await session.storage();
      expect(files).toEqual(note.snapshot().files);
      expect(files).toHaveLength(1);
      const parts: Uint8Array[] = [];
      await session.download("REC00001.raw", { expected: files[0], onPacket: (data) => void parts.push(data) });
      const stored = Buffer.concat(parts);
      expect(stored.equals(note.recording("REC00001.raw") as Uint8Array)).toBe(true);
      expect(stored.subarray(0, 400).equals(live().subarray(0, 400))).toBe(true);
      expect(storedPackets(stored).length * 40).toBe(stored.length);
    });

    it("follows the button on the recorder", async () => {
      const { note, session, events } = await connected();
      const recording = () => note.snapshot().recording;
      note.press("start");
      await vi.waitFor(() =>
        expect(events).toContainEqual({ kind: "recording", origin: "device", quality: 0, file: "REC00001.raw", sn: 1 }),
      );
      note.press("pause");
      await vi.waitFor(() => expect(recording()?.paused).toBe(true));
      expect(events).toContainEqual({ kind: "paused" });
      note.press("resume");
      await vi.waitFor(() => expect(recording()?.paused).toBe(false));
      note.press("stop");
      await vi.waitFor(() => expect(recording()).toBeNull());
      expect(events).toContainEqual({ kind: "stopped", origin: "device" });
      expect((await session.storage()).files.map((file) => file.name)).toEqual(["REC00001.raw"]);
    });

    it("keeps recording into the same file while the link is lost", async () => {
      const { note, session, seen, live } = await connected();
      await session.start(1);
      note.dropLink();
      await vi.waitFor(() => expect(seen("lost")).toHaveLength(1));
      const heard = live().length;
      await vi.waitFor(() => expect(live().length).toBeGreaterThan(heard), 6000);
      expect(seen("recording").at(-1)).toMatchObject({ origin: "app", file: "REC00001.raw" });
      await session.stop();
      await vi.waitFor(() => expect(note.snapshot().recording).toBeNull());
      expect(note.recording("REC00001.raw")?.length).toBeGreaterThan(live().length);
    }, 10_000);

    it("downloads over Bluetooth through damaged packets", async () => {
      const { note, session } = await connected({ recordings });
      note.faults.damagedFilePackets = 2;
      const parts: Uint8Array[] = [];
      await session.download("first.raw", { fromByte: 1500, onPacket: (data) => void parts.push(data) });
      expect(Buffer.concat(parts).equals(recordings[0]!.bytes.subarray(1500))).toBe(true);
      expect(note.faults.damagedFilePackets).toBe(0);
    });

    it("downloads over Wi-Fi, and returns to Bluetooth", async () => {
      const { note, session, seen } = await connected({ recordings, mtu: 100 });
      const parts: Uint8Array[] = [];
      await session.downloadFast("second.raw", {
        network: emulatorNetwork,
        openTcp,
        fromByte: 10_000,
        onPacket: (data) => void parts.push(data),
      });
      expect(Buffer.concat(parts).equals(recordings[1]!.bytes.subarray(10_000))).toBe(true);
      expect(seen("lost")).toEqual([]);
      expect(note.snapshot()).toMatchObject({ wifi: false, link: "approved" });
    }, 10_000);

    it("deletes one recording, then formats the rest", async () => {
      const { note, session } = await connected({ recordings });
      const { files } = await session.storage();
      await session.deleteStored(files[0]!);
      expect(note.snapshot().files.map((file) => file.name)).toEqual(["second.raw"]);
      await session.formatStorage();
      expect((await session.storage()).files).toEqual([]);
    });

    it("binds a new recorder", async () => {
      const { note } = await connected({ bound: false }, true);
      expect(note.snapshot().bound).toBe(true);
    });

    it("answers a record command that is sent again after it was ignored", async () => {
      const { note, session } = await connected();
      note.faults.ignoredRecordCommands = 1;
      await session.start(1);
      expect(note.snapshot().recording?.file).toBe("REC00001.raw");
    });

    it("rejects a wrong app key", async () => {
      const transport = await transportTo(create());
      const session = createNoteSession(transport, { ...KEYS, appKey: "fedcba9876543210" });
      await expect(session.connect(await discover(transport))).rejects.toThrow("rejected the key");
    });
  });
});

describe("the emulated recorder", () => {
  afterEach(cleanUp);

  it("advertises the bytes captured from a recorder", () => {
    expect(Buffer.from(create().manufacturerData()).toString("hex")).toBe(
      "3630320200000000014753504b485740d24600001841314e56",
    );
  });

  it("drops a link that does not authenticate within 20 seconds, and obeys nothing before", async () => {
    vi.useFakeTimers();
    const note = create({ recordings });
    const link = note.connect();
    expect(() => note.connect()).toThrow("already has a connection");
    await link.write(new TextEncoder().encode("*APP#format#"));
    await vi.advanceTimersByTimeAsync(19_999);
    expect(note.snapshot()).toMatchObject({ link: "unapproved", files: [{}, {}] });
    await vi.advanceTimersByTimeAsync(1);
    expect(await link.closed).toBe("peer");
    await expect(link.write(new Uint8Array(1))).rejects.toThrow("closed");
  });

  it("records by its button without a phone, for the length pressed", async () => {
    vi.useFakeTimers();
    const note = create();
    note.press("start");
    expect(() => note.press("start")).toThrow("cannot start");
    await vi.advanceTimersByTimeAsync(3000);
    note.press("stop");
    expect(note.recording("REC00001.raw")).toEqual(
      Uint8Array.from([...TONE, ...TONE, ...TONE]),
    );
  });

  it("ends a recording when its storage is full", async () => {
    vi.useFakeTimers();
    const note = create({ capacityKB: 1 });
    note.press("start");
    await vi.advanceTimersByTimeAsync(5000);
    expect(note.snapshot()).toMatchObject({ recording: null, files: [{ size: 960 }] });
    expect(() => note.press("start")).toThrow("cannot start");
  });

  it("closes with its test, and refuses what cannot be a Note", async () => {
    const note = await withEmulator({}, (open) => open);
    expect(() => note.connect()).toThrow("closed");
    expect(() => new NoteEmulator({ mtu: 23 })).toThrow("MTU");
    expect(() => new NoteEmulator({ audio: new Uint8Array(40) })).toThrow("Opus");
  });
});

describe("the bridge", () => {
  afterEach(cleanUp);

  async function served() {
    const note = create();
    const bridge = await startNoteBridge(note);
    cleanups.push(bridge.close);
    const call = (path: string, init: RequestInit = {}, token = bridge.token) =>
      fetch(new URL(path, bridge.controlUrl), { ...init, headers: { authorization: `Bearer ${token}` } });
    return { note, bridge, call };
  }

  it("turns away clients without the token", async () => {
    const { bridge, call } = await served();
    expect((await call("status", {}, "wrong")).status).toBe(401);
    expect((await fetch(new URL("status", bridge.controlUrl))).status).toBe(401);
    const transport = createBridgeTransport({ url: bridge.url, token: "wrong" });
    await expect(discover(transport)).rejects.toThrow("Could not reach");
  });

  it("survives requests without a token that are malformed, reset or left open", async () => {
    const { bridge, call } = await served();
    const { hostname, port } = new URL(bridge.url);
    const upgrade = "Connection: Upgrade\r\nUpgrade: websocket\r\n";
    const send = (target: string, headers: string) => {
      const socket = connect({ host: hostname, port: Number(port), allowHalfOpen: true });
      cleanups.push(() => socket.destroy());
      socket.on("error", () => {});
      socket.write(`GET ${target} HTTP/1.1\r\nHost: note\r\n${headers}\r\n`);
      return socket;
    };
    const answer = (socket: ReturnType<typeof send>) =>
      new Promise<string>((resolve) => socket.once("data", (data) => resolve(String(data))));
    expect(await answer(send("//", ""))).toContain("401");
    expect(await answer(send("//", upgrade))).toContain("401");
    for (let i = 0; i < 20; i++) {
      const socket = send("/", upgrade);
      await new Promise((resolve) => socket.once("connect", resolve));
      socket.resetAndDestroy();
    }
    expect((await call("status")).status).toBe(200);
    await answer(send("/", upgrade));
    await bridge.close();
  });

  it("presses the button and reports what happened", async () => {
    const { note, call } = await served();
    const post = (body: object) => call("control", { method: "POST", body: JSON.stringify(body) });
    expect(await (await post({ press: "start" })).json()).toMatchObject({ recording: { file: "REC00001.raw" } });
    expect((await post({ press: "start" })).status).toBe(400);
    expect((await post({ press: "constructor" })).status).toBe(400);
    expect(await (await post({ battery: 12 })).json()).toMatchObject({ battery: 12 });
    expect(note.snapshot().battery).toBe(12);
    const events = (await (await call("events?since=1")).json()) as EmulatorEvent[];
    expect(events).toMatchObject([{ seq: 2, kind: "record", action: "start" }]);
  });

  it("ends a client's link with its socket", async () => {
    const { note, bridge } = await served();
    const transport = createBridgeTransport(bridge);
    const link = await transport.connect(await discover(transport), new AbortController().signal);
    expect(note.snapshot().link).toBe("unapproved");
    transport.close();
    expect(await link.closed).toBe("timeout");
    await vi.waitFor(() => expect(note.snapshot().link).toBe("none"));
  });
});
