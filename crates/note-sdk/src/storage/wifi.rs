use super::disk::Import;
use super::wire::{self, Packet, MAX_PACKET, QUIET_LIMIT, TRIES, WAIT_SLICE_MS};
use crate::{NoteError as E, Session};
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::time::{Duration, Instant};

pub(super) const ABILITIES: u32 = (1 << 30) | (1 << 22);
/// The recorder drops BLE while its network is on. It turns an unused network off after about
/// 90 seconds and only then accepts BLE again.
pub(super) const UNUSED_LIMIT: Duration = Duration::from_secs(90);
const ON: &str = "*APP#wifi#1#";
const OFF: &str = "*APP#wifi#0#";
const CANCEL: &str = "*APP#filecmd#0#";
const GREETING: &[u8] = b"*DEV#filecmd#1#";
const PACKET_HEAD: &[u8] = b"*DEV#filect#";
const HEADER_LIMIT: usize = 96;
const SOCKET_TIMEOUT: Duration = Duration::from_millis(WAIT_SLICE_MS as u64);
const OPEN_LIMIT: Duration = Duration::from_secs(15);
const OFF_LIMIT: Duration = Duration::from_millis(200);
const REPEAT_AFTER: Duration = Duration::from_secs(1);

struct Access {
    host: Ipv4Addr,
    port: u16,
    ssid: String,
    password: String,
}

impl Access {
    fn parse(frame: &[u8]) -> Result<Self, E> {
        let frame = std::str::from_utf8(frame).map_err(|_| E::Corrupt)?;
        let fields: Vec<_> = frame.split('#').collect();
        let ["*DEV", "wifi", "1", host, port, _, _, ssid, password, ""] = fields.as_slice() else {
            return Err(E::Corrupt);
        };
        let host: Ipv4Addr = host.parse().map_err(|_| E::Corrupt)?;
        let port = u16::try_from(wire::decimal(port.as_bytes()).ok_or(E::Corrupt)?)
            .map_err(|_| E::Corrupt)?;
        if port == 0
            || host.is_unspecified()
            || host.is_multicast()
            || host.is_broadcast()
            || (host.is_loopback() && *ssid != "Note-Emulator")
            || ssid.is_empty()
            || ssid.len() > 32
            || ssid.chars().any(char::is_control)
            || !(8..=63).contains(&password.len())
            || !password.bytes().all(|byte| (b' '..=b'~').contains(&byte))
        {
            return Err(E::Corrupt);
        }
        Ok(Self {
            host,
            port,
            ssid: (*ssid).to_owned(),
            password: (*password).to_owned(),
        })
    }
}

pub(super) fn transfer(session: &Session, sn: u64, import: &mut Import) -> Result<(), E> {
    session.check_cancelled()?;
    let mut socket = None;
    let mut join_attempted = false;
    let result = (|| {
        wire::send(session, ON)?;
        let access = wire::wait(session, 5_000, |frame| {
            frame
                .starts_with(b"*DEV#wifi#1#")
                .then(|| Access::parse(frame))
        })?
        .ok_or(E::NoReply)??;
        session.check_cancelled()?;
        join_attempted = true;
        session.transport.join_wifi(access.ssid, access.password)?;
        session.check_cancelled()?;
        let address = SocketAddr::from((access.host, access.port));
        let link = connect(session, address)?;
        link.set_read_timeout(Some(SOCKET_TIMEOUT))
            .map_err(|_| E::Network)?;
        link.set_write_timeout(Some(SOCKET_TIMEOUT))
            .map_err(|_| E::Network)?;
        receive(session, socket.insert(link), sn, import)
    })();

    let stopped_over_tcp = socket.is_some_and(|mut link| {
        if result.is_err() {
            let _ = link.write_all(CANCEL.as_bytes());
        }
        switch_off(&mut link)
    });
    if !stopped_over_tcp {
        let _ = session.storage_write(OFF.as_bytes().to_vec());
    }
    if join_attempted {
        session.restore_failed(session.transport.leave_wifi().is_err());
    }
    result
}

fn connect(session: &Session, address: SocketAddr) -> Result<TcpStream, E> {
    let deadline = Instant::now() + OPEN_LIMIT;
    let mut ble_available = true;
    while Instant::now() < deadline {
        check_ble(session, &mut ble_available)?;
        let attempt = Instant::now();
        if let Ok(link) = TcpStream::connect_timeout(&address, SOCKET_TIMEOUT) {
            return Ok(link);
        }
        let retry_in = SOCKET_TIMEOUT.saturating_sub(attempt.elapsed());
        std::thread::park_timeout(retry_in);
    }
    Err(E::Network)
}

fn switch_off(link: &mut TcpStream) -> bool {
    if link.write_all(OFF.as_bytes()).is_err() {
        return false;
    }
    let deadline = Instant::now() + OFF_LIMIT;
    let mut buffer = [0; 128];
    while Instant::now() < deadline {
        match link.read(&mut buffer) {
            Ok(0) => return true,
            Ok(_) => {}
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                ) => {}
            Err(_) => return false,
        }
    }
    true
}

fn check_ble(session: &Session, available: &mut bool) -> Result<(), E> {
    session.check_cancelled()?;
    if *available {
        match session.storage_receive(1) {
            Err(E::Disconnected) => *available = false,
            Err(error) => return Err(error),
            _ => {}
        }
    }
    Ok(())
}

