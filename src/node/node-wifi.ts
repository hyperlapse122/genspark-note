// The Wi-Fi adapter for the computer this runs on.
import { createWifiSwitcher, type NodeWifiNetwork, type WifiDriver } from "./wifi.js";

async function driverFor(platform: NodeJS.Platform): Promise<WifiDriver> {
  // Loaded on demand, so that each OS loads only its own bindings.
  if (platform === "linux") return (await import("./wifi-linux.js")).linuxWifiDriver();
  if (platform === "win32") return (await import("./wifi-windows.js")).windowsWifiDriver();
  if (platform === "darwin") return (await import("./wifi-macos.js")).macWifiDriver();
  throw new Error(`Wi-Fi transfer is not supported on ${platform}.`);
}

/** `stateDir` is where a note of the change is kept until it is undone, for example Electron's `userData`. */
export async function createWifiNetwork({
  stateDir,
  platform = process.platform,
}: {
  stateDir: string;
  platform?: NodeJS.Platform;
}): Promise<NodeWifiNetwork> {
  return createWifiSwitcher(await driverFor(platform), stateDir);
}
