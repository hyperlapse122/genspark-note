use crate::{
    note_request_id, Clock, Device, NoteError as E, Recording, ScanResult, Session, Transport,
};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use tempfile::TempDir;

const SYNTHETIC_TONE: &[u8] = include_bytes!("../../../note-emulator/fixtures/tone.opuspackets");
const CRC: u32 = 2_505_672_666;
const BLE_WIDTH: usize = 100;
const WIFI_WIDTH: usize = 153;
const NAME: &str = "take.raw";
const TEST_ADDRESS: &str = "02:00:00:00:00:01";

fn source() -> &'static [u8] {
    &SYNTHETIC_TONE[..400]
}

fn recording() -> Recording {
    Recording {
        name: NAME.into(),
        size: 400,
        start: 1_792_000_000,
        end: 1_792_000_001,
        crc: Some(CRC),
    }
}

struct State {
    file: Option<Recording>,
    content: Vec<u8>,
    messages: VecDeque<Vec<u8>>,
    commands: Vec<String>,
    list: Vec<u8>,
    connected: bool,
    serial: usize,
    wifi_port: Option<u16>,
    wifi_finished: bool,
    no_ble_after_wifi: bool,
    refuse_wifi: bool,
    /// Fail this many connections after Wi-Fi.
    failed_connects: usize,
    restore_failed: bool,
    blocked_packet: Option<usize>,
    drop_body_once: Option<usize>,
    button_packet: Option<usize>,
    /// Pause this long within the next file packet.
    stall_once: Option<Duration>,
    /// Hold back everything after this many notifications for this long.
    stall: Option<(usize, Duration)>,
    ready_at: Option<Instant>,
    damage_once: bool,
    duplicate_once: bool,
    delete_ack_only: bool,
    drop_write: Option<String>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            file: Some(recording()),
            content: source().to_vec(),
            messages: VecDeque::new(),
            commands: Vec::new(),
            list: Vec::new(),
            connected: false,
            serial: 7,
            wifi_port: None,
            wifi_finished: false,
            no_ble_after_wifi: false,
            refuse_wifi: false,
            failed_connects: 0,
            restore_failed: false,
            blocked_packet: None,
            drop_body_once: None,
            button_packet: None,
            stall_once: None,
            stall: None,
            ready_at: None,
            damage_once: false,
            duplicate_once: false,
            delete_ack_only: false,
            drop_write: None,
        }
    }
}

impl State {
    fn notify(&mut self, bytes: &[u8]) {
        self.messages.extend(bytes.chunks(19).map(<[u8]>::to_vec));
    }

    fn packet(&mut self, number: usize, damaged: bool) {
        let mut frame = file_packet("opusfile", self.serial, number, BLE_WIDTH, &self.content);
        if damaged {
            let last = frame.last_mut().unwrap();
            *last ^= 0xff;
        }
        self.notify(&frame);
    }

    fn inventory_json(&self) -> Value {
        self.file.as_ref().map_or_else(
            || json!([]),
            |file| {
                json!([{
                    "name": file.name,
                    "sn": self.serial.to_string(),
                    "size": file.size,
                    "start_time": file.start.to_string(),
                    "end_time": file.end,
                    "crc": file.crc,
                    "frame_size": 80,
                }])
            },
        )
    }
}

#[derive(Default)]
struct Radio {
    state: Mutex<State>,
    changed: Condvar,
}

impl Radio {
    fn wait_for(&self, command: &str) {
        let state = self.state.lock().unwrap();
        let (state, _) = self
            .changed
            .wait_timeout_while(state, Duration::from_secs(4), |s| {
                !s.commands.iter().any(|frame| frame == command)
            })
            .unwrap();
        assert!(state.commands.iter().any(|frame| frame == command));
    }

    fn commands(&self, prefix: &str) -> Vec<String> {
        self.state
            .lock()
            .unwrap()
            .commands
            .iter()
            .filter(|frame| frame.starts_with(prefix))
            .cloned()
            .collect()
    }
}

impl Transport for Radio {
    fn scan(&self, _: u32) -> Result<Vec<ScanResult>, E> {
        unreachable!("Tests pass the selected advertisement directly")
    }

    fn connect(&self, _: String) -> Result<u32, E> {
        let mut state = self.state.lock().unwrap();
        if state.wifi_finished && state.no_ble_after_wifi {
            return Err(E::Disconnected);
        }
        if state.wifi_finished && state.failed_connects > 0 {
            state.failed_connects -= 1;
            return Err(E::Disconnected);
        }
        state.connected = true;
        Ok(128)
    }

