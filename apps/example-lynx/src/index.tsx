import { root, useEffect, useRef, useState } from "@lynx-js/react";
import { fromByteArray } from "base64-js";
import { createLynxNoteTransport, type Advertisement } from "@hyperlapse122/genspark-note-lynx";
import { KEYS, NOTE } from "@hyperlapse122/genspark-note-protocol/fake-note";
import { createDemo, mockTransport, safeFileName, type Demo, type DemoState } from "example-core/demo";
import "./style.css";

function Action({ label, disabled = false, run }: { label: string; disabled?: boolean; run(): void }) {
  return (
    <view
      className={disabled ? "button disabled" : "button"}
      flatten={false}
      focusable={!disabled}
      accessibility-enable-tap={!disabled}
      accessibility-role-description="android.widget.Button"
      accessibility-value={disabled ? "Unavailable" : undefined}
      accessibility-element
      accessibility-label={label}
      accessibility-traits={disabled ? "disabled" : "button"}
      bindtap={() => { if (!disabled) run(); }}
    >
      <text className="button-label">{label}</text>
    </view>
  );
}

async function save(name: string, bytes: Uint8Array): Promise<string> {
  const files = NativeModules.ExampleFiles;
  if (!files) throw new Error("The example file module is missing.");
  return new Promise((resolve, reject) => {
    files.save(safeFileName(name), fromByteArray(bytes), (json) => {
      try {
        const reply = JSON.parse(json) as { error: string; path: string };
        if (reply.error) reject(new Error(reply.error));
        else resolve(reply.path);
      } catch (error) {
        reject(error);
      }
    });
  });
}

function App() {
  const demo = useRef<Demo | undefined>(undefined);
  const scan = useRef<AbortController | undefined>(undefined);
  const pending = useRef(false);
  const mockMode = useRef(false);
  const keys = useRef({ appKey: "", authKeyHex: "" });
  const [state, setState] = useState<DemoState>();
  const [found, setFound] = useState<Advertisement[]>([]);
  const [scanning, setScanning] = useState(false);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState("");
  const device = state?.device;
  const ready = device?.connection === "ready";
  const idle = device?.recording === "idle";
  const connected = Boolean(demo.current);
  const transport = () => createLynxNoteTransport(NativeModules.NoteBle);
  const connectionText = ready
    ? `${mockMode.current ? "Mock recorder connected" : "Recorder connected"}${device.batteryPercent === undefined ? "" : ` · Battery ${device.batteryPercent}%`}`
    : device?.connection === "connecting" ? "Connecting to recorder…" : scanning ? "Scanning…" : "Disconnected";
  const recordingText = `${device?.recording ?? "idle"} · ${state?.packets ?? 0} live Opus packets`;
  const statusMessage = message || device?.error;


  useEffect(() => () => {
    scan.current?.abort();
    void demo.current?.disconnect().catch(() => {});
  }, []);

  async function action(work: () => Promise<void> | undefined) {
    if (pending.current) return;
    pending.current = true;
    setBusy(true);
    setMessage("");
    try {
      await work();
    } catch (error) {
      setMessage(error instanceof Error ? error.message : String(error));
    } finally {
      pending.current = false;
      setBusy(false);
    }
  }

  async function startScan() {
    if (scan.current) return;
    try {
      const radio = transport();
      const stop = new AbortController();
      scan.current = stop;
      setFound([]);
      setMessage("");
      setScanning(true);
      const timer = setTimeout(() => stop.abort(), 10_000);
      try {
        await radio.scan((advertisement) => setFound((devices) => [
          ...devices.filter(({ handle }) => handle !== advertisement.handle),
          advertisement,
        ]), stop.signal);
      } finally {
        clearTimeout(timer);
        scan.current = undefined;
        setScanning(false);
      }
    } catch (error) {
      setMessage(error instanceof Error ? error.message : String(error));
    }
  }

  async function connect(target: Advertisement, mock: boolean) {
    scan.current?.abort();
    const radio = transport();
    const session = mock
      ? radio.createSession(KEYS, mockTransport())
      : radio.createSession(keys.current);
    if (!mock) keys.current = { appKey: "", authKeyHex: "" };
    mockMode.current = mock;
    demo.current = createDemo(session, setState);
    try {
      await demo.current.connect(target);
    } catch (error) {
      await demo.current.disconnect();
      demo.current = undefined;
      throw error;
    }
  }

  return (
    <scroll-view scroll-y className="screen">
      <view className="content">
        <text className="title" accessibility-heading accessibility-element>SecondBrain Note</text>
        <view className="section">
          <text className="heading" accessibility-heading accessibility-element>Connect a recorder</text>
          {!connected && (
            <view>
              <text className="label">App key</text>
              <input className="input" accessibility-element accessibility-label="App key" type="password"
                bindinput={(event) => { keys.current.appKey = event.detail.value; }} />
              <text className="label">Authentication key (hex)</text>
              <input className="input" accessibility-element accessibility-label="Authentication key in hex" type="password"
                bindinput={(event) => { keys.current.authKeyHex = event.detail.value; }} />
              <Action label={scanning ? "Stop scanning" : "Scan for Bluetooth recorders"} disabled={busy}
                run={() => { if (scanning) scan.current?.abort(); else void startScan(); }} />
              {found.map((target) => (
                <Action key={target.handle} label={`Connect ${target.address}`} disabled={busy}
                  run={() => void action(() => connect(target, false))} />
              ))}
              <Action label="Connect mock recorder" disabled={busy}
                run={() => void action(() => connect(NOTE, true))} />
            </view>
          )}
          {connected && <Action label="Disconnect" disabled={busy} run={() => void action(async () => {
            try { await demo.current?.disconnect(); } finally { demo.current = undefined; }
          })} />}
          <text className="status" accessibility-element accessibility-label={connectionText}>{connectionText}</text>
          {!!statusMessage && <text className="message" accessibility-element accessibility-label={statusMessage}>{statusMessage}</text>}
        </view>
        <view className="section">
          <text className="heading" accessibility-heading accessibility-element>Recording</text>
          <text className="status" accessibility-element accessibility-label={recordingText}>{recordingText}</text>
          <Action label="Start recording" disabled={busy || !ready || !idle} run={() => void action(() => demo.current?.start())} />
          <Action label="Pause" disabled={busy || !ready || device.recording !== "recording"} run={() => void action(() => demo.current?.pause())} />
          <Action label="Resume" disabled={busy || !ready || device.recording !== "paused"} run={() => void action(() => demo.current?.resume())} />
          <Action label="Stop recording" disabled={busy || !ready || idle} run={() => void action(() => demo.current?.stop())} />
        </view>
        <view className="section">
          <text className="heading" accessibility-heading accessibility-element>Saved recordings</text>
          <Action label="Refresh saved recordings" disabled={busy || !ready || !idle} run={() => void action(() => demo.current?.list())} />
          {state?.files.map((file) => (
            <Action key={file.name} label={`Download ${file.name} (${file.size} bytes)`}
              disabled={busy || !ready || !idle} run={() => void action(async () => {
                if (!demo.current) return;
                const bytes = await demo.current.download(file);
                setMessage(`Saved ${await save(file.name, bytes)}`);
              })} />
          ))}
        </view>
      </view>
    </scroll-view>
  );
}

root.render(<App />);
