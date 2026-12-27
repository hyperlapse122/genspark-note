// Takes this computer off its Wi-Fi network for the Note's, and puts it back. The rules are here; what differs
// between operating systems is a WifiDriver.
import { mkdir, readFile, rename, rm, writeFile } from "node:fs/promises";
import { join } from "node:path";
import type { WifiNetwork } from "@hyperlapse122/genspark-note-protocol/contract";

/** The name of the temporary profile, where the OS has one. */
export const PROFILE = "tb-note-wifi";

export type Adapter = {
  id: string;
  /** On a network now. */
  busy: boolean;
  /** What `rejoin` needs to go back to that network, or null when the OS will not say. */
  previous: string | null;
};

/** What was done to an adapter, kept on disk until it is undone. Never holds the password. */
export type Left = { adapter: string; ssid: string; previous: string | null };

export interface WifiDriver {
  /** Wi-Fi adapters whose radio is on. Never a wired one. */
  adapters(): Promise<Adapter[]>;
  /** Adds the temporary profile and connects with it. */
  connect(adapter: string, ssid: string, password: string, signal: AbortSignal): Promise<void>;
  /** Disconnects from the Note and removes the temporary profile. Safe to repeat. Null when nothing is recorded. */
  release(left: Left | null): Promise<void>;
  /** Goes back to `previous`, unless the adapter is already there or that network is no longer known. */
  rejoin(adapter: string, previous: string): Promise<void>;
}

export interface NodeWifiNetwork extends WifiNetwork {
  /** Removes what a crash left behind and goes back to the network from before. Call it when the app starts. */
  cleanUp(): Promise<void>;
}

export function createWifiSwitcher(driver: WifiDriver, stateDir: string): NodeWifiNetwork {
  const file = join(stateDir, "note-wifi.json");

  async function recorded(): Promise<Left | null> {
    try {
      const { adapter, ssid, previous } = JSON.parse(await readFile(file, "utf8"));
      const known = typeof previous === "string" || previous === null;
      return typeof adapter === "string" && typeof ssid === "string" && known
        ? { adapter, ssid, previous }
        : null;
    } catch {
      return null;
    }
  }

  async function record(left: Left) {
    await mkdir(stateDir, { recursive: true });
    await writeFile(`${file}.tmp`, JSON.stringify(left), { mode: 0o600 });
    await rename(`${file}.tmp`, file);
  }

  /** The record outlives a failure, so that the next call tries again. */
  async function restore() {
    const left = await recorded();
    await driver.release(left);
    if (!left) return;
    if (left.previous !== null) await driver.rejoin(left.adapter, left.previous);
    await rm(file, { force: true });
  }

  let last: Promise<unknown> = Promise.resolve();
  const inTurn = <T>(work: () => Promise<T>) => {
    const result = last.then(work);
    last = result.catch(() => {});
    return result;
  };

  return {
    join: (ssid, password, signal) =>
      inTurn(async () => {
        signal.throwIfAborted();
        const stale = await recorded();
        if (stale) await restore().catch(() => {});
        // A network that could not be given back is not taken away.
        const usable = (await driver.adapters()).filter((a) => !a.busy || a.previous !== null);
        const chosen = usable.find((a) => !a.busy) ?? usable[0];
        if (!chosen) {
          throw new Error(
            "No Wi-Fi adapter can be used: none is on, or the OS will not say which network to return to.",
          );
        }
        // A former network that could not be restored last time is still owed.
        const owed = stale?.adapter === chosen.id ? stale.previous : null;
        await record({ adapter: chosen.id, ssid, previous: chosen.busy ? chosen.previous : owed });
        try {
          await driver.connect(chosen.id, ssid, password, signal);
          signal.throwIfAborted();
        } catch (error) {
          await restore().catch(() => {});
          throw error;
        }
        let left = false;
        return {
          leave: () =>
            inTurn(async () => {
              if (left) return;
              await restore();
              left = true;
            }),
        };
      }),
    cleanUp: () => inTurn(restore),
  };
}
