//! Runs `note_sdk::Session` against the manufacturer firmware. The files and keys are not part of
//! this repository, so the tests are ignored by default. docs/firmware.md lists the variables.

use std::io::Write;
use std::net::TcpListener;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;
use std::{env, fs, thread};

use note_firmware::Central;
use note_sdk::{Clock, NoteError, Session, Snapshot};

// Every time here is the emulator's, so a busy computer changes how long a test takes and nothing else.
const BOOT_MS: u32 = 10_000;
const STEP: Duration = Duration::from_secs(20);
/// Opus packets of 20 ms. The firmware drops a recording that is shorter than two seconds.
const LONG_ENOUGH: u64 = 110;

fn variable(name: &str) -> String {
    env::var(name).unwrap_or_else(|_| panic!("set {name}, see docs/firmware.md"))
}

/// The command in radio mode. Its standard input is the Renode monitor.
struct Emulator {
    process: Child,
    port: u16,
}

impl Emulator {
    fn start(card: &Path) -> Self {
        let free = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = free.local_addr().unwrap().port();
        drop(free);
        let process = Command::new(env!("CARGO_BIN_EXE_note-firmware"))
            .args(["--image", &variable("NOTE_FIRMWARE_IMAGE")])
            .args(["--rom", &variable("NOTE_FIRMWARE_ROM")])
            .args(["--key", &variable("NOTE_FIRMWARE_KEY")])
            .args(["--registered", "--radio", &port.to_string(), "--card"])
            .arg(card)
            .env_remove("NOTE_APP_KEY")
            .env_remove("NOTE_AUTH_AES_KEY_HEX")
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        Self { process, port }
    }

    /// The radio port opens when Renode has compiled the board.
    fn central(&mut self) -> Central {
        loop {
            match Central::new(self.port) {
                Ok(central) => return central,
                Err(_) => thread::sleep(Duration::from_millis(100)),
            }
            assert!(self.process.try_wait().unwrap().is_none(), "Renode ended");
        }
    }

    fn monitor(&mut self, command: &str) {
        let input = self.process.stdin.as_mut().unwrap();
        writeln!(input, "{command}").unwrap();
    }
}

impl Drop for Emulator {
    fn drop(&mut self) {
        self.monitor("quit");
        let _ = self.process.wait();
    }
}

/// A recorder that is running and a session that found it.
struct Bench {
    // Fields drop in this order: the session says goodbye before the emulator quits.
    session: Arc<Session>,
    radio: Arc<Central>,
    emulator: Emulator,
    _directory: tempfile::TempDir,
}

impl Bench {
    fn connected() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let card = directory.path().join("card.img");
        fs::copy(variable("NOTE_FIRMWARE_CARD"), &card).unwrap();
        let mut emulator = Emulator::start(&card);
        let radio = Arc::new(emulator.central());
        let session = Session::with_clock(
            radio.clone(),
            radio.clone(),
            "firmware-test".into(),
            directory.path().join("files").to_str().unwrap().into(),
            variable("NOTE_APP_KEY"),
            variable("NOTE_AUTH_AES_KEY_HEX"),
        )
        .unwrap();
        let device = session.scan(BOOT_MS).unwrap().pop();
        let device = device.expect("the firmware advertises after it boots");
        assert_eq!((device.sku.as_str(), device.protocol), ("602", 24));
        assert!(device.bound);
        let state = session.connect(device, false).unwrap();
        assert!(state.connected && state.battery.is_some());
        Self {
            session,
            radio,
            emulator,
            _directory: directory,
        }
    }

    fn until(&self, what: &str, done: impl Fn(&Snapshot) -> bool) {
        let until = self.radio.now() + STEP;
        while !done(&self.session.snapshot()) {
            let state = self.session.poll(200);
            assert!(
                state.is_ok() && self.radio.now() < until,
                "waited for {what}: {state:?}"
            );
        }
    }
}

#[test]
#[ignore = "needs the firmware image, the mask ROM, the SDK keys and Renode"]
fn a_recording_streams_and_imports_and_the_session_connects_again() {
    let bench = Bench::connected();
    let session = &bench.session;
    assert!(session.inventory().unwrap().files.is_empty());

    let started = session.start(1).unwrap();
    assert_eq!(started.phase, "recording");
    bench.until("two seconds of audio", |state| state.packets >= LONG_ENOUGH);
    session.stop().unwrap();
    let mut streamed = Vec::new();
    while let Some(event) = session.next_event(0).unwrap() {
        streamed.extend(event.audio);
    }

    let files = session.inventory().unwrap().files;
    let [file] = &files[..] else {
        panic!("expected one recording: {files:?}")
    };
    assert_eq!(Some(&file.name), started.file.as_ref());
    let import = session.download(file.clone(), false).unwrap();
    assert!(import.verified, "the CRC-32 comes from the firmware");
    let raw = fs::read(&import.raw_path).unwrap();
    assert_eq!(raw.len() as u64, file.size);
    assert!(raw.starts_with(&streamed.concat()));
    assert!(note_audio::duration_ms(&fs::read(import.ogg_path.unwrap()).unwrap()).unwrap() >= 2000);

    session.disconnect();
    assert!(session.reconnect().unwrap().connected);
    assert_eq!(session.inventory().unwrap().files, files);
}

#[test]
#[ignore = "needs the firmware image, the mask ROM, the SDK keys and Renode"]
fn the_firmware_records_on_without_a_link_and_is_silent_without_a_cpu() {
    let mut bench = Bench::connected();
    let started = bench.session.start(1).unwrap();
    bench.until("audio", |state| state.packets >= 10);
    bench.radio.lose();
    while bench.session.poll(200).is_ok() {}
    assert!(!bench.session.snapshot().connected);

    let state = bench.session.reconnect().unwrap();
    assert_eq!(state.file, started.file);
    bench.until("the take to go on", |state| state.phase == "recording");
    bench.until("two seconds of audio", |state| state.packets >= LONG_ENOUGH);
    bench.session.stop().unwrap();
    assert_eq!(bench.session.inventory().unwrap().files.len(), 1);

    let halt = |emulator: &mut Emulator, halted: bool| {
        for core in ["cpu", "cpu1"] {
            emulator.monitor(&format!("sysbus.{core} IsHalted {halted}"));
        }
    };
    halt(&mut bench.emulator, true);
    // The monitor halts them between two calls.
    let error = (0..100).find_map(|_| bench.session.inventory().err());
    assert_eq!(error, Some(NoteError::NoReply));
    // Renode 1.17.1 aborts when it quits with a halted core.
    halt(&mut bench.emulator, false);
}

#[test]
#[ignore = "needs the firmware image, the mask ROM, the SDK keys and Renode"]
fn the_key_of_the_recorder_starts_and_stops_a_take() {
    let mut bench = Bench::connected();
    bench.emulator.monitor("include @press.resc");
    bench.until("the key to start", |state| state.phase == "recording");
    bench.until("audio", |state| state.packets > 0);
    bench.emulator.monitor("include @press.resc");
    bench.until("the key to stop", |state| state.phase == "idle");
    assert_eq!(bench.session.inventory().unwrap().files.len(), 1);
}
