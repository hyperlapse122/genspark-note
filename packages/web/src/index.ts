import type { Advertisement, LinkClosed, NoteLink, NoteTransport } from "@hyperlapse122/genspark-note-protocol/contract";
import { NOTE_UUID, NoteError, parseAdvertisement } from "@hyperlapse122/genspark-note-protocol/protocol";

export { createNoteSession } from "@hyperlapse122/genspark-note-protocol/session";
export type {
  Advertisement, DeviceState, NoteKeys, NoteSession, NoteEvent, NoteQuality, NoteStorage, DownloadOptions,
} from "@hyperlapse122/genspark-note-protocol";

// Only the Web Bluetooth surface this adapter uses, so consumers need no global type augmentation.
export interface WebBluetooth {
  requestDevice(options: {
    filters: { name: string }[];
    optionalServices: string[];
  }): Promise<WebBluetoothDevice>;
}

interface WebBluetoothDevice extends EventTarget {
  id: string;
  gatt?: {
    connected: boolean;
    connect(): Promise<GattServer>;
    disconnect(): void;
  };
}

interface GattServer {
  getPrimaryService(uuid: string): Promise<{
    getCharacteristic(uuid: string): Promise<GattCharacteristic>;
  }>;
}

interface GattCharacteristic extends EventTarget {
  properties: { writeWithoutResponse: boolean };
  value?: DataView;
  startNotifications(): Promise<unknown>;
  writeValueWithoutResponse(frame: BufferSource): Promise<void>;
  readValue(): Promise<DataView>;
}

const NAME = "SecondBrain Note";
const SIG_SUFFIX = "-0000-1000-8000-00805f9b34fb";
const BATTERY_SERVICE = `0000${NOTE_UUID.batteryService}${SIG_SUFFIX}`;
const BATTERY_LEVEL = `0000${NOTE_UUID.battery}${SIG_SUFFIX}`;
const valueBytes = (value: DataView) =>
  new Uint8Array(value.buffer, value.byteOffset, value.byteLength).slice();

export interface WebNoteTransport extends NoteTransport {
  /** Call directly from a user gesture. Pass the selected Note's complete manufacturer data. */
  selectDevice(manufacturerData: Uint8Array): Promise<Advertisement>;
}

export function createWebNoteTransport(
  bluetooth = (globalThis.navigator as (Navigator & { bluetooth?: WebBluetooth }) | undefined)?.bluetooth,
): WebNoteTransport {
  const selected = new Map<string, { device: WebBluetoothDevice; advertisement: Advertisement }>();
  const active = new Set<string>();

  return {
    adapter: () => bluetooth ? "on" : "missing",
    async selectDevice(manufacturerData) {
      if (!bluetooth) throw new Error("Web Bluetooth is unavailable in this browser or context.");
      const metadata = parseAdvertisement(manufacturerData, NAME);
      if (!metadata) throw new Error("Enter the complete manufacturer data from your SecondBrain Note.");
      const device = await bluetooth.requestDevice({
        filters: [{ name: NAME }],
        optionalServices: [NOTE_UUID.service, BATTERY_SERVICE],
      });
      const advertisement = { ...metadata, handle: device.id, rssi: 0 };
      selected.set(device.id, { device, advertisement });
      return { ...advertisement };
    },
    async scan(found, stop) {
      if (stop.aborted) return;
      await new Promise<void>((resolve) => {
        stop.addEventListener("abort", () => resolve(), { once: true });
        for (const { advertisement } of selected.values()) {
          if (stop.aborted) break;
          found({ ...advertisement });
        }
      });
    },
    async connect(target, stop) {
      stop.throwIfAborted();
      const selection = selected.get(target.handle);
      const gatt = selection?.device.gatt;
      if (!selection || !gatt) throw new Error("Select the Note in the browser first.");
      if (active.has(target.handle)) throw new Error("This Note already has an active connection.");
      active.add(target.handle);
      return openLink(selection.device, gatt, stop, () => active.delete(target.handle));
    },
  };
}

async function openLink(
  device: WebBluetoothDevice,
  gatt: NonNullable<WebBluetoothDevice["gatt"]>,
  stop: AbortSignal,
  release: () => void,
): Promise<NoteLink> {
  let opening = true;
  let ended: LinkClosed | undefined;
  let resolveClosed!: (reason: LinkClosed) => void;
  const closed = new Promise<LinkClosed>((resolve) => { resolveClosed = resolve; });
  let listening: GattCharacteristic | undefined;
  let listener: ((value: Uint8Array) => void) | undefined;
  const early: Uint8Array[] = [];

  function receive() {
    if (!listening?.value) return;
    const bytes = valueBytes(listening.value);
    if (listener) listener(bytes);
    else if (early.length < 256) early.push(bytes);
  }
  function end(reason: LinkClosed) {
    if (ended) return;
    ended = reason;
    listening?.removeEventListener("characteristicvaluechanged", receive);
    device.removeEventListener("gattserverdisconnected", lost);
    stop.removeEventListener("abort", abort);
    early.length = 0;
    resolveClosed(reason);
    if (!opening) release();
  }
  function lost() { end("peer"); }
  function abort() {
    end("local");
    if (gatt.connected) gatt.disconnect();
  }

  device.addEventListener("gattserverdisconnected", lost);
  stop.addEventListener("abort", abort, { once: true });
  try {
    const server = await gatt.connect();
    stop.throwIfAborted();
    const service = await server.getPrimaryService(NOTE_UUID.service);
    const write = await service.getCharacteristic(NOTE_UUID.command);
    const notify = await service.getCharacteristic(NOTE_UUID.notify);
    const info = await service.getCharacteristic(NOTE_UUID.info);
    if (!write.properties.writeWithoutResponse) throw new NoteError("incompatible");
    const battery = await server.getPrimaryService(BATTERY_SERVICE)
      .then((service) => service.getCharacteristic(BATTERY_LEVEL)).catch(() => undefined);
    stop.throwIfAborted();
    if (ended) throw new Error("The Note disconnected during setup.");
    listening = notify;
    notify.addEventListener("characteristicvaluechanged", receive);
    await notify.startNotifications();
    stop.throwIfAborted();
    if (ended) throw new Error("The Note disconnected during setup.");
    return {
      // The browser negotiates ATT MTU and exposes no getter. Writes can still reject.
      maxWrite: 512,
      write: (frame) => write.writeValueWithoutResponse(frame.slice()),
      onNotify(next) {
        listener = next;
        for (const bytes of early.splice(0)) next(bytes);
      },
      readInfo: async () => new TextDecoder().decode(await info.readValue()),
      readBattery: async () => {
        if (!battery) return null;
        const level = valueBytes(await battery.readValue())[0];
        return level && level <= 100 ? level : null;
      },
      closed,
      close: async () => abort(),
    };
  } catch (error) {
    abort();
    throw error;
  } finally {
    opening = false;
    if (ended) release();
  }
}
