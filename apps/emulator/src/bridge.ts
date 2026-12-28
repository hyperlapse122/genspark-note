import { createHash, randomBytes, timingSafeEqual } from "node:crypto";
import { createServer, type IncomingMessage, type ServerResponse } from "node:http";
import type { AddressInfo } from "node:net";
import type { NoteLink } from "@hyperlapse122/genspark-note-protocol/contract";
import { NOTE_UUID } from "@hyperlapse122/genspark-note-protocol/protocol";
import { type WebSocket, WebSocketServer } from "ws";
import { type Answer, fromBase64, type Push, type Request, toBase64 } from "./messages.js";
import { type ButtonAction, type EmulatorEvent, NOTE_NAME, type NoteEmulator } from "./note.js";

const HOST = "127.0.0.1";
const MAX_MESSAGE = 64 * 1024;
const MAX_EVENTS = 1000;

export type NoteBridge = {
  /** The WebSocket address for `createBridgeTransport`. */
  url: string;
  /** The HTTP address of `/status`, `/events` and `/control`. */
  controlUrl: string;
  token: string;
  /** Disconnects every client and stops listening. The emulator stays open. */
  close(): Promise<void>;
};

/**
 * Serves one emulated Note to other processes on this computer: raw GATT values over a WebSocket, and the
 * recorder's button, battery and range over HTTP. Both need the token.
 */
export async function startNoteBridge(
  note: NoteEmulator,
  { port = 0, token = randomBytes(24).toString("base64url") }: { port?: number; token?: string } = {},
): Promise<NoteBridge> {
  if (token.length < 16) throw new Error("The bridge token needs at least 16 characters.");
  const events: EmulatorEvent[] = [];
  const forget = note.onEvent((event) => {
    events.push(event);
    if (events.length > MAX_EVENTS) events.shift();
  });
  const secret = digest(token);
  const allowed = (request: IncomingMessage) => {
    const given =
      /^Bearer (.+)$/.exec(request.headers.authorization ?? "")?.[1] ??
      addressOf(request)?.searchParams.get("token");
    return typeof given === "string" && timingSafeEqual(digest(given), secret);
  };

  const http = createServer((request, response) => {
    if (!allowed(request)) return reply(response, 401, { error: "Missing or wrong token." });
    control(note, events, request, response).catch((error: unknown) =>
      reply(response, 400, { error: messageOf(error) }),
    );
  });
  const sockets = new WebSocketServer({ noServer: true, maxPayload: MAX_MESSAGE });
  http.on("upgrade", (request, socket, head) => {
    if (!allowed(request)) {
      socket.on("error", () => socket.destroy());
      const answer = "HTTP/1.1 401 Unauthorized\r\nConnection: close\r\nContent-Length: 0\r\n\r\n";
      // A client that keeps its side open must not hold up `close`.
      socket.end(answer, () => socket.destroy());
      return;
    }
    sockets.handleUpgrade(request, socket, head, (client) => serve(note, client));
  });
  try {
    await new Promise<void>((resolve, reject) => {
      http.once("error", reject);
      http.listen(port, HOST, resolve);
    });
  } catch (error) {
    forget();
    throw error;
  }
  const address = `${HOST}:${(http.address() as AddressInfo).port}`;
  return {
    url: `ws://${address}/`,
    controlUrl: `http://${address}/`,
    token,
    close: async () => {
      forget();
      for (const client of sockets.clients) client.terminate();
      await new Promise<void>((resolve) => {
        http.close(() => resolve());
        http.closeAllConnections();
      });
    },
  };
}

/** Null for a request target that is no URL, such as `//`. */
const addressOf = (request: IncomingMessage) => URL.parse(request.url ?? "/", "http://note");

const digest = (text: string) => createHash("sha256").update(text).digest();

const messageOf = (error: unknown) => (error instanceof Error ? error.message : String(error));

function reply(response: ServerResponse, status: number, body: unknown) {
  response.writeHead(status, { "content-type": "application/json" });
  response.end(`${JSON.stringify(body)}\n`);
}

