import type { NoteRecordingFile } from "@hyperlapse122/genspark-note-protocol/device";
import { BluetoothReturnTimeout, type MobileWifi } from "./mobile-wifi.js";
import type { NoteStorage, StoredFile } from "@hyperlapse122/genspark-note-protocol/contract";
import { parseWifiReply, wifiCommand } from "@hyperlapse122/genspark-note-protocol/protocol";
import {
  crc32,
  deleteStored,
  fetchFile,
  formatStorage,
  inventory,
  lookUp,
  openExchange,
  type Port,
  storedPackets,
} from "@hyperlapse122/genspark-note-protocol/storage";
import { fetchOverWifi } from "@hyperlapse122/genspark-note-protocol/wifi-transfer";

export type { NoteStorage } from "@hyperlapse122/genspark-note-protocol/contract";
export type StorageProgress = { name: string; received: number; total: number };
export type StoredImport = {
  uri: string;
  durationMs: number;
  file?: StoredFile & { name: string };
};
export type RecoveredImport = StoredImport & { file: StoredFile & { name: string } };
type StorageScope = {
  file: Pick<NoteRecordingFile, "ownerId" | "deviceId">;
  signal?: AbortSignal;
  deleteName?: string;
};
type Access = { file: NoteRecordingFile; signal?: AbortSignal };
type ListedFile = StoredFile & { sn: number };
export type RecoverySpool = {
  write(bytes: Uint8Array): void;
  read(offset: number, count: number): Uint8Array;
  close(): void;
};
export type FastRecovery = {
  spool(): RecoverySpool;
  progress(received: number, total: number): void;
  handoff(active: boolean): void;
};
type WifiPrefix = {
  file: ListedFile;
  spool: RecoverySpool;
  received: number;
};

const WIFI_THRESHOLD_BYTES = 60 * 16_500;
const READ_BYTES = 40_000;

class InvalidTransfer extends Error {}

function verifyMetadata(access: Access, file: ListedFile) {
  const scope = access.file;
  if (
    scope.endedAt === undefined ||
    file.crc === null ||
    !Number.isInteger(file.crc) ||
    file.crc < 0 ||
    file.crc > 0xffffffff ||
    !Number.isSafeInteger(file.start) ||
    !Number.isSafeInteger(file.end) ||
    file.start <= 0 ||
    file.end < file.start ||
    Math.abs(file.start * 1000 - scope.startedAt) > CLOCK_LAG_MS ||
    Math.abs(file.end * 1000 - scope.endedAt) > CLOCK_LAG_MS
  ) {
    throw new Error("The Note recording has no verifiable file metadata.");
  }
}

function recordingScope(scope: NoteRecordingFile) {
  return [scope.ownerId, scope.deviceId, scope.id, scope.name, scope.startedAt, scope.endedAt];
}

function prefixKey(scope: NoteRecordingFile, file: ListedFile) {
  return JSON.stringify([...recordingScope(scope), file.start, file.end, file.size, file.crc]);
}

type StorageFrame = { id: string } & ({ bytes: number[] } | { error: string });
const CLOCK_LAG_MS = 5000;

function checkCancelled(signal?: AbortSignal) {
  if (signal?.aborted) throw new Error("The Note recovery was cancelled.");
}

export interface NativeStorage {
  beginStorage(
    id: string,
    formatting: boolean,
    ownerId?: string,
    deviceId?: string,
    deleteName?: string,
  ): Promise<void>;
  manageNote(id: string, owner: string, device: string, action: "unbind" | "reset"): Promise<void>;
  sendStorage(id: string, frame: string): Promise<void>;
  endStorage(id: string, failed: boolean): Promise<void>;
  appendStored(
    id: string,
    bytes: number[],
    frameSize: number,
    name: string,
    received: number,
    total: number,
  ): Promise<void>;
  finishStored(id: string): Promise<StoredImport>;
  addListener(event: "onStorageFrame", listener: (frame: StorageFrame) => void): { remove(): void };
}

let nextId = 0;

