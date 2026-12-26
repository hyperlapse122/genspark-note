// Wi-Fi through NetworkManager's D-Bus API, so the password is never in a process's arguments. The profile is
// volatile and bound to our bus connection: NetworkManager removes it by itself if this process dies.
import { userInfo } from "node:os";
import { PROFILE, type WifiDriver } from "./wifi.js";

export type NmBus = {
  call(path: string, iface: string, method: string, ...args: unknown[]): Promise<unknown>;
  get(path: string, iface: string, property: string): Promise<unknown>;
  close(): void;
};

const NM = "org.freedesktop.NetworkManager";
const ROOT = "/org/freedesktop/NetworkManager";
const SETTINGS_PATH = `${ROOT}/Settings`;
const DEVICE = `${NM}.Device`;
const WIRELESS = `${NM}.Device.Wireless`;
const ACTIVE = `${NM}.Connection.Active`;
const SETTINGS = `${NM}.Settings`;
const CONNECTION = `${NM}.Settings.Connection`;
const ACCESS_POINT = `${NM}.AccessPoint`;
/** `NMDeviceType` and `NMDeviceState`: states below "disconnected" are unmanaged or switched off. */
const WIFI = 2;
const DISCONNECTED = 30;
/** `NMActiveConnectionState`. */
const ACTIVATED = 2;
const SEEN_MS = 20_000;
const RESCAN_MS = 4000;
const REJOIN_MS = 20_000;
const POLL_MS = 250;

const pause = () => new Promise((resolve) => setTimeout(resolve, POLL_MS));

export async function openNmBus(): Promise<NmBus> {
  const { systemBus } = (await import("dbus-next")).default;
  const bus = systemBus();
  bus.on("error", () => {});
  // dbus-next builds these methods from introspection, so its types cannot name them.
  type Proxy = Record<string, (...args: unknown[]) => Promise<unknown>>;
  const proxy = async (path: string, iface: string) =>
    (await bus.getProxyObject(NM, path)).getInterface(iface) as unknown as Proxy;
  return {
    async call(path, iface, method, ...args) {
      const target = await proxy(path, iface);
      const found = target[method];
      if (!found) throw new Error(`NetworkManager has no ${method}.`);
      return found.apply(target, args);
    },
    async get(path, iface, property) {
      const target = await proxy(path, "org.freedesktop.DBus.Properties");
      const found = (await target.Get?.(iface, property)) as { value: unknown } | undefined;
      return found?.value;
    },
    close: () => bus.disconnect(),
  };
}

async function variants() {
  const { Variant } = (await import("dbus-next")).default;
  return {
    s: (value: string) => new Variant("s", value),
    b: (value: boolean) => new Variant("b", value),
    bytes: (value: Buffer) => new Variant("ay", value),
    strings: (value: string[]) => new Variant("as", value),
    byteArrays: (value: Buffer[]) => new Variant("aay", value),
  };
}

async function activated(bus: NmBus, active: string, signal: AbortSignal) {
  for (;;) {
    signal.throwIfAborted();
    // A volatile connection that fails is gone at once, along with its state.
    const state = await bus.get(active, ACTIVE, "State").catch(() => null);
    if (state === ACTIVATED) return;
    if (state === null || (state as number) > ACTIVATED) {
      throw new Error("NetworkManager could not join the network.");
    }
    await pause();
  }
}

