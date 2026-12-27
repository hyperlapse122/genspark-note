import { expect, test, vi } from "vitest";
import { NOTE_UUID } from "@hyperlapse122/genspark-note-protocol/protocol";
import { FakeNote, KEYS } from "@hyperlapse122/genspark-note-protocol/fake-note";
import { createNoteSession, createWebNoteTransport } from "./index.js";

const advertisement = Uint8Array.from(Buffer.from("3630320200000000014753504b485740d24600001841314e56", "hex"));
const area = (bytes: Uint8Array) => {
  const data = Uint8Array.from([0, ...bytes, 0]);
  return new DataView(data.buffer, 1, bytes.length);
};

function radio() {
  const note = new FakeNote();
  note.stored.set("demo.raw", new Uint8Array(100).fill(12));
  const link = note.link();
  const notify = Object.assign(new EventTarget(), {
    value: area(new Uint8Array()),
    startNotifications: vi.fn(async () => {}),
  });
  const write = {
    properties: { writeWithoutResponse: true },
    writeValueWithoutResponse: (frame: Uint8Array) => link.write(frame),
  };
  link.onNotify((value) => {
    notify.value = area(value);
    notify.dispatchEvent(new Event("characteristicvaluechanged"));
  });
  const characteristics: Record<string, unknown> = {
    [NOTE_UUID.command]: write,
    [NOTE_UUID.notify]: notify,
    [NOTE_UUID.info]: { readValue: async () => area(new TextEncoder().encode(await link.readInfo())) },
    ["00002a19-0000-1000-8000-00805f9b34fb"]: { readValue: async () => area(Uint8Array.of(87)) },
  };
  const device = Object.assign(new EventTarget(), {
    id: "browser-note",
    gatt: {
      connected: false,
      async connect() {
        this.connected = true;
        return { getPrimaryService: async () => ({
          getCharacteristic: async (uuid: string) => characteristics[uuid] as never,
        }) };
      },
      disconnect() {
        this.connected = false;
        device.dispatchEvent(new Event("gattserverdisconnected"));
      },
    },
  });
  const requestDevice = vi.fn(async () => device);
  return { note, device, requestDevice, write, transport: createWebNoteTransport({ requestDevice }) };
}

test("selects a recorder and runs the shared recording and download session over GATT", async () => {
  const { transport, requestDevice, device } = radio();
  const target = await transport.selectDevice(advertisement);
  expect(target.address).toBe("02:00:00:00:00:01");
  expect(requestDevice).toHaveBeenCalledWith({
    filters: [{ name: "SecondBrain Note" }],
    optionalServices: [NOTE_UUID.service, "0000180f-0000-1000-8000-00805f9b34fb"],
  });
  const session = createNoteSession(transport, KEYS);
  const events = vi.fn();
  session.onEvent(events);
  try {
    await session.connect(target);
    expect(events).toHaveBeenCalledWith(expect.objectContaining({ kind: "ready", battery: 87 }));
    await session.start(0);
    await session.pause();
    const resumed = new Promise<void>((resolve) => {
      const remove = session.onEvent((event) => {
        if (event.kind !== "packets") return;
        remove();
        resolve();
      });
    });
    await session.resume();
    await resumed;
    await session.stop();
    expect(events).toHaveBeenCalledWith(expect.objectContaining({ kind: "packets" }));
    const [saved] = (await session.storage()).files;
    expect(saved?.name).toBe("demo.raw");
    const output: number[] = [];
    await session.download(saved!.name, { expected: saved, onPacket: (bytes) => { output.push(...bytes); } });
    expect(output).toEqual(Array.from({ length: 100 }, () => 12));
  } finally {
    await session.disconnect();
  }
  expect(device.gatt.connected).toBe(false);
});

test("rejects missing metadata before the chooser and releases a rejected link", async () => {
  const { transport, requestDevice, device, write } = radio();
  await expect(transport.selectDevice(new Uint8Array())).rejects.toThrow("manufacturer data");
  expect(requestDevice).not.toHaveBeenCalled();
  const target = await transport.selectDevice(advertisement);
  write.properties.writeWithoutResponse = false;
  await expect(transport.connect(target, new AbortController().signal)).rejects.toThrow();
  expect(device.gatt.connected).toBe(false);
  write.properties.writeWithoutResponse = true;
  const stop = new AbortController();
  const link = await transport.connect(target, stop.signal);
  stop.abort();
  expect(await link.closed).toBe("local");
  expect(device.gatt.connected).toBe(false);
});

test("disconnects a late browser connection after cancellation", async () => {
  const { transport, device } = radio();
  const target = await transport.selectDevice(advertisement);
  const stop = new AbortController();
  const connect = device.gatt.connect.bind(device.gatt);
  let finish!: () => void;
  device.gatt.connect = async () => {
    await new Promise<void>((resolve) => { finish = resolve; });
    return connect();
  };
  const attempt = transport.connect(target, stop.signal);
  stop.abort();
  finish();
  await expect(attempt).rejects.toThrow();
  expect(device.gatt.connected).toBe(false);
});