async function control(
  note: NoteEmulator,
  events: EmulatorEvent[],
  request: IncomingMessage,
  response: ServerResponse,
) {
  const url = addressOf(request);
  if (!url) throw new Error("The address is unreadable.");
  const route = `${request.method} ${url.pathname}`;
  if (route === "GET /status") return reply(response, 200, note.snapshot());
  if (route === "GET /events") {
    const since = Number(url.searchParams.get("since") ?? 0);
    return reply(response, 200, events.filter((event) => event.seq > since));
  }
  if (route !== "POST /control") return reply(response, 404, { error: "No such route." });

  let body = "";
  for await (const chunk of request.setEncoding("utf8")) {
    body += chunk;
    if (body.length > MAX_MESSAGE) throw new Error("The request is too large.");
  }
  const command: unknown = JSON.parse(body);
  if (!command || typeof command !== "object") throw new Error("Send a JSON object.");
  if ("press" in command) {
    if (!["start", "pause", "resume", "stop"].includes(String(command.press))) {
      throw new Error("Press start, pause, resume or stop.");
    }
    note.press(command.press as ButtonAction);
  } else if ("battery" in command) note.setBattery(Number(command.battery));
  else if ("dropLink" in command && command.dropLink === true) note.dropLink();
  else throw new Error("Send press, battery or dropLink.");
  reply(response, 200, note.snapshot());
}

/** One client. Its scan and its links end with its socket. */
function serve(note: NoteEmulator, client: WebSocket) {
  const links = new Map<number, NoteLink>();
  let nextConnection = 1;
  let scan: AbortController | null = null;
  const send = (message: Answer | Push) => {
    if (client.readyState === client.OPEN) client.send(JSON.stringify(message));
  };
  const linkOf = (connection: number) => {
    const link = links.get(connection);
    if (!link) throw new Error("The link to the Note is closed.");
    return link;
  };

  async function handle(request: Request): Promise<Omit<Answer, "id">> {
    switch (request.op) {
      case "scan":
        scan?.abort();
        scan = new AbortController();
        void note.advertise(
          (data, rssi) =>
            send({ event: "advertisement", name: NOTE_NAME, handle: note.address, rssi, data: toBase64(data) }),
          scan.signal,
        );
        return {};
      case "stopScan":
        scan?.abort();
        return {};
      case "connect": {
        if (request.handle !== note.address) throw new Error("The Note is out of range.");
        const link = note.connect();
        const connection = nextConnection++;
        links.set(connection, link);
        void link.closed.then((reason) => {
          links.delete(connection);
          send({ event: "disconnected", connection, reason });
        });
        return { connection, maxWrite: link.maxWrite };
      }
      case "disconnect":
        await links.get(request.connection)?.close();
        return {};
      case "subscribe": {
        const { connection, characteristic } = request;
        if (characteristic !== NOTE_UUID.notify) throw new Error("That characteristic does not notify.");
        linkOf(connection).onNotify((data) =>
          send({ event: "notification", connection, characteristic, data: toBase64(data) }),
        );
        return {};
      }
      case "read": {
        const link = linkOf(request.connection);
        if (request.characteristic === NOTE_UUID.info) {
          return { data: toBase64(new TextEncoder().encode(await link.readInfo())) };
        }
        if (request.characteristic === NOTE_UUID.battery) {
          return { data: toBase64(Uint8Array.of((await link.readBattery()) ?? 0)) };
        }
        throw new Error("That characteristic cannot be read.");
      }
      case "write":
        if (request.characteristic !== NOTE_UUID.command) {
          throw new Error("That characteristic cannot be written.");
        }
        await linkOf(request.connection).write(fromBase64(request.data));
        return {};
      default:
        throw new Error("Unknown request.");
    }
  }

  client.on("message", (data) => {
    let message: Request & { id: number };
    try {
      message = JSON.parse(String(data)) as typeof message;
      if (!Number.isSafeInteger(message.id)) throw new Error("Missing id.");
    } catch {
      client.close(1008, "Send JSON requests with an integer id.");
      return;
    }
    handle(message).then(
      (answer) => send({ id: message.id, ...answer }),
      (error: unknown) => send({ id: message.id, error: messageOf(error) }),
    );
  });
  client.on("error", () => client.terminate());
  client.on("close", () => {
    scan?.abort();
    for (const link of links.values()) void link.close();
  });
}
