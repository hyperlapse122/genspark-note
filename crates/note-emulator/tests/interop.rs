use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpStream,
    time::Duration,
};

use base64::{engine::general_purpose::STANDARD, Engine};
use note_emulator::{start, start_with, Options, Recording, Server, ADDRESS};
use serde_json::{json, Value};
use tungstenite::{client, Message, WebSocket};

const COMMAND: &str = "06068d1c-6b97-11ef-b864-0241ac120002";
const NOTIFY: &str = "06068d2c-6b97-11ef-b864-0242ac120002";
const INFO: &str = "06068d3c-6b97-11ef-b864-0243ac120002";
const TONE: &[u8] = include_bytes!("../fixtures/tone.opuspackets");

fn json_value(text: String) -> Value {
    serde_json::from_str(&text).unwrap()
}

fn control(note: &Server, command: Value) -> Value {
    json_value(note.control(command.to_string()).unwrap())
}

fn manual() -> Options {
    Options {
        virtual_time: true,
        ..Options::default()
    }
}

fn open_socket(address: &str) -> TcpStream {
    let socket = TcpStream::connect(address).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    socket
        .set_write_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    socket
}

fn host(note: &Server) -> String {
    note.url()
        .trim_start_matches("ws://")
        .trim_end_matches('/')
        .into()
}

fn http(note: &Server, method: &str, path: &str, token: Option<&str>, body: &str) -> (u16, Value) {
    let host = host(note);
    let mut socket = open_socket(&host);
    let auth = token.map_or(String::new(), |token| {
        format!("Authorization: Bearer {token}\r\n")
    });
    write!(
        socket, "{method} {path} HTTP/1.1\r\nHost: {host}\r\n{auth}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()
    ).unwrap();
    let mut answer = String::new();
    socket.read_to_string(&mut answer).unwrap();
    let (headers, json) = answer.split_once("\r\n\r\n").unwrap();
    (
        headers.split_whitespace().nth(1).unwrap().parse().unwrap(),
        serde_json::from_str(json).unwrap(),
    )
}

struct Gatt {
    socket: WebSocket<TcpStream>,
    id: u64,
}

impl Gatt {
    fn open(note: &Server) -> Self {
        let socket = open_socket(&host(note));
        let (socket, _) = client(format!("{}?token={}", note.url(), note.token()), socket).unwrap();
        Self { socket, id: 0 }
    }

    fn request(&mut self, mut request: Value) -> u64 {
        self.id += 1;
        request["id"] = self.id.into();
        self.socket
            .send(Message::Text(request.to_string().into()))
            .unwrap();
        self.id
    }

    fn next(&mut self) -> Value {
        let message = self.socket.read().unwrap();
        serde_json::from_str(message.to_text().unwrap()).unwrap()
    }

    fn call(&mut self, request: Value) -> Value {
        let id = self.request(request);
        let reply = self.next();
        assert_eq!(reply["id"], id, "reply was {reply}");
        reply
    }

    fn connect(&mut self) -> u64 {
        let connected = self.call(json!({"op":"connect","handle": ADDRESS}));
        let connection = connected["connection"].as_u64().unwrap();
        assert!(connected["maxWrite"].as_u64().is_some());
        assert_eq!(
            self.call(json!({"op":"subscribe","connection":connection,"characteristic":NOTIFY}))
                ["error"],
            Value::Null
        );
        connection
    }

    fn write(&mut self, connection: u64, command: impl AsRef<[u8]>) {
        let answer = self.call(json!({"op":"write","connection":connection,"characteristic":COMMAND,"data":STANDARD.encode(command)}));
        assert_eq!(answer["error"], Value::Null);
    }

    fn notify(&mut self, connection: u64) -> Vec<u8> {
        let push = self.next();
        assert_eq!(push["event"], "notification");
        assert_eq!(push["connection"], connection);
        assert_eq!(push["characteristic"], NOTIFY);
        STANDARD.decode(push["data"].as_str().unwrap()).unwrap()
    }

