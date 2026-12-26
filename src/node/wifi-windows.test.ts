import koffi from "koffi";
import { describe, expect, it } from "vitest";
import {
  CONNECTION_BYTES,
  INTERFACE_BYTES,
  parseInterfaceList,
  parseProfileName,
  profileXml,
  SIGNATURES,
  type Wlan,
  windowsWifiDriver,
} from "./wifi-windows.js";

const PASSWORD = "correct-horse<&>";
const signal = new AbortController().signal;

/** One adapter on "office", with the profiles Windows has saved. */
function windows(options: { location?: boolean } = {}) {
  const guid = new Uint8Array(16).fill(7);
  const profiles = new Map([["office", "<saved/>"]]);
  let current: string | null = "office";
  const wlan: Wlan = {
    interfaces: () => [{ guid, state: current ? 1 : 4 }],
    currentProfile: () => (options.location === false ? null : current),
    setProfile: (_, xml) => {
      profiles.set("tb-note-wifi", xml);
      return { code: 0, reason: 0 };
    },
    connect: (_, profile) => {
      if (!profiles.has(profile)) return 1168;
      current = profile;
      return 0;
    },
    deleteProfile: (_, profile) => {
      if (!profiles.delete(profile)) return 1168;
      if (current === profile) current = null;
      return 0;
    },
  };
  return { wlan, driver: windowsWifiDriver(wlan), profiles, current: () => current };
}

const ID = "07".repeat(16);

describe("windowsWifiDriver", () => {
  it("joins with a manual WPA2 profile, removes it and goes back", async () => {
    const pc = windows();
    expect(await pc.driver.adapters()).toEqual([{ id: ID, busy: true, previous: "office" }]);
    await pc.driver.connect(ID, "Note", PASSWORD, signal);
    expect(pc.current()).toBe("tb-note-wifi");
    const xml = pc.profiles.get("tb-note-wifi");
    expect(xml).toContain("<connectionMode>manual</connectionMode>");
    expect(xml).toContain("<authentication>WPA2PSK</authentication>");
    expect(xml).toContain("<keyMaterial>correct-horse&#60;&#38;&#62;</keyMaterial>");
    await pc.driver.release(null);
    await pc.driver.release(null);
    await pc.driver.rejoin(ID, "office");
    expect(pc.current()).toBe("office");
    expect([...pc.profiles.keys()]).toEqual(["office"]);
  });

  it("cannot say what to return to without location access", async () => {
    expect(await windows({ location: false }).driver.adapters()).toEqual([
      { id: ID, busy: true, previous: null },
    ]);
  });

  it("names the error code, never the profile, when Windows refuses it", async () => {
    const pc = windows();
    pc.wlan.setProfile = () => ({ code: 1206, reason: 5 });
    await expect(pc.driver.connect(ID, "Note", PASSWORD, signal)).rejects.toThrow(
      /^Windows could not add the Wi-Fi profile \(error 1206, reason 5\)\.$/,
    );
  });

  it("has nothing to go back to when the former profile was deleted", async () => {
    await expect(windows().driver.rejoin(ID, "gone")).resolves.toBeUndefined();
  });
});

describe("the WLAN structures", () => {
  it("are read at their documented offsets", () => {
    const list = Buffer.alloc(8 + 2 * INTERFACE_BYTES);
    list.writeUInt32LE(2, 0);
    list.fill(1, 8, 24);
    list.writeUInt32LE(4, 8 + 528);
    list.fill(2, 8 + INTERFACE_BYTES, 8 + INTERFACE_BYTES + 16);
    list.writeUInt32LE(1, 8 + INTERFACE_BYTES + 528);
    expect(parseInterfaceList(list)).toEqual([
      { guid: new Uint8Array(16).fill(1), state: 4 },
      { guid: new Uint8Array(16).fill(2), state: 1 },
    ]);
    const connection = Buffer.alloc(CONNECTION_BYTES);
    connection.write("사무실 5G", 8, "utf16le");
    expect(parseProfileName(connection)).toBe("사무실 5G");
  });

  it("are declared in a form koffi accepts", () => {
    for (const signature of Object.values(SIGNATURES)) {
      expect(() => koffi.proto(signature), signature).not.toThrow();
    }
  });

  it("keeps a network name from reaching out of its element", () => {
    expect(profileXml("a</name>", "password1")).toContain("<name>a&#60;/name&#62;</name>");
  });
});