export function linuxWifiDriver(open: () => Promise<NmBus> = openNmBus): WifiDriver {
  /** The connection the activation is bound to. */
  let held: NmBus | null = null;

  async function using<T>(work: (bus: NmBus) => Promise<T>) {
    const bus = await open();
    try {
      return await work(bus);
    } finally {
      bus.close();
    }
  }

  const deviceOf = async (bus: NmBus, name: string) =>
    (await bus.call(ROOT, NM, "GetDeviceByIpIface", name)) as string;

  async function accessPoint(bus: NmBus, device: string, ssid: Buffer, signal: AbortSignal) {
    const { byteArrays } = await variants();
    const began = Date.now();
    for (let scanned = 0; Date.now() - began < SEEN_MS; ) {
      signal.throwIfAborted();
      if (Date.now() - scanned >= RESCAN_MS) {
        scanned = Date.now();
        // Refused right after another scan, which then serves just as well.
        await bus
          .call(device, WIRELESS, "RequestScan", { ssids: byteArrays([ssid]) })
          .catch(() => {});
      }
      const found = (await bus.call(device, WIRELESS, "GetAllAccessPoints")) as string[];
      for (const path of found) {
        const name = await bus.get(path, ACCESS_POINT, "Ssid").catch(() => null);
        if (name && ssid.equals(Buffer.from(name as Buffer))) return path;
      }
      await pause();
    }
    throw new Error("The Note's Wi-Fi network did not appear.");
  }

  return {
    adapters: () =>
      using(async (bus) => {
        const usable = [];
        for (const device of (await bus.call(ROOT, NM, "GetDevices")) as string[]) {
          if ((await bus.get(device, DEVICE, "DeviceType")) !== WIFI) continue;
          if (((await bus.get(device, DEVICE, "State")) as number) < DISCONNECTED) continue;
          const active = (await bus.get(device, DEVICE, "ActiveConnection")) as string;
          const busy = active !== "/";
          usable.push({
            id: (await bus.get(device, DEVICE, "Interface")) as string,
            busy,
            previous: busy ? ((await bus.get(active, ACTIVE, "Uuid")) as string) : null,
          });
        }
        return usable;
      }),

    async connect(adapter, ssid, password, signal) {
      const { s, b, bytes, strings } = await variants();
      const bus = await open();
      held = bus;
      const device = await deviceOf(bus, adapter);
      const name = Buffer.from(ssid);
      const found = await accessPoint(bus, device, name, signal);
      const profile = {
        connection: {
          id: s(PROFILE),
          type: s("802-11-wireless"),
          autoconnect: b(false),
          // Private to this user, which needs no administrator.
          permissions: strings([`user:${userInfo().username}:`]),
        },
        "802-11-wireless": { ssid: bytes(name) },
        "802-11-wireless-security": { "key-mgmt": s("wpa-psk"), psk: s(password) },
        ipv4: { method: s("auto"), "never-default": b(true), "ignore-auto-dns": b(true) },
        ipv6: { method: s("disabled") },
      };
      const options = { persist: s("volatile"), "bind-activation": s("dbus-client") };
      const [, active] = (await bus.call(
        ROOT,
        NM,
        "AddAndActivateConnection2",
        profile,
        device,
        found,
        options,
      )) as [string, string];
      await activated(bus, active, signal);
    },

    async release() {
      try {
        await using(async (bus) => {
          const all = (await bus.call(SETTINGS_PATH, SETTINGS, "ListConnections")) as string[];
          for (const path of all) {
            // Another user's private connection refuses to be read, and is not ours.
            const settings = (await bus
              .call(path, CONNECTION, "GetSettings")
              .catch(() => null)) as { connection?: { id?: { value: string } } } | null;
            if (settings?.connection?.id?.value !== PROFILE) continue;
            // Deleting also disconnects. It may already be on its way out.
            await bus.call(path, CONNECTION, "Delete").catch(() => {});
          }
        });
      } finally {
        held?.close();
        held = null;
      }
    },

    rejoin: (adapter, previous) =>
      using(async (bus) => {
        let connection: unknown;
        try {
          connection = await bus.call(SETTINGS_PATH, SETTINGS, "GetConnectionByUuid", previous);
        } catch (error) {
          // It was deleted meanwhile, so there is nothing to go back to.
          if ((error as { type?: string }).type?.endsWith("InvalidConnection")) return;
          throw error;
        }
        const device = await deviceOf(bus, adapter);
        const current = (await bus.get(device, DEVICE, "ActiveConnection")) as string;
        if (current !== "/" && (await bus.get(current, ACTIVE, "Uuid")) === previous) return;
        const active = await bus.call(ROOT, NM, "ActivateConnection", connection, device, "/");
        await activated(bus, active as string, AbortSignal.timeout(REJOIN_MS));
      }),
  };
}
