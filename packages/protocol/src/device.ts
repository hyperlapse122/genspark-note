export type DeviceBluetooth = "unknown" | "available" | "off" | "denied" | "unsupported";
export type DeviceConnection = "disconnected" | "connecting" | "ready";
export type DeviceRecording = "idle" | "starting" | "recording" | "paused";
export type RecordingOrigin = "app" | "device";
export type NoteQuality = 0 | 1 | 2;
export type NoteInterruptionReason =
  | "connectionLost"
  | "controlUncertain"
  | "transportLoss"
  | "unknownOwner";

export interface NoteRecordingFile {
  id: string;
  ownerId: string;
  deviceId: string;
  name: string;
  /** File serial reported by the Note during recording. The storage inventory can renumber it. */
  sn: number;
  /** Estimated start in Unix milliseconds, retained across reconnects. */
  startedAt: number;
  /** Observed stop in Unix milliseconds. Absent when the record controls did not confirm an end. */
  endedAt?: number;
  durationMs?: number;
}

export interface DeviceState {
  bluetooth: DeviceBluetooth;
  scanning: boolean;
  connection: DeviceConnection;
  recording: DeviceRecording;
  ownerId?: string;
  noteFile?: NoteRecordingFile;
  deviceId?: string;
  batteryPercent?: number;
  error?: string;
}

export interface DiscoveredDevice {
  id: string;
  name: string;
  /** Advertised BLE address for display. Use id to connect. */
  serial: string;
  bound?: boolean;
  rssi: number;
}

export interface CompletedRecording {
  uri: string;
  durationMs: number;
  origin: RecordingOrigin;
  noteFile?: NoteRecordingFile;
  interrupted?: boolean;
  disconnectedAt?: number;
  pausedAtDisconnect?: boolean;
  stoppedOffline?: boolean;
  interruptionReason?: NoteInterruptionReason;
}

export interface DeviceEvents {
  onStateChange: (state: DeviceState) => void;
  onDeviceFound: (device: DiscoveredDevice) => void;
  onRecording: (recording: CompletedRecording) => void;
  onRecordingInterrupted: (event: {
    file: NoteRecordingFile;
    reason: NoteInterruptionReason;
  }) => void;
}

export interface DeviceRecorder {
  setOwner(id: string | null): Promise<void>;
  getState(): Promise<DeviceState>;
  requestPermissions(): Promise<DeviceBluetooth>;
  startScan(): Promise<void>;
  stopScan(): Promise<void>;
  connect(deviceId: string): Promise<void>;
  disconnect(): Promise<void>;
  startRecording(quality?: NoteQuality): Promise<void>;
  togglePause(): Promise<void>;
  stopRecording(): Promise<void>;
  stopInterrupted(owner: string, id: string): Promise<void>;
  listRecordings(ownerId?: string): Promise<CompletedRecording[]>;
  addListener<Event extends keyof DeviceEvents>(
    event: Event,
    listener: DeviceEvents[Event],
  ): { remove(): void };
}