    fn write(&self, data: Vec<u8>) -> Result<(), E> {
        let mut state = self.state.lock().unwrap();
        if !state.connected {
            return Err(E::Disconnected);
        }
        if data.starts_with(b"*APP#appkey#") {
            state.notify(b"*DEV#appkey#0#");
            self.changed.notify_all();
            return Ok(());
        }
        let Ok(frame) = std::str::from_utf8(&data) else {
            return Ok(());
        };
        state.commands.push(frame.into());
        self.changed.notify_all();

        if state.drop_write.as_deref() == Some(frame) {
            state.connected = false;
            return Err(E::Disconnected);
        }

        match frame.split('#').collect::<Vec<_>>().as_slice() {
            ["*APP", "mem", ""] => state.notify(b"*DEV#mem#0#0#*DEV#mem#512#1024#"),
            ["*APP", "getlist", ""] => {
                state.list = serde_json::to_vec(&state.inventory_json()).unwrap();
                let announcement = format!("*DEV#flist#{}#1#", state.list.len());
                state.notify(announcement.as_bytes());
            }
            ["*APP", "listreq", _, "1", ""] => {
                let mut reply = format!(
                    "*DEV#listreq#1#{}#{}#",
                    state.list.len(),
                    crc32fast::hash(&state.list)
                )
                .into_bytes();
                reply.extend(&state.list);
                state.notify(&reply);
            }
            ["*APP", "opusfile", _, serial, packet, "0", "0", ""] => {
                let number = packet.parse::<usize>().unwrap();
                assert_eq!(serial.parse::<usize>().unwrap(), state.serial);
                if number == 0 || state.blocked_packet == Some(number) {
                    return Ok(());
                }
                if state.drop_body_once == Some(number) {
                    state.drop_body_once = None;
                    let packet =
                        file_packet("opusfile", state.serial, number, BLE_WIDTH, &state.content);
                    state.notify(&packet[..52]);
                    return Ok(());
                }
                if let Some(pause) = state.stall_once.take() {
                    state.stall = Some((3, pause));
                }
                if state.button_packet == Some(number) {
                    state.notify(b"*DEV#devrec#1#2#0#");
                    return Ok(());
                }
                if number > 1 && state.duplicate_once {
                    state.packet(number - 1, false);
                    state.duplicate_once = false;
                }
                let damaged = std::mem::take(&mut state.damage_once);
                state.packet(number, damaged);
            }
            ["*APP", "wifi", "1", ""] => {
                let port = state.wifi_port.expect("test access point started");
                let reply = format!(
                    "*DEV#wifi#1#127.0.0.1#{port}#127.0.0.1#{port}#Note-Emulator#note-emulator#"
                );
                state.notify(reply.as_bytes());
            }
            ["*APP", "delfile", serial, name, ""] => {
                assert_eq!(serial.parse::<usize>().unwrap(), state.serial);
                assert_eq!(*name, state.file.as_ref().unwrap().name);
                if !state.delete_ack_only {
                    state.file = None;
                }
                state.notify(format!("*DEV#delfile#0#{serial}#{name}#").as_bytes());
            }
            ["*APP", "format", ""] => {
                state.file = None;
                state.notify(b"*DEV#fmtret#0#1024#1024#");
            }
            ["*APP", "unbound", "1", ""] => state.notify(b"*DEV#unbound#0#0#"),
            ["*APP", "default", ""] => state.notify(b"*DEV#default#0#"),
            _ => {}
        }
        self.changed.notify_all();
        Ok(())
    }

    fn receive(&self, timeout_ms: u32) -> Result<Option<Vec<u8>>, E> {
        let state = self.state.lock().unwrap();
        let (mut state, _) = self
            .changed
            .wait_timeout_while(state, Duration::from_millis(u64::from(timeout_ms)), |s| {
                s.connected && s.messages.is_empty()
            })
            .unwrap();
        if !state.connected {
            return Err(E::Disconnected);
        }
        if let Some(ready) = state.ready_at {
            let wait = ready.saturating_duration_since(Instant::now());
            let limit = Duration::from_millis(u64::from(timeout_ms));
            drop(state);
            thread::sleep(wait.min(limit));
            if wait > limit {
                return Ok(None);
            }
            state = self.state.lock().unwrap();
            state.ready_at = None;
        }
        if let Some((left, pause)) = state.stall {
            if left == 0 {
                state.stall = None;
                state.ready_at = Some(Instant::now() + pause);
                return Ok(None);
            }
            state.stall = Some((left - 1, pause));
        }
        Ok(state.messages.pop_front())
    }

