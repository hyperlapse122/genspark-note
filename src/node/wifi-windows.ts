// Wi-Fi through the native WLAN API (wlanapi.dll). The profile, password included, is handed over in memory, so
// no file and no process argument holds it.
import koffi from "koffi";
import { PROFILE, type WifiDriver } from "./wifi.js";

export type WlanInterface = { guid: Uint8Array; state: number };

/** The few calls of the WLAN API that are used. The numbers returned are Win32 error codes. */
export type Wlan = {
  interfaces(): WlanInterface[];
  /** The profile in use, or null when there is none or Windows will not say. */
  currentProfile(guid: Uint8Array): string | null;
  setProfile(guid: Uint8Array, xml: string): { code: number; reason: number };
  connect(guid: Uint8Array, profile: string): number;
  deleteProfile(guid: Uint8Array, profile: string): number;
};

/** `WLAN_INTERFACE_STATE`. */
const NOT_READY = 0;
const CONNECTED = 1;
const NOT_FOUND = 1168;
const JOIN_MS = 25_000;
const REJOIN_MS = 20_000;
const POLL_MS = 500;

/** `WLAN_INTERFACE_INFO_LIST`: two DWORDs, then a GUID, 256 UTF-16 units and a state for each interface. */
export const INTERFACE_BYTES = 16 + 512 + 4;
export function parseInterfaceList(bytes: Uint8Array): WlanInterface[] {
  const view = Buffer.from(bytes);
  return Array.from({ length: view.readUInt32LE(0) }, (_, i) => {
    const at = 8 + i * INTERFACE_BYTES;
    return {
      guid: Uint8Array.from(view.subarray(at, at + 16)),
      state: view.readUInt32LE(at + 528),
    };
  });
}

/** `WLAN_CONNECTION_ATTRIBUTES` starts with a state, a mode, and 256 UTF-16 units of profile name. */
export const CONNECTION_BYTES = 8 + 512;
export function parseProfileName(bytes: Uint8Array): string {
  const name = Buffer.from(bytes).subarray(8, CONNECTION_BYTES).toString("utf16le");
  return name.split("\0")[0] as string;
}