fn receive(session: &Session, link: &mut TcpStream, sn: u64, import: &mut Import) -> Result<(), E> {
    let mut stream = Stream::default();
    let mut transfer = Incoming {
        wanted: 1,
        geometry: None,
        damaged: 0,
    };
    let mut request_at = None;
    let mut last_progress = Instant::now();
    let mut buffer = [0; 16 * 1024];
    let mut ble_available = true;
    loop {
        check_ble(session, &mut ble_available)?;
        if last_progress.elapsed() >= QUIET_LIMIT {
            return Err(E::NoReply);
        }
        match link.read(&mut buffer) {
            Ok(0) => return Err(E::Network),
            Ok(read) => stream.bytes.extend_from_slice(&buffer[..read]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                ) =>
            {
                if request_at.is_some_and(|at: Instant| at.elapsed() >= REPEAT_AFTER)
                    && stream.bytes.is_empty()
                {
                    request(link, sn, transfer.wanted, 0)?;
                    request_at = Some(Instant::now());
                }
                continue;
            }
            Err(_) => return Err(E::Network),
        }

        let mut consumed = 0;
        while let Some((count, frame)) = Stream::frame(&stream.bytes[consumed..])? {
            consumed += count;
            match frame {
                Frame::Ready if request_at.is_none() && transfer.geometry.is_none() => {
                    request(link, sn, transfer.wanted, 0)?;
                    request_at = Some(Instant::now());
                    last_progress = Instant::now();
                }
                Frame::Packet(packet)
                    if packet.sn == sn
                        && packet.number == transfer.wanted
                        && (request_at.is_some() || transfer.geometry.is_some()) =>
                {
                    if !packet.crc_valid() {
                        transfer.damaged += 1;
                        if transfer.damaged == TRIES {
                            return Err(E::Corrupt);
                        }
                        request(link, sn, transfer.wanted, 1)?;
                        request_at = Some(Instant::now());
                        continue;
                    }
                    let probe_only =
                        packet.number == 1 && import.offset() >= packet.data.len() as u64;
                    if transfer.accept(session, import, packet)? {
                        return Ok(());
                    }
                    request_at = if probe_only {
                        request(link, sn, transfer.wanted, 0)?;
                        Some(Instant::now())
                    } else {
                        None
                    };
                    last_progress = Instant::now();
                }
                _ => {}
            }
        }
        stream.bytes.drain(..consumed);
    }
}

struct Incoming {
    wanted: u64,
    geometry: Option<(u64, u64)>,
    damaged: usize,
}

impl Incoming {
    fn accept(
        &mut self,
        session: &Session,
        import: &mut Import,
        packet: Packet,
    ) -> Result<bool, E> {
        let (width, total) = *self.geometry.get_or_insert_with(|| {
            let width = packet.data.len() as u64;
            (width, import.size().div_ceil(width))
        });
        if packet.total != total || packet.number > total {
            return Err(E::Corrupt);
        }
        let start = (packet.number - 1) * width;
        if packet.data.len() as u64 != width.min(import.size() - start) {
            return Err(E::Corrupt);
        }
        import.accept(session, start, &packet.data)?;
        self.damaged = 0;
        self.wanted = import.offset() / width + 1;
        Ok(packet.number == total)
    }
}

fn request(link: &mut TcpStream, sn: u64, packet: u64, status: u8) -> Result<(), E> {
    link.write_all(wire::file_command("filect", status, sn, packet).as_bytes())
        .map_err(|_| E::Network)
}

enum Frame {
    Ready,
    Other,
    Packet(Packet),
}

#[derive(Default)]
struct Stream {
    bytes: Vec<u8>,
}

impl Stream {
    fn frame(bytes: &[u8]) -> Result<Option<(usize, Frame)>, E> {
        let lead = b"*DEV#";
        if bytes.len() < lead.len() {
            return if lead.starts_with(bytes) {
                Ok(None)
            } else {
                Err(E::Corrupt)
            };
        }
        if !bytes.starts_with(lead) {
            return Err(E::Corrupt);
        }
        let marks = if bytes.starts_with(PACKET_HEAD) { 7 } else { 3 };
        let end = bytes
            .iter()
            .take(HEADER_LIMIT)
            .enumerate()
            .filter(|(_, byte)| **byte == b'#')
            .nth(marks - 1)
            .map(|(index, _)| index + 1);
        let Some(end) = end else {
            return if bytes.len() < HEADER_LIMIT {
                Ok(None)
            } else {
                Err(E::Corrupt)
            };
        };
        let head = &bytes[..end];
        if marks != 7 {
            return Ok(Some((
                end,
                if head == GREETING {
                    Frame::Ready
                } else {
                    Frame::Other
                },
            )));
        }
        let ([sn, total, number, size, crc], _) =
            wire::numbers(head, PACKET_HEAD).ok_or(E::Corrupt)?;
        if size == 0 || size > MAX_PACKET {
            return Err(E::Corrupt);
        }
        let frame_end = end + size as usize;
        let Some(data) = bytes.get(end..frame_end) else {
            return Ok(None);
        };
        let packet = Packet::new(sn, total, number, size, crc, data).map_err(|_| E::Corrupt)?;
        Ok(Some((frame_end, Frame::Packet(packet))))
    }
}
