use note_emulator::{start_with, Options, Server, TEST_APP_KEY, TEST_AUTH_AES_KEY_HEX};
use note_sdk::{NoteError as E, ScanResult, Session, Transport};
use note_testing::{Bridge, BridgeError};
use serde_json::{json, Value};
use std::{
    fs,
    sync::Arc,
    time::{Duration, Instant},
};
use tempfile::TempDir;

struct Radio(Arc<Bridge>);

fn disconnected(_: BridgeError) -> E {
    E::Disconnected
}

impl Transport for Radio {
    fn scan(&self, ms: u32) -> Result<Vec<ScanResult>, E> {
        Ok(self
            .0
            .scan(ms)
            .map_err(disconnected)?
            .into_iter()
            .map(|s| ScanResult {
                name: s.name,
                handle: s.handle,
                manufacturer: s.manufacturer,
                rssi: s.rssi,
            })
            .collect())
    }
    fn connect(&self, handle: String) -> Result<u32, E> {
        self.0.connect(handle).map_err(disconnected)
    }
    fn write(&self, data: Vec<u8>) -> Result<(), E> {
        self.0.write(data).map_err(disconnected)
    }
    fn receive(&self, ms: u32) -> Result<Option<Vec<u8>>, E> {
        self.0.receive(ms).map_err(disconnected)
    }
    fn info(&self) -> Option<String> {
        self.0.info()
    }
    fn battery(&self) -> Option<u8> {
        self.0.battery()
    }
    fn disconnect(&self) {
        self.0.disconnect()
    }
    fn join_wifi(&self, ssid: String, password: String) -> Result<(), E> {
        assert_eq!(ssid, "Note-Emulator");
        self.0.join_wifi(ssid, password).map_err(disconnected)
    }
    fn leave_wifi(&self) -> Result<(), E> {
        self.0.leave_wifi().map_err(disconnected)
    }
}

fn session(server: &Server, root: &TempDir, owner: &str) -> Arc<Session> {
    let bridge = Bridge::new(server.url(), server.token()).unwrap();
    Session::new(
        Arc::new(Radio(bridge)),
        owner.into(),
        root.path().to_str().unwrap().into(),
        TEST_APP_KEY.into(),
        TEST_AUTH_AES_KEY_HEX.into(),
    )
    .unwrap()
}

fn connect(s: &Session) {
    let d = s.scan(120).unwrap().pop().unwrap();
    assert!(s.connect(d, false).unwrap().connected);
}

fn until(s: &Session, phase: &str) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while s.snapshot().phase != phase {
        assert!(
            Instant::now() < deadline,
            "expected {phase}, received {:?}",
            s.snapshot()
        );
        s.poll(100).unwrap();
    }
}

fn status(server: &Server) -> Value {
    serde_json::from_str(&server.status()).unwrap()
}

#[test]
fn session_lifetime_subscription_and_button_echo() {
    let server = start_with(Options {
        battery: 0,
        bound: false,
        mtu: 100,
        ..Options::default()
    })
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let s = session(&server, &dir, "reader");
    let d = s.scan(100).unwrap().pop().unwrap();
    assert!(!d.bound);
    assert_eq!(s.connect(d.clone(), false).unwrap().battery, Some(0));
    assert_eq!(status(&server)["bound"], false);
    s.disconnect();
    s.connect(d, true).unwrap();
    assert_eq!(status(&server)["bound"], true);
    assert_eq!(s.start(3).unwrap_err(), E::InvalidInput);
    for quality in 0..3 {
        let recording = s.start(quality).unwrap();
        assert_eq!(recording.quality, quality);
        assert!(recording.packets > 0);
        assert_eq!(s.pause().unwrap().phase, "paused");
        assert_eq!(status(&server)["recording"]["paused"], true);
        assert_eq!(s.resume().unwrap().phase, "recording");
        s.stop().unwrap();
    }
    let mut seq = 0;
    let mut packets = Vec::new();
    while let Some(event) = s.next_event(0).unwrap() {
        assert!(event.sequence > seq);
        seq = event.sequence;
        packets.extend(event.audio);
    }
    assert!(packets.len() >= 12);
    assert!(packets.iter().all(|packet| packet.len() == 40));
    s.unsubscribe();
    server
        .control(json!({"press":"start"}).to_string())
        .unwrap();
    until(&s, "recording");
    assert_eq!(status(&server)["recording"]["paused"], false);
    assert!(s.next_event(1).unwrap().is_none());
    s.subscribe();
    server.control(json!({"press":"stop"}).to_string()).unwrap();
    until(&s, "idle");
    assert!(s.next_event(10).unwrap().unwrap().sequence > seq);
    drop(s);
    assert_eq!(status(&server)["link"], "none");
}

