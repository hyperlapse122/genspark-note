// What the bridge and its clients say to each other: JSON text messages, with GATT values in base64.
import type { LinkClosed } from "@hyperlapse122/genspark-note-protocol/contract";

/** Every request carries an `id`, and gets one answer with the same `id`. */
export type Request =
  | { op: "scan" | "stopScan" }
  | { op: "connect"; handle: string }
  | { op: "disconnect"; connection: number }
  /** Turns notifications on. */
  | { op: "subscribe"; connection: number; characteristic: string }
  | { op: "read"; connection: number; characteristic: string }
  /** Always a write without response. */
  | { op: "write"; connection: number; characteristic: string; data: string };

export type Answer = {
  id: number;
  error?: string;
  /** For `connect`. */
  connection?: number;
  maxWrite?: number;
  /** For `read`. */
  data?: string;
};

export type Push =
  | { event: "advertisement"; name: string; handle: string; rssi: number; data: string }
  | { event: "notification"; connection: number; characteristic: string; data: string }
  | { event: "disconnected"; connection: number; reason: LinkClosed };

export const toBase64 = (bytes: Uint8Array) => {
  let text = "";
  for (const byte of bytes) text += String.fromCharCode(byte);
  return btoa(text);
};

export const fromBase64 = (text: string) => Uint8Array.from(atob(text), (char) => char.charCodeAt(0));
