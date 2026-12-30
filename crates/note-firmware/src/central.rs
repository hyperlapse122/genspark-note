//! The other end of the radio model: a Bluetooth LE central on the socket of [`crate::Run::Radio`].
//! It answers the link layer and L2CAP signaling of the firmware and carries ATT, so
//! `note_sdk::Session` can use the firmware as its recorder.
//!
//! Time is the emulator's. It passes only while a call waits here, so neither a slow emulator nor
//! a busy computer makes anyone late. Give the same value to `Session::with_clock` as the clock.

use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, Shutdown, TcpStream};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use note_gatt::{Att, Channel};
use note_sdk::{Clock, NoteError, ScanResult, Transport};

/// The model keeps no signal strength. This is a recorder close by.
const RSSI: i32 = -40;
const CONNECT: Duration = Duration::from_secs(20);
const CLOSE: Duration = Duration::from_secs(2);

/// Kinds of a socket frame. `renode/radio.cs` has the other end.
const ADVERTISEMENT: u8 = 1;
const SCAN_RESPONSE: u8 = 2;
const CONNECT_REQUEST: u8 = 3;
const DATA: u8 = 4;
const TIME: u8 = 5;
const OVER: u8 = 6;

const CONTINUATION: u8 = 1;
const START: u8 = 2;
const CONTROL: u8 = 3;
/// Payload octets of a data packet. Bluetooth 5.4, Vol 6, Part B, 4.5.10.
const DEFAULT_OCTETS: usize = 27;
const OCTETS: u16 = 251;

const ATT: u16 = 4;
const SIGNALING: u16 = 5;
const SECURITY: u16 = 6;

/// A connection interval of 15 ms and a supervision timeout of 5 s.
const INTERVAL: u16 = 12;
const SUPERVISION: u16 = 500;

/// Drives the firmware of a [`crate::Session`] in radio mode.
pub struct Central {
    air: Arc<Air>,
    link: Mutex<Option<Att<Link>>>,
}

impl Central {
    /// Connect to the radio port. It opens a moment after the emulator starts.
    pub fn new(port: u16) -> io::Result<Self> {
        let mut socket = TcpStream::connect((Ipv4Addr::LOCALHOST, port))?;
        socket.set_nodelay(true)?;
        let air = Arc::new(Air {
            started: Instant::now(),
            state: Mutex::new(State {
                socket: socket.try_clone()?,
                now: Duration::ZERO,
                asked: false,
                until: None,
                closed: None,
                heard: Advertiser::default(),
                link: None,
            }),
            changed: Condvar::new(),
        });
        let shared = air.clone();
        thread::spawn(move || {
            while let Ok(frame) = frame_from(&mut socket) {
                if locked(&shared.state).hear(&frame).is_err() {
                    break;
                }
                shared.changed.notify_all();
            }
            let mut state = locked(&shared.state);
            state.closed = Some(Instant::now());
            state.link = None;
            shared.changed.notify_all();
        });
        Ok(Self {
            air,
            link: Mutex::new(None),
        })
    }

    /// Break the connection without a goodbye, as when the phone goes out of range. The firmware
    /// notices when its supervision timeout ends.
    pub fn lose(&self) {
        let mut state = locked(&self.air.state);
        state.link = None;
        let _ = state.send(OVER, &[]);
    }

    fn with<T>(
        &self,
        run: impl FnOnce(&mut Att<Link>) -> Result<T, NoteError>,
    ) -> Result<T, NoteError> {
        run(locked(&self.link).as_mut().ok_or(NoteError::Disconnected)?)
    }
}

impl Drop for Central {
    fn drop(&mut self) {
        self.disconnect();
        let _ = locked(&self.air.state).socket.shutdown(Shutdown::Both);
    }
}

impl Clock for Central {
    fn now(&self) -> Instant {
        self.air.now()
    }

    fn sleep(&self, time: Duration) {
        if self.air.wait(time, |_| None::<()>).is_err() {
            thread::sleep(time);
        }
    }
}

impl Transport for Central {
    fn scan(&self, timeout_ms: u32) -> Result<Vec<ScanResult>, NoteError> {
        locked(&self.air.state).heard = Advertiser::default();
        let time = Duration::from_millis(timeout_ms.into());
        self.air
            .wait(time, |state| state.heard.is_complete().then_some(()))?;
        Ok(locked(&self.air.state).heard.result().into_iter().collect())
    }

