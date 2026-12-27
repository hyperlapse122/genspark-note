import { fromByteArray, toByteArray } from "base64-js";
import type { Advertisement, LinkClosed, NoteKeys, NoteLink, NoteSession, NoteTransport } from "@hyperlapse122/genspark-note-protocol/contract";
import { NOTE_UUID, parseAdvertisement, type NoteCrypto } from "@hyperlapse122/genspark-note-protocol/protocol";
import { createNoteSession } from "@hyperlapse122/genspark-note-protocol/session";
import { installLynxRuntime } from "./runtime.js";

export { installLynxRuntime };
export type {
  Advertisement, DeviceState, NoteKeys, NoteSession, NoteEvent, NoteQuality, NoteStorage, DownloadOptions,
} from "@hyperlapse122/genspark-note-protocol";

/** Register NoteBle on the Lynx host and pass NativeModules.NoteBle here. */
export interface NoteBleModule {
  call(method: string, args: string, reply: (json: string) => void): void;
}

type Adapter = ReturnType<NoteTransport["adapter"]>;
type NativeEvent =
  | { type: "state"; state: Adapter }
  | { type: "scanFailed" }
  | { type: "device"; id: string; data: string; rssi: number }
  | { type: "value"; subscription: number; data: string }
  | { type: "disconnected"; id: string };

type Observer = (event: NativeEvent | Error) => void;
type NativeCall = <T>(method: string, ...args: unknown[]) => Promise<T>;
const transports = new WeakMap<NoteBleModule, LynxNoteTransport>();

export interface LynxNoteTransport extends NoteTransport {
  requestAccess(): Promise<Adapter>;
  createSession(keys: NoteKeys, source?: NoteTransport): NoteSession;
}

export function createLynxNoteTransport(native: NoteBleModule | undefined): LynxNoteTransport {
  if (!native) throw new Error("Register the native NoteBle module in the Lynx host.");
  const existing = transports.get(native);
  if (existing) return existing;
  installLynxRuntime();

  const call: NativeCall = (method, ...args) => new Promise((resolve, reject) => {
    native.call(method, JSON.stringify(args), (json) => {
      try {
        const reply = JSON.parse(json) as { value: never; error?: string };
        if (reply.error) reject(new Error(reply.error));
        else resolve(reply.value);
      } catch (error) {
        reject(error);
      }
    });
  });
  let adapter: Adapter = "off";
  let eventError: Error | undefined;
  let pumping = false;
  let subscribed = 0;
  const listeners = new Set<Observer>();
  const targets = new Map<string, AbortSignal>();
  const scanners = new Set<symbol>();
  let scanOperation = Promise.resolve();
  let scanning = false;

  async function pump() {
    try {
      while (listeners.size) {
        const events = await call<NativeEvent[]>("nextEvents");
        for (const event of events) {
          if (event.type === "state") adapter = event.state;
          for (const listener of Array.from(listeners)) listener(event);
        }
      }
    } catch (error) {
      eventError = error instanceof Error ? error : new Error(String(error));
      for (const listener of Array.from(listeners)) listener(eventError);
    } finally {
      pumping = false;
    }
  }

  function listen(observer: Observer) {
    if (eventError) throw eventError;
    listeners.add(observer);
    if (!pumping) {
      pumping = true;
      void pump();
    }
    return () => listeners.delete(observer);
  }

  function updateScan() {
    const update = async () => {
      const wanted = scanners.size > 0;
      if (wanted === scanning) return;
      await call(wanted ? "startScan" : "stopScan");
      scanning = wanted;
    };
    scanOperation = scanOperation.then(update, update);
    return scanOperation;
  }

  const crypto: NoteCrypto = {
    async randomBlock() {
      return Uint8Array.from(toByteArray(await call<string>("randomBlock")));
    },
    async prepareCipher(key) {
      const raw = fromByteArray(key);
      return async (iv, plain) => toByteArray(await call<string>(
        "encryptBlock", raw, fromByteArray(iv), fromByteArray(plain),
      ));
    },
  };

  const transport: LynxNoteTransport = {
    adapter: () => adapter,
    async requestAccess() {
      adapter = await call<Adapter>("requestAccess");
      return adapter;
    },
    createSession: (keys, source = transport) => createNoteSession(source, keys, crypto),
    async scan(found, stop) {
      if (stop.aborted) return;
      const state = await transport.requestAccess();
      if (stop.aborted) return;
      if (state !== "on") throw new Error(`Bluetooth is ${state}.`);
      const scanner = Symbol();
      scanners.add(scanner);
      let remove = () => {};
      let abort = () => {};
      try {
        const done = new Promise<void>((resolve, reject) => {
          abort = resolve;
          stop.addEventListener("abort", abort, { once: true });
          const finish = (error: Error) => reject(error);
          const observe = (event: NativeEvent | Error) => {
            if (stop.aborted) return;
            try {
              if (event instanceof Error) throw event;
              if (event.type === "scanFailed" || (event.type === "state" && event.state !== "on")) {
                throw new Error("Bluetooth scanning stopped.");
              }
              if (event.type === "device") {
                const parsed = parseAdvertisement(toByteArray(event.data), "SecondBrain Note");
                if (parsed && event.rssi !== 127 && event.rssi !== 0) {
                  found({ ...parsed, handle: event.id, rssi: event.rssi });
                }
              }
            } catch (error) {
              finish(error instanceof Error ? error : new Error(String(error)));
            }
          };
          remove = listen(observe);
        });
        await Promise.all([updateScan(), done]);
      } finally {
        remove();
        stop.removeEventListener("abort", abort);
        scanners.delete(scanner);
        await updateScan();
      }
    },
    async connect(target, stop) {
      stop.throwIfAborted();
      if (targets.has(target.handle)) throw new Error("This Note already has an active connection.");
      targets.set(target.handle, stop);
      const release = () => {
        if (targets.get(target.handle) === stop) targets.delete(target.handle);
      };
      try {
        return await openLink(call, listen, target, ++subscribed, stop, release);
      } catch (error) {
        release();
        throw error;
      }
    },
  };
  transports.set(native, transport);
  return transport;
}

