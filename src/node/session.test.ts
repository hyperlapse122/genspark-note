import { createCipheriv, createDecipheriv } from "node:crypto";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  harness,
  KEYS,
  NOTE,
  pass,
  ready,
  recording,
  records,
  streaming,
  trackWebCrypto,
} from "./fake-note.js";
import { createNoteSession } from "./session.js";

const KEY = Buffer.from(KEYS.authKeyHex, "hex");

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "Date"] });
  trackWebCrypto();
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

describe("handshake", () => {
  it("authenticates, then reports the battery and label", async () => {
    const h = await ready();
    expect(h.note().sent).toEqual(["switch", "appkey", "algkey", "rtc", "ostype"]);
    expect(h.events).toEqual([{ kind: "ready", battery: 87, label: "LABEL-1" }]);
  });

  it("never sends a payload byte the Note would read as the end of the frame", async () => {
    const cipher = (iv: Uint8Array) =>
      createCipheriv("aes-128-cbc", KEY, iv).setAutoPadding(false).update(KEYS.appKey);
    const ivs = Array.from({ length: 4000 }, (_, i) =>
      Uint8Array.from({ length: 16 }, (_, j) => (j < 2 ? (i >> (8 * j)) & 0xff : 1)),
    ).filter((iv) => !iv.includes(0x23));
    const hashInIv = new Uint8Array(16).fill(0x23);
    const hashInCipher = ivs.find((iv) => cipher(iv).includes(0x23)) as Uint8Array;
    const clean = ivs.find((iv) => !cipher(iv).includes(0x23)) as Uint8Array;
    const draws = [hashInIv, hashInCipher, clean, hashInIv];
    const real = crypto.getRandomValues.bind(crypto);
    vi.spyOn(crypto, "getRandomValues").mockImplementation((array) => {
      const next = draws.shift();
      if (!next) return real(array);
      (array as Uint8Array).set(next);
      return array;
    });

    const h = await ready();
    const payload = (name: string) => {
      const head = `*APP#${name}#`;
      const frame = h.note().raw.find((f) => f.toString("latin1").startsWith(head)) as Buffer;
      return frame.subarray(head.length, -1);
    };
    const packet = payload("appkey");
    const algkey = payload("algkey");

    expect(packet.includes(0x23)).toBe(false);
    expect(algkey.includes(0x23)).toBe(false);
    expect(packet.subarray(0, 16)).toEqual(Buffer.from(clean));
    const plain = createDecipheriv("aes-128-cbc", KEY, packet.subarray(0, 16))
      .setAutoPadding(false)
      .update(packet.subarray(16));
    expect(plain.toString()).toBe(KEYS.appKey);
  });

  it("gives up at once on a rejected key", async () => {
    const h = harness((note) => (note.approve = false));
    const connected = expect(h.session.connect(NOTE)).rejects.toThrow("rejected the key");
    await pass(60_000);
    await connected;
    expect(h.connect).toHaveBeenCalledTimes(1);
    expect(h.events).toEqual([{ kind: "failed", reason: "rejected-key" }]);
    expect(h.note().closedBy).toBe("local");
  });

  it("gives up after three attempts on a Note that does not answer", async () => {
    const h = harness((note) => (note.answers = false));
    const connected = expect(h.session.connect(NOTE)).rejects.toThrow();
    await pass(70_000);
    await connected;
    expect(h.connect).toHaveBeenCalledTimes(3);
    expect(h.events).toEqual([{ kind: "failed", reason: "no-reply" }]);
    expect(h.notes.every((n) => n.closedBy === "local")).toBe(true);
  });

  it("refuses a link too short for the key frame", async () => {
    const h = harness((note) => (note.maxWrite = 20));
    const connected = expect(h.session.connect(NOTE)).rejects.toThrow();
    await pass(500);
    await connected;
    expect(h.events).toEqual([{ kind: "failed", reason: "incompatible" }]);
  });

  it("does not take malformed keys, and does not repeat them in the error", () => {
    const transport = harness();
    expect(() =>
      createNoteSession({ ...transport, adapter: () => "on" } as never, {
        appKey: "short-secret",
        authKeyHex: "zz",
      }),
    ).toThrow(/^The Note keys are missing or malformed\.$/);
  });
});

