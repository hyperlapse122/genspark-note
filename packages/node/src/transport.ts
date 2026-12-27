// Scanning through noble on every OS. Connecting through noble on Windows (WinRT) and macOS (CoreBluetooth),
// and through our own ATT socket on Linux.
import type { Noble, Peripheral } from "@stoprocent/noble";
import { openAttLink } from "./att.js";
import type { Advertisement, LinkClosed, NoteLink, NoteTransport } from "@hyperlapse122/genspark-note-protocol/contract";
import { NOTE_UUID, NoteError, parseAdvertisement } from "@hyperlapse122/genspark-note-protocol/protocol";

const BINDINGS = { linux: "dbus", win32: "win", darwin: "mac" } as const;
const STATE_MS = 3000;
const CLOSE_MS = 3000;
const MTU_MS = 2000;

const dashless = (uuid: string) => uuid.replaceAll("-", "");

const settled = (promise: Promise<unknown>, ms: number) =>
  Promise.race([promise.catch(() => {}), new Promise((resolve) => setTimeout(resolve, ms))]);

const aborted = (signal: AbortSignal) =>
  new Promise<void>((resolve) => {
    if (signal.aborted) resolve();
    else signal.addEventListener("abort", () => resolve(), { once: true });
  });

/**
 * bluetoothd attaches to the link our socket opens and keeps it up after the socket is gone, which would leave
 * the Note tied to this PC. noble cannot drop a link it did not make, so ask BlueZ directly.
 */
export async function releaseFromBlueZ(address: string) {
  const { systemBus } = (await import("dbus-next")).default;
  const bus = systemBus();
  // dbus-next builds these methods from introspection, so its types cannot name them.
  type Manager = {
    GetManagedObjects(): Promise<
      Record<string, Record<string, { Address?: { value: string } } | undefined>>
    >;
  };
  type Device = { Disconnect(): Promise<void> };
  const open = async <T>(path: string, name: string) =>
    (await bus.getProxyObject("org.bluez", path)).getInterface(name) as unknown as T;
  try {
    const manager = await open<Manager>("/", "org.freedesktop.DBus.ObjectManager");
    for (const [path, interfaces] of Object.entries(await manager.GetManagedObjects())) {
      if (interfaces["org.bluez.Device1"]?.Address?.value !== address) continue;
      await (await open<Device>(path, "org.bluez.Device1")).Disconnect();
    }
  } finally {
    bus.disconnect();
  }
}

/** Loading `@stoprocent/noble` itself would pick the raw HCI backend on Linux, which needs root. */
async function loadNoble(binding: string): Promise<Noble> {
  // @ts-expect-error noble ships no types for this module
  const loaded = await import("@stoprocent/noble/lib/resolve-bindings.js");
  return (loaded.default as (binding: string) => Noble)(binding);
}

