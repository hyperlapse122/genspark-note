import { mkdtemp, readFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { type Adapter, createWifiSwitcher, type WifiDriver } from "./wifi.js";

const PASSWORD = "correct-horse-9";
const signal = new AbortController().signal;

let directory: string;
beforeEach(async () => {
  directory = await mkdtemp(join(tmpdir(), "note-wifi-"));
});
afterEach(async () => {
  await rm(directory, { recursive: true, force: true });
});

/** A computer whose adapters each hold the name of the network they are on, or null. */
function computer(networks: Record<string, string | null>, options: { silent?: boolean } = {}) {
  const on = new Map(Object.entries(networks));
  const fail = { connect: false, rejoin: false };
  let during = () => {};
  const driver: WifiDriver = {
    adapters: async () =>
      [...on].map(
        ([id, network]): Adapter => ({
          id,
          busy: network !== null,
          previous: options.silent ? null : network,
        }),
      ),
    connect: async (adapter, ssid) => {
      on.set(adapter, ssid);
      during();
      if (fail.connect) throw new Error("wrong key");
    },
    release: async (left) => {
      for (const [id, network] of on) if (network === left?.ssid) on.set(id, null);
    },
    rejoin: async (adapter, previous) => {
      if (fail.rejoin) throw new Error("out of range");
      on.set(adapter, previous);
    },
  };
  return {
    on: () => Object.fromEntries(on),
    fail,
    whileConnecting: (work: () => void) => {
      during = work;
    },
    switcher: () => createWifiSwitcher(driver, directory),
  };
}

const state = () => readFile(join(directory, "note-wifi.json"), "utf8");

describe("createWifiSwitcher", () => {
  it("takes the adapter that is not in use", async () => {
    const pc = computer({ wlan0: "office", wlan1: null });
    const joined = await pc.switcher().join("Note", PASSWORD, signal);
    expect(pc.on()).toEqual({ wlan0: "office", wlan1: "Note" });
    await joined.leave();
    expect(pc.on()).toEqual({ wlan0: "office", wlan1: null });
  });

  it("gives the only adapter its network back, and records no password", async () => {
    const pc = computer({ wlan0: "office" });
    const joined = await pc.switcher().join("Note", PASSWORD, signal);
    expect(await state()).not.toContain(PASSWORD);
    await joined.leave();
    await joined.leave();
    expect(pc.on()).toEqual({ wlan0: "office" });
    await expect(state()).rejects.toThrow("ENOENT");
  });

  it("does not take away a network it could not give back", async () => {
    const pc = computer({ wlan0: "office" }, { silent: true });
    await expect(pc.switcher().join("Note", PASSWORD, signal)).rejects.toThrow("No Wi-Fi adapter");
    expect(pc.on()).toEqual({ wlan0: "office" });
  });

  it("restores after a failed join", async () => {
    const pc = computer({ wlan0: "office" });
    pc.fail.connect = true;
    await expect(pc.switcher().join("Note", PASSWORD, signal)).rejects.toThrow("wrong key");
    expect(pc.on()).toEqual({ wlan0: "office" });
  });

  it("restores after an abort that arrives while joining", async () => {
    const pc = computer({ wlan0: "office" });
    const abort = new AbortController();
    pc.whileConnecting(() => abort.abort());
    await expect(pc.switcher().join("Note", PASSWORD, abort.signal)).rejects.toThrow("aborted");
    expect(pc.on()).toEqual({ wlan0: "office" });
  });

  it("cleans up after a crash", async () => {
    const pc = computer({ wlan0: "office" });
    await pc.switcher().join("Note", PASSWORD, signal);
    await pc.switcher().cleanUp();
    expect(pc.on()).toEqual({ wlan0: "office" });
    await expect(state()).rejects.toThrow("ENOENT");
  });

  it("still owes a network it could not restore", async () => {
    const pc = computer({ wlan0: "office" });
    const switcher = pc.switcher();
    pc.fail.rejoin = true;
    const joined = await switcher.join("Note", PASSWORD, signal);
    await expect(joined.leave()).rejects.toThrow("out of range");
    // The next transfer starts from an idle adapter and still ends on the former network.
    const again = await switcher.join("Note", PASSWORD, signal);
    pc.fail.rejoin = false;
    await again.leave();
    expect(pc.on()).toEqual({ wlan0: "office" });
  });
});