    fn battery(&self) -> Option<u8> {
        Some(0)
    }

    fn info(&self) -> Option<String> {
        None
    }

    fn disconnect(&self) {
        let mut state = self.state.lock().unwrap();
        state.connected = false;
        state.messages.clear();
        self.changed.notify_all();
    }

    fn join_wifi(&self, ssid: String, password: String) -> Result<(), E> {
        assert_eq!(ssid, "Note-Emulator");
        assert_eq!(password, "note-emulator");
        self.disconnect();
        if self.state.lock().unwrap().refuse_wifi {
            return Err(E::Network);
        }
        Ok(())
    }

    fn leave_wifi(&self) -> Result<(), E> {
        let mut state = self.state.lock().unwrap();
        state.wifi_finished = true;
        state.serial = 19;
        if state.restore_failed {
            Err(E::Network)
        } else {
            Ok(())
        }
    }
}

/// Jumps over every pause that the session asks for.
#[derive(Default)]
struct SkippingClock(Mutex<Duration>);

impl Clock for SkippingClock {
    fn now(&self) -> Instant {
        Instant::now() + *self.0.lock().unwrap()
    }

    fn sleep(&self, time: Duration) {
        *self.0.lock().unwrap() += time;
    }
}

struct RealClock;

impl Clock for RealClock {}

fn session(root: &TempDir, owner: &str, address: &str, radio: Arc<Radio>) -> Arc<Session> {
    session_on(Arc::new(RealClock), root, owner, address, radio)
}

fn session_on(
    clock: Arc<dyn Clock>,
    root: &TempDir,
    owner: &str,
    address: &str,
    radio: Arc<Radio>,
) -> Arc<Session> {
    let session = Session::with_clock(
        radio,
        clock,
        owner.into(),
        root.path().to_str().unwrap().into(),
        "0123456789abcdef".into(),
        "000102030405060708090a0b0c0d0e0f".into(),
    )
    .unwrap();
    session
        .connect(
            Device {
                handle: "host-handle".into(),
                address: address.into(),
                sku: "602".into(),
                protocol: 24,
                abilities: (1 << 30) | (1 << 22),
                bound: true,
                rssi: -50,
            },
            false,
        )
        .unwrap();
    session
}

fn file_packet(kind: &str, serial: usize, number: usize, width: usize, data: &[u8]) -> Vec<u8> {
    let total = data.len().div_ceil(width);
    let start = (number - 1) * width;
    let body = &data[start..(start + width).min(data.len())];
    let mut packet = format!(
        "*DEV#{kind}#{serial}#{total}#{number}#{}#{}#",
        body.len(),
        crc32fast::hash(body)
    )
    .into_bytes();
    packet.extend(body);
    packet
}

fn loopback(packets: usize) -> (u16, JoinHandle<()>) {
    tcp_peer(move |link| {
        let frames: Vec<_> = (1..=packets)
            .flat_map(|number| file_packet("filect", 7, number, WIFI_WIDTH, source()))
            .collect();
        link.write_all(&frames[..40]).unwrap();
        link.write_all(&frames[40..]).unwrap();
        if packets == source().len().div_ceil(WIFI_WIDTH) {
            expect_command(link, b"*APP#wifi#0#");
        }
    })
}

fn tcp_peer(exchange: impl FnOnce(&mut TcpStream) + Send + 'static) -> (u16, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    listener.set_nonblocking(true).unwrap();
    let task = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut link = loop {
            match listener.accept() {
                Ok((socket, _)) => break socket,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(Instant::now() < deadline, "SDK did not connect to TCP");
                    thread::park_timeout(Duration::from_millis(10));
                }
                Err(error) => panic!("{error}"),
            }
        };
        link.set_nonblocking(false).unwrap();
        link.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        link.write_all(b"*DEV#file").unwrap();
        link.write_all(b"cmd#1#").unwrap();
        expect_command(&mut link, b"*APP#filect#0#7#1#0#0#");
        exchange(&mut link);
    });
    (port, task)
}

fn expect_command(link: &mut TcpStream, expected: &[u8]) {
    let mut bytes = vec![0; expected.len()];
    link.read_exact(&mut bytes).unwrap();
    assert_eq!(bytes, expected);
}