    fn connect(&self, handle: String) -> Result<u32, NoteError> {
        self.disconnect();
        locked(&self.air.state).heard = Advertiser::default();
        self.air
            .wait(CONNECT, |state| {
                (state.heard.handle().as_ref() == Some(&handle)).then_some(())
            })?
            .ok_or(NoteError::NoReply)?;
        {
            let mut state = locked(&self.air.state);
            let request = state.heard.connect_request();
            state.send(CONNECT_REQUEST, &request)?;
            state.link = Some(Connection {
                octets: DEFAULT_OCTETS,
                message: Vec::new(),
                att: VecDeque::new(),
            });
        }
        let link = Att::open(Link(self.air.clone()))?;
        let size = link.max_write();
        *locked(&self.link) = Some(link);
        Ok(size)
    }

    fn write(&self, data: Vec<u8>) -> Result<(), NoteError> {
        self.with(|link| link.write(&data))
    }

    fn receive(&self, timeout_ms: u32) -> Result<Option<Vec<u8>>, NoteError> {
        self.with(|link| link.receive(Duration::from_millis(timeout_ms.into())))
    }

    fn battery(&self) -> Option<u8> {
        self.with(|link| Ok(link.battery())).ok()?
    }

    fn info(&self) -> Option<String> {
        self.with(|link| Ok(link.info())).ok()?
    }

    fn disconnect(&self) {
        *locked(&self.link) = None;
    }

    /// The model has no Wi-Fi coprocessor.
    fn join_wifi(&self, _ssid: String, _password: String) -> Result<(), NoteError> {
        Err(NoteError::Network)
    }

    fn leave_wifi(&self) -> Result<(), NoteError> {
        Ok(())
    }
}

fn locked<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(|error| error.into_inner())
}

/// What a thread that reads the socket shares with the calls that wait.
struct Air {
    started: Instant,
    state: Mutex<State>,
    changed: Condvar,
}

struct State {
    socket: TcpStream,
    /// Virtual time since the emulator started.
    now: Duration,
    /// The emulator stands still until it gets a permission.
    asked: bool,
    /// A call waits until this time, or until the thread hears something for it.
    until: Option<Duration>,
    closed: Option<Instant>,
    heard: Advertiser,
    link: Option<Connection>,
}

struct Connection {
    octets: usize,
    /// L2CAP fragments of an unfinished message.
    message: Vec<u8>,
    att: VecDeque<Vec<u8>>,
}

impl Air {
    fn now(&self) -> Instant {
        let state = locked(&self.state);
        // Without an emulator the system's clock goes on, so that no wait lasts forever.
        self.started + state.now + state.closed.map_or(Duration::ZERO, |at| at.elapsed())
    }

    /// Let virtual time pass until `ready` has a value, but no longer than `time`.
    fn wait<T>(
        &self,
        time: Duration,
        mut ready: impl FnMut(&mut State) -> Option<T>,
    ) -> Result<Option<T>, NoteError> {
        let mut state = locked(&self.state);
        let until = state.now + time;
        loop {
            if let Some(value) = ready(&mut state) {
                return Ok(Some(value));
            }
            if state.closed.is_some() {
                return Err(NoteError::Disconnected);
            }
            if state.now >= until {
                return Ok(None);
            }
            state.until = Some(until);
            state.permit()?;
            state = self
                .changed
                .wait_while(state, |state| {
                    state.until.is_some() && state.closed.is_none()
                })
                .unwrap_or_else(|error| error.into_inner());
        }
    }
}

impl State {
    fn send(&mut self, kind: u8, payload: &[u8]) -> Result<(), NoteError> {
        let mut frame = (payload.len() as u16 + 1).to_le_bytes().to_vec();
        frame.push(kind);
        frame.extend(payload);
        self.socket
            .write_all(&frame)
            .map_err(|_| NoteError::Disconnected)
    }

    /// Let the emulator go on if it asked and a call still waits for a later time.
    fn permit(&mut self) -> Result<(), NoteError> {
        if self.asked && self.until.is_some_and(|until| self.now < until) {
            self.asked = false;
            self.send(TIME, &[])?;
        }
        Ok(())
    }

    fn hear(&mut self, frame: &[u8]) -> Result<(), NoteError> {
        let news = match frame {
            [ADVERTISEMENT | SCAN_RESPONSE, ..] => {
                self.heard.see(frame);
                true
            }
            [DATA, head, _, payload @ ..] => self.data(head & 3, payload)?,
            [OVER] => self.link.take().is_some(),
            [TIME, time @ ..] => {
                let time = time.first_chunk().map_or(0, |b| u64::from_le_bytes(*b));
                self.now = Duration::from_micros(time);
                self.asked = true;
                self.permit()?;
                self.asked // nobody waits for a later time
            }
            _ => false,
        };
        if news {
            self.until = None;
        }
        Ok(())
    }

