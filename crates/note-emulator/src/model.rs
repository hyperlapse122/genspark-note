use std::{
    collections::{HashSet, VecDeque},
    sync::Arc,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use aes::cipher::{block_padding::NoPadding, BlockDecryptMut, KeyIvInit};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use subtle::ConstantTimeEq;

use crate::{bridge::Outbound, wifi::AccessPoint, Options};

pub const TEST_APP_KEY: &str = "0123456789abcdef";
pub const TEST_AUTH_AES_KEY_HEX: &str = "000102030405060708090a0b0c0d0e0f";

pub(crate) const COMMAND: &str = "06068d1c-6b97-11ef-b864-0241ac120002";
pub(crate) const NOTIFY: &str = "06068d2c-6b97-11ef-b864-0242ac120002";
pub(crate) const INFO: &str = "06068d3c-6b97-11ef-b864-0243ac120002";
pub(crate) const BATTERY: &str = "2a19";
const FRAME_MS: u64 = 20;
const FRAME_BYTES: usize = 40;
const BURST_FRAMES: usize = 2;
const FORMAT: u32 = 1084752896;
const MAX_EVENTS: usize = 1000;
const APPROVAL_MS: u64 = 20_000;
const ECHO_MS: u64 = 1000;
const VIRTUAL_EPOCH_MS: u64 = 1_700_000_000_000;
const TONE: &[u8] = include_bytes!("../fixtures/tone.opuspackets");

pub struct Keys {
    pub app_key: String,
    pub auth_key_hex: String,
}

impl Keys {
    pub fn public_test() -> Self {
        Self {
            app_key: TEST_APP_KEY.into(),
            auth_key_hex: TEST_AUTH_AES_KEY_HEX.into(),
        }
    }
}

struct Credentials {
    app: [u8; 16],
    aes: [u8; 16],
}

impl Credentials {
    fn new(keys: Keys) -> Result<Self, String> {
        let malformed = "The Note keys are missing or malformed.";
        let app: [u8; 16] = keys
            .app_key
            .into_bytes()
            .try_into()
            .map_err(|_| malformed)?;
        let mut aes = [0; 16];
        if !app.iter().all(|byte| (b' '..=b'~').contains(byte))
            || hex::decode_to_slice(keys.auth_key_hex, &mut aes).is_err()
        {
            return Err(malformed.into());
        }
        Ok(Self { app, aes })
    }

    fn approves(&self, payload: &[u8]) -> bool {
        let Ok(packet) = <&[u8; 32]>::try_from(payload) else {
            return false;
        };
        let mut ciphertext: [u8; 16] = packet[16..].try_into().unwrap();
        cbc::Decryptor::<aes::Aes128>::new_from_slices(&self.aes, &packet[..16])
            .unwrap()
            .decrypt_padded_mut::<NoPadding>(&mut ciphertext)
            .is_ok_and(|plain| plain.ct_eq(&self.app).into())
    }
}

/// A finished recording with timestamps in Unix seconds.
pub struct Recording {
    pub name: String,
    pub bytes: Vec<u8>,
    pub start: u64,
    pub end: u64,
}

struct File {
    name: String,
    bytes: Arc<[u8]>,
    start: u64,
    end: u64,
    crc: u32,
}

impl File {
    fn new(recording: Recording) -> Arc<Self> {
        let crc = crc32fast::hash(&recording.bytes);
        let Recording {
            name,
            bytes,
            start,
            end,
        } = recording;
        Arc::new(Self {
            name,
            bytes: bytes.into(),
            start,
            end,
            crc,
        })
    }

    fn summary(&self) -> Value {
        let Self {
            name,
            bytes,
            start,
            end,
            ..
        } = self;
        json!({"name": name, "size": bytes.len(), "start": start, "end": end, "crc": self.crc})
    }
}

struct Inventory {
    files: Vec<Arc<File>>,
    bytes: Vec<u8>,
}

struct Take {
    name: String,
    serial: u64,
    start: u64,
    bytes: Vec<u8>,
    running: Option<Running>,
}

#[derive(Clone, Copy)]
struct Running {
    since: u64,
    frames_before: usize,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Button {
    Stop,
    Start,
    Pause,
    Resume,
}

impl Button {
    fn parse(text: &str) -> Option<Self> {
        match text {
            "0" => Some(Self::Stop),
            "1" => Some(Self::Start),
            "2" => Some(Self::Pause),
            "3" => Some(Self::Resume),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Stop => "stop",
            Self::Start => "start",
            Self::Pause => "pause",
            Self::Resume => "resume",
        }
    }

    fn code(self) -> u8 {
        match self {
            Self::Stop => 0,
            Self::Start => 1,
            Self::Pause => 2,
            Self::Resume => 3,
        }
    }
}

struct Link {
    socket: u64,
    connection: u64,
    outbound: Outbound,
    approved: bool,
    approval_deadline: Option<u64>,
    subscribed: bool,
}

struct Clock {
    now: u64,
    real: Option<Instant>,
    rtc_offset: i64,
}

impl Clock {
    fn new(virtual_time: bool) -> Self {
        let (now, real) = if virtual_time {
            (VIRTUAL_EPOCH_MS, None)
        } else {
            (
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u64,
                Some(Instant::now()),
            )
        };
        Self {
            now,
            real,
            rtc_offset: 0,
        }
    }

    fn elapsed(&mut self) -> u64 {
        let Some(real) = self.real.as_mut() else {
            return 0;
        };
        let elapsed = real.elapsed().as_millis() as u64;
        *real += std::time::Duration::from_millis(elapsed);
        elapsed
    }

    fn note_seconds(&self) -> u64 {
        self.now.saturating_add_signed(self.rtc_offset) / 1000
    }

    fn set_rtc(&mut self, seconds: i64) -> Option<()> {
        self.rtc_offset = seconds.checked_mul(1000)?.checked_sub(self.now as i64)?;
        Some(())
    }
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Faults {
    ignored_record_commands: u32,
    damaged_file_packets: u32,
    ignored_file_requests: u32,
    duplicate_file_packets: u32,
    pub(crate) ignored_wifi_requests: u32,
    pub(crate) damaged_wifi_packets: u32,
    pub(crate) disconnect_wifi_after_packets: Option<usize>,
    pub(crate) stall_wifi_after_packets: Option<usize>,
    mute_stream: bool,
}

pub(crate) fn consume(count: &mut u32) -> bool {
    if *count == 0 {
        return false;
    }
    *count -= 1;
    true
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ClockMode {
    Manual,
    Realtime,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Control {
    Press(Button),
    Battery(u8),
    Bound(bool),
    DropLink(bool),
    #[serde(rename = "capacityKB")]
    CapacityKb(u32),
    Audio(String),
    Clock(ClockMode),
    AdvanceMs(u64),
    Faults(Faults),
}

pub(crate) struct Note {
    keys: Credentials,
    address: [u8; 6],
    pub(crate) handle: String,
    info: String,
    max_write: usize,
    capacity_kb: u32,
    audio: Vec<u8>,
    ble_bytes: usize,
    pub(crate) wifi_bytes: usize,
    wifi_drops_link: bool,
    pub(crate) faults: Faults,
    closed: bool,
    seq: u64,
    events: VecDeque<Value>,
    bound: bool,
    battery: u8,
    clock: Clock,
    files: Vec<Arc<File>>,
    inventory: Option<Inventory>,
    serial: u64,
    take: Option<Take>,
    link: Option<Link>,
    pressed: Option<(Button, u64)>,
    wifi: Option<AccessPoint>,
}

impl Note {
    pub(crate) fn new(options: Options) -> Result<Self, String> {
        let keys = Credentials::new(options.keys)?;
        let mut address = [0; 6];
        let pairs: Vec<_> = options.address.split(':').collect();
        if pairs.len() != address.len() {
            return Err("Invalid Note address.".into());
        }
        for (byte, pair) in address.iter_mut().zip(pairs) {
            hex::decode_to_slice(pair, std::slice::from_mut(byte))
                .map_err(|_| "Invalid Note address.")?;
        }
        let handle = options.address.to_ascii_uppercase();
        let address_text = hex::encode_upper(address);
        let label = &address_text[8..];
        let info = format!(
            "0,{address_text},{address_text},{address_text},EMULATOR,EMU-{label},{address_text}"
        );
        if !(100..=517).contains(&options.mtu) {
            return Err("The MTU must be 100 to 517.".into());
        }
        if options.battery > 100 {
            return Err("The battery level must be 0 to 100.".into());
        }
        if options.capacity_kb == 0
            || [options.ble_packet_bytes, options.wifi_packet_bytes]
                .iter()
                .any(|size| !(1..=1_048_576).contains(size))
        {
            return Err(
                "Capacity must be positive. Packet sizes must be 1 to 1048576 bytes.".into(),
            );
        }
        let audio = options.audio.unwrap_or_else(|| TONE.to_vec());
        validate_audio(&audio)?;
        let mut names = HashSet::new();
        for file in &options.recordings {
            if file.name.is_empty()
                || file.name.len() > 60
                || !file
                    .name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
                || !names.insert(&file.name)
            {
                return Err("Recordings need unique names of up to 60 letters, digits, dots, dashes or underscores.".into());
            }
            if file.bytes.is_empty() || file.start == 0 || file.end < file.start {
                return Err(format!(
                    "Recording {} needs audio and valid times.",
                    file.name
                ));
            }
        }
        Ok(Self {
            keys,
            address,
            handle,
            info,
            max_write: (options.mtu - 3).into(),
            capacity_kb: options.capacity_kb,
            audio,
            ble_bytes: options.ble_packet_bytes,
            wifi_bytes: options.wifi_packet_bytes,
            wifi_drops_link: options.wifi_drops_link,
            faults: Faults::default(),
            closed: false,
            seq: 0,
            events: VecDeque::new(),
            bound: options.bound,
            battery: options.battery,
            clock: Clock::new(options.virtual_time),
            files: options.recordings.into_iter().map(File::new).collect(),
            inventory: None,
            serial: 0,
            take: None,
            link: None,
            pressed: None,
            wifi: None,
        })
    }

    pub(crate) fn control(&mut self, command: Control) -> Result<Value, String> {
        if self.closed {
            return Err("The emulator is closed.".into());
        }
        self.tick();
        match command {
            Control::Press(action) => self.press(action)?,
            Control::Battery(value) if value <= 100 => self.battery = value,
            Control::Battery(_) => return Err("The battery level must be 0 to 100.".into()),
            Control::Bound(value) => self.bound = value,
            Control::DropLink(true) => self.drop_link("timeout"),
            Control::DropLink(false) => {
                return Err("Set dropLink to true to close the link.".into())
            }
            Control::CapacityKb(value) if value > 0 => self.capacity_kb = value,
            Control::CapacityKb(_) => return Err("Capacity must be positive.".into()),
            Control::Audio(value) => {
                let audio = STANDARD
                    .decode(value)
                    .map_err(|_| "Audio must be Base64.")?;
                validate_audio(&audio)?;
                self.audio = audio;
            }
            Control::Clock(mode) => {
                self.clock.real = match mode {
                    ClockMode::Manual => None,
                    ClockMode::Realtime => Some(Instant::now()),
                };
            }
            Control::AdvanceMs(ms) => {
                if ms > 3_600_000 {
                    return Err("Advance at most 3600000 milliseconds per command.".into());
                }
                self.clock.real = None;
                self.advance(ms);
            }
            Control::Faults(faults) => self.faults = faults,
        }
        Ok(self.status())
    }

    pub(crate) fn status(&self) -> Value {
        let recording = self.take.as_ref().map(|take| {
            json!({
                "file": take.name,
                "paused": take.running.is_none(),
                "durationMs": (take.bytes.len() / FRAME_BYTES) as u64 * FRAME_MS
            })
        });
        let link = match self.link.as_ref() {
            Some(link) if link.approved => "approved",
            Some(_) => "unapproved",
            None => "none",
        };
        json!({
            "address": self.handle,
            "bound": self.bound,
            "battery": self.battery,
            "link": link,
            "recording": recording,
            "wifi": self.wifi.is_some(),
            "files": self.files.iter().map(|file| file.summary()).collect::<Vec<_>>(),
            "capacityKB": self.capacity_kb,
            "freeKB": self.free_kb(),
            "clockMs": self.clock.now,
            "virtualTime": self.clock.real.is_none(),
            "faults": self.faults,
        })
    }

    pub(crate) fn events(&self, since: u64) -> Value {
        let skip = since.saturating_sub(self.seq - self.events.len() as u64);
        let offset = skip.min(self.events.len() as u64) as usize;
        Value::Array(self.events.iter().skip(offset).cloned().collect())
    }

    pub(crate) fn recording(&self, name: &str) -> Option<Vec<u8>> {
        self.files
            .iter()
            .find(|file| file.name == name)
            .map(|file| file.bytes.to_vec())
    }

    pub(crate) fn close(&mut self) {
        self.closed = true;
        self.pressed = None;
        self.take = None;
        self.drop_link("peer");
        self.stop_wifi();
    }

    pub(crate) fn advertisement(&self) -> Option<Value> {
        if self.closed || self.link.is_some() {
            return None;
        }
        let mut bytes = *b"602\x02\0\0\0\0\x01GSPKHW\0\xd2\x46\0\0\x18A1NV";
        bytes[3..9].copy_from_slice(&self.address);
        bytes[15] = if self.bound { 0x40 } else { 0 };
        Some(json!({
            "event": "advertisement", "name": "SecondBrain Note", "handle": self.handle,
            "rssi": -60, "data": STANDARD.encode(bytes),
        }))
    }

    pub(crate) fn connect(
        &mut self,
        socket: u64,
        connection: u64,
        outbound: Outbound,
    ) -> Result<usize, &'static str> {
        if self.closed {
            return Err("The emulator is closed.");
        }
        if self.link.is_some() {
            return Err("The Note already has a connection.");
        }
        self.link = Some(Link {
            socket,
            connection,
            outbound,
            approved: false,
            approval_deadline: Some(self.clock.now + APPROVAL_MS),
            subscribed: false,
        });
        self.emit(json!({"kind": "connected"}));
        Ok(self.max_write)
    }

    fn matches(&self, socket: u64, connection: u64) -> bool {
        self.link
            .as_ref()
            .is_some_and(|link| (link.socket, link.connection) == (socket, connection))
    }

    pub(crate) fn disconnect(&mut self, socket: u64, connection: Option<u64>) {
        if self.link.as_ref().is_some_and(|link| {
            link.socket == socket && connection.is_none_or(|id| link.connection == id)
        }) {
            self.drop_link("local");
        }
    }

    pub(crate) fn subscribe(&mut self, socket: u64, connection: u64) -> Result<(), &'static str> {
        if !self.matches(socket, connection) {
            return Err("The link to the Note is closed.");
        }
        self.link.as_mut().unwrap().subscribed = true;
        Ok(())
    }

    pub(crate) fn read(
        &self,
        socket: u64,
        connection: u64,
        characteristic: &str,
    ) -> Result<String, &'static str> {
        if !self.matches(socket, connection) {
            return Err("The link to the Note is closed.");
        }
        match characteristic {
            INFO => Ok(STANDARD.encode(self.info.as_bytes())),
            BATTERY => Ok(STANDARD.encode([self.battery])),
            _ => Err("That characteristic cannot be read."),
        }
    }

    pub(crate) fn check_write(
        &self,
        socket: u64,
        connection: u64,
        frame: &[u8],
    ) -> Result<(), &'static str> {
        if !self.matches(socket, connection) {
            return Err("The link to the Note is closed.");
        }
        if frame.len() > self.max_write {
            return Err("The write exceeds the MTU.");
        }
        Ok(())
    }

    fn drop_link(&mut self, reason: &str) {
        if let Some(link) = self.link.take() {
            link.outbound.push(
                json!({"event": "disconnected", "connection": link.connection, "reason": reason}),
            );
            self.emit(json!({"kind": "disconnected", "reason": reason}));
        }
    }

    fn emit(&mut self, mut event: Value) {
        self.seq += 1;
        event["seq"] = self.seq.into();
        event["at"] = self.clock.now.into();
        if self.events.len() == MAX_EVENTS {
            self.events.pop_front();
        }
        self.events.push_back(event);
    }

    fn send(&self, head: &str, body: &[u8]) {
        let Some(link) = self.link.as_ref().filter(|link| link.subscribed) else {
            return;
        };
        let mut frame = Vec::with_capacity(head.len() + body.len());
        frame.extend_from_slice(head.as_bytes());
        frame.extend_from_slice(body);
        for part in frame.chunks(self.max_write) {
            if !link.outbound.push(json!({
                "event": "notification", "connection": link.connection, "characteristic": NOTIFY,
                "data": STANDARD.encode(part),
            })) {
                break;
            }
        }
    }

    fn say(&self, text: &str) {
        self.send(text, &[]);
    }

    pub(crate) fn receive(
        &mut self,
        frame: &[u8],
        open_wifi: impl FnOnce() -> std::io::Result<AccessPoint>,
    ) {
        let Some(packet) = frame
            .strip_prefix(b"*APP#")
            .and_then(|bytes| bytes.strip_suffix(b"#"))
        else {
            self.emit(json!({"kind": "command", "command": "malformed", "handled": false}));
            return;
        };
        let name = packet
            .split(|byte| *byte == b'#')
            .next()
            .unwrap_or_default();
        let (command, handled) = match name {
            b"appkey" => {
                let approved = packet
                    .strip_prefix(b"appkey#")
                    .is_some_and(|payload| self.keys.approves(payload));
                let link = self.link.as_mut().unwrap();
                link.approved = approved;
                if approved {
                    link.approval_deadline = None;
                }
                self.emit(json!({"kind": "authenticated", "approved": approved}));
                self.say(if approved {
                    "*DEV#appkey#0#"
                } else {
                    "*DEV#appkey#1#"
                });
                if approved {
                    if let Some(take) = &self.take {
                        let action = if take.running.is_some() {
                            Button::Start
                        } else {
                            Button::Pause
                        };
                        self.say_record(action, Some(take), 0);
                    }
                }
                ("appkey", true)
            }
            b"algkey" => {
                if self.approved() {
                    // The recorder answers with 16 bytes of its own, which are rarely valid UTF-8.
                    self.send(
                        "*DEV#algkey#",
                        b"\xf0\x3c\x94\x03\xbd\x92\xec\x59\x47\x80\x52\xb8\x19\xff\x00\x01#",
                    );
                }
                ("algkey", self.approved())
            }
            _ => {
                let Ok(text) = std::str::from_utf8(packet) else {
                    self.emit(json!({"kind": "command", "command": "malformed", "handled": false}));
                    return;
                };
                let mut parts = text.split('#');
                let name = parts.next().unwrap_or_default();
                let args = std::array::from_fn(|_| parts.next().unwrap_or_default());
                (
                    text,
                    name == "switch" || (self.approved() && self.command(name, args, open_wifi)),
                )
            }
        };
        self.emit(json!({"kind": "command", "command": command, "handled": handled}));
    }

    fn approved(&self) -> bool {
        self.link.as_ref().is_some_and(|link| link.approved)
    }

    fn command(
        &mut self,
        name: &str,
        [first, second, third]: [&str; 3],
        open_wifi: impl FnOnce() -> std::io::Result<AccessPoint>,
    ) -> bool {
        match name {
            "ostype" => self.say("*DEV#ostype#"),
            "rtc" => {
                if first.is_empty() || !first.bytes().all(|byte| byte.is_ascii_digit()) {
                    return false;
                }
                let set = first
                    .parse()
                    .ok()
                    .and_then(|seconds| self.clock.set_rtc(seconds))
                    .is_some();
                if set {
                    self.say(&format!("*DEV#rtc#0#{first}#"));
                }
                return set;
            }
            "bound" => {
                self.bound = true;
                self.say("*DEV#bound#0#1#");
            }
            "unbound" => {
                self.bound = false;
                self.say("*DEV#unbound#0#0#");
            }
            "record" => {
                return Button::parse(first).is_some_and(|action| self.record_command(action))
            }
            "mem" => {
                self.say("*DEV#mem#0#0#");
                self.say(&format!(
                    "*DEV#mem#{}#{}#",
                    self.free_kb(),
                    self.capacity_kb
                ));
            }
            "getlist" => self.announce_list(),
            "listreq" => return second.parse().is_ok_and(|packet| self.list_packet(packet)),
            "opusfile" => {
                return second
                    .parse()
                    .ok()
                    .zip(third.parse().ok())
                    .is_some_and(|(serial, packet)| self.file_packet(serial, packet));
            }
            "filecmd" => return first == "0",
            "delfile" => {
                let Some(file) = first.parse().ok().and_then(|serial| self.file_at(serial)) else {
                    return false;
                };
                let Some(index) = self
                    .files
                    .iter()
                    .position(|stored| Arc::ptr_eq(stored, file) && stored.name == second)
                else {
                    return false;
                };
                self.files.remove(index);
                self.say(&format!("*DEV#delfile#0#{first}#{second}#"));
            }
            "format" if self.take.is_some() => self.say("*DEV#fmtret#1#"),
            "format" => {
                self.erase();
                self.say(&format!(
                    "*DEV#fmtret#0#{}#{}#",
                    self.free_kb(),
                    self.capacity_kb
                ));
            }
            "default" if self.take.is_none() => {
                self.erase();
                self.bound = false;
                self.say("*DEV#default#0#");
            }
            "wifi" if first == "1" => {
                if self.wifi.is_none() {
                    let Ok(point) = open_wifi() else {
                        return false;
                    };
                    self.wifi = Some(point);
                    self.emit(json!({"kind": "wifi", "on": true}));
                }
                let port = self.wifi.as_ref().unwrap().port;
                self.say(&format!(
                    "*DEV#wifi#1#127.0.0.1#{port}#127.0.0.1#{port}#Note-Emulator#note-emulator#"
                ));
                if self.wifi_drops_link {
                    self.drop_link("timeout");
                }
            }
            "wifi" if first == "0" => {
                self.stop_wifi();
                self.say("*DEV#wifi#0#");
            }
            _ => return false,
        }
        true
    }

    pub(crate) fn tick(&mut self) {
        let elapsed = self.clock.elapsed();
        if !self.closed && elapsed != 0 {
            self.advance(elapsed);
        }
    }

    fn advance(&mut self, ms: u64) {
        let end = self.clock.now + ms;
        loop {
            let press = self.pressed.map(|(_, at)| at);
            let approval = self.link.as_ref().and_then(|link| link.approval_deadline);
            let Some(next) = press
                .into_iter()
                .chain(approval)
                .min()
                .filter(|next| *next <= end)
            else {
                break;
            };
            self.clock.now = next;
            self.hear(BURST_FRAMES);
            if approval == Some(next) {
                self.drop_link("peer");
            }
            if press == Some(next) {
                let (action, _) = self.pressed.take().unwrap();
                if self.can(action) {
                    self.record(action);
                }
            }
        }
        self.clock.now = end;
        self.hear(BURST_FRAMES);
    }

    fn can(&self, action: Button) -> bool {
        match action {
            Button::Start => self.take.is_none() && self.free_kb() > 0,
            Button::Pause => self
                .take
                .as_ref()
                .is_some_and(|take| take.running.is_some()),
            Button::Resume => self
                .take
                .as_ref()
                .is_some_and(|take| take.running.is_none()),
            Button::Stop => self.take.is_some(),
        }
    }

    fn press(&mut self, action: Button) -> Result<(), String> {
        if !self.can(action) {
            return Err(format!("The Note cannot {} now.", action.name()));
        }
        self.pressed = None;
        self.emit(json!({"kind": "button", "action": action}));
        if self
            .link
            .as_ref()
            .is_some_and(|link| link.approved && link.subscribed)
        {
            self.pressed = Some((action, self.clock.now + ECHO_MS));
            self.say(&format!("*DEV#devrec#{}#0#0#", action.code()));
        } else {
            self.record(action);
        }
        Ok(())
    }

    fn record_command(&mut self, action: Button) -> bool {
        if consume(&mut self.faults.ignored_record_commands) {
            return false;
        }
        if self.pressed.is_some_and(|(pressed, _)| pressed == action) {
            self.pressed = None;
        }
        let acted = self.can(action) && self.record(action);
        if acted || self.take.is_some() {
            self.say_record(action, self.take.as_ref(), 1);
            true
        } else {
            false
        }
    }

    fn say_record(&self, action: Button, take: Option<&Take>, kind: u8) {
        let elapsed = if kind == 0 {
            take.map_or(0, |take| (take.bytes.len() / FRAME_BYTES) as u64 * FRAME_MS)
        } else {
            0
        };
        let mut message = format!("*DEV#record#{}#0#{FORMAT}#{kind}#{elapsed}#", action.code());
        if let Some(take) = take.filter(|_| action != Button::Stop) {
            message.push_str(&format!("{}#{}#", take.serial, take.name));
        }
        self.say(&message);
    }

    fn record(&mut self, action: Button) -> bool {
        if action == Button::Start {
            let name = loop {
                self.serial += 1;
                let candidate = format!("REC{:05}.raw", self.serial);
                if !self.files.iter().any(|file| file.name == candidate) {
                    break candidate;
                }
            };
            self.take = Some(Take {
                name,
                serial: self.serial,
                start: self.clock.note_seconds().max(1),
                bytes: Vec::new(),
                running: None,
            });
        } else if matches!(action, Button::Pause | Button::Stop) {
            self.hear(1);
        }

        let Some(take) = self.take.as_mut() else {
            return false;
        };
        take.running = match action {
            Button::Start | Button::Resume => Some(Running {
                since: self.clock.now,
                frames_before: take.bytes.len() / FRAME_BYTES,
            }),
            Button::Pause | Button::Stop => None,
        };
        let name = take.name.clone();
        if action == Button::Stop {
            self.keep();
        }
        self.emit(json!({"kind": "record", "action": action, "file": name}));
        true
    }

    fn keep(&mut self) -> Option<Take> {
        let mut take = self.take.take()?;
        let bytes = std::mem::take(&mut take.bytes);
        if !bytes.is_empty() {
            self.files.push(File::new(Recording {
                name: take.name.clone(),
                bytes,
                start: take.start,
                end: take.start.max(self.clock.note_seconds()),
            }));
        }
        Some(take)
    }

    fn hear(&mut self, burst: usize) {
        let Some(running) = self.take.as_ref().and_then(|take| take.running) else {
            return;
        };
        let due = running.frames_before + ((self.clock.now - running.since) / FRAME_MS) as usize;
        let mut free = self.free_bytes();
        while let Some(take) = self.take.as_mut() {
            let missing = due - take.bytes.len() / FRAME_BYTES;
            if missing < burst {
                return;
            }
            let frames = missing.min(BURST_FRAMES);
            let length = frames * FRAME_BYTES;
            if free < length as u64 {
                let now = self.clock.now;
                let since_start =
                    (take.bytes.len() / FRAME_BYTES + burst - running.frames_before) as u64;
                self.clock.now = running.since + since_start * FRAME_MS;
                let full = self.keep().unwrap();
                self.emit(json!({"kind": "record", "action": Button::Stop, "file": full.name}));
                if self.approved() {
                    self.say("*DEV#devrec#0#0#0#");
                }
                self.clock.now = now;
                return;
            }
            let mut chunk = [0; FRAME_BYTES * BURST_FRAMES];
            for frame in chunk[..length].as_chunks_mut::<FRAME_BYTES>().0 {
                let offset = take.bytes.len() % self.audio.len();
                frame.copy_from_slice(&self.audio[offset..offset + FRAME_BYTES]);
                take.bytes.extend_from_slice(frame);
            }
            free -= length as u64;
            if self.approved() && !self.faults.mute_stream {
                self.send(
                    &format!("*DEV#stream#{length}#{FRAME_BYTES}#"),
                    &chunk[..length],
                );
            }
        }
    }

    fn free_bytes(&self) -> u64 {
        let live = self.take.as_ref().map_or(0, |take| take.bytes.len()) as u64;
        let used: u64 = self.files.iter().map(|file| file.bytes.len() as u64).sum();
        (u64::from(self.capacity_kb) * 1024).saturating_sub(used + live)
    }

    fn free_kb(&self) -> u64 {
        self.free_bytes() / 1024
    }

    fn erase(&mut self) {
        self.files.clear();
        self.inventory = None;
    }

    fn file_at(&self, serial: usize) -> Option<&Arc<File>> {
        self.inventory
            .as_ref()
            .map_or(&self.files, |list| &list.files)
            .get(serial)
    }

    pub(crate) fn wifi_file(&self, serial: usize) -> Option<Arc<[u8]>> {
        self.file_at(serial).map(|file| file.bytes.clone())
    }

    fn announce_list(&mut self) {
        #[derive(Serialize)]
        struct Entry<'a> {
            sn: usize,
            name: &'a str,
            size: usize,
            crc: String,
            start_time: u64,
            end_time: u64,
            frame_size: u8,
        }
        let entries: Vec<_> = self
            .files
            .iter()
            .enumerate()
            .map(|(sn, file)| {
                let File {
                    name,
                    bytes,
                    start,
                    end,
                    ..
                } = file.as_ref();
                Entry {
                    sn,
                    name,
                    size: bytes.len(),
                    crc: file.crc.to_string(),
                    start_time: *start,
                    end_time: *end,
                    frame_size: 80,
                }
            })
            .collect();
        let bytes = serde_json::to_vec(&entries).unwrap();
        self.say("*DEV#getlist#0#");
        self.say(&format!(
            "*DEV#flist#{}#{}#",
            bytes.len(),
            bytes.len().div_ceil(self.ble_bytes)
        ));
        self.inventory = Some(Inventory {
            files: self.files.clone(),
            bytes,
        });
    }

    fn list_packet(&self, packet: usize) -> bool {
        if packet == 0 {
            return true;
        }
        let Some(body) = self
            .inventory
            .as_ref()
            .and_then(|list| packet_at(&list.bytes, self.ble_bytes, packet))
        else {
            return false;
        };
        self.send(
            &format!(
                "*DEV#listreq#{packet}#{}#{}#",
                body.len(),
                crc32fast::hash(body)
            ),
            body,
        );
        true
    }

    fn file_packet(&mut self, serial: usize, packet: usize) -> bool {
        if packet == 0 {
            return true;
        }
        if consume(&mut self.faults.ignored_file_requests) {
            return false;
        }
        let Some(file) = self.file_at(serial).cloned() else {
            return false;
        };
        if packet_at(&file.bytes, self.ble_bytes, packet).is_none() {
            return false;
        }
        if packet > 1 && consume(&mut self.faults.duplicate_file_packets) {
            self.ble_file_packet(&file, serial, packet - 1, false);
        }
        let damage = consume(&mut self.faults.damaged_file_packets);
        self.ble_file_packet(&file, serial, packet, damage)
    }

    fn ble_file_packet(&self, file: &File, serial: usize, packet: usize, damage: bool) -> bool {
        let bytes = &file.bytes;
        let Some(body) = packet_at(bytes, self.ble_bytes, packet) else {
            return false;
        };
        let total = bytes.len().div_ceil(self.ble_bytes);
        let header = packet_header("opusfile", serial, total, packet, body);
        if damage {
            let mut altered = body.to_vec();
            altered[0] ^= 0xff;
            self.send(&header, &altered);
        } else {
            self.send(&header, body);
        }
        true
    }

    pub(crate) fn stop_wifi(&mut self) {
        if self.wifi.take().is_some() {
            self.emit(json!({"kind": "wifi", "on": false}));
        }
    }
}

