import { describe, expect, it, vi } from "vitest";
import { macWifiDriver } from "./wifi-macos.js";

describe("macWifiDriver", () => {
  it("uses CoreWLAN for adapter discovery, association, and release", async () => {
    const adapters = [{ id: "en0", busy: true, previous: "auto" }];
    const request = vi
      .fn()
      .mockResolvedValueOnce(adapters)
      .mockResolvedValueOnce("joined")
      .mockResolvedValueOnce("left");
    const driver = macWifiDriver(request);
    expect(await driver.adapters()).toEqual(adapters);
    await driver.connect("en0", "Note", "password", new AbortController().signal);
    await driver.release(null);
    await driver.release({ adapter: "en0", ssid: "Note", previous: "auto" });
    expect(request.mock.calls).toEqual([
      [{ kind: "adapters" }],
      [{ kind: "join", device: "en0", ssid: "Note", password: "password" }],
      [{ kind: "leave", device: "en0", ssid: "Note" }],
    ]);
  });

  it.each(["refused", "absent"])("rejects when CoreWLAN returns %s", async (outcome) => {
    const driver = macWifiDriver(vi.fn().mockResolvedValue(outcome));
    await expect(
      driver.connect("en0", "Note", "password", new AbortController().signal),
    ).rejects.toThrow();
  });

  it("lets an in-flight association settle before reporting cancellation", async () => {
    let finish!: (value: "joined") => void;
    const request = new Promise<"joined">((resolve) => {
      finish = resolve;
    });
    const stop = new AbortController();
    const driver = macWifiDriver(() => request);
    const connected = driver.connect("en0", "Note", "password", stop.signal);
    const settled = vi.fn();
    void connected.catch(settled);
    stop.abort();
    await Promise.resolve();
    expect(settled).not.toHaveBeenCalled();
    finish("joined");
    await expect(connected).rejects.toMatchObject({ name: "AbortError" });
  });
});