const escapeXml = (text: string) => text.replace(/[&<>"']/g, (char) => `&#${char.charCodeAt(0)};`);

/** A WPA2 profile that Windows never connects to by itself. */
export function profileXml(ssid: string, password: string): string {
  return `<?xml version="1.0"?>
<WLANProfile xmlns="http://www.microsoft.com/networking/WLAN/profile/v1">
  <name>${PROFILE}</name>
  <SSIDConfig><SSID><name>${escapeXml(ssid)}</name></SSID></SSIDConfig>
  <connectionType>ESS</connectionType>
  <connectionMode>manual</connectionMode>
  <MSM><security>
    <authEncryption><authentication>WPA2PSK</authentication><encryption>AES</encryption><useOneX>false</useOneX></authEncryption>
    <sharedKey><keyType>passPhrase</keyType><protected>false</protected><keyMaterial>${escapeXml(password)}</keyMaterial></sharedKey>
  </security></MSM>
</WLANProfile>`;
}

// Registered once per process, under the name the `WlanConnect` signature uses.
koffi.struct("WLAN_CONNECTION_PARAMETERS", {
  wlanConnectionMode: "int",
  strProfile: "str16",
  pDot11Ssid: "void *",
  pDesiredBssidList: "void *",
  dot11BssType: "int",
  dwFlags: "uint32_t",
});

export const SIGNATURES = {
  open: "uint32_t __stdcall WlanOpenHandle(uint32_t version, void *reserved, _Out_ uint32_t *negotiated, _Out_ void **handle)",
  close: "uint32_t __stdcall WlanCloseHandle(void *handle, void *reserved)",
  enumerate:
    "uint32_t __stdcall WlanEnumInterfaces(void *handle, void *reserved, _Out_ void **list)",
  query:
    "uint32_t __stdcall WlanQueryInterface(void *handle, const uint8_t *guid, int opcode, void *reserved, _Out_ uint32_t *size, _Out_ void **data, void *type)",
  setProfile:
    "uint32_t __stdcall WlanSetProfile(void *handle, const uint8_t *guid, uint32_t flags, const char16_t *xml, const char16_t *security, int overwrite, void *reserved, _Out_ uint32_t *reason)",
  connect:
    "uint32_t __stdcall WlanConnect(void *handle, const uint8_t *guid, const WLAN_CONNECTION_PARAMETERS *parameters, void *reserved)",
  deleteProfile:
    "uint32_t __stdcall WlanDeleteProfile(void *handle, const uint8_t *guid, const char16_t *name, void *reserved)",
  free: "void __stdcall WlanFreeMemory(void *memory)",
};

export function openWlan(): Wlan {
  const library = koffi.load("wlanapi.dll");
  const api = {
    open: library.func(SIGNATURES.open),
    close: library.func(SIGNATURES.close),
    enumerate: library.func(SIGNATURES.enumerate),
    query: library.func(SIGNATURES.query),
    setProfile: library.func(SIGNATURES.setProfile),
    connect: library.func(SIGNATURES.connect),
    deleteProfile: library.func(SIGNATURES.deleteProfile),
    free: library.func(SIGNATURES.free),
  };
  const read = (pointer: unknown, length: number) =>
    Uint8Array.from(koffi.decode(pointer, "uint8_t", length) as ArrayLike<number>);

  function using<T>(work: (handle: unknown) => T): T {
    const handle: unknown[] = [null];
    const code = api.open(2, null, [0], handle);
    if (code !== 0) throw new Error(`Windows Wi-Fi is not available (error ${code}).`);
    try {
      return work(handle[0]);
    } finally {
      api.close(handle[0], null);
    }
  }

  return {
    interfaces: () =>
      using((handle) => {
        const list: unknown[] = [null];
        const code = api.enumerate(handle, null, list);
        if (code !== 0) throw new Error(`Windows could not list Wi-Fi adapters (error ${code}).`);
        try {
          const count = Buffer.from(read(list[0], 4)).readUInt32LE(0);
          return parseInterfaceList(read(list[0], 8 + count * INTERFACE_BYTES));
        } finally {
          api.free(list[0]);
        }
      }),
    currentProfile: (guid) =>
      using((handle) => {
        const data: unknown[] = [null];
        // 7 is `wlan_intf_opcode_current_connection`, which Windows 11 24H2 refuses without location access.
        if (api.query(handle, guid, 7, null, [0], data, null) !== 0) return null;
        try {
          return parseProfileName(read(data[0], CONNECTION_BYTES));
        } finally {
          api.free(data[0]);
        }
      }),
    setProfile: (guid, xml) =>
      using((handle) => {
        const reason = [0];
        // 2 is `WLAN_PROFILE_USER`: this user's own profile, which needs no administrator.
        const code = api.setProfile(handle, guid, 2, xml, null, 1, null, reason);
        return { code, reason: reason[0] as number };
      }),
    connect: (guid, profile) =>
      using((handle) => {
        // Mode 0 connects with a saved profile, and BSS type 1 is infrastructure.
        const parameters = {
          wlanConnectionMode: 0,
          strProfile: profile,
          pDot11Ssid: null,
          pDesiredBssidList: null,
          dot11BssType: 1,
          dwFlags: 0,
        };
        return api.connect(handle, guid, parameters, null);
      }),
    deleteProfile: (guid, profile) =>
      using((handle) => api.deleteProfile(handle, guid, profile, null)),
  };
}

const idOf = (guid: Uint8Array) => Buffer.from(guid).toString("hex");

export function windowsWifiDriver(wlan: Wlan = openWlan()): WifiDriver {
  const find = (id: string) => {
    const found = wlan.interfaces().find((candidate) => idOf(candidate.guid) === id);
    if (!found) throw new Error("The Wi-Fi adapter is gone.");
    return found;
  };

  /** Connecting only starts here, so waits until the adapter is on the profile. */
  async function connectTo(id: string, profile: string, ms: number, signal?: AbortSignal) {
    const began = Date.now();
    while (Date.now() - began < ms) {
      signal?.throwIfAborted();
      const { guid, state } = find(id);
      if (state === CONNECTED) {
        const current = wlan.currentProfile(guid);
        // Without location access the name is unknown, and the socket will show whether this is the Note.
        if (current === profile || current === null) return;
      }
      await new Promise((resolve) => setTimeout(resolve, POLL_MS));
    }
    throw new Error("Windows could not join the network.");
  }

  return {
    async adapters() {
      return wlan
        .interfaces()
        .filter(({ state }) => state !== NOT_READY)
        .map(({ guid, state }) => {
          const busy = state === CONNECTED;
          return { id: idOf(guid), busy, previous: busy ? wlan.currentProfile(guid) : null };
        });
    },

    async connect(adapter, ssid, password, signal) {
      const { guid } = find(adapter);
      const added = wlan.setProfile(guid, profileXml(ssid, password));
      if (added.code !== 0) {
        throw new Error(
          `Windows could not add the Wi-Fi profile (error ${added.code}, reason ${added.reason}).`,
        );
      }
      const code = wlan.connect(guid, PROFILE);
      if (code !== 0) throw new Error(`Windows could not join the network (error ${code}).`);
      await connectTo(adapter, PROFILE, JOIN_MS, signal);
    },

    /** Deleting the profile in use also disconnects. */
    async release() {
      for (const { guid } of wlan.interfaces()) {
        const code = wlan.deleteProfile(guid, PROFILE);
        if (code !== 0 && code !== NOT_FOUND) {
          throw new Error(`Windows could not remove the Wi-Fi profile (error ${code}).`);
        }
      }
    },

    async rejoin(adapter, previous) {
      const { guid } = find(adapter);
      if (wlan.currentProfile(guid) === previous) return;
      const code = wlan.connect(guid, previous);
      if (code === NOT_FOUND) return;
      if (code !== 0) throw new Error(`Windows could not rejoin the network (error ${code}).`);
      await connectTo(adapter, previous, REJOIN_MS);
    },
  };
}