#[test]
fn interrupted_take_survives_restart_and_offline_stop() {
    let server = note_emulator::start().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let s = session(&server, &dir, "a");
    connect(&s);
    let take = s.start(2).unwrap();
    assert!(take.file.is_some());
    server
        .control(json!({"dropLink":true}).to_string())
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while s.poll(100).is_ok() {
        assert!(Instant::now() < deadline);
    }
    assert_eq!(s.snapshot().phase, "interrupted");
    assert!(status(&server)["recording"].is_object());
    drop(s);
    let s = session(&server, &dir, "a");
    connect(&s);
    assert_eq!(s.snapshot().file, take.file);
    assert_eq!(s.snapshot().phase, "recording");
    s.disconnect();
    assert_eq!(s.stop().unwrap_err(), E::Disconnected);
    drop(s);
    let s = session(&server, &dir, "a");
    connect(&s);
    assert_eq!(s.snapshot().phase, "idle");
    assert!(status(&server)["recording"].is_null());
    assert_eq!(s.inventory().unwrap().files.len(), 1);
}

#[test]
fn wifi_cutover_recovers_by_durable_byte_count_and_guarded_delete() {
    let bytes = include_bytes!("../../note-emulator/fixtures/tone.opuspackets").repeat(9);
    let server = start_with(Options {
        recordings: vec![note_emulator::Recording {
            name: "file.raw".into(),
            bytes: bytes.clone(),
            start: 1700000000,
            end: 1700000009,
        }],
        ble_packet_bytes: 604,
        wifi_packet_bytes: 2697,
        mtu: 100,
        ..Options::default()
    })
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let s = session(&server, &dir, "owner-a");
    connect(&s);
    let file = s.inventory().unwrap().files.remove(0);
    assert_eq!(s.delete_recording(file.clone(), true), Err(E::Unverified));
    server
        .control(
            json!({"faults":{"disconnectWifiAfterPackets":2,"damagedFilePackets":1}}).to_string(),
        )
        .unwrap();
    let result = s.download(file.clone(), true).unwrap();
    assert_eq!(fs::read(&result.raw_path).unwrap(), bytes);
    assert!(result.verified);
    assert!(fs::read(result.ogg_path.unwrap())
        .unwrap()
        .starts_with(b"OggS"));
    let log = server.events(0);
    assert!(
        log.contains("\"wifi\"") && log.contains("opusfile"),
        "{log}"
    );
    assert_eq!(s.inventory().unwrap().files.len(), 1);
    s.disconnect();
    let other = session(&server, &dir, "owner-b");
    connect(&other);
    assert_eq!(
        other.delete_recording(file.clone(), true),
        Err(E::Unverified)
    );
    other.disconnect();
    s.reconnect().unwrap();
    assert_eq!(s.delete_recording(file.clone(), false), Err(E::Permission));
    s.delete_recording(file, true).unwrap();
    assert!(s.inventory().unwrap().files.is_empty());
    assert_eq!(fs::read(&result.raw_path).unwrap(), bytes);
}

#[test]
fn no_audio_does_not_confirm_a_start() {
    let server = note_emulator::start().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let s = session(&server, &dir, "owner");
    connect(&s);
    server
        .control(json!({"faults":{"muteStream":true}}).to_string())
        .unwrap();
    assert_eq!(s.start(0).unwrap_err(), E::NoAudio);
    assert_ne!(s.snapshot().phase, "recording");
    s.stop().unwrap();
}

#[test]
fn rejected_key_cannot_bind_or_trigger_mutations() {
    let server = start_with(Options {
        bound: false,
        ..Options::default()
    })
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let bridge = Bridge::new(server.url(), server.token()).unwrap();
    let s = Session::new(
        Arc::new(Radio(bridge)),
        "owner".into(),
        dir.path().to_string_lossy().into(),
        "invalid-test-key".into(),
        TEST_AUTH_AES_KEY_HEX.into(),
    )
    .unwrap();
    let d = s.scan(100).unwrap().pop().unwrap();
    assert_eq!(s.connect(d, true).unwrap_err(), E::RejectedKey);
    assert_eq!(status(&server)["bound"], false);
    assert_eq!(s.format_storage(true), Err(E::Disconnected));
}