fn files_with_extension(root: &Path, extension: &str) -> Vec<std::path::PathBuf> {
    let mut found = Vec::new();
    for entry in fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(files_with_extension(&path, extension));
        } else if path.extension().is_some_and(|part| part == extension) {
            found.push(path);
        }
    }
    found
}

#[test]
fn inventory_reads_fragmented_replies_and_fresh_metadata() {
    let root = TempDir::new().unwrap();
    let radio = Arc::new(Radio::default());
    let session = session(&root, "alice", TEST_ADDRESS, radio.clone());
    let inventory = session.inventory().unwrap();
    assert_eq!((inventory.free_kb, inventory.total_kb), (512, 1024));
    assert_eq!(inventory.files, [recording()]);
    assert_eq!(
        note_request_id("02-00-00-00-00-01".into(), recording()).unwrap(),
        "note-storage-020000000001-1792000000-1792000001-take.raw-400-2505672666",
    );

    radio.state.lock().unwrap().file.as_mut().unwrap().end += 1;
    assert_eq!(
        session.download(recording(), false).unwrap_err(),
        E::Changed
    );
    assert!(radio.commands("*APP#opusfile#").is_empty());
}

#[test]
fn ble_retries_crc_and_ignores_duplicates_without_duplicating_bytes() {
    let root = TempDir::new().unwrap();
    let radio = Arc::new(Radio::default());
    {
        let mut state = radio.state.lock().unwrap();
        state.damage_once = true;
        state.duplicate_once = true;
    }
    let session = session(&root, "alice", TEST_ADDRESS, radio.clone());
    let copy = session.download(recording(), false).unwrap();
    assert!(copy.verified);
    assert_eq!(fs::read(&copy.raw_path).unwrap(), source());
    let ogg = fs::read(copy.ogg_path.unwrap()).unwrap();
    assert_eq!(note_audio::duration_ms(&ogg).unwrap(), 200);
    assert!(radio
        .commands("*APP#opusfile#1#")
        .contains(&"*APP#opusfile#1#7#1#0#0#".into()));
    assert!(radio.commands("*APP#delfile#").is_empty());
}

#[test]
fn ble_retry_discards_the_incomplete_frame_before_reassembly() {
    let root = TempDir::new().unwrap();
    let radio = Arc::new(Radio::default());
    radio.state.lock().unwrap().drop_body_once = Some(2);
    let session = session(&root, "alice", TEST_ADDRESS, radio.clone());
    let copy = session.download(recording(), false).unwrap();
    assert_eq!(fs::read(copy.raw_path).unwrap(), source());
    assert_eq!(
        radio.commands("*APP#opusfile#2#"),
        ["*APP#opusfile#2#7#2#0#0#"]
    );
}

fn cancel_ble_after_two_packets(root: &TempDir) -> Arc<Session> {
    let radio = Arc::new(Radio::default());
    radio.state.lock().unwrap().blocked_packet = Some(3);
    let original = session(root, "alice", TEST_ADDRESS, radio.clone());
    let worker = {
        let original = original.clone();
        thread::spawn(move || original.download(recording(), false))
    };
    radio.wait_for("*APP#opusfile#0#7#3#0#0#");
    let concurrent = session(root, "alice", TEST_ADDRESS, Arc::new(Radio::default()));
    assert_eq!(concurrent.inventory().unwrap_err(), E::Busy);
    original.cancel();
    assert_eq!(worker.join().unwrap().unwrap_err(), E::Cancelled);
    assert_eq!(original.snapshot().progress, 200);
    assert_eq!(radio.commands("*APP#filecmd#0#"), ["*APP#filecmd#0#"]);
    original
}

#[test]
fn ble_packet_survives_a_pause_longer_than_the_reply_timeout() {
    let root = tempfile::tempdir().unwrap();
    let radio = Arc::new(Radio::default());
    let session = session(&root, "owner", TEST_ADDRESS, radio.clone());
    let file = session.inventory().unwrap().files.remove(0);
    radio.state.lock().unwrap().stall_once = Some(Duration::from_secs(2));
    let result = session.download(file, false).unwrap();
    assert_eq!(fs::read(&result.raw_path).unwrap(), source());
    // Four packets and the closing command, without a repeated request.
    assert_eq!(radio.commands("*APP#opusfile#").len(), 5);
}

