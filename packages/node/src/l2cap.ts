// An LE L2CAP socket on the ATT channel. No root: the kernel lets any user open it, and naming the LE address
// type keeps it from dialing the Note over classic Bluetooth.
import koffi from "koffi";
import type { AttChannel } from "./att.js";
import type { LinkClosed } from "@hyperlapse122/genspark-note-protocol/contract";

const AF_BLUETOOTH = 31;
const SOCK_SEQPACKET = 5;
const SOCK_NONBLOCK = 0o4000;
const SOCK_CLOEXEC = 0o2000000;
const ATT_CHANNEL = 4;
const LE_PUBLIC = 1;
const LE_RANDOM = 2;
const SOL_SOCKET = 1;
const SO_ERROR = 4;
const MSG_DONTWAIT = 0x40;
const MSG_NOSIGNAL = 0x4000;
const POLLIN = 0x1;
const POLLOUT = 0x4;
const EAGAIN = 11;
const EINPROGRESS = 115;
const ETIMEDOUT = 110;
const POLL_MS = 100;

function load() {
  const libc = koffi.load("libc.so.6");
  return {
    socket: libc.func("int socket(int domain, int type, int protocol)"),
    bind: libc.func("int bind(int fd, const void *addr, uint32_t len)"),
    connect: libc.func("int connect(int fd, const void *addr, uint32_t len)"),
    poll: libc.func("int poll(_Inout_ void *fds, unsigned long count, int timeout)"),
    send: libc.func("long send(int fd, const void *buf, size_t length, int flags)"),
    recv: libc.func("long recv(int fd, _Out_ void *buf, size_t length, int flags)"),
    getsockopt: libc.func(
      "int getsockopt(int fd, int level, int name, _Out_ void *value, _Inout_ void *length)",
    ),
    close: libc.func("int close(int fd)"),
  };
}
let libc: ReturnType<typeof load> | undefined;

/** `struct sockaddr_l2`. The address is little-endian, last byte first. */
function sockaddr(address: string, type: number) {
  const out = Buffer.alloc(14);
  out.writeUInt16LE(AF_BLUETOOTH, 0);
  Buffer.from(address.replaceAll(":", ""), "hex").reverse().copy(out, 4);
  out.writeUInt16LE(ATT_CHANNEL, 10);
  out[12] = type;
  return out;
}

export async function openL2cap(
  address: string,
  addressType: string,
  stop: AbortSignal,
): Promise<AttChannel> {
  libc ??= load();
  const c = libc;
  const fd: number = c.socket(AF_BLUETOOTH, SOCK_SEQPACKET | SOCK_NONBLOCK | SOCK_CLOEXEC, 0);
  if (fd < 0) throw new Error(`Bluetooth socket failed (errno ${koffi.errno()}).`);

  /** The events that are ready, or 0 after `POLL_MS`. Runs on a worker thread. */
  const poll = (events: number) =>
    new Promise<number>((resolve, reject) => {
      const set = Buffer.alloc(8);
      set.writeInt32LE(fd, 0);
      set.writeInt16LE(events, 4);
      c.poll.async(set, 1, POLL_MS, (error: Error | null, count: number) => {
        if (error) reject(error);
        else resolve(count > 0 ? set.readInt16LE(6) : 0);
      });
    });
  const socketError = () => {
    const value = Buffer.alloc(4);
    const length = Buffer.from(Uint32Array.of(4).buffer);
    c.getsockopt(fd, SOL_SOCKET, SO_ERROR, value, length);
    return value.readInt32LE(0);
  };

  try {
    if (c.bind(fd, sockaddr("00:00:00:00:00:00", LE_PUBLIC), 14) !== 0) {
      throw new Error(`Bluetooth bind failed (errno ${koffi.errno()}).`);
    }
    const type = addressType === "random" ? LE_RANDOM : LE_PUBLIC;
    if (c.connect(fd, sockaddr(address, type), 14) !== 0 && koffi.errno() !== EINPROGRESS) {
      throw new Error(`Bluetooth connect failed (errno ${koffi.errno()}).`);
    }
    while (!(await poll(POLLOUT))) {
      if (stop.aborted) throw new Error("Bluetooth connect was abandoned.");
    }
    const failed = socketError();
    if (failed) throw new Error(`Bluetooth connect failed (errno ${failed}).`);
  } catch (error) {
    c.close(fd);
    throw error;
  }

  let open = true;
  let listener: (pdu: Uint8Array) => void = () => {};
  const buffer = Buffer.alloc(1024);

  async function read(): Promise<LinkClosed> {
    while (open) {
      if (!(await poll(POLLIN)) || !open) continue;
      const length = Number(c.recv(fd, buffer, buffer.length, MSG_DONTWAIT));
      if (length > 0) {
        listener(Uint8Array.from(buffer.subarray(0, length)));
        continue;
      }
      const errno = length < 0 ? koffi.errno() : socketError();
      if (errno === EAGAIN) continue;
      return errno === ETIMEDOUT ? "timeout" : "peer";
    }
    return "local";
  }
  // Only the reader closes the descriptor, so no call can be polling it then.
  const closed = read()
    .catch((): LinkClosed => "peer")
    .finally(() => {
      open = false;
      c.close(fd);
    });

  return {
    send(pdu) {
      const sent = open ? Number(c.send(fd, pdu, pdu.length, MSG_DONTWAIT | MSG_NOSIGNAL)) : -1;
      if (sent !== pdu.length) throw new Error("The Bluetooth link is gone.");
    },
    receive(next) {
      listener = next;
    },
    closed,
    async close() {
      open = false;
      await closed;
    },
  };
}