    /// A data packet from the firmware. True when it completes something that a call waits for.
    fn data(&mut self, kind: u8, payload: &[u8]) -> Result<bool, NoteError> {
        let Some(link) = &mut self.link else {
            return Ok(false);
        };
        if kind == CONTROL {
            // LL_TERMINATE_IND
            if payload.first() == Some(&0x02) {
                self.link = None;
                return Ok(true);
            }
            if let Some(reply) = control(payload, &mut link.octets) {
                self.send_data(CONTROL, &reply)?;
            }
            return Ok(false);
        }
        if kind == START {
            link.message.clear();
        }
        link.message.extend_from_slice(payload);
        let Some((channel, payload)) = whole(&link.message) else {
            return Ok(false);
        };
        let payload = payload.to_vec();
        link.message.clear();
        if channel == ATT {
            link.att.push_back(payload);
            return Ok(true);
        }
        if let Some(reply) = signal(channel, &payload) {
            self.send_message(channel, &reply)?;
        }
        Ok(false)
    }

    fn send_message(&mut self, channel: u16, payload: &[u8]) -> Result<(), NoteError> {
        let link = self.link.as_ref().ok_or(NoteError::Disconnected)?;
        let octets = link.octets;
        let mut message = (payload.len() as u16).to_le_bytes().to_vec();
        message.extend(channel.to_le_bytes());
        message.extend(payload);
        for (index, part) in message.chunks(octets).enumerate() {
            self.send_data(if index == 0 { START } else { CONTINUATION }, part)?;
        }
        Ok(())
    }

    fn send_data(&mut self, kind: u8, payload: &[u8]) -> Result<(), NoteError> {
        let mut packet = vec![kind, payload.len() as u8];
        packet.extend(payload);
        self.send(DATA, &packet)
    }
}

/// The ATT channel of the connection.
struct Link(Arc<Air>);

impl Channel for Link {
    fn send(&mut self, pdu: &[u8]) -> Result<(), NoteError> {
        locked(&self.0.state).send_message(ATT, pdu)
    }

    fn recv(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, NoteError> {
        self.0
            .wait(wait, |state| match &mut state.link {
                Some(link) => link.att.pop_front().map(Ok),
                None => Some(Err(NoteError::Disconnected)),
            })?
            .transpose()
    }

    fn now(&self) -> Instant {
        self.0.now()
    }
}

impl Drop for Link {
    /// Say goodbye with LL_TERMINATE_IND and wait until the firmware has it.
    fn drop(&mut self) {
        {
            let mut state = locked(&self.0.state);
            if state.link.is_none() || state.send_data(CONTROL, &[0x02, 0x13]).is_err() {
                return;
            }
        }
        let _ = self
            .0
            .wait(CLOSE, |state| state.link.is_none().then_some(()));
        locked(&self.0.state).link = None;
    }
}

/// What the firmware said about itself in advertising packets.
#[derive(Default)]
struct Advertiser {
    /// Header and address of the last advertisement.
    seen: Option<(u8, [u8; 6])>,
    name: Option<String>,
    manufacturer: Vec<u8>,
}

impl Advertiser {
    fn see(&mut self, frame: &[u8]) {
        let [kind @ (ADVERTISEMENT | SCAN_RESPONSE), head, _, rest @ ..] = frame else {
            return;
        };
        let Some((address, mut data)) = rest.split_first_chunk() else {
            return;
        };
        if *kind == ADVERTISEMENT {
            self.seen = Some((*head, *address));
        }
        while let [length, rest @ ..] = data {
            let Some((field, next)) = rest.split_at_checked((*length).into()) else {
                return;
            };
            match field {
                [8 | 9, name @ ..] => {
                    self.name = Some(String::from_utf8_lossy(name).into_owned());
                }
                [0xff, value @ ..] => self.manufacturer = value.to_vec(),
                _ => (),
            }
            data = next;
        }
    }

    fn is_complete(&self) -> bool {
        self.seen.is_some() && self.name.is_some() && !self.manufacturer.is_empty()
    }

    fn handle(&self) -> Option<String> {
        let (_, address) = self.seen?;
        let octets: Vec<_> = address.iter().rev().map(|b| format!("{b:02X}")).collect();
        Some(octets.join(":"))
    }

    fn result(&self) -> Option<ScanResult> {
        Some(ScanResult {
            handle: self.handle()?,
            name: self.name.clone().unwrap_or_default(),
            manufacturer: self.manufacturer.clone(),
            rssi: RSSI,
        })
    }

