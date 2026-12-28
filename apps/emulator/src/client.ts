// The bridge's client. No Node imports, so browsers can use it.
import type {
  LinkClosed,
  NoteLink,
  NoteTransport,
  WifiNetwork,
} from "@hyperlapse122/genspark-note-protocol/contract";
import { NOTE_UUID, parseAdvertisement } from "@hyperlapse122/genspark-note-protocol/protocol";
import { type Answer, fromBase64, type Push, type Request, toBase64 } from "./messages.js";

export type BridgeTransport = NoteTransport & {
  /** Closes the socket, and with it every link. A later scan or connect opens a new one. */
  close(): void;
};

type Socket = {
  request(request: Request): Promise<Answer>;
  links: Map<number, { notify(data: Uint8Array): void; closed(reason: LinkClosed): void }>;
  scans: Set<(push: Extract<Push, { event: "advertisement" }>) => void>;
  closed: Promise<void>;
  close(): void;
};

/** The emulator's access point is on this computer already, so there is no network to join or leave. */
export const emulatorNetwork: WifiNetwork = {
  async join(_ssid, _password, signal) {
    signal.throwIfAborted();
    return { leave: async () => {} };
  },
};

/** Reaches a Note emulator over its bridge, for use with `createNoteSession`. */
export function createBridgeTransport({ url, token }: { url: string; token: string }): BridgeTransport {
  let opened: Promise<Socket> | null = null;

  const open = () => {
    if (opened) return opened;
    const address = new URL(url);
    address.searchParams.set("token", token);
    const opening = openSocket(address.href);
    opened = opening;
    const forget = () => {
      if (opened === opening) opened = null;
    };
    opening.then((socket) => socket.closed.then(forget), forget);
    return opening;
  };

  return {
    adapter: () => "on",
    async scan(onFound, stop) {
      if (stop.aborted) return;
      const socket = await open();
      const found = (push: Extract<Push, { event: "advertisement" }>) => {
        const parsed = parseAdvertisement(fromBase64(push.data), push.name);
        if (parsed) onFound({ ...parsed, handle: push.handle, rssi: push.rssi });
      };
      const stopped = new Promise<void>((resolve) => {
        if (stop.aborted) resolve();
        stop.addEventListener("abort", () => resolve(), { once: true });
      });
      socket.scans.add(found);
      try {
        await socket.request({ op: "scan" });
        await Promise.race([stopped, socket.closed]);
      } finally {
        socket.scans.delete(found);
        if (!socket.scans.size) socket.request({ op: "stopScan" }).catch(() => {});
      }
    },
    async connect(target, stop) {
      stop.throwIfAborted();
      const socket = await open();
      stop.throwIfAborted();
      const { connection, maxWrite } = await socket.request({ op: "connect", handle: target.handle });
      if (connection === undefined || maxWrite === undefined) throw new Error("The bridge is incompatible.");
      const link = bridgeLink(socket, connection, maxWrite);
      const abort = () => void link.close();
      stop.addEventListener("abort", abort, { once: true });
      void link.closed.then(() => stop.removeEventListener("abort", abort));
      try {
        stop.throwIfAborted();
        await socket.request({ op: "subscribe", connection, characteristic: NOTE_UUID.notify });
        return link;
      } catch (error) {
        await link.close();
        throw error;
      }
    },
    close() {
      opened?.then((socket) => socket.close(), () => {});
    },
  };
}

function bridgeLink(socket: Socket, connection: number, maxWrite: number): NoteLink {
  let listener: ((data: Uint8Array) => void) | null = null;
  let resolveClosed!: (reason: LinkClosed) => void;
  const closed = new Promise<LinkClosed>((resolve) => {
    resolveClosed = resolve;
  });
  const end = (reason: LinkClosed) => {
    socket.links.delete(connection);
    resolveClosed(reason);
  };
  socket.links.set(connection, { notify: (data) => listener?.(data), closed: end });
  void socket.closed.then(() => end("timeout"));
  const read = async (characteristic: string) => {
    const { data = "" } = await socket.request({ op: "read", connection, characteristic });
    return fromBase64(data);
  };
  return {
    maxWrite,
    write: async (frame) => {
      await socket.request({
        op: "write",
        connection,
        characteristic: NOTE_UUID.command,
        data: toBase64(frame),
      });
    },
    onNotify: (next) => {
      listener = next;
    },
    readInfo: async () => new TextDecoder().decode(await read(NOTE_UUID.info)),
    readBattery: async () => (await read(NOTE_UUID.battery))[0] ?? null,
    closed,
    close: async () => {
      if (!socket.links.has(connection)) return;
      end("local");
      await socket.request({ op: "disconnect", connection }).catch(() => {});
    },
  };
}

function openSocket(address: string): Promise<Socket> {
  return new Promise((resolve, reject) => {
    const ws = new WebSocket(address);
    const waiting = new Map<number, { resolve(answer: Answer): void; reject(error: Error): void }>();
    let nextId = 1;
    let resolveClosed!: () => void;
    const socket: Socket = {
      links: new Map(),
      scans: new Set(),
      closed: new Promise<void>((done) => {
        resolveClosed = done;
      }),
      request: (request) =>
        new Promise<Answer>((answered, failed) => {
          if (ws.readyState !== WebSocket.OPEN) return failed(new Error("The bridge connection is closed."));
          const id = nextId++;
          waiting.set(id, { resolve: answered, reject: failed });
          ws.send(JSON.stringify({ id, ...request }));
        }),
      close: () => ws.close(),
    };
    ws.addEventListener("open", () => resolve(socket));
    ws.addEventListener("close", () => {
      const error = new Error("Could not reach the Note emulator, or it closed the connection.");
      reject(error);
      for (const { reject: failed } of waiting.values()) failed(error);
      waiting.clear();
      resolveClosed();
    });
    ws.addEventListener("message", ({ data }) => {
      const message = JSON.parse(String(data)) as Answer | Push;
      if ("event" in message) {
        if (message.event === "advertisement") for (const found of socket.scans) found(message);
        else if (message.event === "notification") {
          socket.links.get(message.connection)?.notify(fromBase64(message.data));
        } else socket.links.get(message.connection)?.closed(message.reason);
        return;
      }
      const request = waiting.get(message.id);
      waiting.delete(message.id);
      if (message.error !== undefined) request?.reject(new Error(message.error));
      else request?.resolve(message);
    });
  });
}
