import { expect, test, vi } from "vitest";
import { NOTE_UUID } from "@hyperlapse122/genspark-note-protocol/protocol";
import { createLynxNoteTransport, installLynxRuntime, type Advertisement, type NoteBleModule } from "./index.js";

function native(android = true) {
  const queued: object[] = [];
  let waiting: ((reply: string) => void) | undefined;
  const advertisement = Buffer.from("3630320200000000014753504b485740d24600001841314e56", "hex").toString("base64");
  const publish = (event: object) => {
    if (!waiting) queued.push(event);
    else {
      const reply = waiting;
      waiting = undefined;
      reply(JSON.stringify({ value: [event] }));
    }
  };
  const module = {
    call: vi.fn<NoteBleModule["call"]>((method, args, reply) => {
      const params = JSON.parse(args);
      let value: unknown = null;
      switch (method) {
        case "requestAccess": value = "on"; break;
        case "startScan": publish({ type: "device", id: "note", data: advertisement, rssi: -55 }); break;
        case "nextEvents":
          if (queued.length) value = queued.splice(0);
          else {
            waiting = reply;
            return;
          }
          break;
        case "connect": value = android ? { canRequestMtu: true } : { maxWrite: 185 }; break;
        case "requestMtu": value = 247; break;
        case "subscribe":
          publish({ type: "value", subscription: params[3], data: "AQI=" });
          break;
        case "read":
          value = params[2] === NOTE_UUID.info ? "bGFiZWw=" : "Vw==";
          break;
      }
      reply(JSON.stringify({ value }));
    }),
  };
  return { module, publish };
}

test.each([true, false])("uses native bridge for scan and GATT setup (Android=%s)", async (android) => {
  const { module, publish } = native(android);
  const transport = createLynxNoteTransport(module);
  expect(createLynxNoteTransport(module)).toBe(transport);
  const stop = new AbortController();
  const found = vi.fn((_advertisement: Advertisement) => { stop.abort(); });
  await transport.scan(found, stop.signal);
  const [target] = found.mock.lastCall!;
  expect(target).toMatchObject({ handle: "note", rssi: -55, sku: "602" });
  expect(transport.adapter()).toBe("on");
  const signal = new AbortController().signal;
  const link = await transport.connect(target, signal);
  expect(link.maxWrite).toBe(android ? 244 : 185);
  const notify = vi.fn();
  link.onNotify(notify);
  expect(notify).toHaveBeenCalledWith(Uint8Array.of(1, 2));
  expect(await link.readInfo()).toBe("label");
  expect(await link.readBattery()).toBe(87);
  await link.write(Uint8Array.of(19, 42));
  expect(module.call).toHaveBeenCalledWith("write", JSON.stringify([
    "note", NOTE_UUID.service, NOTE_UUID.command, "Eyo=",
  ]), expect.any(Function));
  await expect(transport.connect(target, signal)).rejects.toThrow("active connection");
  publish({ type: "disconnected", id: "note" });
  expect(await link.closed).toBe("peer");
  const next = await transport.connect(target, signal);
  await next.close();
  expect(await next.closed).toBe("local");
});


test("replaces the older PrimJS AbortSignal surface", () => {
  class OldSignal {}
  vi.stubGlobal("AbortSignal", OldSignal);
  vi.stubGlobal("AbortController", class {});
  try {
    installLynxRuntime();
    const controller = new AbortController();
    const reason = new Error("Stop scanning");
    const onAbort = vi.fn();
    controller.signal.addEventListener("abort", onAbort);
    controller.abort(reason);
    expect(onAbort).toHaveBeenCalledOnce();
    expect(() => controller.signal.throwIfAborted()).toThrow(reason);
  } finally {
    vi.unstubAllGlobals();
  }
});