#[test]
fn ble_retry_survives_the_late_rest_of_an_abandoned_packet() {
    let root = tempfile::tempdir().unwrap();
    let radio = Arc::new(Radio::default());
    let session = session(&root, "owner", TEST_ADDRESS, radio.clone());
    let file = session.inventory().unwrap().files.remove(0);
    radio.state.lock().unwrap().stall_once = Some(Duration::from_millis(5_500));
    let result = session.download(file, false).unwrap();
    assert_eq!(fs::read(&result.raw_path).unwrap(), source());
    assert_eq!(radio.commands("*APP#opusfile#").len(), 6);
}

#[test]
fn cancellation_keeps_only_durable_bytes_and_resumes_after_reopening() {
    let root = TempDir::new().unwrap();
    let original = cancel_ble_after_two_packets(&root);
    assert!(files_with_extension(root.path(), "raw").is_empty());
    let partial = files_with_extension(root.path(), "partial").pop().unwrap();
    assert_eq!(fs::read(&partial).unwrap(), source()[..200]);

    let mut raw = fs::OpenOptions::new().append(true).open(&partial).unwrap();
    raw.write_all(b"uncommitted bytes").unwrap();
    drop(raw);
    original.disconnect();
    drop(original);

    let next_radio = Arc::new(Radio::default());
    let resumed = session(&root, "alice", TEST_ADDRESS, next_radio.clone());
    let copy = resumed.download(recording(), false).unwrap();
    assert_eq!(fs::read(copy.raw_path).unwrap(), source());
    assert_eq!(
        next_radio.commands("*APP#opusfile#")[..2],
        ["*APP#opusfile#0#7#1#0#0#", "*APP#opusfile#0#7#3#0#0#",]
    );
}

#[test]
fn recording_button_preempts_a_ble_import() {
    let root = TempDir::new().unwrap();
    let radio = Arc::new(Radio::default());
    radio.state.lock().unwrap().button_packet = Some(2);
    let session = session(&root, "alice", TEST_ADDRESS, radio.clone());
    assert_eq!(session.download(recording(), false).unwrap_err(), E::Busy);
    assert_eq!(session.snapshot().phase, "starting");
    assert_eq!(session.snapshot().progress, 100);
    assert_eq!(radio.commands("*APP#record#"), ["*APP#record#1#2#1#"]);
    assert!(files_with_extension(root.path(), "raw").is_empty());
}

#[test]
fn wifi_seeks_to_the_ble_checkpoint_even_if_the_peer_keeps_streaming() {
    let root = TempDir::new().unwrap();
    let original = cancel_ble_after_two_packets(&root);
    original.disconnect();

    let (port, tcp) = tcp_peer(|link| {
        let packet = |number| file_packet("filect", 7, number, 80, source());
        link.write_all(&packet(1)).unwrap();
        expect_command(link, b"*APP#filect#0#7#3#0#0#");
        for number in [2, 3, 3, 4, 5] {
            link.write_all(&packet(number)).unwrap();
        }
        expect_command(link, b"*APP#wifi#0#");
    });
    let resumed_radio = Arc::new(Radio::default());
    resumed_radio.state.lock().unwrap().wifi_port = Some(port);
    let resumed = session(&root, "alice", TEST_ADDRESS, resumed_radio.clone());
    let result = resumed.download(recording(), true);
    tcp.join().unwrap();
    let copy = result.unwrap();
    assert!(copy.verified);
    assert_eq!(fs::read(copy.raw_path).unwrap(), source());
    assert!(resumed_radio.commands("*APP#opusfile#").is_empty());
}

#[test]
fn wifi_drop_resumes_the_exact_tcp_offset_over_ble_with_fresh_number() {
    let (port, tcp) = loopback(1);
    let root = TempDir::new().unwrap();
    let radio = Arc::new(Radio::default());
    {
        let mut state = radio.state.lock().unwrap();
        state.wifi_port = Some(port);
        state.restore_failed = true;
    }
    let session = session(&root, "alice", TEST_ADDRESS, radio.clone());
    let copy = session.download(recording(), true).unwrap();
    tcp.join().unwrap();
    assert!(copy.verified);
    assert!(copy.restore_failed);
    assert!(session.snapshot().restore_failed);
    assert_eq!(fs::read(copy.raw_path).unwrap(), source());
    assert_eq!(
        radio.commands("*APP#opusfile#")[..2],
        ["*APP#opusfile#0#19#1#0#0#", "*APP#opusfile#0#19#2#0#0#",]
    );
}

