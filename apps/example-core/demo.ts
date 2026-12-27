import type { DeviceState, NoteQuality, NoteSession, NoteStorage } from "@hyperlapse122/genspark-note-protocol";
import type { Advertisement } from "@hyperlapse122/genspark-note-protocol/contract";
import { createFakeNoteTransport } from "@hyperlapse122/genspark-note-protocol/fake-note";

export const mockTransport = () => createFakeNoteTransport(new Map([
  ["sample.raw", new Uint8Array(400).fill(24)],
]));

export type DemoState = {
  device: DeviceState;
  packets: number;
  files: NoteStorage["files"];
};

export function createDemo(session: NoteSession, render: (state: DemoState) => void) {
  let device: DeviceState = { bluetooth: "available", scanning: false, connection: "disconnected", recording: "idle" };
  let files: NoteStorage["files"] = [];
  let packets = 0;
  let meter: ReturnType<typeof setTimeout> | undefined;
  const refresh = () => render({ device, files, packets });
  const update = (change: Partial<DeviceState>) => {
    device = { ...device, ...change };
    refresh();
  };
  const remove = session.onEvent((event) => {
    switch (event.kind) {
      case "ready":
        update({ connection: "ready", batteryPercent: event.battery ?? undefined, error: undefined });
        break;
      case "recording": update({ recording: "recording" }); break;
      case "paused": update({ recording: "paused" }); break;
      case "stopped": update({ recording: "idle" }); break;
      case "lost":
        files = [];
        update({ connection: "connecting", batteryPercent: undefined });
        break;
      case "failed":
        files = [];
        if (event.reason === "no-audio") update({ recording: "idle", error: "The recorder sent no audio." });
        else update({ connection: "disconnected", recording: "idle", batteryPercent: undefined, error: event.reason });
        break;
      case "packets":
        packets += event.packets.length;
        meter ??= setTimeout(() => {
          meter = undefined;
          refresh();
        }, 250);
        break;
    }
  });

  return {
    async connect(target: Advertisement) {
      update({ connection: "connecting", deviceId: target.handle });
      try {
        await session.connect(target);
      } catch (error) {
        update({ connection: "disconnected", deviceId: undefined, batteryPercent: undefined });
        throw error;
      }
    },
    async start(quality: NoteQuality = 0) {
      packets = 0;
      update({ recording: "starting" });
      try {
        await session.start(quality);
      } catch (error) {
        update({ recording: "idle" });
        throw error;
      }
    },
    pause: () => session.pause(),
    resume: () => session.resume(),
    stop: () => session.stop(),
    async list() {
      files = (await session.storage()).files;
      refresh();
    },
    async download(file: NoteStorage["files"][number]) {
      if (file.size > 16 * 1024 * 1024) throw new Error("The example can save files up to 16 MiB.");
      const bytes = new Uint8Array(file.size);
      let offset = 0;
      await session.download(file.name, {
        expected: file,
        onPacket(data) {
          bytes.set(data, offset);
          offset += data.length;
        },
      });
      if (offset !== bytes.length) throw new Error("The download ended before the file was complete.");
      return bytes;
    },
    async disconnect() {
      try {
        await session.disconnect();
      } finally {
        remove();
        clearTimeout(meter);
        files = [];
        update({ connection: "disconnected", recording: "idle", batteryPercent: undefined, deviceId: undefined });
      }
    },
  };
}

export type Demo = ReturnType<typeof createDemo>;

export function safeFileName(name: string) {
  return name.replace(/[^a-zA-Z0-9_.-]/g, "_").replace(/^\.+/, "") || "recording.raw";
}
