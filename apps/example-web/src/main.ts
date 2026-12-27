import "./style.css";
import { createWebNoteTransport, createNoteSession } from "@hyperlapse122/genspark-note-web";
import { KEYS, NOTE } from "@hyperlapse122/genspark-note-protocol/fake-note";
import { createDemo, mockTransport, safeFileName, type Demo, type DemoState } from "example-core/demo";

const web = createWebNoteTransport();
const connect = document.querySelector<HTMLFormElement>("#connect")!;
const status = document.querySelector<HTMLParagraphElement>("#status")!;
const error = document.querySelector<HTMLParagraphElement>("#error")!;
const packets = document.querySelector<HTMLParagraphElement>("#packets")!;
const files = document.querySelector<HTMLUListElement>("#files")!;
const button = (name: string) => document.querySelector<HTMLButtonElement>(`[data-action="${name}"]`)!;
let demo: Demo | undefined;
let state: DemoState | undefined;
let busy = false;
let mockMode = false;
let renderedFiles: DemoState["files"] | undefined;

function render() {
  const device = state?.device;
  const idle = device?.recording === "idle";
  const ready = device?.connection === "ready";
  const battery = device?.batteryPercent;
  status.textContent = !device || device.connection === "disconnected" ? "Disconnected"
    : device.connection === "connecting" ? "Connecting to recorder…"
    : `${mockMode ? "Mock recorder connected" : "Recorder connected"} · ${device.recording === "idle" ? "Ready" : device.recording}${battery === undefined ? "" : ` · Battery ${battery}%`}`;
  packets.textContent = `${state?.packets ?? 0} live Opus packets`;
  if (device?.error) error.textContent = device.error;
  button("real").disabled = busy || Boolean(demo) || web.adapter() === "missing";
  button("mock").disabled = busy || Boolean(demo);
  button("disconnect").disabled = busy || !demo;
  button("start").disabled = busy || !ready || !idle;
  button("pause").disabled = busy || !ready || device.recording !== "recording";
  button("resume").disabled = busy || !ready || device.recording !== "paused";
  button("stop").disabled = busy || !ready || idle;
  button("list").disabled = busy || !ready || !idle;

  if (renderedFiles !== state?.files) {
    renderedFiles = state?.files;
    files.replaceChildren();
    for (const file of renderedFiles ?? []) {
      const row = document.createElement("li");
      const download = document.createElement("button");
      download.textContent = `Download ${file.name} (${file.size} bytes)`;
      download.addEventListener("click", () => void action(async () => {
        if (!demo) return;
        const bytes = await demo.download(file);
        const url = URL.createObjectURL(new Blob([bytes], { type: "application/octet-stream" }));
        const anchor = document.createElement("a");
        anchor.href = url;
        anchor.download = safeFileName(file.name);
        anchor.click();
        setTimeout(() => URL.revokeObjectURL(url), 1000);
      }));
      row.append(download);
      files.append(row);
    }
  }
  for (const download of files.querySelectorAll("button")) download.disabled = busy || !ready || !idle;
}

function update(next: DemoState) {
  state = next;
  render();
}

async function action(work: () => Promise<void> | undefined) {
  if (busy) return;
  busy = true;
  error.textContent = "";
  render();
  try {
    await work();
  } catch (reason) {
    error.textContent = reason instanceof Error ? reason.message : String(reason);
  } finally {
    busy = false;
    render();
  }
}

connect.addEventListener("submit", (event) => {
  event.preventDefault();
  void action(async () => {
    const fields = new FormData(connect);
    const hex = String(fields.get("advertisement")).replace(/[\s:-]/g, "");
    if (!/^(?:[0-9a-fA-F]{2})+$/.test(hex)) throw new Error("Enter complete hex bytes for the advertisement.");
    const keys = { appKey: String(fields.get("appKey")), authKeyHex: String(fields.get("authKeyHex")) };
    const session = createNoteSession(web, keys);
    const target = await web.selectDevice(Uint8Array.from(hex.match(/../g)!, (byte) => parseInt(byte, 16)));
    connect.reset();
    mockMode = false;
    demo = createDemo(session, update);
    try {
      await demo.connect(target);
    } catch (reason) {
      await demo.disconnect();
      demo = undefined;
      throw reason;
    }
  });
});

button("mock").addEventListener("click", () => void action(async () => {
  mockMode = true;
  demo = createDemo(createNoteSession(mockTransport(), KEYS), update);
  await demo.connect(NOTE);
}));
button("disconnect").addEventListener("click", () => void action(async () => {
  try { await demo?.disconnect(); } finally { demo = undefined; }
}));
for (const name of ["start", "pause", "resume", "stop", "list"] as const) {
  button(name).addEventListener("click", () => void action(() => demo?.[name]()));
}

render();
if (web.adapter() === "missing") {
  error.textContent = "Use a Web Bluetooth browser on HTTPS or localhost, or connect the mock recorder.";
}