#[test]
fn wifi_retries_crc_and_resumes_on_the_same_tcp_connection() {
    let (port, tcp) = tcp_peer(|link| {
        let mut damaged = file_packet("filect", 7, 1, WIFI_WIDTH, source());
        *damaged.last_mut().unwrap() ^= 1;
        link.write_all(&damaged).unwrap();
        expect_command(link, b"*APP#filect#1#7#1#0#0#");
        for number in 1..=3 {
            link.write_all(&file_packet("filect", 7, number, WIFI_WIDTH, source()))
                .unwrap();
        }
        expect_command(link, b"*APP#wifi#0#");
    });
    let root = TempDir::new().unwrap();
    let radio = Arc::new(Radio::default());
    radio.state.lock().unwrap().wifi_port = Some(port);
    let session = session(&root, "alice", TEST_ADDRESS, radio.clone());
    let copy = session.download(recording(), true).unwrap();
    tcp.join().unwrap();
    assert_eq!(fs::read(copy.raw_path).unwrap(), source());
    assert!(radio.commands("*APP#opusfile#").is_empty());
}

#[test]
fn cancelling_wifi_stops_tcp_and_restores_the_network() {
    let (port, tcp) = tcp_peer(|link| {
        link.write_all(&file_packet("filect", 7, 1, WIFI_WIDTH, source()))
            .unwrap();
        expect_command(link, b"*APP#filecmd#0#");
        expect_command(link, b"*APP#wifi#0#");
    });
    let root = TempDir::new().unwrap();
    let radio = Arc::new(Radio::default());
    radio.state.lock().unwrap().wifi_port = Some(port);
    let session = session(&root, "alice", TEST_ADDRESS, radio.clone());
    let worker = {
        let session = session.clone();
        thread::spawn(move || session.download(recording(), true))
    };
    loop {
        let event = session.next_event(4_000).unwrap().expect("import progress");
        if event.kind == "progress" && event.snapshot.progress == WIFI_WIDTH as u64 {
            break;
        }
    }
    session.cancel();
    assert_eq!(worker.join().unwrap().unwrap_err(), E::Cancelled);
    tcp.join().unwrap();
    assert!(radio.state.lock().unwrap().wifi_finished);
    assert!(radio.commands("*APP#opusfile#").is_empty());
    assert!(files_with_extension(root.path(), "raw").is_empty());
}

#[test]
fn wifi_prefix_survives_a_failed_ble_return_and_isolated_retry() {
    let (port, tcp) = loopback(2);
    let root = TempDir::new().unwrap();
    let radio = Arc::new(Radio::default());
    {
        let mut state = radio.state.lock().unwrap();
        state.wifi_port = Some(port);
        state.no_ble_after_wifi = true;
    }
    let original = session(&root, "alice", TEST_ADDRESS, radio.clone());
    assert_eq!(
        original.download(recording(), true).unwrap_err(),
        E::Disconnected
    );
    tcp.join().unwrap();
    assert_eq!(original.snapshot().progress, (2 * WIFI_WIDTH) as u64);

    let other = Arc::new(Radio::default());
    let different_owner = session(&root, "bob", TEST_ADDRESS, other.clone());
    different_owner.download(recording(), false).unwrap();
    assert_eq!(other.commands("*APP#opusfile#").len(), 5);
    let other = Arc::new(Radio::default());
    let different_device = session(&root, "alice", "02:00:00:00:00:02", other.clone());
    different_device.download(recording(), false).unwrap();
    assert_eq!(other.commands("*APP#opusfile#").len(), 5);

    radio.state.lock().unwrap().no_ble_after_wifi = false;
    original.reconnect().unwrap();
    let copy = original.download(recording(), false).unwrap();
    assert_eq!(fs::read(copy.raw_path).unwrap(), source());
    assert_eq!(
        radio.commands("*APP#opusfile#"),
        [
            "*APP#opusfile#0#19#1#0#0#",
            "*APP#opusfile#0#19#4#0#0#",
            "*APP#opusfile#0#19#0#0#0#",
        ]
    );
}

#[test]
fn unused_wifi_waits_for_the_recorder_to_return_to_ble() {
    let root = TempDir::new().unwrap();
    let radio = Arc::new(Radio::default());
    {
        let mut state = radio.state.lock().unwrap();
        state.wifi_port = Some(1);
        state.refuse_wifi = true;
        state.failed_connects = 12;
    }
    let clock = Arc::new(SkippingClock::default());
    let session = session_on(clock, &root, "alice", TEST_ADDRESS, radio.clone());
    let copy = session.download(recording(), true).unwrap();
    assert_eq!(radio.state.lock().unwrap().failed_connects, 0);
    assert_eq!(fs::read(copy.raw_path).unwrap(), source());
}

