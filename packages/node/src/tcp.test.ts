import { createServer, type Server } from "node:net";
import { crc32 } from "node:zlib";
import { afterEach, describe, expect, it } from "vitest";
import { openTcp } from "./tcp.js";
import { fetchOverWifi } from "@hyperlapse122/genspark-note-protocol/wifi-transfer";

let server: Server | undefined;
afterEach(() => new Promise((resolve) => (server ? server.close(resolve) : resolve(undefined))));

const listen = async (port = 0) => {
  server = createServer((socket) => socket.on("data", (data) => socket.end(data)));
  await new Promise<void>((resolve) => server?.listen(port, "127.0.0.1", resolve));
  return (server.address() as { port: number }).port;
};

describe("openTcp", () => {
  it("writes, reads, and says when the other side closed", async () => {
    const port = await listen();
    const link = await openTcp("127.0.0.1", port, new AbortController().signal);
    const got: number[] = [];
    link.onData((data) => got.push(...data));
    await link.write(Uint8Array.of(1, 2, 3));
    await link.closed;
    expect(got).toEqual([1, 2, 3]);
  });

  it("keeps trying until the other side listens", async () => {
    const port = await listen();
    await new Promise((resolve) => server?.close(resolve));
    const opening = openTcp("127.0.0.1", port, AbortSignal.timeout(5000));
    await new Promise((resolve) => setTimeout(resolve, 200));
    await listen(port);
    (await opening).close();
  });

  it("gives up when aborted", async () => {
    const port = await listen();
    await new Promise((resolve) => server?.close(resolve));
    server = undefined;
    await expect(openTcp("127.0.0.1", port, AbortSignal.timeout(300))).rejects.toThrow("timeout");
  });
});

describe("a Wi-Fi download over a real socket", () => {
  it("takes a few megabytes in packets of 40,000 bytes, then switches the Note off", async () => {
    const audio = Uint8Array.from({ length: 2_960_000 + 123 }, (_, i) => (i * 31) % 251);
    const total = Math.ceil(audio.length / 40_000);
    const heard: string[] = [];
    let closed!: () => void;
    const gone = new Promise<void>((resolve) => {
      closed = resolve;
    });
    server = createServer((socket) => {
      socket.on("close", closed);
      socket.on("data", (data) => {
        heard.push(data.toString());
        if (!data.toString().startsWith("*APP#filect#")) return;
        for (let packet = 1; packet <= total; packet++) {
          const body = audio.subarray((packet - 1) * 40_000, packet * 40_000);
          socket.write(`*DEV#filect#5#${total}#${packet}#${body.length}#${crc32(body)}#`);
          socket.write(body);
        }
      });
      socket.write("*DEV#filecmd#1#");
    });
    await new Promise<void>((resolve) => server?.listen(0, "127.0.0.1", resolve));
    const { port } = server.address() as { port: number };

    const parts: Uint8Array[] = [];
    let left = false;
    await fetchOverWifi({
      access: { host: "127.0.0.1", port, ssid: "Note", password: "password1" },
      sn: 5,
      size: audio.length,
      fromByte: 0,
      network: {
        join: async () => ({
          leave: async () => {
            left = true;
          },
        }),
      },
      openTcp,
      onPacket: (data) => void parts.push(data),
      signal: new AbortController().signal,
      switchOff: () => {},
    });
    await gone;

    expect(Buffer.concat(parts).equals(audio)).toBe(true);
    expect(heard.join("")).toBe("*APP#filect#0#5#1#0#0#*APP#wifi#0#");
    expect(left).toBe(true);
  });
});