#[test]
fn another_owner_cannot_adopt_live_audio_or_stop_the_take() {
    let server = note_emulator::start().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let first = session(&server, &dir, "first");
    connect(&first);
    first.start(2).unwrap();
    first.disconnect();
    let second = session(&server, &dir, "second");
    connect(&second);
    for _ in 0..5 {
        let _ = second.poll(100);
    }
    assert_eq!(second.snapshot().packets, 0);
    assert!(second.snapshot().file.is_none());
    while let Some(event) = second.next_event(0).unwrap() {
        assert!(event.audio.is_empty());
        assert!(event.snapshot.file.is_none());
    }
    assert_eq!(second.stop().unwrap_err(), E::Permission);
    assert!(status(&server)["recording"].is_object());
    second.disconnect();
    first.reconnect().unwrap();
    first.stop().unwrap();
}

#[test]
fn offline_stop_already_stored_is_resolved_without_stopping_a_new_take() {
    let server = note_emulator::start().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let first = session(&server, &dir, "first");
    connect(&first);
    let file = first.start(1).unwrap().file.unwrap();
    first.disconnect();
    assert_eq!(first.stop().unwrap_err(), E::Disconnected);
    server
        .control(json!({"clock":"manual"}).to_string())
        .unwrap();
    server.control(json!({"press":"stop"}).to_string()).unwrap();
    server
        .control(json!({"advanceMs":1100}).to_string())
        .unwrap();
    assert!(status(&server)["recording"].is_null());
    let state = first.reconnect().unwrap();
    assert_eq!(state.phase, "idle");
    assert_eq!(first.inventory().unwrap().files[0].name, file);
}

#[test]
fn local_demo_has_no_host_setup_or_shared_state() {
    let mock = Bridge::new("mock://local".into(), String::new()).unwrap();
    let other = Bridge::new("mock://local".into(), String::new()).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let session = Session::new(
        Arc::new(Radio(mock.clone())),
        "demo".into(),
        dir.path().to_string_lossy().into(),
        TEST_APP_KEY.into(),
        TEST_AUTH_AES_KEY_HEX.into(),
    )
    .unwrap();
    connect(&session);
    session.start(0).unwrap();
    assert!(serde_json::from_str::<Value>(&other.status()).unwrap()["recording"].is_null());
    session.stop().unwrap();
    let file = session.inventory().unwrap().files.remove(0);
    assert!(session.download(file, true).unwrap().verified);
}

#[test]
fn offline_stop_matches_paused_take_and_never_a_replacement() {
    let server = note_emulator::start().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let s = session(&server, &dir, "owner");
    connect(&s);
    s.start(2).unwrap();
    s.pause().unwrap();
    s.disconnect();
    assert_eq!(s.stop().unwrap_err(), E::Disconnected);
    assert_eq!(s.reconnect().unwrap().phase, "idle");
    assert!(status(&server)["recording"].is_null());
    s.start(1).unwrap();
    s.disconnect();
    assert_eq!(s.stop().unwrap_err(), E::Disconnected);
    for action in ["stop", "start"] {
        server.control(json!({"press":action}).to_string()).unwrap();
    }
    let events: Vec<Value> = serde_json::from_str(&server.events(0)).unwrap();
    let before_reconnect = events.last().unwrap()["seq"].as_u64().unwrap();
    let new_state = s.reconnect().unwrap();
    assert!(new_state.connected);
    assert_eq!(new_state.packets, 0);
    assert!(new_state.file.is_none());
    assert_eq!(s.stop().unwrap_err(), E::Permission);
    assert_eq!(s.inventory().unwrap_err(), E::Busy);
    let events: Vec<Value> = serde_json::from_str(&server.events(before_reconnect)).unwrap();
    assert!(events.iter().any(|event| event["kind"] == "authenticated"));
    assert!(!events.iter().any(|event| {
        event["command"]
            .as_str()
            .is_some_and(|cmd| cmd == "getlist" || cmd.starts_with("record#0#"))
    }));
    assert!(status(&server)["recording"].is_object());
    s.disconnect();
    server.control(json!({"press":"stop"}).to_string()).unwrap();
    drop(s);
    let restored = session(&server, &dir, "owner");
    connect(&restored);
    assert_eq!(restored.snapshot().phase, "idle");
    assert!(server.events(before_reconnect).contains("\"getlist\""));
}

#[test]
fn retries_ignored_start_and_emits_one_terminal_event_per_button_stop() {
    let server = note_emulator::start().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let s = session(&server, &dir, "owner");
    connect(&s);
    server
        .control(json!({"faults":{"ignoredRecordCommands":1}}).to_string())
        .unwrap();
    assert_eq!(s.start(1).unwrap().phase, "recording");
    server.control(json!({"press":"stop"}).to_string()).unwrap();
    until(&s, "idle");
    s.poll(120).unwrap();
    let mut stopped = 0;
    while let Some(e) = s.next_event(0).unwrap() {
        if e.kind == "stopped" {
            stopped += 1
        }
    }
    assert_eq!(stopped, 1);
}
