import { createRequire } from "node:module";
import { Worker } from "node:worker_threads";
import type { Adapter, WifiDriver } from "./wifi.js";

type Request =
  | { kind: "adapters" }
  | { kind: "join"; device: string; ssid: string; password: string }
  | { kind: "leave"; device: string; ssid: string };

type Result = Adapter[] | "joined" | "absent" | "refused" | "left";
type Run = (request: Request) => Promise<Result>;

// Every Cocoa call for a request runs on the same worker thread, including the pool push and pop.
const CORE_WLAN = `
const { parentPort, workerData } = require("node:worker_threads");
const koffi = require(workerData.koffi);
const objc = koffi.load("/usr/lib/libobjc.A.dylib");
koffi.load("/System/Library/Frameworks/CoreWLAN.framework/CoreWLAN");
const cls = objc.func("objc_getClass", "void *", ["str"]);
const sel = objc.func("sel_registerName", "void *", ["str"]);
const method = (result, ...args) => objc.func("objc_msgSend", result, ["void *", "void *", ...args]);
const get = method("void *");
const getString = method("str");
const getInteger = method("intptr_t");
const getBool = method("bool");
const withObject = method("void *", "void *");
const withIndex = method("void *", "size_t");
const withString = method("void *", "str");
const scan = method("void *", "void *", "void *");
const associate = method("bool", "void *", "void *", "void *");
const power = method("bool", "bool", "void *");
const commit = method("bool", "void *", "void *", "void *");
const strip = method("void", "size_t");
const replace = method("void", "void *");
const release = method("void");
const string = (value) => withString(cls("NSString"), sel("stringWithUTF8String:"), value);
const push = objc.func("objc_autoreleasePoolPush", "void *", []);
const pop = objc.func("objc_autoreleasePoolPop", "void", ["void *"]);

function run(request) {
  const client = get(cls("CWWiFiClient"), sel("sharedWiFiClient"));
  if (request.kind === "adapters") {
    const interfaces = get(client, sel("interfaces"));
    const found = [];
    for (let i = 0; i < Number(getInteger(interfaces, sel("count"))); i++) {
      const wifi = withIndex(interfaces, sel("objectAtIndex:"), i);
      if (!getBool(wifi, sel("powerOn"))) continue;
      const name = get(wifi, sel("interfaceName"));
      const busy = Number(getInteger(wifi, sel("rssiValue"))) !== 0;
      found.push({ id: getString(name, sel("UTF8String")), busy, previous: busy ? "auto" : null });
    }
    return found;
  }

  const wifi = withObject(client, sel("interfaceWithName:"), string(request.device));
  if (!wifi) return request.kind === "leave" ? "left" : "absent";
  if (request.kind === "join") {
    const networks = scan(wifi, sel("scanForNetworksWithName:error:"), string(request.ssid), null);
    const network = get(networks, sel("anyObject"));
    if (!network) return "absent";
    return associate(wifi, sel("associateToNetwork:password:error:"), network, string(request.password), null)
      ? "joined" : "refused";
  }

  // Removing a preferred profile can require administrator rights. Still cycle the radio so
  // the session leaves the Note when macOS refuses to update its preferred list.
  const configuration = get(get(wifi, sel("configuration")), sel("mutableCopy"));
  const profiles = get(get(configuration, sel("networkProfiles")), sel("mutableCopy"));
  try {
    for (let i = Number(getInteger(profiles, sel("count"))) - 1; i >= 0; i--) {
      const profile = withIndex(profiles, sel("objectAtIndex:"), i);
      if (getString(get(profile, sel("ssid")), sel("UTF8String")) === request.ssid) {
        strip(profiles, sel("removeObjectAtIndex:"), i);
        replace(configuration, sel("setNetworkProfiles:"), profiles);
        commit(wifi, sel("commitConfiguration:authorization:error:"), configuration, null, null);
      }
    }
  } finally {
    release(profiles, sel("release"));
    release(configuration, sel("release"));
  }
  const off = power(wifi, sel("setPower:error:"), false, null);
  const on = power(wifi, sel("setPower:error:"), true, null);
  if (!off || !on) throw new Error("macOS could not cycle the adapter.");
  return "left";
}

const pool = push();
try {
  parentPort.postMessage(run(workerData.request));
} finally {
  pop(pool);
}
`;

const run: Run = (request) =>
  new Promise((resolve, reject) => {
    const resolveModule = typeof require === "function" ? require : createRequire(import.meta.url);
    const workerData = { request, koffi: resolveModule.resolve("koffi") };
    const worker = new Worker(CORE_WLAN, { eval: true, workerData });
    worker.once("message", resolve);
    worker.once("error", () => reject(new Error("CoreWLAN request failed.")));
    worker.once("exit", () => reject(new Error("CoreWLAN worker ended without a reply.")));
  });

export function macWifiDriver(request: Run = run): WifiDriver {
  return {
    async adapters() {
      const adapters = await request({ kind: "adapters" });
      if (!Array.isArray(adapters)) throw new Error("CoreWLAN did not list the adapters.");
      return adapters;
    },

    async connect(device, ssid, password, signal) {
      signal.throwIfAborted();
      const timeout = AbortSignal.timeout(30_000);
      // A scan or association cannot be interrupted. The switcher restores the adapter after
      // this call settles, so a late association cannot overtake restoration.
      const outcome = await request({ kind: "join", device, ssid, password });
      signal.throwIfAborted();
      timeout.throwIfAborted();
      if (outcome === "absent") throw new Error("The Note's Wi-Fi network did not appear.");
      if (outcome !== "joined") throw new Error("macOS could not join the network.");
    },

    async release(left) {
      if (!left) return;
      await request({ kind: "leave", device: left.adapter, ssid: left.ssid });
    },

    async rejoin() {},
  };
}
