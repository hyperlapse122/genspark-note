import { AbortController, AbortSignal } from "abortcontroller-polyfill/dist/cjs-ponyfill.js";
import { TextDecoder, TextEncoder } from "@kayahr/text-encoding/no-encodings";

/** Supply the web-standard globals that PrimJS may omit. Keep complete host implementations. */
export function installLynxRuntime() {
  if (typeof globalThis.AbortController !== "function" ||
      typeof globalThis.AbortSignal?.prototype?.throwIfAborted !== "function") {
    globalThis.AbortController = AbortController;
    globalThis.AbortSignal = AbortSignal;
  }
  globalThis.TextDecoder ??= TextDecoder;
  globalThis.TextEncoder ??= TextEncoder;
}