    /// A CONNECT_IND from a fixed random address. Bluetooth 5.4, Vol 6, Part B, 2.3.3.1.
    fn connect_request(&self) -> Vec<u8> {
        let (head, address) = self.seen.unwrap_or_default();
        // The address type of the advertiser moves from TxAdd to RxAdd.
        let mut packet = vec![0x45 | (head & 0x40) << 1, 34];
        packet.extend([0x01, 0, 0, 0, 0, 0xc0]);
        packet.extend(address);
        packet.extend([0xd6, 0x5b, 0x29, 0x71]); // access address
        packet.extend([0x15, 0x3a, 0x7c]); // CRC start value
        packet.push(2); // window of 2.5 ms
        packet.extend([0, 0]);
        packet.extend(INTERVAL.to_le_bytes());
        packet.extend([0, 0]); // latency
        packet.extend(SUPERVISION.to_le_bytes());
        packet.extend([0xff, 0xff, 0xff, 0xff, 0x1f]); // all channels
        packet.push(5); // hop
        packet
    }
}

/// An L2CAP message, once all its fragments are here.
fn whole(message: &[u8]) -> Option<(u16, &[u8])> {
    let [l0, l1, c0, c1, payload @ ..] = message else {
        return None;
    };
    let length = usize::from(u16::from_le_bytes([*l0, *l1]));
    Some((
        u16::from_le_bytes([*c0, *c1]),
        (payload.len() == length).then_some(payload)?,
    ))
}

/// The answer to a link-layer control packet. Bluetooth 5.4, Vol 6, Part B, 2.4.2.
fn control(pdu: &[u8], octets: &mut usize) -> Option<Vec<u8>> {
    Some(match pdu {
        // LL_VERSION_IND, sent in reply because this side does not ask first.
        [0x0c, ..] => vec![0x0c, 0x0c, 0xff, 0xff, 0, 0],
        // LL_PERIPHERAL_FEATURE_REQ. This side has data length extension and nothing else.
        [0x0e, ..] => vec![0x09, 0x20, 0, 0, 0, 0, 0, 0, 0],
        [0x0f, ..] => vec![0x11, 0x0f, 0x3b], // LL_CONNECTION_PARAM_REQ: unacceptable values
        [0x12] => vec![0x13],                 // LL_PING_REQ
        // LL_LENGTH_REQ
        [0x14, theirs @ ..] => {
            let theirs = u16::from_le_bytes(*theirs.first_chunk()?);
            *octets = usize::from(theirs.min(OCTETS)).max(DEFAULT_OCTETS);
            let size = OCTETS.to_le_bytes();
            let time = 2120u16.to_le_bytes();
            [&[0x15][..], &size, &time, &size, &time].concat()
        }
        [0x16, ..] => vec![0x18, 0, 0, 0, 0], // LL_PHY_REQ: stay on this PHY
        // Answers and rejections need no answer.
        [0x07 | 0x09 | 0x0d | 0x11 | 0x13 | 0x15, ..] | [] => return None,
        [other, ..] => vec![0x07, *other],
    })
}

/// The other two fixed channels: parameter updates and pairing. This side accepts neither.
fn signal(channel: u16, payload: &[u8]) -> Option<Vec<u8>> {
    match (channel, payload) {
        (SIGNALING, [0x12, id, ..]) => Some(vec![0x13, *id, 2, 0, 1, 0]),
        (SECURITY, [0x0b, ..]) => Some(vec![0x05, 0x05]), // pairing not supported
        _ => None,
    }
}

fn frame_from(socket: &mut TcpStream) -> io::Result<Vec<u8>> {
    let mut length = [0; 2];
    socket.read_exact(&mut length)?;
    let mut frame = vec![0; u16::from_le_bytes(length).into()];
    socket.read_exact(&mut frame)?;
    Ok(frame)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    /// The emulator's end of the socket.
    struct Emulator(TcpStream);

    impl Emulator {
        fn send(&mut self, kind: u8, payload: &[u8]) {
            let mut frame = (payload.len() as u16 + 1).to_le_bytes().to_vec();
            frame.push(kind);
            frame.extend(payload);
            self.0.write_all(&frame).unwrap();
        }

        fn time(&mut self, ms: u64) {
            self.send(TIME, &(ms * 1000).to_le_bytes());
        }

        fn next(&mut self) -> Vec<u8> {
            frame_from(&mut self.0).unwrap()
        }
    }

    fn pair() -> (Central, Emulator) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let central = Central::new(listener.local_addr().unwrap().port()).unwrap();
        (central, Emulator(listener.accept().unwrap().0))
    }