fn validate_audio(bytes: &[u8]) -> Result<(), String> {
    const TWENTY_MS: [u8; 9] = [1, 5, 9, 13, 15, 19, 23, 27, 31];
    let (packets, remainder) = bytes.as_chunks::<FRAME_BYTES>();
    if packets.is_empty()
        || !remainder.is_empty()
        || !packets
            .iter()
            .all(|packet| packet[0] & 7 == 0 && TWENTY_MS.contains(&(packet[0] >> 3)))
    {
        return Err(
            "The microphone input must contain mono 20 ms Opus packets of 40 bytes.".into(),
        );
    }
    Ok(())
}

pub(crate) fn packet_at(bytes: &[u8], packet_bytes: usize, packet: usize) -> Option<&[u8]> {
    let start = packet.checked_sub(1)?.checked_mul(packet_bytes)?;
    let end = start.saturating_add(packet_bytes).min(bytes.len());
    bytes.get(start..end).filter(|bytes| !bytes.is_empty())
}

pub(crate) fn packet_header(
    kind: &str,
    serial: usize,
    total: usize,
    packet: usize,
    bytes: &[u8],
) -> String {
    format!(
        "*DEV#{kind}#{serial}#{total}#{packet}#{}#{}#",
        bytes.len(),
        crc32fast::hash(bytes)
    )
}