describe("recording from the app", () => {
  it("starts, pauses, resumes and stops", async () => {
    const h = await recording();
    h.note().audio(3);
    expect(h.packets()).toBe(4);

    await h.session.pause();
    h.note().audio(5);
    expect(h.packets()).toBe(4);

    await h.session.resume();
    await pass(100);
    expect(h.packets()).toBe(5);

    await h.session.stop();
    await pass(100);
    expect(records(h.note())).toEqual([
      "record#1#2#1",
      "record#2#2#1",
      "record#3#2#1",
      "record#0#2#1",
    ]);
    expect(h.kinds()).toEqual(["ready", "recording", "paused", "recording", "stopped"]);
  });

  it("repeats a command the Note dropped until it answers", async () => {
    const h = await ready((note) => (note.deaf = 2));
    const started = h.session.start(2);
    await pass(3500);
    await started;
    await streaming(h, 5000);
    expect(records(h.note())).toEqual(["record#1#2#1", "record#1#2#1", "record#1#2#1"]);
    expect(h.kinds()).toEqual(["ready", "recording"]);
  });

  it("fails when no audio arrives, and stops the Note", async () => {
    const h = await ready((note) => (note.speaks = false));
    const started = expect(h.session.start(2)).rejects.toThrow("no audio");
    await pass(6000);
    await started;
    expect(h.events.at(-1)).toEqual({ kind: "failed", reason: "no-audio" });
    expect(records(h.note()).at(-1)).toBe("record#0#2#1");
    expect(h.kinds()).not.toContain("stopped");
  });

  it("keeps the old recording's tail out of the next one", async () => {
    const h = await recording();
    h.note().deaf = 1;
    await h.session.stop();
    const next = h.session.start(2);
    h.note().audio(3);
    await pass(2000);
    await next;
    expect(h.packets()).toBe(2);
    expect(records(h.note())).toEqual([
      "record#1#2#1",
      "record#0#2#1",
      "record#0#2#1",
      "record#1#2#1",
    ]);
    expect(h.kinds()).toEqual(["ready", "recording", "stopped", "recording"]);
  });

  it("does not take the tail of a stopped recording for a new one", async () => {
    const h = await recording();
    await h.session.stop();
    await pass(500);
    h.note().audio(3);
    expect(h.packets()).toBe(1);
    expect(h.kinds()).toEqual(["ready", "recording", "stopped"]);
  });
});

describe("the Note's name for the recording", () => {
  it("is in the recording event", async () => {
    const h = await recording();
    expect(h.events.at(-1)).toMatchObject({ kind: "recording", file: "take.raw" });
  });

  it("is null when the Note does not give one", async () => {
    const h = await recording((note) => (note.file = null));
    expect(h.events.at(-1)).toMatchObject({ kind: "recording", file: null });
  });

  it("is reported again when it arrives after the audio", async () => {
    const h = await ready();
    h.note().audio();
    h.note().say("*DEV#record#1#0#1084752896#1#0#9#late.raw#");
    expect(h.events.slice(1)).toEqual([
      { kind: "recording", origin: "device", quality: 2, file: null },
      { kind: "recording", origin: "device", quality: 2, file: "late.raw", sn: 9 },
    ]);
  });

  it("does not carry over to the next recording", async () => {
    const h = await recording();
    // Stopped from the button, with the echo left unanswered.
    h.note().deaf = 99;
    h.note().say("*DEV#devrec#0#1#0#");
    await pass(3000);
    h.note().audio();
    expect(h.events.at(-1)).toMatchObject({ kind: "recording", file: null });
  });
});