#[test]
fn unused_wifi_gives_up_when_the_recorder_stays_away() {
    let root = TempDir::new().unwrap();
    let radio = Arc::new(Radio::default());
    {
        let mut state = radio.state.lock().unwrap();
        state.wifi_port = Some(1);
        state.refuse_wifi = true;
        state.no_ble_after_wifi = true;
    }
    let clock = Arc::new(SkippingClock::default());
    let session = session_on(clock.clone(), &root, "alice", TEST_ADDRESS, radio);
    assert_eq!(
        session.download(recording(), true).unwrap_err(),
        E::Disconnected
    );
    assert!(*clock.0.lock().unwrap() < Duration::from_secs(120));
}

#[test]
fn complete_wifi_copy_is_available_when_recorders_ble_stays_down() {
    let (port, tcp) = loopback(3);
    let root = TempDir::new().unwrap();
    let radio = Arc::new(Radio::default());
    {
        let mut state = radio.state.lock().unwrap();
        state.wifi_port = Some(port);
        state.no_ble_after_wifi = true;
    }
    let session = session(&root, "alice", TEST_ADDRESS, radio.clone());
    let copy = session.download(recording(), true).unwrap();
    tcp.join().unwrap();
    assert!(!session.snapshot().connected);
    assert_eq!(fs::read(copy.raw_path).unwrap(), source());
    assert!(copy.verified);
    assert!(radio.commands("*APP#opusfile#").is_empty());
}

#[test]
fn whole_file_crc_failure_cannot_be_deleted_and_next_attempt_starts_fresh() {
    let root = TempDir::new().unwrap();
    let radio = Arc::new(Radio::default());
    radio.state.lock().unwrap().content[6] ^= 0xff;
    let session = session(&root, "alice", TEST_ADDRESS, radio.clone());
    assert_eq!(
        session.download(recording(), false).unwrap_err(),
        E::Corrupt
    );
    assert_eq!(
        session.delete_recording(recording(), true).unwrap_err(),
        E::Unverified
    );
    assert!(files_with_extension(root.path(), "raw").is_empty());
    assert_eq!(session.inventory().unwrap().files, [recording()]);

    radio.state.lock().unwrap().content = source().to_vec();
    let copy = session.download(recording(), false).unwrap();
    assert_eq!(fs::read(copy.raw_path).unwrap(), source());
}

#[test]
fn missing_checksum_saves_raw_without_authorizing_deletion() {
    let root = TempDir::new().unwrap();
    let radio = Arc::new(Radio::default());
    let mut file = recording();
    file.crc = None;
    file.name = "../unsafe.raw".into();
    radio.state.lock().unwrap().file = Some(file.clone());
    let session = session(&root, "alice", TEST_ADDRESS, radio.clone());
    let copy = session.download(file, false).unwrap();
    assert!(!copy.verified);
    assert!(copy.ogg_path.is_none());
    assert!(Path::new(&copy.raw_path).starts_with(root.path()));
    assert!(!copy.raw_path.contains("unsafe.raw"));
    assert_eq!(fs::read(copy.raw_path).unwrap(), source());

    let mut file = recording();
    file.crc = None;
    radio.state.lock().unwrap().file = Some(file.clone());
    assert_eq!(
        session.delete_recording(file, true).unwrap_err(),
        E::Unverified
    );
    assert!(radio.commands("*APP#delfile#").is_empty());
}

