import type { NoteStorage } from "./node/contract.js";

export type NoteFile = NoteStorage["files"][number];

export function noteRequestId(serial: string, file: NoteFile) {
  const address = serial.replace(/[:-]/g, "").toLowerCase();
  const { name, start, end, size, crc } = file;
  if (
    !/^[a-f0-9]{12}$/.test(address) ||
    !/^[A-Za-z0-9_.-]{1,60}$/.test(name) ||
    ![start, end, size, crc].every(Number.isSafeInteger) ||
    start <= 0 ||
    end < start ||
    size <= 0 ||
    crc === null ||
    crc < 0 ||
    crc > 0xffffffff
  )
    throw new Error("Unverifiable Note file");
  return `note-storage-${address}-${start}-${end}-${name}-${size}-${crc}`;
}