describe("recording from the button", () => {
  it("echoes each press and follows it", async () => {
    const h = await ready();
    h.note().say("*DEV#devrec#1#1#0#");
    await pass(100);
    h.note().audio(2);
    h.note().say("*DEV#devrec#2#1#0#");
    await pass(100);
    h.note().audio(2);
    h.note().say("*DEV#devrec#0#1#0#");
    await pass(100);

    expect(records(h.note())).toEqual(["record#1#1#1", "record#2#1#1", "record#0#1#1"]);
    expect(h.events.slice(1)).toEqual([
      { kind: "recording", origin: "device", quality: 1, file: "take.raw", sn: 7 },
      { kind: "paused" },
      { kind: "stopped", origin: "device" },
    ]);
    // Two sent while recording, and the one the echo of the start produced.
    expect(h.packets()).toBe(3);
  });

  it("takes audio it was not told about as a recording of the Note's", async () => {
    const h = await ready();
    h.note().audio(2);
    expect(h.events.at(-1)).toEqual({
      kind: "recording",
      origin: "device",
      quality: 2,
      file: null,
    });
    expect(h.packets()).toBe(2);
  });
});

describe("a lost link", () => {
  it("reconnects and continues the recording the Note kept", async () => {
    const h = await recording();
    h.note().drop("timeout");
    await pass(2500);
    expect(h.connect).toHaveBeenCalledTimes(2);
    h.note().audio(3);
    await streaming(h, 10_000);

    expect(records(h.note())).toEqual([]);
    expect(h.events.slice(2)).toEqual([
      { kind: "lost", reason: "timeout" },
      { kind: "ready", battery: 87, label: "LABEL-1" },
      { kind: "recording", origin: "app", quality: 2, file: "take.raw", sn: 7 },
    ]);
    expect(h.packets()).toBe(14);
  });

  it("sends nothing to a Note that says it is still recording", async () => {
    const h = await recording();
    h.note().drop();
    await pass(2500);
    h.note().say("*DEV#record#1#0#1084752896#0#13683#8#next.raw#");
    await pass(3000);
    expect(records(h.note())).toEqual([]);
    h.note().audio();
    expect(h.events.at(-1)).toMatchObject({ kind: "recording", origin: "app", file: "next.raw" });
  });

  it("sends nothing to a Note that said so before it was ready", async () => {
    const h = await recording((note, attempt) => {
      note.announces = attempt === 1;
    });
    h.note().drop();
    await pass(5500);
    expect(records(h.note())).toEqual([]);
  });

  it("backs off while the Note stays away, and keeps trying", async () => {
    const h = await recording();
    h.connect.mockImplementation(async () => {
      throw new Error("out of range");
    });
    h.note().drop("timeout");
    await pass(2000 + 4000 + 8000 + 15_000 + 30_000 + 30_000 + 1000);
    expect(h.connect).toHaveBeenCalledTimes(7);
    expect(h.kinds()).toEqual(["ready", "recording", "lost"]);
  });

  it("asks a silent Note to resume, then to start again", async () => {
    const h = await recording((note, attempt) => {
      if (attempt === 1) note.speaks = false;
    });
    h.note().drop("peer");
    await pass(5000);
    expect(records(h.note())).toEqual(["record#3#2#1"]);
    await pass(3000);
    expect(records(h.note())).toEqual(["record#3#2#1", "record#1#2#1"]);
    await pass(6000);
    expect(h.events.slice(-2)).toEqual([
      { kind: "failed", reason: "no-audio" },
      { kind: "stopped", origin: "app" },
    ]);
  });

  it("keeps a pause, and resumes the recording the Note still holds", async () => {
    const h = await recording();
    await h.session.pause();
    h.note().drop();
    await pass(2500);
    expect(records(h.note())).toEqual(["record#2#2#1"]);

    await h.session.resume();
    await pass(100);
    expect(records(h.note())).toEqual(["record#2#2#1", "record#3#2#1"]);
    expect(h.kinds().at(-1)).toBe("recording");
    expect(h.packets()).toBe(2);
  });

  it("delivers a stop given while the link was down", async () => {
    const h = await recording((note, attempt) => {
      note.streaming = attempt === 1;
    });
    // Away long enough that the stop's own tail window has passed on return.
    h.connect.mockImplementationOnce(async () => {
      throw new Error("out of range");
    });
    h.note().drop();
    await pass(100);
    await h.session.stop();
    expect(h.kinds().at(-1)).toBe("stopped");
    await pass(7000);
    expect(records(h.note())).toEqual(["record#0#2#1"]);
    expect(h.kinds()).toEqual(["ready", "recording", "lost", "stopped", "ready"]);
    expect(h.packets()).toBe(1);
  });

  it("drops a start that never produced audio, and stops what the Note may have begun", async () => {
    const h = await ready((note) => (note.speaks = false));
    const started = expect(h.session.start(2)).rejects.toThrow("lost");
    h.note().drop();
    await pass(2500);
    await started;
    expect(records(h.note())).toEqual(["record#0#2#1"]);
    expect(h.kinds()).toEqual(["ready", "lost", "ready"]);
  });
});

