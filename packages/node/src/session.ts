// One Note over an injected transport: authentication, commands, recording, reconnection, and stored files.
// No Node or Electron imports, so the mobile app can use it.
import type { NoteQuality, RecordingOrigin } from "@hyperlapse122/genspark-note-protocol/device";
import type {
  Advertisement,
  ConnectOptions,
  CreateNoteSession,
  FastDownloadOptions,
  NoteEvent,
  NoteLink,
  NoteSession,
  Unfinished,
} from "@hyperlapse122/genspark-note-protocol/contract";
import {
  APPKEY_FRAME_BYTES,
  assertKeys,
  bindCommand,
  cancelTransferCommand,
  handshake,
  labelOf,
  NoteError,
  NoteStream,
  parseWifiReply,
  RECORD,
  recordCommand,
  wifiCommand,
} from "@hyperlapse122/genspark-note-protocol/protocol";
import {
  deleteStored,
  fetchFile,
  formatStorage,
  inventory,
  lookUp,
  openExchange,
  type Port,
} from "@hyperlapse122/genspark-note-protocol/storage";
import { fetchOverWifi } from "@hyperlapse122/genspark-note-protocol/wifi-transfer";

const CONNECT_MS = 15_000;
const CONNECT_ATTEMPTS = 3;
/** The device drops an unapproved link after about 20 seconds. */
const APPKEY_MS = 15_000;
/**
 * The Note silently drops a record command for a while after the handshake, so one is sent again until it
 * answers. Its answer takes up to 1.1 s, so one that comes before the command is repeated is to the first.
 */
const RESEND_MS = 1500;
const SENDS = 4;
/**
 * A Note that is recording answers a stop. One that has not this long after the last try, on a link that
 * still stands, was not recording. A dead link takes up to 5 s to be noticed.
 */
const OWED_MS = 4000;
/** A closed link lingers for about 2 seconds, during which a new one fails. */
const RETRY_MS = [2000, 4000, 8000, 15_000, 30_000];
const AUDIO_MS = 5000;
/**
 * How long a running recording may go without audio: the Note sends 50 packets a second, in silence too.
 * Well over the 5 s that a dead link takes to be noticed, through which the Note records on.
 */
const SILENT_MS = 10_000;
const RESUME_MS = 3000;
/** How long after a reconnect the Note gets to say it kept recording. It was measured to within 1 second. */
const SELF_RESUME_MS = 2500;
/** Audio still arriving this long after a stop is its tail, not a new recording. */
const TAIL_MS = 2000;
const WRITE_GAP_MS = 30;
/** How long `disconnect` waits for the Note to answer a stop. */
const STOP_MS = 2500;
const WRITE_MS = 5000;
const WIFI_REPLY_MS = 5000;
/** How long after a Wi-Fi transfer the Note gets to return on Bluetooth before the link counts as lost. */
const BACK_MS = 30_000;
/** Abilities the Note advertises for Wi-Fi, and for sending files over TCP rather than UDP. */
const CAN_WIFI = 30;
const CAN_FILECT = 22;
const HEARD: Record<number, "pause" | "resume" | "stop" | undefined> = {
  [RECORD.stop]: "stop",
  [RECORD.pause]: "pause",
  [RECORD.resume]: "resume",
};
/** A whole notification of this shape means the Note is recording. No stored audio looks like it. */
const RECORDING_NOTICE = /^\*DEV#(devrec|record#[13])#[ -~]*#$/;

type Take = {
  origin: RecordingOrigin;
  quality: NoteQuality;
  paused: boolean;
  /** `recording` was emitted at least once, so its end has to be announced too. */
  announced: boolean;
  /** Audio arrived since the last start, resume or reconnect. */
  live: boolean;
  file: string | null;
  sn?: number;
};

type Deferred = { promise: Promise<void>; resolve(): void; reject(error: Error): void };

function deferred(): Deferred {
  let resolve!: () => void;
  let reject!: (error: Error) => void;
  const promise = new Promise<void>((yes, no) => {
    resolve = yes;
    reject = no;
  });
  return { promise, resolve, reject };
}

/** More bytes than the recording has can only be another recording's. */
function holdsAll(held: number, size: number) {
  if (held > size) throw new Error("The bytes already held are not from this recording.");
  return held === size;
}

