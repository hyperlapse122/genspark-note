import type { DeviceEvents, DeviceRecorder } from "@hyperlapse122/genspark-note-protocol/device";
import { requireNativeModule } from "expo";

import { mobileStorage, type NativeStorage, type StorageProgress } from "./mobile-storage.js";
import { mobileWifi, type WifiNative } from "./mobile-wifi.js";

export type {
  FastRecovery,
  NoteStorage,
  RecoveredImport,
  RecoverySpool,
  StorageProgress,
  StoredImport,
} from "./mobile-storage.js";

type NoteEvents = DeviceEvents & { storageProgress: (progress: StorageProgress) => void };
type NoteEventChannel = {
  addListener<Event extends keyof NoteEvents>(
    event: Event,
    listener: NoteEvents[Event],
  ): { remove(): void };
};
type NoteRecorder = Omit<DeviceRecorder, "addListener"> &
  NoteEventChannel &
  Omit<ReturnType<typeof mobileStorage>, "resetRecovery"> &
  Pick<ReturnType<typeof mobileWifi>, "waitForBluetooth">;

const native = requireNativeModule<
  Omit<DeviceRecorder, "addListener"> & NoteEventChannel & NativeStorage & WifiNative
>("DeviceNote");

const wifi = mobileWifi(native);
const { resetRecovery, ...storage } = mobileStorage(native, wifi);
let owner: string | null = null;

export const deviceNote: NoteRecorder = {
  ...storage,
  waitForBluetooth: wifi.waitForBluetooth,
  setOwner(id) {
    if (owner !== id) resetRecovery();
    owner = id;
    return native.setOwner(id);
  },
  getState: () => native.getState(),
  requestPermissions: () => native.requestPermissions(),
  startScan: () => native.startScan(),
  stopScan: () => native.stopScan(),
  connect: (id) => native.connect(id),
  disconnect: () => native.disconnect(),
  startRecording: (quality = 2) => native.startRecording(quality),
  togglePause: () => native.togglePause(),
  stopInterrupted: (owner, id) => native.stopInterrupted(owner, id),
  stopRecording: () => native.stopRecording(),
  listRecordings: (ownerId) => native.listRecordings(ownerId),
  addListener: (event, listener) => native.addListener(event, listener),
};

export default deviceNote;