describe("a recording the Note has not said it ended", () => {
  const audible = (note: { streaming: boolean }, attempt: number) => {
    note.streaming = attempt === 1;
  };

  it("is stopped after a link that was dead for longer than the stop was repeated", async () => {
    const h = await recording(audible);
    h.note().deaf = 99;
    await h.session.stop();
    await pass(5000);
    expect(h.unfinished()).toMatchObject({ file: "take.raw", ended: true });
    h.note().drop();
    await pass(4000);
    expect(records(h.note())).toEqual(["record#0#2#1"]);
    expect(h.kinds()).toEqual(["ready", "recording", "stopped", "lost", "ready"]);
    expect(h.unfinished()).toBeNull();
  });

  it("is told to stop again as long as it is heard", async () => {
    const h = await recording();
    h.note().deaf = 4;
    await h.session.stop();
    await pass(6000);
    h.note().audio();
    await pass(500);
    expect(records(h.note()).slice(1)).toEqual(Array(5).fill("record#0#2#1"));
    expect(h.kinds()).toEqual(["ready", "recording", "stopped"]);
    expect(h.unfinished()).toBeNull();
  });

  it("is forgotten when the Note stays silent on a link that stands", async () => {
    const h = await recording();
    h.note().deaf = 99;
    await h.session.stop();
    await pass(12_000);
    expect(h.unfinished()).toBeNull();
    h.note().audio();
    expect(h.events.at(-1)).toMatchObject({ kind: "recording", origin: "device" });
  });

  it("is ended by the next session, before anything new starts", async () => {
    const h = harness((note) => (note.streaming = true));
    const connected = h.connectTo({ file: "old.raw", paused: true, ended: true });
    let started: Promise<void> | undefined;
    h.session.onEvent((event) => {
      if (event.kind === "ready") started = h.session.start(2);
    });
    await pass(500);
    await connected;
    await started;
    expect(records(h.note())).toEqual(["record#0#2#1", "record#1#2#1"]);
    expect(h.packets()).toBe(1);
  });

  it("goes on in the next session when it had not ended", async () => {
    const h = harness();
    const connected = h.connectTo({ file: "old.raw", paused: true, ended: false });
    await pass(500);
    await connected;
    expect(records(h.note())).toEqual(["record#2#2#1"]);
    await h.session.resume();
    await pass(200);
    expect(records(h.note()).at(-1)).toBe("record#3#2#1");
    expect(h.events.at(-1)).toMatchObject({ kind: "recording", origin: "app" });
  });
});

