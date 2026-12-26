import { describe, expect, it } from "vitest";
import { linuxWifiDriver, type NmBus } from "./wifi-linux.js";

const PASSWORD = "correct-horse-9";
const signal = new AbortController().signal;

/** NetworkManager with a wired port, a switched-off adapter, and one adapter on "office". */
function networkManager() {
  const calls: { method: string; path: string; args: unknown[] }[] = [];
  const saved: Record<string, string> = { "/s/1": "office", "/s/2": "tb-note-wifi" };
  let activation = 2;
  let open = 0;
  const properties: Record<string, Record<string, unknown>> = {
    "/d/eth": { DeviceType: 1, State: 100, ActiveConnection: "/a/eth", Interface: "eth0" },
    "/d/off": { DeviceType: 2, State: 20, ActiveConnection: "/", Interface: "wlan1" },
    "/d/wifi": { DeviceType: 2, State: 100, ActiveConnection: "/a/office", Interface: "wlan0" },
    "/a/office": { Uuid: "uuid-office", State: 2 },
    "/ap/other": { Ssid: Buffer.from("other") },
    "/ap/note": { Ssid: Buffer.from("Note") },
  };
  const bus = async (): Promise<NmBus> => {
    open++;
    return {
      async call(path, _, method, ...args) {
        calls.push({ method, path, args });
        if (method === "GetDevices") return ["/d/eth", "/d/off", "/d/wifi"];
        if (method === "GetDeviceByIpIface") return "/d/wifi";
        if (method === "GetAllAccessPoints") return ["/ap/other", "/ap/note"];
        if (method === "AddAndActivateConnection2") return ["/s/2", "/a/note", {}];
        if (method === "ListConnections") return Object.keys(saved);
        if (method === "GetSettings") return { connection: { id: { value: saved[path] } } };
        if (method === "ActivateConnection") return "/a/office";
        if (method === "GetConnectionByUuid") {
          if (args[0] === "uuid-office") return "/s/1";
          throw Object.assign(new Error("no"), {
            type: "org.freedesktop.NetworkManager.Settings.InvalidConnection",
          });
        }
        return undefined;
      },
      async get(path, _, property) {
        if (path === "/a/note") return activation;
        return properties[path]?.[property];
      },
      close: () => void open--,
    };
  };
  return {
    driver: linuxWifiDriver(bus),
    calls,
    called: (method: string) => calls.filter((call) => call.method === method),
    failActivation: () => {
      activation = 4;
    },
    moveAway: () => {
      (properties["/d/wifi"] as Record<string, unknown>).ActiveConnection = "/";
    },
    open: () => open,
  };
}

describe("linuxWifiDriver", () => {
  it("lists Wi-Fi adapters that are on, with what each is on", async () => {
    const nm = networkManager();
    expect(await nm.driver.adapters()).toEqual([
      { id: "wlan0", busy: true, previous: "uuid-office" },
    ]);
    expect(nm.open()).toBe(0);
  });

  it("adds a profile that dies with the process and is never the default route", async () => {
    const nm = networkManager();
    await nm.driver.connect("wlan0", "Note", PASSWORD, signal);
    const [add] = nm.called("AddAndActivateConnection2");
    const [profile, device, ap, options] = (add?.args ?? []) as [
      Record<string, Record<string, { value: unknown }>>,
      string,
      string,
      Record<string, { value: unknown }>,
    ];
    expect([device, ap]).toEqual(["/d/wifi", "/ap/note"]);
    expect(profile["802-11-wireless-security"]?.psk?.value).toBe(PASSWORD);
    expect(profile.ipv4?.["never-default"]?.value).toBe(true);
    expect(profile.ipv6?.method?.value).toBe("disabled");
    expect(options.persist?.value).toBe("volatile");
    expect(options["bind-activation"]?.value).toBe("dbus-client");
    // The connection that the profile is bound to stays open until it is released.
    expect(nm.open()).toBe(1);
    await nm.driver.release(null);
    expect(nm.open()).toBe(0);
  });

  it("rejects when NetworkManager gives up", async () => {
    const nm = networkManager();
    nm.failActivation();
    await expect(nm.driver.connect("wlan0", "Note", PASSWORD, signal)).rejects.toThrow(
      /^NetworkManager could not join the network\.$/,
    );
    await nm.driver.release(null);
    expect(nm.open()).toBe(0);
  });

  it("deletes only its own profile", async () => {
    const nm = networkManager();
    await nm.driver.release(null);
    expect(nm.called("Delete").map((call) => call.path)).toEqual(["/s/2"]);
  });

  it("goes back to the former network, unless it is there or that network is gone", async () => {
    const nm = networkManager();
    await nm.driver.rejoin("wlan0", "uuid-office");
    await nm.driver.rejoin("wlan0", "uuid-deleted");
    expect(nm.called("ActivateConnection")).toEqual([]);
    nm.moveAway();
    await nm.driver.rejoin("wlan0", "uuid-office");
    expect(nm.called("ActivateConnection")[0]?.args).toEqual(["/s/1", "/d/wifi", "/"]);
    expect(nm.open()).toBe(0);
  });
});
