// A scripted access point: the computer's side of joining it, and the Note's side of the TCP socket.
import { crc32 } from "node:zlib";
import type { OpenTcp, TcpLink, WifiNetwork } from "@hyperlapse122/genspark-note-protocol/contract";

export const SSID = "Note-5F2A";
export const PASSWORD = "correct-horse-9";
export const WIFI_REPLY = `*DEV#wifi#1#192.168.4.1#9527#192.168.4.2#9528#${SSID}#${PASSWORD}#`;

const ascii = (text: string) => new TextEncoder().encode(text);

const until = <T>(signal: AbortSignal) =>
  new Promise<T>((_, reject) =>
    signal.addEventListener("abort", () => reject(signal.reason), { once: true }),
  );

export class FakeAp {
  /** Whether the computer is on the Note's network now. */
  joined = false;
  joins = 0;
  /** What was written to the socket. */
  written: string[] = [];
  open = false;
  join: "ok" | "fail" | "hang" = "ok";
  tcp: "ok" | "hang" = "ok";
  leaveFails = false;
  packetBytes = 100;
  /** Bytes per read from the socket. */
  chunk = 33;
  /** How many packets arrive damaged. */
  damaged = 0;
  /** How many requests go unanswered. */
  deaf = 0;
  /** No packet after this many. */
  stallAfter = Number.POSITIVE_INFINITY;
  #file: Uint8Array;

  constructor(file: Uint8Array) {
    this.#file = file;
  }

  network: WifiNetwork = {
    join: async (ssid, password, signal) => {
      signal.throwIfAborted();
      if (this.join === "hang") return until(signal);
      if (this.join === "fail") throw new Error(`Could not join ${ssid} with ${password}.`);
      this.joins++;
      this.joined = true;
      return {
        leave: async () => {
          if (this.leaveFails) throw new Error("The former network is out of range.");
          this.joined = false;
        },
      };
    },
  };

  openTcp: OpenTcp = async (host, port, signal) => {
    if (!this.joined || host !== "192.168.4.1" || port !== 9527) throw new Error("unreachable");
    if (this.tcp === "hang") return until(signal);
    this.open = true;
    let listener: (data: Uint8Array) => void = () => {};
    let ended!: () => void;
    const link: TcpLink = {
      closed: new Promise<void>((resolve) => {
        ended = resolve;
      }),
      write: async (data) => {
        const frame = new TextDecoder().decode(data);
        this.written.push(frame);
        const [, name, , , packet] = frame.split("#");
        if (name === "filect" && this.deaf-- <= 0) {
          queueMicrotask(() => this.#send(listener, Number(packet)));
        }
      },
      onData: (next) => {
        listener = next;
        queueMicrotask(() => next(ascii("*DEV#filecmd#1#")));
      },
      close: () => {
        this.open = false;
        ended();
      },
    };
    return link;
  };

  #send(listener: (data: Uint8Array) => void, from: number) {
    const total = Math.ceil(this.#file.length / this.packetBytes);
    const bytes: number[] = [];
    for (let packet = from; packet <= Math.min(total, this.stallAfter); packet++) {
      const at = (packet - 1) * this.packetBytes;
      const body = this.#file.slice(at, at + this.packetBytes);
      // The fake Note's file list gives this recording serial number 1.
      bytes.push(...ascii(`*DEV#filect#1#${total}#${packet}#${body.length}#${crc32(body)}#`));
      if (this.damaged-- > 0) body[0] = (body[0] as number) ^ 0xff;
      bytes.push(...body);
    }
    for (let at = 0; at < bytes.length; at += this.chunk) {
      listener(Uint8Array.from(bytes.slice(at, at + this.chunk)));
    }
  }
}
