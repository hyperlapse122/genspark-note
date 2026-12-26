import type { NoteQuality, RecordingOrigin } from "../device.js";

/** The Note's own Bluetooth address, read from its advertisement because macOS hides addresses. */
export type NoteAddress = string & { readonly __brand: "NoteAddress" };

export type Advertisement = {
  /** The transport's handle for connecting: an address or, on macOS, a per-host UUID. */
  handle: string;
  bound?: boolean;
  address: NoteAddress;
  sku: string;
  protocol: number;
  abilities: number;
  rssi: number;
};

export type LinkClosed = "timeout" | "peer" | "local";

export interface NoteLink {
  readonly maxWrite: number;
  write(frame: Uint8Array): Promise<void>;
  onNotify(listener: (data: Uint8Array) => void): void;
  readInfo(): Promise<string>;
  /** The standard Battery Service level. The Note's own `battery` command answered 0 on the measured unit. */
  readBattery(): Promise<number | null>;
  readonly closed: Promise<LinkClosed>;
  close(): Promise<void>;
}

/** The only part that differs between operating systems. */
export interface NoteTransport {
  readonly adapter: () => "on" | "off" | "missing" | "denied";
  scan(onFound: (found: Advertisement) => void, stop: AbortSignal): Promise<void>;
  connect(target: Advertisement, stop: AbortSignal): Promise<NoteLink>;
}

export type NoteKeys = { appKey: string; authKeyHex: string };

export type NoteEvent =
  | { kind: "ready"; battery: number | null; label: string | null }
  /**
   * Audio is arriving: after a start, after a resume, and again after a reconnect. `file` names the Note's own
   * copy, or is null. The event also comes again if the name arrives after the audio.
   */
  | {
      kind: "recording";
      origin: RecordingOrigin;
      quality: NoteQuality;
      file: string | null;
      sn?: number;
    }
  | { kind: "paused" }
  | { kind: "stopped"; origin: RecordingOrigin }
  /**
   * Whether the Note did what `pause`, `resume` or `stop` asked for at once. When it did not, `file` holds
   * what was said after a pause or a stop, or lacks what was said after a resume.
   */
  | { kind: "heard"; what: "pause" | "resume" | "stop"; file: string | null; prompt: boolean }
  /** A `start` waits, longer than usual, for the Note to end its last recording. */
  | { kind: "busy" }
  /** Opus packets of 20 ms each, in order. */
  | { kind: "packets"; packets: Uint8Array[] }
  /** The session keeps reconnecting until `disconnect`, and a recording stays open meanwhile. */
  | { kind: "lost"; reason: LinkClosed }
  | { kind: "failed"; reason: "rejected-key" | "no-reply" | "no-audio" | "incompatible" };

/**
 * What the Note may still be recording, whatever becomes of the link or of this process. `ended`: it should
 * have stopped, and has not said that it did.
 */
export type Unfinished = { file: string | null; paused: boolean; ended: boolean };

export type ConnectOptions = {
  bind?: boolean;
  /** What the last session with this Note left. Its audio then never passes for a press of the button. */
  unfinished?: Unfinished | null;
  /** Called at every change, to keep it for the next session. */
  onUnfinished?(unfinished: Unfinished | null): void;
};

/** A recording as the Note stored it. `start` and `end` are Unix seconds on the Note's clock. */
export type StoredFile = {
  size: number;
  /** CRC-32 of the whole file, when the Note gives one. */
  crc: number | null;
  start: number;
  end: number;
};

/**
 * Where a download starts. Bytes mean the same over BLE and Wi-Fi, whose packets differ in size, so a caller
 * that may switch between them counts bytes.
 */
export type ResumeFrom =
  /** 1, or one more than the last packet `onPacket` finished. BLE packet numbers only. */
  | { fromPacket?: number; fromByte?: never }
  /** How many bytes of the file the caller already holds. `onPacket` gets only what follows. */
  | { fromByte: number; fromPacket?: never };

export type DownloadOptions = ResumeFrom & {
  expected?: StoredFile;
  /** The next packet is asked for once this returns. */
  onPacket(data: Uint8Array, packet: number, total: number): void | Promise<void>;
  signal?: AbortSignal;
};

/** Joining a Wi-Fi network, which differs between operating systems. */
export interface WifiNetwork {
  /**
   * Joins a WPA2 network. A rejection, also after `signal` aborts, leaves this computer's network as it was.
   * `leave` removes what was added and goes back to the network from before.
   */
  join(ssid: string, password: string, signal: AbortSignal): Promise<{ leave(): Promise<void> }>;
}

export interface TcpLink {
  write(data: Uint8Array): Promise<void>;
  onData(listener: (data: Uint8Array) => void): void;
  readonly closed: Promise<void>;
  close(): void;
}

/** Keeps trying until `signal` aborts, since an address may still be on its way after joining. */
export type OpenTcp = (host: string, port: number, signal: AbortSignal) => Promise<TcpLink>;

export type FastDownloadOptions = {
  expected?: StoredFile;
  network: WifiNetwork;
  openTcp: OpenTcp;
  /** How many bytes of the file the caller already holds. */
  fromByte?: number;
  /** As in `download`, but `packet` and `total` count Wi-Fi packets, so resume by bytes. Never await `start` here. */
  onPacket: DownloadOptions["onPacket"];
  signal?: AbortSignal;
  /** This computer's former network could not be restored. The download's own outcome stands. */
  onRestoreFailed?(error: Error): void;
};

export type NoteStorage = {
  freeKB: number;
  totalKB: number;
  files: (StoredFile & { name: string })[];
};

export interface NoteSession {
  /**
   * Resolves once the Note is ready. Rejects after three attempts, or at once on a `failed` reason. With
   * something unfinished it keeps trying, as after a lost link.
   */
  connect(target: Advertisement, options?: ConnectOptions): Promise<void>;
  /** Resolves when the first audio arrives. */
  start(quality: NoteQuality): Promise<void>;
  pause(): Promise<void>;
  resume(): Promise<void>;
  stop(): Promise<void>;
  disconnect(): Promise<void>;
  storage(): Promise<NoteStorage>;
  /** Only after an owner-scoped receipt. Re-checks the version and confirms absence. */
  deleteStored(file: NoteStorage["files"][number], signal?: AbortSignal): Promise<void>;
  /** Erases every file on the connected Note. Call only after explicit user confirmation. */
  formatStorage(): Promise<void>;
  /**
   * Looks one stored recording up by name, and keeps nothing else of the Note's list. Only between recordings,
   * and one storage call at a time.
   */
  findStored(name: string): Promise<StoredFile | null>;
  /**
   * Resolves once every packet was delivered. Rejects on abort, a lost link, or a new recording from here or
   * from the button; call again with `fromByte` to continue.
   */
  download(name: string, options: DownloadOptions): Promise<StoredFile>;
  /**
   * `download` over the Note's own Wi-Fi access point, about 20 times as fast. This computer leaves its Wi-Fi
   * network meanwhile, and the Note usually drops Bluetooth, which is not reported as a loss. Settles once the
   * network is restored and the Note is back on Bluetooth. On any failure but an abort or a recording, call
   * `download` with `fromByte` set to what `onPacket` delivered.
   */
  downloadFast(name: string, options: FastDownloadOptions): Promise<StoredFile>;
  onEvent(listener: (event: NoteEvent) => void): () => void;
}

export type CreateNoteSession = (transport: NoteTransport, keys: NoteKeys) => NoteSession;
