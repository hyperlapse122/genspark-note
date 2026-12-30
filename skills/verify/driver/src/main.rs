//! Drives the public `note_sdk::Session` against a running `note-emulator`, one command per line
//! of standard input. Each command prints one JSON line. A line that starts with `!` must fail.

use std::cell::Cell;
use std::io::{self, BufRead};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};

use note_testing::{Bridge, BridgeError};
use note_sdk::{Device, NoteError, Recording, ScanResult, Session, Snapshot, Transport};
use serde_json::{Value, json};

const HELP: &str = "\
scan                       list the Notes in reach
connect                    scan and connect to the Note, reconnect after a lost link with `reconnect`
start QUALITY              start a recording (0, 1 or 2)
until PHASE [PACKETS]      poll until the phase is reached and that many packets arrived
pause | resume | stop | state | disconnect | reconnect
list                       list the recordings on the Note
import NAME [wifi]         save a recording
delete NAME                delete a recording from the Note, with consent
                           NAME can be `last`, the newest recording on the Note
control JSON               send a control command to the emulator, such as {\"press\":\"start\"}
status                     what the emulator itself reports
log                        what the emulator heard and did since the last `log`
events                     kinds of the session events since the last call";

struct Link(Arc<Bridge>);

fn lost(_: BridgeError) -> NoteError {
    NoteError::Disconnected
}

impl Transport for Link {
    fn scan(&self, timeout_ms: u32) -> Result<Vec<ScanResult>, NoteError> {
        let found = self.0.scan(timeout_ms).map_err(lost)?;
        Ok(found
            .into_iter()
            .map(|scan| ScanResult {
                handle: scan.handle,
                name: scan.name,
                manufacturer: scan.manufacturer,
                rssi: scan.rssi,
            })
            .collect())
    }
    fn connect(&self, handle: String) -> Result<u32, NoteError> {
        self.0.connect(handle).map_err(lost)
    }
    fn write(&self, data: Vec<u8>) -> Result<(), NoteError> {
        self.0.write(data).map_err(lost)
    }
    fn receive(&self, timeout_ms: u32) -> Result<Option<Vec<u8>>, NoteError> {
        self.0.receive(timeout_ms).map_err(lost)
    }
    fn battery(&self) -> Option<u8> {
        self.0.battery()
    }
    fn info(&self) -> Option<String> {
        self.0.info()
    }
    fn disconnect(&self) {
        self.0.disconnect();
    }
    fn join_wifi(&self, ssid: String, password: String) -> Result<(), NoteError> {
        self.0.join_wifi(ssid, password).map_err(lost)
    }
    fn leave_wifi(&self) -> Result<(), NoteError> {
        self.0.leave_wifi().map_err(lost)
    }
}

type Outcome = Result<Value, Box<dyn std::error::Error>>;

fn snapshot(state: Snapshot) -> Value {
    json!({
        "connected": state.connected, "battery": state.battery, "phase": state.phase,
        "file": state.file, "packets": state.packets,
    })
}

fn recording(file: &Recording) -> Value {
    json!({ "name": file.name, "size": file.size, "crc": file.crc })
}

fn run(session: &Session, bridge: &Bridge, seen: &Cell<u64>, line: &str) -> Outcome {
    let (name, rest) = line.split_once(' ').unwrap_or((line, ""));
    let words: Vec<&str> = rest.split_whitespace().collect();
    let find = |name: &str| -> Result<Recording, Box<dyn std::error::Error>> {
        let files = session.inventory()?.files;
        let file = match name {
            "last" => files.into_iter().max_by(|a, b| a.name.cmp(&b.name)),
            _ => files.into_iter().find(|file| file.name == name),
        };
        Ok(file.ok_or("no such recording on the Note")?)
    };
    let scan = || -> Result<Vec<Device>, NoteError> { session.scan(1000) };
    Ok(match (name, &words[..]) {
        ("scan", []) => scan()?
            .iter()
            .map(|d| json!({ "address": d.address, "sku": d.sku, "protocol": d.protocol, "bound": d.bound }))
            .collect(),
        ("connect", []) => {
            let device = scan()?.pop().ok_or("no Note in reach")?;
            snapshot(session.connect(device, false)?)
        }
        ("start", [quality]) => snapshot(session.start(quality.parse()?)?),
        ("pause", []) => snapshot(session.pause()?),
        ("resume", []) => snapshot(session.resume()?),
        ("stop", []) => snapshot(session.stop()?),
        ("state", []) => snapshot(session.snapshot()),
        ("reconnect", []) => snapshot(session.reconnect()?),
        ("disconnect", []) => {
            session.disconnect();
            snapshot(session.snapshot())
        }
        ("until", [phase, packets @ ..]) => {
            let packets: u64 = packets.first().map_or(Ok(0), |count| count.parse())?;
            let limit = Instant::now() + Duration::from_secs(20);
            loop {
                let state = session.snapshot();
                if state.phase == *phase && state.packets >= packets {
                    break snapshot(state);
                }
                if Instant::now() > limit {
                    return Err(format!("still {} after 20 s", snapshot(state)).into());
                }
                session.poll(200)?;
            }
        }
        ("list", []) => session.inventory()?.files.iter().map(recording).collect(),
        ("import", [name, how @ ..]) => {
            let wifi = match how {
                [] => false,
                ["wifi"] => true,
                _ => return Err("import NAME [wifi]".into()),
            };
            let saved = session.download(find(name)?, wifi)?;
            json!({
                "size": saved.size, "verified": saved.verified,
                "raw": saved.raw_path, "ogg": saved.ogg_path,
            })
        }
        ("delete", [name]) => {
            session.delete_recording(find(name)?, true)?;
            json!("deleted")
        }
        ("control", _) => {
            let status: Value = serde_json::from_str(&bridge.control(rest.into()))?;
            match status.get("error").and_then(Value::as_str) {
                Some(error) => return Err(error.into()),
                None => json!("done"),
            }
        }
        ("status", []) => serde_json::from_str(&bridge.status())?,
        ("log", []) => {
            let entries: Vec<Value> = serde_json::from_str(&bridge.events(seen.get()))?;
            if let Some(last) = entries.last().and_then(|entry| entry["seq"].as_u64()) {
                seen.set(last);
            }
            json!(entries)
        }
        ("events", []) => {
            let mut kinds = Vec::new();
            while let Some(event) = session.next_event(0)? {
                if kinds.last() != Some(&event.kind) {
                    kinds.push(event.kind);
                }
            }
            json!(kinds)
        }
        _ => return Err(format!("unknown command. Commands:\n{HELP}").into()),
    })
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [url, directory] = &args[..] else {
        eprintln!(
            "usage: note-drive URL DIRECTORY < commands\n\nSet NOTE_DRIVE_TOKEN to the emulator's token.\n\n{HELP}"
        );
        return ExitCode::from(2);
    };
    let token = std::env::var("NOTE_DRIVE_TOKEN").unwrap_or_default();
    let bridge = Bridge::new(url.clone(), token).expect("a loopback URL and a token");
    // The public test keys of docs/emulator.md.
    let session = Session::new(
        Arc::new(Link(bridge.clone())),
        "verify".into(),
        directory.clone(),
        "0123456789abcdef".into(),
        "000102030405060708090a0b0c0d0e0f".into(),
    )
    .expect("a session");

    let seen = Cell::new(0);
    let mut failed = false;
    for line in io::stdin().lock().lines() {
        let line = line.expect("UTF-8 text");
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (must_fail, command) = match line.strip_prefix('!') {
            Some(rest) => (true, rest.trim()),
            None => (false, line),
        };
        let outcome = run(&session, &bridge, &seen, command);
        let expected = outcome.is_err() == must_fail;
        let result = match outcome {
            Ok(value) => json!({ "command": command, "ok": value }),
            Err(error) => json!({ "command": command, "error": error.to_string() }),
        };
        println!("{result}");
        if !expected {
            eprintln!("UNEXPECTED: {line}");
            failed = true;
            break;
        }
    }
    session.disconnect();
    ExitCode::from(u8::from(failed))
}
