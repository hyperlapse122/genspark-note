// The Wi-Fi part of a fast download: join the Note's access point, take the file over TCP, and undo both.
// No Node or Electron imports, so the mobile app can use it.
import type { FastDownloadOptions, TcpLink } from "./contract.js";
import {
  cancelTransferCommand,
  fileStreamCommand,
  NoteFileStream,
  type WifiAccess,
  wifiCommand,
} from "./protocol.js";
import { crc32, openExchange } from "./storage.js";

const JOIN_MS = 30_000;
const OPEN_MS = 15_000;
/** A request that nothing answers is sent again after this long. */
const REPEAT_MS = 1000;
const SILENCE_MS = 5000;
/** The socket stays open this long after the Note is told to switch its Wi-Fi off. */
const OFF_MS = 200;
const SWITCH_OFF_MS = 1500;
const CRC_TRIES = 4;

type Job = Omit<FastDownloadOptions, "fromByte" | "signal"> & {
  access: WifiAccess;
  sn: number;
  size: number;
  fromByte: number;
  signal: AbortSignal;
  /** Tells the Note over Bluetooth to switch its Wi-Fi off, for when the socket never opened. */
  switchOff(): void | Promise<void>;
};

/** Runs `work` with a signal that also aborts after `ms`. */
async function limited<T>(
  ms: number,
  signal: AbortSignal,
  late: string,
  work: (signal: AbortSignal) => Promise<T>,
): Promise<T> {
  signal.throwIfAborted();
  const limit = new AbortController();
  const abort = () => limit.abort(signal.reason);
  signal.addEventListener("abort", abort, { once: true });
  const timer = setTimeout(() => limit.abort(new Error(late)), ms);
  try {
    return await work(limit.signal);
  } finally {
    clearTimeout(timer);
    signal.removeEventListener("abort", abort);
  }
}

/** Errors come from code outside this file, and none may carry the password on. */
function safe(error: unknown, password: string, otherwise: string): Error {
  const told = error instanceof Error ? `${error.message}\n${error.stack}\n${error.cause}` : null;
  return told !== null && !told.includes(password) ? (error as Error) : new Error(otherwise);
}

export async function fetchOverWifi(job: Job): Promise<void> {
  const { access, signal } = job;
  let joined: { leave(): Promise<void> } | null = null;
  let socket: TcpLink | null = null;
  try {
    joined = await limited(JOIN_MS, signal, "Joining the Note's Wi-Fi took too long.", (stop) =>
      job.network.join(access.ssid, access.password, stop),
    ).catch((error) => {
      throw safe(error, access.password, "Could not join the Note's Wi-Fi.");
    });
    socket = await limited(OPEN_MS, signal, "The Note did not accept a connection.", (stop) =>
      job.openTcp(access.host, access.port, stop),
    );
    await receive(socket, job);
  } finally {
    // The Note first, while there is still a way to reach it, and then this computer's network.
    let switchedOff = false;
    if (socket) {
      let timer: ReturnType<typeof setTimeout> | undefined;
      try {
        const send = socket.write(wifiCommand(0)).then(
          () => true,
          () => false,
        );
        switchedOff = await Promise.race([
          send,
          new Promise<false>((resolve) => {
            timer = setTimeout(() => resolve(false), SWITCH_OFF_MS);
          }),
        ]);
        if (switchedOff) await new Promise((resolve) => setTimeout(resolve, OFF_MS));
      } finally {
        clearTimeout(timer);
        socket.close();
      }
    }
    if (!switchedOff) await job.switchOff();
    await joined?.leave().catch((error) => {
      job.onRestoreFailed?.(safe(error, access.password, "Could not restore the network."));
    });
  }
}

/** The Note sends every packet from the one asked for, back to back, and takes no acknowledgement. */
async function receive(socket: TcpLink, job: Job): Promise<void> {
  const { sn, fromByte, size, signal } = job;
  signal.throwIfAborted();
  let wanted = 1;
  let requested = false;
  let receiving = true;
  const send = (frame: Uint8Array) => {
    if (requested && receiving) socket.write(frame).catch(() => {});
  };
  const exchange = openExchange(send, () => send(cancelTransferCommand()));
  const abort = () => exchange.cancel(signal.reason);
  signal.addEventListener("abort", abort, { once: true });
  const aborted = new Promise<void>((resolve) =>
    signal.addEventListener("abort", () => resolve(), { once: true }),
  );
  socket.onData(exchange.push);
  socket.closed.then(() => {
    if (receiving) exchange.cancel(new Error("The Note closed the Wi-Fi connection."));
  });

  const stream = new NoteFileStream();
  let unheard = false;
  const ask = (status: number) => {
    requested = true;
    unheard = true;
    exchange.port.send(fileStreamCommand(status, sn, wanted));
  };
  try {
    let quiet = 0;
    let offset = 0;
    let damaged = 0;
    for (;;) {
      const bytes = await exchange.port.next(REPEAT_MS);
      if (!bytes) {
        quiet += REPEAT_MS;
        if (quiet >= SILENCE_MS) throw new Error("The Note stopped sending over Wi-Fi.");
        if (unheard) ask(0);
        continue;
      }
      quiet = 0;
      unheard = false;
      for (const frame of stream.push(bytes)) {
        if (frame.kind === "ready") ask(0);
        // Packets still on the way after a request to send one again are passed over.
        if (frame.kind !== "packet" || frame.sn !== sn || frame.packet !== wanted) continue;
        if (crc32(frame.data) !== frame.crc) {
          if (++damaged === CRC_TRIES) throw new Error("The Note's data arrived damaged.");
          ask(1);
          continue;
        }
        damaged = 0;
        const skip = Math.max(0, fromByte - offset);
        offset += frame.data.length;
        if (skip < frame.data.length) {
          // Not held up by a writer that is slow to return once the transfer is cancelled.
          await Promise.race([
            job.onPacket(frame.data.subarray(skip), frame.packet, frame.total),
            aborted,
          ]);
        }
        // Before the abort check, so that nothing can fail a download that is complete.
        if (frame.packet >= frame.total) {
          if (offset !== size) throw new Error("The Note sent less than the whole recording.");
          return;
        }
        signal.throwIfAborted();
        wanted++;
      }
    }
  } catch (error) {
    exchange.cancel(error);
    throw error;
  } finally {
    receiving = false;
    signal.removeEventListener("abort", abort);
  }
}