describe("what the Note heard", () => {
  it("is prompt when it answers the first command", async () => {
    const h = await recording();
    await h.session.pause();
    await pass(200);
    await h.session.resume();
    await pass(200);
    await h.session.stop();
    await pass(200);
    expect(h.heard).toEqual(["pause:true", "resume:true", "stop:true"]);
  });

  it("is late when only a repeated command got through", async () => {
    const h = await recording();
    h.note().deaf = 2;
    await h.session.pause();
    await pass(3000);
    expect(h.heard).toEqual(["pause:false"]);
  });

  it("counts from the first of several commands without an answer", async () => {
    const h = await recording();
    h.note().deaf = 3;
    await h.session.pause();
    await pass(1800);
    h.note().deaf = 0;
    await h.session.stop();
    await pass(200);
    expect(h.heard).toEqual(["stop:false"]);
  });

  it("is late when the link turns out to be lost", async () => {
    const h = await recording();
    h.note().deaf = 9;
    await h.session.pause();
    await pass(200);
    h.note().drop();
    await pass(4000);
    // The pause is repeated after the reconnect, which says nothing about the recording.
    expect(h.heard).toEqual(["pause:false"]);
  });
});

it("gives up on a recording that falls silent while the link stands", async () => {
  const h = await recording();
  await streaming(h, 20_000);
  expect(h.kinds()).toEqual(["ready", "recording"]);
  // A dead link may not be noticed yet, and then the Note records on.
  await pass(8000);
  expect(h.kinds()).toEqual(["ready", "recording"]);
  await pass(3000);
  expect(h.events.slice(-2)).toEqual([
    { kind: "failed", reason: "no-audio" },
    { kind: "stopped", origin: "app" },
  ]);
  expect(records(h.note()).at(-1)).toBe("record#0#2#1");
});

describe("disconnect", () => {
  it("closes only after the Note has answered the stop", async () => {
    const h = await recording();
    const note = h.note();
    note.deaf = 1;
    const done = h.session.disconnect();
    await pass(500);
    expect(note.closedBy).toBeNull();
    await pass(1500);
    await done;
    expect(records(note)).toEqual(["record#1#2#1", "record#0#2#1", "record#0#2#1"]);
    expect(note.closedBy).toBe("local");
    expect(h.kinds()).toEqual(["ready", "recording", "stopped"]);
    await pass(60_000);
    expect(h.connect).toHaveBeenCalledTimes(1);
  });

  it("abandons a connect that is under way", async () => {
    const h = harness((note) => (note.answers = false));
    const connected = expect(h.session.connect(NOTE)).rejects.toThrow("Disconnected");
    await pass(100);
    const done = h.session.disconnect();
    await pass(200);
    await done;
    await connected;
    await pass(60_000);
    expect(h.connect).toHaveBeenCalledTimes(1);
    expect(h.note().closedBy).toBe("local");
    expect(h.events).toEqual([]);
  });
});

it("requires confirmation to bind an unbound Note during explicit registration", async () => {
  const h = harness();
  const connected = h.session.connect({ ...NOTE, bound: false }, { bind: true });
  await pass(500);
  expect(h.note().sent).toContain("bound");
  expect(h.events).toEqual([]);
  h.note().say("*DEV#bound#0#1#");
  await pass(100);
  await connected;
  expect(h.kinds()).toEqual(["ready"]);
});
it("does not stop a button recording when the sync link closes", async () => {
  const h = await ready();
  h.note().say("*DEV#devrec#1#1#0#");
  h.note().audio();
  await pass(200);
  const closing = h.session.disconnect();
  await pass(1000);
  await closing;
  expect(h.note().sent.some((name) => name.startsWith("record#0#"))).toBe(false);
});

it("does not resume a button recording that ended out of range", async () => {
  const h = await ready();
  h.note().say("*DEV#devrec#1#1#0#");
  h.note().audio();
  await pass(200);
  h.note().drop("timeout");
  await pass(12000);
  expect(records(h.note())).toEqual([]);
});