const sleep = (ms: number, stop?: AbortSignal) =>
  new Promise<void>((resolve) => {
    const done = () => {
      clearTimeout(timer);
      stop?.removeEventListener("abort", done);
      resolve();
    };
    const timer = setTimeout(done, ms);
    stop?.addEventListener("abort", done, { once: true });
  });

function within<T>(promise: Promise<T>, ms: number): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const late = new Promise<never>((_, reject) => {
    timer = setTimeout(() => reject(new Error("The Note did not respond.")), ms);
  });
  return Promise.race([promise, late]).finally(() => clearTimeout(timer));
}

/** One open link: writes go out one at a time, urgent ones first, each kind in the order given. */
function openWire(link: NoteLink) {
  const queue: Uint8Array[] = [];
  const first: Uint8Array[] = [];
  const approval = deferred();
  approval.promise.catch(() => {});
  let drained: Promise<void> | null = null;

  const drain = async () => {
    try {
      const pop = () => first.shift() ?? queue.shift();
      for (let next = pop(); next; next = pop()) {
        await within(link.write(next), WRITE_MS);
        await sleep(WRITE_GAP_MS);
      }
    } catch {
      queue.length = first.length = 0;
      await link.close();
    } finally {
      drained = null;
    }
  };

  return {
    link,
    ready: false,
    /** The Note is about to be an access point, so losing this link is no news. */
    expectedDrop: false,
    stream: new NoteStream(),
    approval,
    binding: false,
    needsBind: false,
    send(frame: Uint8Array, urgent = false) {
      (urgent ? first : queue).push(frame);
      drained ??= drain();
    },
    dropQueued(frame: Uint8Array) {
      const index = queue.indexOf(frame);
      if (index >= 0) queue.splice(index, 1);
    },
    drained: () => drained ?? Promise.resolve(),
  };
}