#[test]
fn deletion_checks_consent_owner_copy_integrity_and_post_delete_inventory() {
    let root = TempDir::new().unwrap();
    let radio = Arc::new(Radio::default());
    let alice = session(&root, "alice", TEST_ADDRESS, radio.clone());
    let copy = alice.download(recording(), false).unwrap();
    let bob_radio = Arc::new(Radio::default());
    let bob = session(&root, "bob", TEST_ADDRESS, bob_radio.clone());
    assert_eq!(
        alice.delete_recording(recording(), false).unwrap_err(),
        E::Permission
    );
    assert_eq!(
        bob.delete_recording(recording(), true).unwrap_err(),
        E::Unverified
    );
    assert!(bob_radio.commands("*APP#delfile#").is_empty());
    fs::write(&copy.raw_path, [0; 400]).unwrap();
    assert_eq!(
        alice.delete_recording(recording(), true).unwrap_err(),
        E::Unverified
    );
    fs::write(&copy.raw_path, source()).unwrap();
    assert!(radio.commands("*APP#delfile#").is_empty());

    radio.state.lock().unwrap().delete_ack_only = true;
    assert_eq!(
        alice.delete_recording(recording(), true).unwrap_err(),
        E::UnknownOutcome
    );
    assert_eq!(alice.inventory().unwrap().files, [recording()]);
    radio.state.lock().unwrap().delete_ack_only = false;
    radio.state.lock().unwrap().serial = 19;
    alice.delete_recording(recording(), true).unwrap();
    assert_eq!(
        radio.commands("*APP#delfile#"),
        ["*APP#delfile#7#take.raw#", "*APP#delfile#19#take.raw#",]
    );
    assert!(alice.inventory().unwrap().files.is_empty());
    assert_eq!(fs::read(copy.raw_path).unwrap(), source());
}

#[test]
fn format_reset_and_unbind_preserve_each_command_safety_rule() {
    for (command, run) in [
        (
            "*APP#unbound#1#",
            Session::unbind as fn(&Session, bool) -> Result<(), E>,
        ),
        ("*APP#default#", Session::factory_reset),
    ] {
        let root = TempDir::new().unwrap();
        let radio = Arc::new(Radio::default());
        let session = session(&root, "alice", TEST_ADDRESS, radio.clone());
        assert_eq!(run(&session, false).unwrap_err(), E::Permission);
        assert_eq!(run(&session, true).unwrap_err(), E::Busy);
        assert!(radio.commands(command).is_empty());
        assert_eq!(session.format_storage(false).unwrap_err(), E::Permission);
        assert!(radio.commands("*APP#format#").is_empty());
        session.format_storage(true).unwrap();
        assert!(session.inventory().unwrap().files.is_empty());
        run(&session, true).unwrap();
        assert_eq!(radio.commands(command), [command]);
        assert!(!session.snapshot().connected);
        assert_eq!(session.reconnect().unwrap_err(), E::Disconnected);
    }
}

#[test]
fn lost_destructive_write_reports_unknown_and_sends_no_automatic_retry() {
    for (command, run) in [
        (
            "*APP#format#",
            Session::format_storage as fn(&Session, bool) -> Result<(), E>,
        ),
        ("*APP#unbound#1#", Session::unbind),
        ("*APP#default#", Session::factory_reset),
    ] {
        let root = TempDir::new().unwrap();
        let radio = Arc::new(Radio::default());
        {
            let mut state = radio.state.lock().unwrap();
            state.file = None;
            state.drop_write = Some(command.into());
        }
        let session = session(&root, "alice", TEST_ADDRESS, radio.clone());
        assert_eq!(run(&session, true).unwrap_err(), E::UnknownOutcome);
        assert_eq!(radio.commands(command), [command]);
    }
}

#[test]
fn stale_stop_acknowledgements_do_not_end_the_current_recording() {
    let root = TempDir::new().unwrap();
    let radio = Arc::new(Radio::default());
    let note = session(&root, "owner", TEST_ADDRESS, radio.clone());
    let mut input = radio.state.lock().unwrap();
    input.notify(b"*DEV#devrec#1#1#0#*DEV#record#1#0#1084752896#1#0#2#next.raw#");
    input.notify(b"*DEV#stream#40#40#");
    input.notify(&source()[..40]);
    input.notify(b"*DEV#record#0#0#1084752896#1#0#1#previous.raw#");
    input.notify(b"*DEV#record#0#0#1084752896#1#0#");
    input.notify(b"*DEV#record#0#0#1084752896#1#0#2#next.raw#");
    input.notify(b"*DEV#record#0#0#1084752896#1#0#2#next.raw#");
    drop(input);
    for _ in 0..2 {
        note.poll(300).unwrap();
    }
    for _ in 0..3 {
        let live = note.poll(300).unwrap();
        assert_eq!(live.phase, "recording");
        assert_eq!(live.file.as_deref(), Some("next.raw"));
    }
    assert_eq!(note.poll(300).unwrap().phase, "idle");
    assert_eq!(note.poll(300).unwrap().phase, "idle");
    let mut stopped = 0;
    while let Some(event) = note.next_event(0).unwrap() {
        if event.kind == "stopped" {
            stopped += 1
        }
    }
    assert_eq!(stopped, 1);
}
