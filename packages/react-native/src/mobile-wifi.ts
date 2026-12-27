import type { DeviceState } from "@hyperlapse122/genspark-note-protocol/device";
import type { OpenTcp, WifiNetwork } from "@hyperlapse122/genspark-note-protocol/contract";

type WifiEvent = { id: string; bytes?: number[] };
export type WifiNative = {
  prepareWifi(): Promise<boolean>;
  joinWifi(id: string, ssid: string, password: string): Promise<void>;
  openWifiTcp(id: string, host: string, port: number): Promise<void>;
  writeWifiTcp(id: string, bytes: number[]): Promise<void>;
  closeWifi(id: string): Promise<void>;
  getState(): Promise<DeviceState>;
  addListener(event: "onWifiData", listener: (data: WifiEvent) => void): { remove(): void };
  addListener(event: "onStateChange", listener: (state: DeviceState) => void): { remove(): void };
};

export type MobileWifi = {
  prepare(signal: AbortSignal): Promise<boolean>;
  waitForBluetooth(ownerId: string, deviceId: string, signal: AbortSignal): Promise<void>;
  session(): { network: WifiNetwork; openTcp: OpenTcp };
};

function abortable<T>(signal: AbortSignal, work: () => Promise<T>): Promise<T> {
  signal.throwIfAborted();
  let stop = () => {};
  return new Promise<T>((resolve, reject) => {
    stop = () => reject(signal.reason);
    signal.addEventListener("abort", stop, { once: true });
    work().then(resolve, reject);
  }).finally(() => signal.removeEventListener("abort", stop));
}

export class BluetoothReturnTimeout extends Error {}

let sequence = 0;

export function mobileWifi(native: WifiNative): MobileWifi {
  return {
    prepare: (signal) => abortable(signal, () => native.prepareWifi()),
    async waitForBluetooth(ownerId, deviceId, signal) {
      signal.throwIfAborted();
      let remove = () => {};
      let stop = () => {};
      let timer: ReturnType<typeof setTimeout> | undefined;
      try {
        await new Promise<void>((resolve, reject) => {
          const inspect = (state: DeviceState) => {
            if (
              state.ownerId !== ownerId ||
              state.deviceId !== deviceId ||
              state.recording !== "idle"
            )
              reject(new Error("The Note recovery scope changed."));
            else if (state.connection === "ready") resolve();
          };
          const subscription = native.addListener("onStateChange", inspect);
          remove = () => subscription.remove();
          stop = () => reject(signal.reason);
          signal.addEventListener("abort", stop, { once: true });
          timer = setTimeout(
            () => reject(new BluetoothReturnTimeout("The Note did not reconnect over Bluetooth.")),
            25_000,
          );
          native.getState().then(inspect, reject);
        });
      } finally {
        clearTimeout(timer);
        signal.removeEventListener("abort", stop);
        remove();
      }
    },
    session() {
      const id = String(++sequence);
      return {
        network: {
          async join(ssid, password, signal) {
            try {
              await abortable(signal, () => native.joinWifi(id, ssid, password));
              signal.throwIfAborted();
              return { leave: () => native.closeWifi(id) };
            } catch (error) {
              await native.closeWifi(id);
              throw error;
            }
          },
        },
        async openTcp(host, port, signal) {
          let onData: ((bytes: Uint8Array) => void) | undefined;
          const pending: Uint8Array[] = [];
          let lost = false;
          let closed = () => {};
          const ended = new Promise<void>((resolve) => {
            closed = resolve;
          });
          const listener = native.addListener("onWifiData", (frame) => {
            if (frame.id !== id) return;
            if (!frame.bytes) {
              lost = true;
              closed();
              return;
            }
            const bytes = Uint8Array.from(frame.bytes);
            if (onData) onData(bytes);
            else pending.push(bytes);
          });
          try {
            await abortable(signal, async () => {
              for (;;) {
                signal.throwIfAborted();
                try {
                  await native.openWifiTcp(id, host, port);
                  return;
                } catch (error) {
                  if (lost) throw error;
                  await new Promise((resolve) => setTimeout(resolve, 300));
                }
              }
            });
          } catch (error) {
            listener.remove();
            throw error;
          }
          return {
            write: (data) => native.writeWifiTcp(id, Array.from(data)),
            onData(receive) {
              onData = receive;
              for (const bytes of pending) receive(bytes);
              pending.length = 0;
            },
            closed: ended,
            close() {
              listener.remove();
              closed();
            },
          };
        },
      };
    },
  };
}