export function mobileStorage(native: NativeStorage, wifi?: MobileWifi) {
  const wifiAttempts = new Set<string>();
  let bluetoothReturn:
    | { scope: string; staged: WifiPrefix; expiry: ReturnType<typeof setTimeout> }
    | undefined;
  let ownerRevision = 0;

  function discardWifiPrefix() {
    const saved = bluetoothReturn;
    bluetoothReturn = undefined;
    if (saved) {
      clearTimeout(saved.expiry);
      saved.staged.spool.close();
    }
  }
  // Replay verified packets into the new native Ogg writer after a BLE interruption.
  let prefix: { key: string; packets: Uint8Array[]; count: number; expires: number } | undefined;

  async function exchange<T>(
    work: (port: Port, id: string) => Promise<T>,
    formatting = false,
    access?: StorageScope,
  ) {
    const id = String(++nextId);
    const current = openExchange((bytes) => native.sendStorage(id, String.fromCharCode(...bytes)));
    const listener = native.addListener("onStorageFrame", (frame) => {
      if (frame.id !== id) return;
      if ("error" in frame) current.cancel(new Error(frame.error));
      else current.push(Uint8Array.from(frame.bytes));
    });
    const signal = access?.signal;
    const cancel = () => current.cancel(new Error("The Note recovery was cancelled."));
    signal?.addEventListener("abort", cancel, { once: true });
    let failed = true;
    try {
      checkCancelled(signal);
      await native.beginStorage(
        id,
        formatting,
        access?.file.ownerId,
        access?.file.deviceId,
        access?.deleteName,
      );
      checkCancelled(signal);
      const result = await work(current.port, id);
      failed = false;
      return result;
    } finally {
      signal?.removeEventListener("abort", cancel);
      listener.remove();
      await native.endStorage(id, failed);
    }
  }

  async function findFile(port: Port, name: string, access?: Access, expected?: StoredFile) {
    const file = await lookUp(port, name, expected);
    if (!file) throw new Error("The Note does not have that recording.");
    if (!Number.isSafeInteger(file.size) || file.size <= 0) {
      throw new Error("The Note recording has no valid size.");
    }
    if (access) verifyMetadata(access, file);
    return file;
  }

  function transfer(
    name: string,
    access?: Access,
    wifiPrefix?: WifiPrefix,
    expected: StoredFile | undefined = wifiPrefix?.file,
    scope?: StorageScope,
  ): Promise<RecoveredImport> {
    return exchange(
      async (port, id) => {
        const file = await findFile(port, name, access, expected);
        const total = file.size;

        let received = 0;
        let crc = 0;
        let frameSize: 40 | 80 = 40;
        let packetCount = 0;
        let tail = new Uint8Array();
        const key = access && total <= 16 * 1024 * 1024 ? prefixKey(access.file, file) : undefined;
        if (prefix && (prefix.key !== key || Date.now() >= prefix.expires)) prefix = undefined;
        const saved = wifiPrefix ? undefined : prefix;

        const append = async (bytes: Uint8Array, final: boolean) => {
          checkCancelled(access?.signal);
          if (received === 0) frameSize = (bytes[0] ?? 0) & 4 ? 80 : 40;
          received += bytes.length;
          if (
            !bytes.length ||
            received > total ||
            (final ? received !== total : received >= total)
          ) {
            throw new InvalidTransfer("The Note recording size does not match its file list.");
          }
          crc = crc32(bytes, crc);
          if (final && file.crc !== null && crc !== file.crc) {
            throw new InvalidTransfer("The Note recording checksum does not match its file list.");
          }

          // BLE packet boundaries and Opus frame boundaries need not coincide.
          const chunk = new Uint8Array(tail.length + bytes.length);
          chunk.set(tail);
          chunk.set(bytes, tail.length);
          const complete = chunk.subarray(0, chunk.length - (chunk.length % frameSize));
          tail = chunk.slice(complete.length);
          if (final && tail.length) throw new Error("The Note recording has a partial Opus frame.");
          if (access && final) {
            const duration = (received / frameSize) * 20;
            if (
              duration > (file.end - file.start) * 1000 + CLOCK_LAG_MS ||
              (access.file.durationMs !== undefined &&
                Math.abs(duration - access.file.durationMs) > CLOCK_LAG_MS)
            ) {
              throw new Error("The Note recording duration does not match its file metadata.");
            }
          }
          if (complete.length) {
            try {
              storedPackets(complete, frameSize);
            } catch {
              throw new InvalidTransfer("The stored recording is not 20 ms Opus packets.");
            }
          }
          await native.appendStored(id, Array.from(complete), frameSize, name, received, total);
        };
        if (wifiPrefix) {
          for (let offset = 0; offset < wifiPrefix.received; ) {
            const bytes = wifiPrefix.spool.read(
              offset,
              Math.min(READ_BYTES, wifiPrefix.received - offset),
            );
            if (!bytes.length) throw new InvalidTransfer("The recovered data ended early.");
            offset += bytes.length;
            await append(bytes, offset === total && offset === wifiPrefix.received);
          }
        } else if (saved) {
          packetCount = saved.count;
          for (const bytes of saved.packets) await append(bytes, false);
        }
        const packets = saved?.packets ?? [];
        if (received < total) {
          const from = wifiPrefix ? { fromByte: received } : { fromPacket: packets.length + 1 };
          await fetchFile(port, file.sn, from, async (bytes, packet, count) => {
            if (packet === count || (packetCount && packetCount !== count)) prefix = undefined;
            if (!packetCount) packetCount = count;
            if (count !== packetCount || !Number.isSafeInteger(count) || count < packet) {
              throw new InvalidTransfer("The Note recording size does not match its file list.");
            }
            await append(bytes, packet === count);
            if (!wifiPrefix && key && packet < count) {
              packets.push(bytes);
              prefix = { key, packets, count, expires: Date.now() + 120_000 };
            }
          });
        }
        checkCancelled(access?.signal);
        const { size, crc: fileCrc, start, end } = file;
        return {
          ...(await native.finishStored(id)),
          file: { name, size, crc: fileCrc, start, end },
        };
      },
      false,
      access ?? scope,
    );
  }

  async function resumeStaged(access: Access, staged: WifiPrefix) {
    try {
      return await transfer(access.file.name, access, staged);
    } catch (error) {
      // A packet CRC alone cannot prove that a resumed prefix belongs to the whole file.
      if (!(error instanceof InvalidTransfer)) throw error;
      prefix = undefined;
      return transfer(access.file.name, access, undefined, staged.file);
    }
  }

  async function recover(access: Access, fast?: FastRecovery): Promise<RecoveredImport> {
    const { file: scope, signal } = access;
    const name = scope.name;
    const identity = JSON.stringify(recordingScope(scope));
    if (bluetoothReturn?.scope === identity) {
      const saved = bluetoothReturn;
      bluetoothReturn = undefined;
      clearTimeout(saved.expiry);
      try {
        return await resumeStaged(access, saved.staged);
      } finally {
        saved.staged.spool.close();
      }
    }
    if (!wifi || !fast || !signal) return transfer(name, access);

    const revision = ownerRevision;

    let staged: WifiPrefix | undefined;
    let requested = false;
    let expected: ListedFile | undefined;
    let stoppingWifi: Promise<void> | undefined;
    const off = () =>
      (stoppingWifi ??= exchange(
        async (port) => {
          await port.send(wifiCommand(0));
        },
        false,
        { file: scope },
      ).catch(() => {}));
    try {
      try {
        const hotspot = await exchange(
          async (port) => {
            const file = await findFile(port, name, access);
            expected = file;
            const key = prefixKey(scope, file);
            const held = prefix?.key === key && Date.now() < prefix.expires ? prefix.packets : [];
            const fromByte = held.reduce((sum, bytes) => sum + bytes.length, 0);
            if (file.size - fromByte <= WIFI_THRESHOLD_BYTES || wifiAttempts.has(key)) return;
            if (wifiAttempts.size >= 128) {
              const oldest = wifiAttempts.values().next().value;
              if (oldest !== undefined) wifiAttempts.delete(oldest);
            }
            wifiAttempts.add(key);
            if (!(await wifi.prepare(signal))) return;
            checkCancelled(signal);
            staged = { file, spool: fast.spool(), received: 0 };
            for (const bytes of held) {
              staged.spool.write(bytes);
              staged.received += bytes.length;
            }
            requested = true;
            fast.handoff(true);
            await port.send(wifiCommand(1));
            const deadline = Date.now() + 5_000;
            while (Date.now() < deadline) {
              const reply = await port.next(deadline - Date.now());
              if (!reply) break;
              const parsed = parseWifiReply(reply);
              if (parsed) return parsed;
            }
            throw new Error("The Note did not turn its Wi-Fi on.");
          },
          false,
          access,
        );
        const receiving = staged;
        if (hotspot && receiving) {
          await fetchOverWifi({
            ...wifi.session(),
            access: hotspot,
            sn: receiving.file.sn,
            size: receiving.file.size,
            fromByte: receiving.received,
            signal,
            switchOff: off,
            onPacket(bytes) {
              checkCancelled(signal);
              const next = receiving.received + bytes.length;
              if (next > receiving.file.size)
                throw new InvalidTransfer("The Note sent too much data.");
              receiving.spool.write(bytes);
              receiving.received = next;
              fast.progress(next, receiving.file.size);
            },
          });
        }
      } catch {
        checkCancelled(signal);
      } finally {
        if (requested) {
          // Bluetooth can time out while the Note acts as an access point.
          // Release the app/network session before waiting for the existing auto-reconnect.
          await off();
          if (!signal.aborted) await wifi.waitForBluetooth(scope.ownerId, scope.deviceId, signal);
        }
      }
      checkCancelled(signal);
      if (requested) fast.handoff(false);
      return await (staged?.received
        ? resumeStaged(access, staged)
        : transfer(name, access, undefined, expected));
    } catch (error) {
      if (
        error instanceof BluetoothReturnTimeout &&
        !signal.aborted &&
        revision === ownerRevision &&
        staged?.received
      ) {
        discardWifiPrefix();
        bluetoothReturn = {
          scope: identity,
          staged,
          expiry: setTimeout(discardWifiPrefix, 120_000),
        };
        staged = undefined;
      }
      throw error;
    } finally {
      if (requested) fast.handoff(false);
      const receiving = staged;
      receiving?.spool.close();
    }
  }

  return {
    resetRecovery() {
      ownerRevision++;
      prefix = undefined;
      wifiAttempts.clear();
      discardWifiPrefix();
    },
    storage: (ownerId?: string, deviceId?: string, signal?: AbortSignal): Promise<NoteStorage> =>
      exchange(
        inventory,
        false,
        ownerId && deviceId ? { file: { ownerId, deviceId }, signal } : undefined,
      ),
    manage: (action: "unbind" | "reset", ownerId: string, deviceId: string, signal: AbortSignal) =>
      exchange(
        async (port, id) => {
          const current = await inventory(port);
          if (current.files.length) return "notEmpty" as const;
          if (!(current.totalKB > 0) || !ownerId || !deviceId)
            throw new Error("Invalid management scope");
          checkCancelled(signal);
          await native.manageNote(id, ownerId, deviceId, action);
          const expected = action === "reset" ? "*DEV#default#0#" : "*DEV#unbound#0#0#";
          const until = Date.now() + 8000;
          while (Date.now() < until) {
            const data = await port.next(Math.max(1, until - Date.now()));
            if (!data) break;
            if (
              data.length === expected.length &&
              data.every((byte, i) => byte === expected.charCodeAt(i))
            )
              return "confirmed" as const;
          }
          throw new Error("Unconfirmed Note command");
        },
        false,
        { file: { ownerId, deviceId }, signal },
      ),
    formatStorage: (): Promise<void> => exchange(formatStorage, true),
    importStored: (
      name: string,
      expected?: StoredFile,
      ownerId?: string,
      deviceId?: string,
      signal?: AbortSignal,
    ): Promise<StoredImport> =>
      transfer(
        name,
        undefined,
        undefined,
        expected,
        ownerId && deviceId ? { file: { ownerId, deviceId }, signal } : undefined,
      ),
    deleteStored: (
      file: NoteStorage["files"][number],
      ownerId: string,
      deviceId: string,
      signal?: AbortSignal,
    ) =>
      exchange((port) => deleteStored(port, file), false, {
        file: { ownerId, deviceId },
        signal,
        deleteName: file.name,
      }),
    recoverStored: (
      file: NoteRecordingFile,
      ownerId: string,
      signal?: AbortSignal,
      fast?: FastRecovery,
    ): Promise<RecoveredImport> => {
      if (file.ownerId !== ownerId)
        return Promise.reject(new Error("The Note recording owner changed."));
      if (
        !Number.isSafeInteger(file.startedAt) ||
        file.endedAt === undefined ||
        !Number.isSafeInteger(file.endedAt) ||
        file.endedAt < file.startedAt ||
        file.endedAt > Date.now() + CLOCK_LAG_MS
      ) {
        return Promise.reject(new Error("The Note recording has no confirmed end."));
      }
      return recover({ file, signal }, fast);
    },
  };
}
