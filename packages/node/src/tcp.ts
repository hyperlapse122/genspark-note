import { connect } from "node:net";
import type { OpenTcp, TcpLink } from "@hyperlapse122/genspark-note-protocol/contract";

const ATTEMPT_MS = 3000;
const RETRY_MS = 500;

function attempt(host: string, port: number, signal: AbortSignal): Promise<TcpLink> {
  return new Promise((resolve, reject) => {
    const socket = connect({ host, port });
    const abandon = () => socket.destroy(new Error("The connection was abandoned."));
    const timer = setTimeout(abandon, ATTEMPT_MS);
    const done = () => {
      clearTimeout(timer);
      signal.removeEventListener("abort", abandon);
    };
    signal.addEventListener("abort", abandon, { once: true });
    const closed = new Promise<void>((ended) => socket.once("close", () => ended()));
    // Stays for the life of the socket: an error after connecting only ends it.
    socket.on("error", (error) => {
      done();
      reject(error);
    });
    socket.once("connect", () => {
      done();
      resolve({
        closed,
        write: (data) =>
          new Promise((written, failed) => {
            socket.write(data, (error) => (error ? failed(error) : written()));
          }),
        onData: (listener) => {
          socket.on("data", (data) => listener(data));
        },
        close: () => void socket.destroy(),
      });
    });
  });
}

export const openTcp: OpenTcp = async (host, port, signal) => {
  for (;;) {
    signal.throwIfAborted();
    try {
      return await attempt(host, port, signal);
    } catch {
      signal.throwIfAborted();
      await new Promise((resolve) => setTimeout(resolve, RETRY_MS));
    }
  }
};