    fn authenticate(&mut self, connection: u64) {
        self.write(connection, auth_frame());
        assert_eq!(self.notify(connection), b"*DEV#appkey#0#");
    }
}

fn auth_frame() -> Vec<u8> {
    // AES-128-CBC fixture calculated from the old public keys and an all-01 IV with OpenSSL.
    let block =
        hex::decode("01010101010101010101010101010101bfcd1df6fb6ba823865730815f3c8d21").unwrap();
    let mut frame = b"*APP#appkey#".to_vec();
    frame.extend(block);
    frame.push(b'#');
    frame
}

#[test]
fn http_control_and_session_lifetime() {
    fn send_sync<T: Send + Sync>() {}
    send_sync::<Server>();

    let note = start().unwrap();
    let other = start().unwrap();
    assert_ne!(note.url(), other.url());
    assert_ne!(note.token(), other.token());
    let token = note.token();
    assert_eq!(http(&note, "GET", "//", None, "").0, 401);
    assert_eq!(http(&note, "GET", "/status", Some("wrong"), "").0, 401);
    for bad in [
        "null",
        "{",
        r#"{"press":"constructor"}"#,
        r#"{"battery":101}"#,
        r#"{"audio":"AA=="}"#,
    ] {
        assert_eq!(
            http(&note, "POST", "/control", Some(&token), bad).0,
            400,
            "{bad}"
        );
    }
    assert_eq!(
        http(&note, "POST", "/control", Some(&token), &"x".repeat(65537)).0,
        400
    );
    assert_eq!(
        http(&note, "GET", "/events?since=NaN", Some(&token), "").0,
        400
    );
    assert_eq!(http(&note, "GET", "/missing", Some(&token), "").0, 404);
    assert_eq!(
        http(&note, "POST", "/control", Some(&token), r#"{"battery":0}"#).1["battery"],
        0,
    );
    assert_eq!(
        http(&note, "GET", &format!("/status?token={token}"), None, "").1["battery"],
        0
    );
    assert_eq!(json_value(other.status())["battery"], 87);

    let addr = host(&note);
    let rejected = client(format!("{}?token=wrong", note.url()), open_socket(&addr));
    assert!(
        matches!(rejected, Err(tungstenite::HandshakeError::Failure(tungstenite::Error::Http(response))) if response.status() == 401)
    );

    let _incomplete_http = open_socket(&addr);
    let mut gatt = Gatt::open(&note);
    let connection = gatt.connect();
    gatt.authenticate(connection);
    gatt.write(connection, "*APP#wifi#1#");
    let wifi = gatt.notify(connection);
    let port = std::str::from_utf8(&wifi)
        .unwrap()
        .split('#')
        .nth(4)
        .unwrap();
    let ap = format!("127.0.0.1:{port}");
    let _active_tcp = open_socket(&ap);
    note.stop();
    note.stop();
    assert!(TcpStream::connect(addr).is_err());
    assert!(TcpStream::connect(ap).is_err());
    assert!(note.control(r#"{"battery":50}"#.into()).is_err());
    let other_host = host(&other);
    drop(other);
    assert!(TcpStream::connect(other_host).is_err());
}

#[test]
fn gatt_button_echo_preserves_the_take_across_reconnection() {
    let note = start_with(manual()).unwrap();
    let token = note.token();
    let mut gatt = Gatt::open(&note);
    let scan = gatt.request(json!({"op": "scan"}));
    let advertisement = gatt.next();
    assert_eq!(advertisement["name"], "SecondBrain Note");
    assert_eq!(advertisement["handle"], ADDRESS);
    assert_eq!(advertisement["rssi"], -60);
    assert_eq!(
        hex::encode(
            STANDARD
                .decode(advertisement["data"].as_str().unwrap())
                .unwrap()
        ),
        "3630320200000000014753504b485740d24600001841314e56"
    );
    assert_eq!(gatt.next()["id"], scan);
    let stop_scan = gatt.request(json!({"op": "stopScan"}));
    loop {
        let next = gatt.next();
        if next["id"] == stop_scan {
            break;
        }
        assert_eq!(next["event"], "advertisement");
    }

    let connection = gatt.connect();
    let mut other = Gatt::open(&note);
    assert!(other.call(json!({"op": "connect", "handle": ADDRESS}))["error"].is_string());
    assert!(
        other.call(json!({"op": "read", "connection": connection, "characteristic": INFO}))
            ["error"]
            .is_string()
    );
    let info = gatt.call(json!({"op":"read","connection":connection,"characteristic":INFO}));
    assert_eq!(
        STANDARD.decode(info["data"].as_str().unwrap()).unwrap(),
        b"0,020000000001,020000000001,020000000001,EMULATOR,EMU-0001,020000000001"
    );
    assert!(gatt.call(json!({"op":"bogus"}))["error"].is_string());

    let mut wrong_key = auth_frame();
    wrong_key[30] ^= 1;
    gatt.write(connection, wrong_key);
    assert_eq!(gatt.notify(connection), b"*DEV#appkey#1#");
    assert_eq!(json_value(note.status())["link"], "unapproved");
    gatt.authenticate(connection);

    let start = http(
        &note,
        "POST",
        "/control",
        Some(&token),
        r#"{"press":"start"}"#,
    );
    assert_eq!(start.0, 200);
    assert!(start.1["recording"].is_null());
    assert_eq!(gatt.notify(connection), b"*DEV#devrec#1#0#0#");
    control(&note, json!({"advanceMs":999}));
    assert!(json_value(note.status())["recording"].is_null());

    control(&note, json!({"faults":{"ignoredRecordCommands":1}}));
    gatt.write(connection, "*APP#record#1#2#1#");
    assert!(json_value(note.status())["recording"].is_null());
    gatt.write(connection, "*APP#record#1#2#1#");
    assert_eq!(
        gatt.notify(connection),
        b"*DEV#record#1#0#1084752896#1#0#1#REC00001.raw#"
    );
    control(&note, json!({"advanceMs":40}));
    let stream = gatt.notify(connection);
    assert_eq!(
        stream.strip_prefix(b"*DEV#stream#80#40#").unwrap(),
        &TONE[..80]
    );

    control(&note, json!({"dropLink":true}));
    assert_eq!(
        gatt.next(),
        json!({"event":"disconnected","connection":connection,"reason":"timeout"})
    );
    control(&note, json!({"advanceMs":40}));
    let reconnected = gatt.connect();
    assert_ne!(reconnected, connection);
    gatt.authenticate(reconnected);
    assert_eq!(
        gatt.notify(reconnected),
        b"*DEV#record#1#0#1084752896#0#80#1#REC00001.raw#"
    );

    for (press, code) in [("pause", 2), ("resume", 3), ("stop", 0)] {
        control(&note, json!({"press":press}));
        assert_eq!(
            gatt.notify(reconnected),
            format!("*DEV#devrec#{code}#0#0#").as_bytes()
        );
        gatt.write(reconnected, format!("*APP#record#{code}#2#1#"));
        let response = gatt.notify(reconnected);
        assert!(response.starts_with(format!("*DEV#record#{code}#0#1084752896#1#0#").as_bytes()));
    }
    assert_eq!(note.recording("REC00001.raw").unwrap(), TONE[..160]);
    let events = http(&note, "GET", "/events?since=1", Some(&token), "").1;
    assert_eq!(events[0]["seq"], 2);
    assert!(events
        .as_array()
        .unwrap()
        .iter()
        .any(|event| event["kind"] == "button" && event["action"] == "stop"));
}

#[test]
fn virtual_clock_controls_approval_fallback_and_storage() {
    let note = start_with(Options {
        capacity_kb: 1,
        ..manual()
    })
    .unwrap();
    let mut gatt = Gatt::open(&note);
    let connection = gatt.connect();
    control(&note, json!({"advanceMs":19_999}));
    assert_eq!(json_value(note.status())["link"], "unapproved");
    control(&note, json!({"advanceMs":1}));
    assert_eq!(
        gatt.next(),
        json!({"event":"disconnected","connection":connection,"reason":"peer"})
    );

    let connection = gatt.connect();
    gatt.authenticate(connection);
    control(&note, json!({"press":"start"}));
    assert_eq!(gatt.notify(connection), b"*DEV#devrec#1#0#0#");
    control(&note, json!({"advanceMs":999}));
    assert!(json_value(note.status())["recording"].is_null());
    control(&note, json!({"advanceMs":1}));
    assert_eq!(json_value(note.status())["recording"]["durationMs"], 0);
    control(&note, json!({"dropLink":true}));
    control(&note, json!({"advanceMs":5000}));
    assert!(json_value(note.status())["recording"].is_null());
    assert_eq!(note.recording("REC00001.raw").unwrap(), TONE[..960]);
    assert!(note.control(r#"{"press":"start"}"#.into()).is_err());
}

fn binary_frame(bytes: &[u8], marks: usize) -> (Vec<&str>, &[u8]) {
    let end = bytes
        .iter()
        .enumerate()
        .filter(|(_, byte)| **byte == b'#')
        .nth(marks - 1)
        .unwrap()
        .0;
    (
        std::str::from_utf8(&bytes[..end])
            .unwrap()
            .split('#')
            .collect(),
        &bytes[end + 1..],
    )
}

fn ble_packet(gatt: &mut Gatt, connection: u64, header_marks: usize, body_field: usize) -> Vec<u8> {
    let mut bytes = gatt.notify(connection);
    let (fields, body) = binary_frame(&bytes, header_marks);
    let size: usize = fields[body_field].parse().unwrap();
    let total = bytes.len() - body.len() + size;
    while bytes.len() < total {
        bytes.extend(gatt.notify(connection));
    }
    assert_eq!(bytes.len(), total);
    bytes
}

fn tcp_packet(reader: &mut impl BufRead) -> Vec<u8> {
    let mut packet = Vec::new();
    for _ in 0..7 {
        assert_ne!(reader.read_until(b'#', &mut packet).unwrap(), 0);
    }
    let (head, _) = binary_frame(&packet, 7);
    let size: usize = head[5].parse().unwrap();
    let offset = packet.len();
    packet.resize(offset + size, 0);
    reader.read_exact(&mut packet[offset..]).unwrap();
    packet
}

fn wifi_endpoint(gatt: &mut Gatt, connection: u64) -> String {
    gatt.write(connection, "*APP#wifi#1#");
    let reply = gatt.notify(connection);
    let fields: Vec<_> = std::str::from_utf8(&reply).unwrap().split('#').collect();
    assert_eq!(fields[0..4], ["*DEV", "wifi", "1", "127.0.0.1"]);
    assert_eq!(fields[6..9], [fields[4], "Note-Emulator", "note-emulator"]);
    assert_eq!(gatt.next()["reason"], "timeout");
    format!("127.0.0.1:{}", fields[4])
}

fn open_tcp(ap: &str) -> BufReader<TcpStream> {
    let mut socket = BufReader::new(open_socket(ap));
    let mut greeting = [0; 15];
    socket.read_exact(&mut greeting).unwrap();
    assert_eq!(&greeting, b"*DEV#filecmd#1#");
    socket
}

#[test]
fn wifi_interruption_and_ble_resume_match_the_original_bytes() {
    let source = TONE.repeat(3);
    let note = start_with(Options {
        mtu: 100,
        wifi_packet_bytes: 1500,
        recordings: vec![Recording {
            name: "first.raw".into(),
            bytes: source.clone(),
            start: 10,
            end: 13,
        }],
        ..manual()
    })
    .unwrap();
    let mut gatt = Gatt::open(&note);
    let connection = gatt.connect();
    gatt.authenticate(connection);
    gatt.write(connection, "*APP#getlist#");
    assert_eq!(gatt.notify(connection), b"*DEV#getlist#0#");
    assert!(gatt.notify(connection).starts_with(b"*DEV#flist#"));
    gatt.write(connection, "*APP#listreq#0#1#");
    let list = ble_packet(&mut gatt, connection, 5, 3);
    let (head, data) = binary_frame(&list, 5);
    assert_eq!(head[4], crc32fast::hash(data).to_string());
    let list: Value = serde_json::from_slice(data).unwrap();
    assert_eq!(
        list[0],
        json!({
            "name":"first.raw", "sn":0, "size":source.len(), "crc":crc32fast::hash(&source).to_string(),
            "start_time":10,"end_time":13,"frame_size":80,
        })
    );

    control(&note, json!({"faults":{"disconnectWifiAfterPackets":1}}));
    let ap = wifi_endpoint(&mut gatt, connection);
    let mut malformed = open_tcp(&ap);
    malformed.get_mut().write_all(b"nonsense").unwrap();
    assert_eq!(malformed.read(&mut [0]).unwrap(), 0);

    let mut wifi = open_tcp(&ap);
    for part in [b"*APP#file".as_slice(), b"ct#0#0#1#0#0#"] {
        wifi.get_mut().write_all(part).unwrap();
    }
    let packet = tcp_packet(&mut wifi);
    let (head, body) = binary_frame(&packet, 7);
    assert_eq!(
        head,
        [
            "*DEV",
            "filect",
            "0",
            "4",
            "1",
            "1500",
            &crc32fast::hash(body).to_string()
        ]
    );
    let mut recovered = body.to_vec();
    assert_eq!(wifi.read(&mut [0]).unwrap(), 0);
    let mut wifi = open_tcp(&ap);
    wifi.get_mut()
        .write_all(b"*APP#filecmd#0#*APP#wifi#0#")
        .unwrap();
    assert_eq!(wifi.read(&mut [0]).unwrap(), 0);
    assert_eq!(json_value(note.status())["wifi"], false);

    let connection = gatt.connect();
    gatt.authenticate(connection);
    control(&note, json!({"faults":{"damagedFilePackets":1}}));
    gatt.write(connection, "*APP#opusfile#0#0#2#0#0#");
    let bad = ble_packet(&mut gatt, connection, 7, 5);
    let (fields, bytes) = binary_frame(&bad, 7);
    assert_ne!(crc32fast::hash(bytes).to_string(), fields[6]);
    for number in 2..=6 {
        gatt.write(connection, format!("*APP#opusfile#0#0#{number}#0#0#"));
        let packet = ble_packet(&mut gatt, connection, 7, 5);
        let (fields, bytes) = binary_frame(&packet, 7);
        assert_eq!(crc32fast::hash(bytes).to_string(), fields[6]);
        let saved_into_packet = recovered.len() - (number - 1) * 1024;
        recovered.extend(&bytes[saved_into_packet..]);
    }
    assert_eq!(recovered, source);
    gatt.write(connection, "*APP#delfile#0#first.raw#");
    assert_eq!(gatt.notify(connection), b"*DEV#delfile#0#0#first.raw#");
    assert!(json_value(note.status())["files"]
        .as_array()
        .unwrap()
        .is_empty());
}

#[test]
fn custom_microphone_audio_is_paused_and_repeated_byte_for_byte() {
    let note = start_with(manual()).unwrap();
    let custom = &TONE[40..120];
    control(&note, json!({"audio": STANDARD.encode(custom)}));
    control(&note, json!({"press":"start"}));
    control(&note, json!({"advanceMs":80}));
    control(&note, json!({"press":"pause"}));
    assert_eq!(
        control(&note, json!({"advanceMs":5000}))["recording"]["durationMs"],
        80
    );
    control(&note, json!({"press":"resume"}));
    control(&note, json!({"advanceMs":40}));
    control(&note, json!({"press":"stop"}));
    assert_eq!(note.recording("REC00001.raw").unwrap(), custom.repeat(3));
}