    fn connected() -> (Link, Emulator, Central) {
        let (central, emulator) = pair();
        locked(&central.air.state).link = Some(Connection {
            octets: DEFAULT_OCTETS,
            message: Vec::new(),
            att: VecDeque::new(),
        });
        (Link(central.air.clone()), emulator, central)
    }

    const MOMENT: Duration = Duration::from_secs(1);

    #[test]
    fn time_passes_only_while_a_call_waits() {
        let (central, mut emulator) = pair();
        let start = central.now();
        let emulated = thread::spawn(move || {
            for tick in 1..=100 {
                emulator.time(tick * 10);
                assert_eq!(emulator.next(), [TIME]);
            }
            emulator.time(1010);
            emulator
        });
        assert!(central.scan(1005).unwrap().is_empty());
        assert_eq!(central.now() - start, Duration::from_millis(1010));

        let mut emulator = emulated.join().unwrap();
        emulator
            .0
            .set_read_timeout(Some(Duration::from_millis(50)))
            .unwrap();
        assert!(
            frame_from(&mut emulator.0).is_err(),
            "no call waits, so the emulator must stand still"
        );
    }

    #[test]
    fn a_scan_joins_the_advertisement_and_the_scan_response() {
        let (central, mut emulator) = pair();
        let address = [6, 5, 4, 3, 2, 1];
        let packet = move |data: &[u8]| {
            let mut packet = vec![0x40, 6 + data.len() as u8];
            packet.extend(address);
            packet.extend(data);
            packet
        };
        // The scan forgets what it heard before, so repeat until it has an answer.
        let emulated = thread::spawn(move || {
            for tick in 1.. {
                emulator.send(ADVERTISEMENT, &packet(b"\x02\x01\x0a\x05\x09Note"));
                emulator.send(SCAN_RESPONSE, &packet(b"\x04\xffabc"));
                emulator.time(tick);
                if frame_from(&mut emulator.0).is_err() {
                    break;
                }
            }
        });
        let found = central.scan(1000).unwrap();
        assert_eq!(found[0].handle, "01:02:03:04:05:06");
        assert_eq!(found[0].name, "Note");
        assert_eq!(found[0].manufacturer, b"abc");
        drop(central);
        emulated.join().unwrap();
    }

    #[test]
    fn messages_are_split_and_joined_at_the_agreed_length() {
        let (mut link, mut emulator, _central) = connected();
        let long = [7; 60];
        link.send(&long).unwrap();
        let sizes = [(START, 27), (CONTINUATION, 27), (CONTINUATION, 10)];
        for (kind, size) in sizes {
            assert_eq!(emulator.next()[..3], [DATA, kind, size]);
        }

        emulator.send(
            DATA,
            &[&[CONTROL, 9, 0x14][..], &[60, 0, 0, 1, 60, 0, 0, 1]].concat(),
        );
        assert_eq!(emulator.next()[..5], [DATA, CONTROL, 9, 0x15, 251]);
        link.send(&long).unwrap();
        assert_eq!(emulator.next()[..3], [DATA, START, 60]);
        assert_eq!(emulator.next()[..3], [DATA, CONTINUATION, 4]);

        emulator.send(DATA, &[START, 5, 3, 0, 4, 0, 1]);
        emulator.send(DATA, &[CONTINUATION, 2, 2, 3]);
        assert_eq!(link.recv(MOMENT).unwrap(), Some(vec![1, 2, 3]));
        emulator.send(OVER, &[]);
        assert_eq!(link.recv(MOMENT), Err(NoteError::Disconnected));
    }

    #[test]
    fn a_firmware_that_hangs_up_or_vanishes_ends_the_wait() {
        let (mut link, mut emulator, central) = connected();
        emulator.send(DATA, &[CONTROL, 2, 0x02, 0x13]);
        assert_eq!(link.recv(MOMENT), Err(NoteError::Disconnected));
        drop(emulator);
        assert_eq!(central.scan(1000).err(), Some(NoteError::Disconnected));
        let before = central.now();
        central.sleep(Duration::from_millis(5));
        assert!(central.now() > before, "waits must still end");
    }

    #[test]
    fn requests_for_pairing_and_unknown_features_are_refused() {
        let (_link, mut emulator, _central) = connected();
        emulator.send(DATA, &[START, 6, 2, 0, 6, 0, 0x0b, 0x01]);
        assert_eq!(emulator.next(), [DATA, START, 6, 2, 0, 6, 0, 5, 5]);
        emulator.send(DATA, &[CONTROL, 1, 0x7e]);
        assert_eq!(emulator.next(), [DATA, CONTROL, 2, 0x07, 0x7e]);
    }
}
