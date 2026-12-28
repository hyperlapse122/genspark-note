import { createServer, type AddressInfo, type Socket } from "node:net";
import { crc32 } from "@hyperlapse122/genspark-note-protocol/storage";

const HOST = "127.0.0.1";
const MAX_COMMAND = 96;

export type AccessPoint = { host: string; port: number; close(): void };

type AccessPointOptions = {
  packetBytes: number;
  file(sn: number): Uint8Array | undefined;
  /** The client asked over the socket to switch Wi-Fi off. */
  switchOff(): void;
};

/** The Note's file server. It listens on loopback, because this computer never leaves its network. */
export async function openAccessPoint(options: AccessPointOptions): Promise<AccessPoint> {
  const sockets = new Set<Socket>();
  const server = createServer((socket) => {
    sockets.add(socket);
    socket.on("close", () => sockets.delete(socket));
    serve(socket, options);
  });
  await new Promise<void>((resolve, reject) => {
    server.once("error", reject);
    server.listen(0, HOST, resolve);
  });
  return {
    host: HOST,
    port: (server.address() as AddressInfo).port,
    close() {
      server.close();
      for (const socket of sockets) socket.destroy();
    },
  };
}

function serve(socket: Socket, { packetBytes, file, switchOff }: AccessPointOptions) {
  /** Counts requests, so that a newer one or a cancel ends the transfer under way. */
  let transfer = 0;
  let pending = "";

  async function send(sn: number, from: number) {
    const mine = ++transfer;
    const bytes = file(sn);
    if (!bytes) return;
    const total = Math.ceil(bytes.length / packetBytes);
    for (let packet = Math.max(1, from); packet <= total; packet++) {
      if (mine !== transfer || socket.destroyed) return;
      const body = bytes.subarray((packet - 1) * packetBytes, packet * packetBytes);
      socket.write(`*DEV#filect#${sn}#${total}#${packet}#${body.length}#${crc32(body)}#`);
      if (!socket.write(body)) {
        await new Promise<void>((resolve) => {
          const done = () => {
            socket.off("drain", done);
            socket.off("close", done);
            resolve();
          };
          socket.on("drain", done);
          socket.on("close", done);
        });
      }
    }
  }

  socket.on("error", () => socket.destroy());
  socket.on("close", () => transfer++);
  socket.on("data", (data) => {
    pending += data.toString("latin1");
    for (;;) {
      const match = /^\*APP#(?:filect#\d+#(\d+)#(\d+)#\d+#\d+|filecmd#(0)|wifi#(0))#/.exec(pending);
      if (!match) break;
      pending = pending.slice(match[0].length);
      const [, sn, packet, cancel, off] = match;
      if (off) return switchOff();
      if (cancel) transfer++;
      else void send(Number(sn), Number(packet));
    }
    if (pending.length > MAX_COMMAND) socket.destroy();
  });
  socket.write("*DEV#filecmd#1#");
}