const BATTERY_SERVICE = "0000180f-0000-1000-8000-00805f9b34fb";
const BATTERY_LEVEL = "00002a19-0000-1000-8000-00805f9b34fb";

async function openLink(
  call: NativeCall,
  listen: (observer: Observer) => () => void,
  { handle }: Advertisement,
  subscription: number,
  stop: AbortSignal,
  release: () => void,
): Promise<NoteLink> {
  let resolveClosed!: (reason: LinkClosed) => void;
  const closed = new Promise<LinkClosed>((resolve) => { resolveClosed = resolve; });
  let reason: LinkClosed | undefined;
  let closing: Promise<void> | undefined;
  let operation = Promise.resolve<unknown>(undefined);
  let notify: ((data: Uint8Array) => void) | undefined;
  const early: Uint8Array[] = [];

  const remove = listen((event) => {
    if (event instanceof Error) {
      void close("peer").catch(() => {});
    } else if (event.type === "disconnected" && event.id === handle) {
      end("peer");
      release();
    } else if (event.type === "value" && event.subscription === subscription) {
      const value = toByteArray(event.data);
      if (notify) notify(value);
      else if (early.length < 256) early.push(value);
    }
  });

  function end(why: LinkClosed) {
    reason ??= why;
    remove();
    stop.removeEventListener("abort", abort);
    early.length = 0;
    resolveClosed(reason);
  }
  function close(why: LinkClosed) {
    if (!reason) {
      end(why);
      closing = call<void>("disconnect", handle).finally(release);
    }
    return closing ?? Promise.resolve();
  }
  function abort() { void close("local").catch(() => {}); }

  function perform<T>(method: string, ...args: unknown[]): Promise<T> {
    const run = async () => {
      if (reason) throw new Error("The connection is closed.");
      let timeout: ReturnType<typeof setTimeout> | undefined;
      try {
        return await Promise.race([
          call<T>(method, handle, ...args),
          new Promise<never>((_, reject) => {
            timeout = setTimeout(() => {
              void close("timeout").catch(() => {});
              reject(new Error(`Bluetooth ${method} timed out.`));
            }, 5000);
          }),
        ]);
      } finally {
        clearTimeout(timeout);
      }
    };
    const next = operation.then(run, run);
    operation = next;
    return next;
  }

  stop.addEventListener("abort", abort, { once: true });
  try {
    const native = await call<{ canRequestMtu?: boolean; maxWrite?: number }>("connect", handle, 12_000);
    const maxWrite = native.canRequestMtu
      ? (await perform<number>("requestMtu", 517).catch(() => 23)) - 3
      : native.maxWrite ?? 20;
    await perform("discover");
    await perform("subscribe", NOTE_UUID.service, NOTE_UUID.notify, subscription);
    stop.throwIfAborted();
    if (reason) throw new Error("The Note disconnected during setup.");

    async function read(service: string, characteristic: string) {
      const base64 = await perform<string | null>("read", service, characteristic);
      return base64 ? toByteArray(base64) : new Uint8Array();
    }

    return {
      maxWrite,
      closed,
      close: () => close("local"),
      write: (frame) => perform("write", NOTE_UUID.service, NOTE_UUID.command, fromByteArray(frame)),
      onNotify(next) {
        notify = next;
        for (const data of early.splice(0)) next(data);
      },
      readInfo: async () => new TextDecoder().decode(await read(NOTE_UUID.service, NOTE_UUID.info)),
      readBattery: async () => {
        const level = (await read(BATTERY_SERVICE, BATTERY_LEVEL).catch(() => undefined))?.[0];
        return level && level <= 100 ? level : null;
      },
    };
  } catch (error) {
    await close("local").catch(() => {});
    throw error;
  }
}