export async function createNoteTransport(
  platform: string = process.platform,
): Promise<NoteTransport> {
  if (platform !== "linux" && platform !== "win32" && platform !== "darwin") {
    throw new Error(`The Note is not supported on ${platform}.`);
  }
  const noble = await loadNoble(BINDINGS[platform]);
  const peripherals = new Map<string, Peripheral>();
  const listeners = new Set<(found: Advertisement) => void>();

  noble.on("stateChange", (state) => {
    // noble forgets its peripherals here, so the next connect has to scan again.
    if (state !== "poweredOn") peripherals.clear();
  });
  await new Promise<void>((resolve) => {
    const timer = setTimeout(resolve, STATE_MS);
    noble.once("stateChange", () => {
      clearTimeout(timer);
      resolve();
    });
  });

  noble.on("discover", (peripheral) => {
    const { manufacturerData, localName } = peripheral.advertisement;
    const parsed = parseAdvertisement(manufacturerData, localName);
    // 0 and 127 are remembered devices that are not on the air.
    if (!parsed || !peripheral.rssi || peripheral.rssi === 127) return;
    const handle = platform === "linux" ? peripheral.address.toUpperCase() : peripheral.id;
    peripherals.set(handle, peripheral);
    for (const listener of listeners) listener({ ...parsed, handle, rssi: peripheral.rssi });
  });

  // The app's picker and a reconnect may look at once, so the radio scans while anyone listens.
  async function scan(onFound: (found: Advertisement) => void, stop: AbortSignal) {
    if (stop.aborted) return;
    await noble.waitForPoweredOnAsync(STATE_MS);
    const first = listeners.size === 0;
    listeners.add(onFound);
    try {
      if (first) await noble.startScanningAsync([], true);
      await aborted(stop);
    } finally {
      listeners.delete(onFound);
      if (listeners.size === 0) await settled(noble.stopScanningAsync(), CLOSE_MS);
    }
  }

  async function find({ handle }: Advertisement, stop: AbortSignal) {
    const known = peripherals.get(handle);
    if (known) return known;
    const seen = new AbortController();
    await scan(
      (found) => {
        if (found.handle === handle) seen.abort();
      },
      AbortSignal.any([stop, seen.signal]),
    );
    const found = peripherals.get(handle);
    if (!found) throw new Error("The Note is not in range.");
    return found;
  }

  return {
    adapter: () => {
      if (noble.state === "unsupported") return "missing";
      if (noble.state === "unauthorized") return "denied";
      return noble.state === "poweredOn" ? "on" : "off";
    },
    scan,
    async connect(target, stop) {
      if (platform !== "linux") return connectNoble(platform, await find(target, stop), stop);
      // Loaded here so that only Linux needs koffi.
      const { openL2cap } = await import("./l2cap.js");
      const type = peripherals.get(target.handle)?.addressType ?? "public";
      const channel = await openL2cap(target.handle, type, stop);
      const abandon = () => channel.close();
      stop.addEventListener("abort", abandon, { once: true });
      const release = () => settled(releaseFromBlueZ(target.handle), CLOSE_MS);
      try {
        const link = await openAttLink(channel);
        return {
          ...link,
          get maxWrite() {
            return link.maxWrite;
          },
          close: async () => {
            await link.close();
            await release();
          },
        };
      } catch (error) {
        await release();
        throw error;
      } finally {
        stop.removeEventListener("abort", abandon);
      }
    },
  };
}

async function connectNoble(
  platform: "win32" | "darwin",
  peripheral: Peripheral,
  stop: AbortSignal,
): Promise<NoteLink> {
  let closing = false;
  const closed = new Promise<LinkClosed>((resolve) => {
    peripheral.once("disconnect", () => resolve(closing ? "local" : "peer"));
  });
  const close = async () => {
    if (peripheral.state === "disconnected") return;
    closing = true;
    if (peripheral.state === "connecting") peripheral.cancelConnect();
    else await settled(peripheral.disconnectAsync(), CLOSE_MS);
  };
  const abandon = () => void close();
  stop.addEventListener("abort", abandon, { once: true });
  try {
    await peripheral.connectAsync();
    const services = await peripheral.discoverServicesAsync([
      dashless(NOTE_UUID.service),
      NOTE_UUID.batteryService,
    ]);
    const characteristics = (
      await Promise.all(services.map((service) => service.discoverCharacteristicsAsync([])))
    ).flat();
    const find = (uuid: string) => characteristics.find((c) => c.uuid === dashless(uuid));
    const write = find(NOTE_UUID.command);
    const notify = find(NOTE_UUID.notify);
    const info = find(NOTE_UUID.info);
    const battery = find(NOTE_UUID.battery);
    if (!write?.properties.includes("writeWithoutResponse") || !notify || !info) {
      throw new NoteError("incompatible");
    }

    // Windows reports the MTU shortly after the connection.
    if (!peripheral.mtu) {
      await settled(new Promise((resolve) => peripheral.once("mtu", resolve)), MTU_MS);
    }

    let listener: ((data: Uint8Array) => void) | null = null;
    const early: Uint8Array[] = [];
    notify.on("data", (data) => {
      if (listener) listener(data);
      else early.push(data);
    });
    await notify.subscribeAsync();

    return {
      get maxWrite() {
        // macOS reports the longest write, Windows the ATT MTU, 3 bytes more.
        const mtu = peripheral.mtu ?? 23;
        return platform === "darwin" ? mtu : mtu - 3;
      },
      write: (frame) => write.writeAsync(Buffer.from(frame), true),
      onNotify(next) {
        listener = next;
        for (const data of early.splice(0)) next(data);
      },
      readInfo: async () => (await info.readAsync()).toString("utf8"),
      readBattery: async () => {
        const level = (await battery?.readAsync())?.[0];
        return level !== undefined && level >= 1 && level <= 100 ? level : null;
      },
      closed,
      close,
    };
  } catch (error) {
    await close();
    throw error;
  } finally {
    stop.removeEventListener("abort", abandon);
  }
}