export const createNoteSession: CreateNoteSession = (transport, keys): NoteSession => {
  assertKeys(keys);
  const listeners = new Set<(event: NoteEvent) => void>();
  const emit = (event: NoteEvent) => {
    for (const listener of listeners) listener(event);
  };

  /** Lives from `connect` until `disconnect` or a fatal failure. */
  let session: {
    id: string;
    abilities: number;
    stop: AbortController;
    connected: Deferred;
  } | null = null;
  /** A Wi-Fi download under way. `over` resolves once the network and the Bluetooth link are settled again. */
  let fast: { stop: AbortController; over: Promise<void> } | null = null;
  /** Pending while the Note may be an access point: reconnecting waits for it. */
  let onWifi: Deferred | null = null;
  /** Pending while a Wi-Fi download waits for the Note to return. */
  let returning: Deferred | null = null;
  /** Counts stops, so that a `start` still waiting its turn can tell that it was taken back. */
  let stops = 0;
  let wire: ReturnType<typeof openWire> | null = null;
  let take: Take | null = null;
  let starting: Deferred | null = null;
  let stoppedAt = Number.NEGATIVE_INFINITY;
  /** A stop the Note has not confirmed. Until it does, its audio is of the recording that ended. */
  let owed: { quality: NoteQuality; file: string | null } | null = null;
  let onUnfinished: NonNullable<ConnectOptions["onUnfinished"]> = () => {};
  let audioTimer: ReturnType<typeof setTimeout> | undefined;
  /** The file the Note has said on this link that it is recording into. */
  let namedFile: { file: string; sn?: number } | null = null;
  let exchange: ReturnType<typeof openExchange> | null = null;
  let mutatingStorage = false;

  /** The record command the Note has not answered yet. A newer one replaces it. */
  let unanswered: {
    action: number;
    file: string | null;
    /** Only puts the Note back where it should be, so its answer says nothing about the recording. */
    repeat: boolean;
    /** When this command, or one that it replaced before the Note answered, was given. */
    since: number;
    sends: number;
    answered: Deferred;
    timer?: ReturnType<typeof setTimeout>;
  } | null = null;

  function tellUnfinished() {
    let unfinished: Unfinished | null = null;
    if (take?.origin === "app") unfinished = { file: take.file, paused: take.paused, ended: false };
    else if (owed) unfinished = { file: owed.file, paused: false, ended: true };
    onUnfinished(unfinished);
  }

  function owe(next: typeof owed) {
    if (owed === next) return;
    owed = next;
    tellUnfinished();
  }

  function settleCommand(answered = false) {
    const sent = unanswered;
    if (!sent) return;
    clearTimeout(sent.timer);
    unanswered = null;
    sent.answered.resolve();
    const what = HEARD[sent.action];
    if (!what || sent.repeat) return;
    const prompt = answered && sent.sends === 1 && Date.now() - sent.since <= RESEND_MS;
    emit({ kind: "heard", what, file: sent.file, prompt });
  }

  function record(action: number, quality: NoteQuality, file: string | null, repeat = false) {
    const replaced = unanswered;
    if (replaced) {
      clearTimeout(replaced.timer);
      replaced.answered.resolve();
    }
    const since = replaced && !replaced.repeat ? replaced.since : Date.now();
    const sent: NonNullable<typeof unanswered> = {
      action,
      file,
      repeat,
      since,
      sends: 0,
      answered: deferred(),
    };
    unanswered = sent;
    const on = wire;
    if (!on?.ready) return settleCommand();
    const attempt = () => {
      if (sent.sends === SENDS) {
        settleCommand();
        const mine = owed;
        if (action !== RECORD.stop || !mine) return;
        setTimeout(() => {
          if (wire === on && owed === mine && !unanswered) owe(null);
        }, OWED_MS);
        return;
      }
      sent.sends++;
      // Armed first, so that even an immediate answer finds it.
      sent.timer = setTimeout(attempt, RESEND_MS);
      on.send(recordCommand(action, quality), action === RECORD.stop);
    };
    attempt();
  }

  /** Ends the recording on the Note, now or as soon as it can hear. */
  function stopNote({ quality, file }: Take) {
    owe({ quality, file });
    record(RECORD.stop, quality, file);
  }

  /** Until the Note has answered a stop, it still sends the old recording. */
  async function lastStopSettled() {
    let told = false;
    while (unanswered?.action === RECORD.stop) {
      const { answered, repeat, since } = unanswered;
      const usual = repeat ? 0 : since + RESEND_MS - Date.now();
      if (!told) await within(answered.promise, usual).catch(() => emit({ kind: "busy" }));
      told = true;
      await answered.promise;
    }
  }

  const noAudio = () => {
    if (take?.origin === "app") stopNote(take);
    emit({ kind: "failed", reason: "no-audio" });
    endTake(new Error("The Note sent no audio."));
  };

  /** Waits `ms` for audio, then tries each command in turn before giving up. */
  function awaitAudio(current: Take, ms: number, fallbacks: number[] = []) {
    clearTimeout(audioTimer);
    audioTimer = setTimeout(() => {
      const [action, ...rest] = fallbacks;
      if (action === undefined) return noAudio();
      awaitAudio(current, action === RECORD.start ? AUDIO_MS : RESUME_MS, rest);
      if (action === RECORD.start) {
        // It may open another file, whose name is not known yet.
        current.file = null;
        tellUnfinished();
      }
      record(action, current.quality, current.file, true);
    }, ms);
  }

  const newTake = (origin: RecordingOrigin, quality: NoteQuality): Take => ({
    origin,
    quality,
    paused: false,
    announced: false,
    live: false,
    ...(namedFile ?? { file: null }),
  });

  function endTake(reason = new Error("The recording was stopped.")) {
    const ended = take;
    if (!ended) return;
    take = null;
    clearTimeout(audioTimer);
    wire?.stream.reset();
    namedFile = null;
    stoppedAt = Date.now();
    starting?.reject(reason);
    starting = null;
    tellUnfinished();
    if (ended.announced) emit({ kind: "stopped", origin: ended.origin });
  }

  function announce(current: Take) {
    current.announced = true;
    current.live = true;
    starting?.resolve();
    starting = null;
    emit({
      kind: "recording",
      origin: current.origin,
      quality: current.quality,
      file: current.file,
      ...(current.sn === undefined ? {} : { sn: current.sn }),
    });
  }

  function nameFile(file: string, sn?: number) {
    namedFile = sn === undefined ? { file } : { file, sn };
    if (owed?.file && owed.file !== file) {
      // The recording that had to stop did, and a person has started this one since.
      owe(null);
      if (unanswered?.action === RECORD.stop) settleCommand();
    }
    if (!take || take.file === file) return;
    delete take.sn;
    if (sn !== undefined) take.sn = sn;
    take.file = file;
    tellUnfinished();
    if (take.live && !take.paused) announce(take);
  }

  function receiveAudio(packets: Uint8Array[]) {
    if (unanswered?.action === RECORD.start || unanswered?.action === RECORD.resume)
      settleCommand(true);
    if (!take) {
      // It records on, so it did not hear the stop.
      if (owed && !unanswered) record(RECORD.stop, owed.quality, owed.file, true);
      if (owed || Date.now() - stoppedAt < TAIL_MS) return;
      // The button was pressed before this link existed, or its notice was missed.
      take = newTake("device", 2);
      tellUnfinished();
    }
    const current = take;
    if (current.paused) return;
    awaitAudio(current, SILENT_MS);
    if (!current.live) announce(current);
    // The listener may have paused or stopped the take it was just told of.
    if (take === current && !current.paused) emit({ kind: "packets", packets });
  }

  function pauseTake(current: Take) {
    if (!current.announced) announce(current);
    current.paused = true;
    tellUnfinished();
    clearTimeout(audioTimer);
    emit({ kind: "paused" });
  }

  function resumeTake(current: Take) {
    current.paused = false;
    current.live = false;
    tellUnfinished();
  }

  /** The B-flow: echo the values back at once, then follow the device. */
  function deviceButton(action: number, mode: number) {
    wire?.send(recordCommand(action, mode), true);
    settleCommand();
    if (action === RECORD.stop || action === RECORD.start) owe(null);
    if (action === RECORD.stop) endTake();
    else if (action === RECORD.start && !take) {
      take = newTake("device", mode === 0 || mode === 1 ? mode : 2);
      tellUnfinished();
      awaitAudio(take, AUDIO_MS);
    } else if (action === RECORD.pause && take && !take.paused) pauseTake(take);
    else if (action === RECORD.resume && take?.paused) {
      resumeTake(take);
      awaitAudio(take, AUDIO_MS);
    }
  }

  function recordNotice(action: number, file: string | null, sn?: number) {
    const answered = action === unanswered?.action;
    if (answered) {
      // Audio runs on until a stop is answered, so its tail starts here.
      if (action === RECORD.stop) stoppedAt = Date.now();
      settleCommand(true);
    }
    if (action === RECORD.stop) {
      namedFile = null;
      owe(null);
    } else if (file) nameFile(file, sn);
    // Unasked, it says the Note kept recording through a lost link: there is only its audio to wait for.
    if (!answered && action === RECORD.start && take && !take.paused && !take.live) {
      awaitAudio(take, AUDIO_MS);
    }
  }

  /** Whether a notification that arrives during a storage call shows that the Note is recording. */
  function isRecording(bytes: Uint8Array) {
    const text = String.fromCharCode(...bytes.subarray(0, 200));
    if (text.startsWith("*DEV#stream#")) return Date.now() - stoppedAt >= TAIL_MS;
    return bytes.length <= 200 && RECORDING_NOTICE.test(text);
  }

  function receive(from: ReturnType<typeof openWire>, bytes: Uint8Array) {
    if (from !== wire) return;
    if (fast && isRecording(bytes)) fast.stop.abort(new Error("The Note started recording."));
    if (exchange) {
      if (!isRecording(bytes)) return exchange.push(bytes);
      exchange.cancel(new Error("The Note started recording."));
      exchange = null;
    }
    const message = from.stream.accept(bytes);
    // While disconnecting only the answer to the stop still matters.
    if (!session && message.kind !== "record") return;
    if (message.kind === "appkey") {
      if (!message.approved) from.approval.reject(new NoteError("rejected-key"));
      else if (!from.needsBind) from.approval.resolve();
      else if (!from.binding) {
        from.binding = true;
        from.send(bindCommand());
      }
    } else if (message.kind === "bound" && from.binding) {
      if (message.approved) from.approval.resolve();
      else from.approval.reject(new NoteError("rejected-key"));
    } else if (message.kind === "record") recordNotice(message.action, message.file, message.sn);
    else if (message.kind === "devrec") deviceButton(message.action, message.mode);
    else if (message.kind === "audio" && message.packets.length) receiveAudio(message.packets);
  }

  async function open(target: Advertisement, stop: AbortSignal, bind: boolean) {
    const attempt = new AbortController();
    const cancel = () => attempt.abort();
    stop.addEventListener("abort", cancel, { once: true });
    const connecting = transport.connect(target, attempt.signal);
    let link: NoteLink;
    try {
      link = await within(connecting, CONNECT_MS);
    } catch (error) {
      attempt.abort();
      connecting.then((late) => late.close()).catch(() => {});
      throw error;
    } finally {
      stop.removeEventListener("abort", cancel);
    }
    let opened: ReturnType<typeof openWire> | null = null;
    try {
      if (stop.aborted) throw new Error("Disconnected.");
      if (link.maxWrite < APPKEY_FRAME_BYTES) throw new NoteError("incompatible");
      const frames = await handshake(target, keys, Math.floor(Date.now() / 1000));
      if (stop.aborted) throw new Error("Disconnected.");
      const current = openWire(link);
      current.needsBind = bind && target.bound === false;
      opened = current;
      wire = current;
      link.onNotify((bytes) => receive(current, bytes));
      link.closed.then(() => current.approval.reject(new Error("The link closed.")));
      for (const frame of frames) current.send(frame);
      await within(current.approval.promise, APPKEY_MS);
      const battery = await link.readBattery().catch(() => null);
      const label = await link.readInfo().then(labelOf, () => null);
      return { opened: current, battery, label };
    } catch (error) {
      // A newer connect may own `wire` by now.
      if (wire === opened) wire = null;
      await link.close();
      throw error;
    }
  }

  /** Brings the Note back in line with the recording after a link was lost. */
  function restore(current: Take) {
    if (current.live) return;
    if (current.origin === "device") return awaitAudio(current, AUDIO_MS);
    // It already said that it is recording.
    if (!current.paused && namedFile) return awaitAudio(current, AUDIO_MS);
    // The Note keeps a paused recording through a lost link. It may not have heard a pause or a resume
    // given while the link was down.
    if (current.paused) record(RECORD.pause, current.quality, current.file, true);
    else awaitAudio(current, SELF_RESUME_MS, [RECORD.resume, RECORD.start]);
  }

  function linkDown() {
    wire = null;
    namedFile = null;
    exchange?.cancel(new Error("The link to the Note was lost."));
    clearTimeout(audioTimer);
    settleCommand();
    if (!take) return;
    // A button recording can end out of range. Relearn its state from the next notification.
    if (take.origin === "device") {
      endTake();
      stoppedAt = Number.NEGATIVE_INFINITY;
      return;
    }
    if (take.announced) take.live = false;
    else {
      owe({ quality: take.quality, file: take.file });
      endTake(new Error("The link to the Note was lost."));
    }
  }

  async function run(target: Advertisement, stop: AbortSignal, connected: Deferred, bind: boolean) {
    let failures = 0;
    let everReady = take !== null || owed !== null;
    while (!stop.aborted) {
      let ready: Awaited<ReturnType<typeof open>>;
      try {
        ready = await open(target, stop, bind);
        bind = false;
      } catch (error) {
        if (stop.aborted) return;
        const fatal = error instanceof NoteError ? error.reason : null;
        failures++;
        if (fatal || (!everReady && failures >= CONNECT_ATTEMPTS)) {
          session = null;
          if (take?.origin === "app") owe({ quality: take.quality, file: take.file });
          returning?.resolve();
          endTake();
          emit({ kind: "failed", reason: fatal ?? "no-reply" });
          connected.reject(error as Error);
          return;
        }
        await sleep(RETRY_MS[Math.min(failures, RETRY_MS.length - 1)] as number, stop);
        continue;
      }
      if (stop.aborted) return;
      const { opened, battery, label } = ready;
      failures = 0;
      everReady = true;
      opened.ready = true;
      connected.resolve();
      const interrupted = take;
      // First of all, so that a recording that starts now waits for the Note to have ended the last one.
      if (owed) record(RECORD.stop, owed.quality, owed.file, true);
      emit({ kind: "ready", battery, label });
      if (interrupted && take === interrupted) restore(interrupted);
      returning?.resolve();
      const reason = await opened.link.closed;
      if (stop.aborted) return;
      linkDown();
      // The session closes a link itself only when a write does not get through, or after a Wi-Fi download.
      if (!opened.expectedDrop || take) {
        emit({ kind: "lost", reason: reason === "local" ? "timeout" : reason });
      }
      await onWifi?.promise;
      await sleep(RETRY_MS[0] as number, stop);
    }
  }

  /** Runs a storage request, one at a time and only between recordings. */
  async function withStorage<T>(
    signal: AbortSignal | undefined,
    work: (port: Port) => Promise<T>,
    mode: "ble" | "wifi" | "format" | "delete" = "ble",
  ) {
    const destructive = mode === "format" || mode === "delete";
    if (fast && mode !== "wifi") throw new Error("The Note is already sending.");
    const requestedWire = wire;
    while (unanswered?.action === RECORD.stop) await unanswered.answered.promise;
    signal?.throwIfAborted();
    const on = wire;
    if (destructive && on !== requestedWire) throw new Error("The connected Note changed.");
    if (!on?.ready || take) throw new Error("Connect to an idle Note before reading its storage.");
    if (exchange || mutatingStorage) throw new Error("The Note is already sending.");
    let pendingMutation: Uint8Array | undefined;
    const current = openExchange(
      (frame) => {
        if (wire !== on) return;
        if (destructive) pendingMutation = frame;
        on.send(frame);
      },
      () => {
        if (destructive) {
          if (pendingMutation) on.dropQueued(pendingMutation);
        } else if (wire === on) {
          on.send(cancelTransferCommand(), true);
        }
      },
    );
    mutatingStorage = destructive;
    const abort = () => current.cancel(signal?.reason);
    signal?.addEventListener("abort", abort, { once: true });
    exchange = current;
    try {
      return await work(current.port);
    } catch (error) {
      current.cancel(error);
      throw error;
    } finally {
      signal?.removeEventListener("abort", abort);
      if (exchange === current) exchange = null;
      if (destructive) mutatingStorage = false;
    }
  }

  async function wifiAccess(port: Port) {
    for (let bytes = await port.next(WIFI_REPLY_MS); bytes; ) {
      const access = parseWifiReply(bytes);
      if (access) return access;
      bytes = await port.next(WIFI_REPLY_MS);
    }
    throw new Error("The Note did not turn its Wi-Fi on.");
  }

  /** After Wi-Fi: lets reconnecting go on, and waits for the Note unless a recording already holds the link. */
  async function backToBluetooth(on: ReturnType<typeof openWire>, ours: typeof session) {
    onWifi?.resolve();
    onWifi = null;
    if (session !== ours) return;
    if (take) {
      // The recording stays on this link, so a later loss of it is real.
      on.expectedDrop = false;
      return;
    }
    const arrived = deferred();
    returning = arrived;
    // A link that sat through the transfer may be dead without knowing it yet, so it is opened anew.
    if (wire === on) {
      await within(on.drained(), 1000).catch(() => {});
      await on.link.close();
    } else if (wire?.ready) arrived.resolve();
    await within(arrived.promise, BACK_MS).catch(() => {
      on.expectedDrop = false;
      emit({ kind: "lost", reason: "timeout" });
    });
    returning = null;
  }

  async function downloadOverWifi(
    name: string,
    { fromByte = 0, signal: _, ...options }: FastDownloadOptions,
    signal: AbortSignal,
  ) {
    const ours = session;
    const switchOff = () => {
      if (wire?.ready) wire.send(wifiCommand(0), true);
    };
    /** The link on which the Note was asked to turn its Wi-Fi on. */
    let asked: ReturnType<typeof openWire> | null = null;
    let handedOver = false;
    try {
      const { file, sn, access } = await withStorage(
        signal,
        async (port) => {
          const can = (bit: number) => (((ours?.abilities ?? 0) >>> bit) & 1) === 1;
          if (!can(CAN_WIFI) || !can(CAN_FILECT)) {
            throw new Error("This Note cannot send over Wi-Fi.");
          }
          const found = await lookUp(port, name, options.expected);
          if (!found) throw new Error("The Note does not have that recording.");
          const { sn, ...file } = found;
          if (holdsAll(fromByte, file.size)) return { file, sn, access: null };
          asked = wire;
          if (asked) asked.expectedDrop = true;
          onWifi = deferred();
          port.send(wifiCommand(1));
          return { file, sn, access: await wifiAccess(port) };
        },
        "wifi",
      );
      if (access) {
        handedOver = true;
        const { size } = file;
        await fetchOverWifi({ ...options, access, sn, size, fromByte, signal, switchOff });
      }
      return file;
    } finally {
      if (asked) {
        if (!handedOver) switchOff();
        await backToBluetooth(asked, ours);
      }
    }
  }

  return {
    connect(target, { bind = false, unfinished, onUnfinished: onChange = () => {} } = {}) {
      if (session) {
        if (session.id === target.address) return session.connected.promise;
        return Promise.reject(new Error("Disconnect the current Note first."));
      }
      const connected = deferred();
      const stop = new AbortController();
      session = { id: target.address, abilities: target.abilities, stop, connected };
      stoppedAt = Number.NEGATIVE_INFINITY;
      onUnfinished = onChange;
      owed = null;
      if (unfinished?.ended) owed = { quality: 2, file: unfinished.file };
      else if (unfinished) {
        const { file, paused } = unfinished;
        take = { origin: "app", quality: 2, paused, announced: true, live: false, file };
      }
      run(target, stop.signal, connected, bind);
      return connected.promise;
    },

    async start(quality) {
      if (mutatingStorage) throw new Error("The Note is formatting or cleaning its storage.");
      const stopsBefore = stops;
      const transfer = fast;
      transfer?.stop.abort(new Error("A recording started."));
      exchange?.cancel(new Error("A recording started."));
      exchange = null;
      // The Note leaves its Wi-Fi and returns on Bluetooth first.
      if (transfer) await transfer.over;
      await lastStopSettled();
      if (stops !== stopsBefore) throw new Error("The recording was stopped.");
      if (!wire?.ready || take) throw new Error("Connect to an idle Note before recording.");
      owed = null;
      take = newTake("app", quality);
      tellUnfinished();
      const started = deferred();
      starting = started;
      awaitAudio(take, AUDIO_MS);
      record(RECORD.start, quality, null);
      return started.promise;
    },

    async pause() {
      if (!take || take.paused) return;
      record(RECORD.pause, take.quality, take.file);
      pauseTake(take);
    },

    async resume() {
      if (!take?.paused) return;
      resumeTake(take);
      // With the link down, `restore` does the waiting.
      if (!wire?.ready) return;
      awaitAudio(take, RESUME_MS, take.origin === "app" ? [RECORD.start] : []);
      record(RECORD.resume, take.quality, take.file);
    },

    async stop() {
      stops++;
      if (!take) return;
      stopNote(take);
      endTake();
    },

    async disconnect() {
      const ending = session;
      if (!ending) return;
      session = null;
      stops++;
      ending.stop.abort();
      const transfer = fast;
      if (transfer) {
        transfer.stop.abort(new Error("Disconnected."));
        returning?.resolve();
        // It switches the Note's Wi-Fi off and restores the network, over the link that is closed below.
        await transfer.over;
      }
      const closing = wire;
      if (take) {
        if (take.origin === "app") stopNote(take);
        endTake();
      }
      exchange?.cancel(new Error("Disconnected."));
      ending.connected.reject(new Error("Disconnected."));
      // Closing at once could drop a stop still on its way, and leave the Note recording.
      if (unanswered?.action === RECORD.stop) {
        await within(unanswered.answered.promise, STOP_MS).catch(() => {});
      }
      settleCommand();
      if (wire === closing) wire = null;
      if (!closing) return;
      await within(closing.drained(), 1000).catch(() => {});
      await closing.link.close();
    },

    storage() {
      return withStorage(undefined, inventory);
    },

    deleteStored(file, signal) {
      return withStorage(signal, (port) => deleteStored(port, file), "delete");
    },
    formatStorage() {
      return withStorage(undefined, formatStorage, "format");
    },

    findStored(name) {
      return withStorage(undefined, async (port) => {
        const found = await lookUp(port, name);
        if (!found) return null;
        const { sn, ...file } = found;
        return file;
      });
    },

    download(name, { onPacket, signal, expected, ...from }) {
      return withStorage(signal, async (port) => {
        const found = await lookUp(port, name, expected);
        if (!found) throw new Error("The Note does not have that recording.");
        const { sn, ...file } = found;
        if (!holdsAll(from.fromByte ?? 0, file.size)) await fetchFile(port, sn, from, onPacket);
        return file;
      });
    },

    async downloadFast(name, options) {
      if (mutatingStorage || fast) throw new Error("The Note is already sending.");
      const stop = new AbortController();
      const over = deferred();
      fast = { stop, over: over.promise };
      const abort = () => stop.abort(options.signal?.reason);
      options.signal?.addEventListener("abort", abort, { once: true });
      if (options.signal?.aborted) abort();
      try {
        return await downloadOverWifi(name, options, stop.signal);
      } catch (error) {
        // What a cancelled step threw matters less than why it was cancelled.
        stop.signal.throwIfAborted();
        throw error;
      } finally {
        options.signal?.removeEventListener("abort", abort);
        fast = null;
        over.resolve();
      }
    },

    onEvent(listener) {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
  };
};
