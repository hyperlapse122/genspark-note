use super::disk::Import;
use crate::{NoteError as E, Recording, Session};
use serde_json::Value;
use std::time::{Duration, Instant};

pub(super) const WAIT_SLICE_MS: u32 = 100;
const LIST_MS: u32 = 3_000;
const PACKET_MS: u32 = 1_500;
pub(super) const QUIET_LIMIT: Duration = Duration::from_secs(5);
pub(super) const TRIES: usize = 4;
const MAX_LIST: u64 = 16 * 1024 * 1024;
pub(super) const MAX_PACKET: u64 = 1024 * 1024;
pub(super) const MAX_SAFE_INTEGER: u64 = (1 << 53) - 1;

pub(super) struct Entry {
    pub(super) file: Recording,
    sn: Option<u64>,
}

impl Entry {
    pub(super) fn lookup(entries: &[Self], expected: &Recording) -> Result<Option<u64>, E> {
        let mut names = entries
            .iter()
            .filter(|entry| entry.file.name == expected.name);
        let Some(entry) = names.next() else {
            return Ok(None);
        };
        let sn = entry.sn.ok_or(E::Corrupt)?;
        if names.next().is_some()
            || entries.iter().filter(|entry| entry.sn == Some(sn)).count() != 1
        {
            return Err(E::Corrupt);
        }
        if &entry.file != expected {
            return Err(E::Changed);
        }
        Ok(Some(sn))
    }
}

pub(super) fn send(session: &Session, frame: impl Into<Vec<u8>>) -> Result<(), E> {
    session.check_cancelled()?;
    session.storage_write(frame.into())
}

/// Waits `ms` for a reply to begin. Once a message is arriving, only a silence of `QUIET_LIMIT` ends the wait.
/// The recorder sends file packets of about 24 KB, and a weak link pauses for more than a second within one.
pub(super) fn wait<T>(
    session: &Session,
    ms: u32,
    mut parse: impl FnMut(&[u8]) -> Option<T>,
) -> Result<Option<T>, E> {
    let mut deadline = Instant::now() + Duration::from_millis(u64::from(ms));
    let mut incoming = session.storage_incoming();
    loop {
        session.check_cancelled()?;
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Ok(None);
        }
        let timeout = (remaining.as_millis() as u32).clamp(1, WAIT_SLICE_MS);
        if let Some(bytes) = session.storage_receive(timeout)? {
            session.check_cancelled()?;
            if let Some(value) = parse(&bytes) {
                return Ok(Some(value));
            }
        }
        let now = session.storage_incoming();
        if now.is_some() && now != incoming {
            deadline = deadline.max(Instant::now() + QUIET_LIMIT);
        }
        incoming = now;
    }
}

pub(super) fn capacity(session: &Session) -> Result<(u64, u64), E> {
    for _ in 0..TRIES {
        send(session, "*APP#mem#")?;
        if let Some(capacity) = wait(session, LIST_MS, |frame| {
            let ([free, total], data) = numbers(frame, b"*DEV#mem#")?;
            (data.is_empty() && total > 0 && free <= total).then_some((free, total))
        })? {
            return Ok(capacity);
        }
        session.storage_discard_fragment();
    }
    Err(E::NoReply)
}

pub(super) fn list(session: &Session) -> Result<Vec<Entry>, E> {
    let mut announcement = None;
    for _ in 0..TRIES {
        send(session, "*APP#getlist#")?;
        announcement = wait(session, LIST_MS, |frame| {
            let (fields, data) = numbers::<2>(frame, b"*DEV#flist#")?;
            data.is_empty().then_some(fields)
        })?;
        if announcement.is_some() {
            break;
        }
        session.storage_discard_fragment();
    }
    let [size, total] = announcement.ok_or(E::NoReply)?;
    if size > MAX_LIST || total > size || (size > 0 && total == 0) {
        return Err(E::Corrupt);
    }
    if size == 0 {
        return Ok(Vec::new());
    }

    let mut list = Vec::with_capacity(size as usize);
    for number in 1..=total {
        let packet = receive_packet(
            session,
            |status| format!("*APP#listreq#{status}#{number}#"),
            |frame| {
                let ([got, size, crc], data) = numbers(frame, b"*DEV#listreq#")?;
                (got == number).then(|| Packet::new(0, total, got, size, crc, data))
            },
        )?;
        if list.len() + packet.data.len() > size as usize {
            return Err(E::Corrupt);
        }
        list.extend(packet.data);
    }
    send(session, "*APP#listreq#0#0#")?;
    if list.len() != size as usize {
        return Err(E::Corrupt);
    }
    parse_list(&list)
}

fn parse_list(bytes: &[u8]) -> Result<Vec<Entry>, E> {
    let list: Vec<Value> = serde_json::from_slice(bytes).map_err(|_| E::Corrupt)?;
    list.iter()
        .map(|entry| {
            let name = entry
                .get("name")
                .and_then(Value::as_str)
                .ok_or(E::Corrupt)?;
            if name.is_empty() {
                return Err(E::Corrupt);
            }
            let file = parse_metadata(entry, name).unwrap_or_else(|| Recording {
                name: name.to_owned(),
                size: 0,
                start: 0,
                end: 0,
                crc: None,
            });
            Ok(Entry {
                file,
                sn: uint(entry.get("sn")),
            })
        })
        .collect()
}

fn parse_metadata(entry: &Value, name: &str) -> Option<Recording> {
    let crc = match entry.get("crc") {
        None | Some(Value::Null) => None,
        value => Some(u32::try_from(uint(value)?).ok()?),
    };
    Some(Recording {
        name: name.to_owned(),
        size: uint(entry.get("size"))?,
        start: uint(entry.get("start_time"))?,
        end: uint(entry.get("end_time"))?,
        crc,
    })
}

fn uint(value: Option<&Value>) -> Option<u64> {
    let value = value?;
    let number = match value {
        Value::String(text) => decimal(text.as_bytes())?,
        Value::Number(number) => number.as_u64()?,
        _ => return None,
    };
    (number <= MAX_SAFE_INTEGER).then_some(number)
}

pub(super) fn decimal(bytes: &[u8]) -> Option<u64> {
    if bytes.is_empty() || !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(bytes).ok()?.parse().ok()
}

pub(super) fn numbers<'a, const N: usize>(
    frame: &'a [u8],
    prefix: &[u8],
) -> Option<([u64; N], &'a [u8])> {
    let mut fields = frame.strip_prefix(prefix)?;
    let mut result = [0; N];
    for value in &mut result {
        let end = fields.iter().position(|&byte| byte == b'#')?;
        *value = decimal(&fields[..end])?;
        fields = &fields[end + 1..];
    }
    Some((result, fields))
}

pub(super) struct Packet {
    pub(super) sn: u64,
    pub(super) total: u64,
    pub(super) number: u64,
    crc: u32,
    pub(super) data: Vec<u8>,
}

impl Packet {
    pub(super) fn new(
        sn: u64,
        total: u64,
        number: u64,
        size: u64,
        crc: u64,
        data: &[u8],
    ) -> Result<Self, u8> {
        if size == 0 || size > MAX_PACKET || data.len() as u64 != size {
            return Err(2);
        }
        let crc = u32::try_from(crc).map_err(|_| 2)?;
        Ok(Self {
            sn,
            total,
            number,
            crc,
            data: data.to_vec(),
        })
    }

    pub(super) fn crc_valid(&self) -> bool {
        crc32fast::hash(&self.data) == self.crc
    }
}

fn receive_packet(
    session: &Session,
    request: impl Fn(u8) -> String,
    parse: impl Fn(&[u8]) -> Option<Result<Packet, u8>>,
) -> Result<Packet, E> {
    let mut status = 0;
    let mut damaged = false;
    for _ in 0..TRIES {
        send(session, request(status))?;
        status = match wait(session, PACKET_MS, &parse) {
            Ok(Some(Ok(packet))) if packet.crc_valid() => return Ok(packet),
            Ok(Some(Ok(_))) => {
                damaged = true;
                1
            }
            Ok(Some(Err(status))) => {
                damaged = true;
                status
            }
            Ok(None) => {
                session.storage_discard_fragment();
                2
            }
            Err(E::Corrupt) => {
                session.storage_discard_fragment();
                damaged = true;
                2
            }
            Err(error) => return Err(error),
        };
    }
    Err(if damaged { E::Corrupt } else { E::NoReply })
}

fn ble_packet(session: &Session, sn: u64, number: u64) -> Result<Packet, E> {
    receive_packet(
        session,
        |status| file_command("opusfile", status, sn, number),
        |frame| {
            let ([source, total, got, size, crc], data) = numbers(frame, b"*DEV#opusfile#")?;
            (source == sn && got == number)
                .then(|| Packet::new(source, total, got, size, crc, data))
        },
    )
}

pub(super) fn file_command(command: &str, status: u8, sn: u64, number: u64) -> String {
    format!("*APP#{command}#{status}#{sn}#{number}#0#0#")
}

pub(super) fn ble_file(session: &Session, sn: u64, import: &mut Import) -> Result<(), E> {
    let first = ble_packet(session, sn, 1)?;
    let width = first.data.len() as u64;
    let total = import.size().div_ceil(width);
    let mut number = import.offset() / width + 1;
    if first.total != total || number > total {
        return Err(E::Corrupt);
    }
    let mut held = Some(first);
    while number <= total {
        let packet = match held.take() {
            Some(first) if number == 1 => first,
            _ => ble_packet(session, sn, number)?,
        };
        let start = (number - 1) * width;
        let expected = width.min(import.size() - start);
        if packet.total != total || packet.data.len() as u64 != expected {
            return Err(E::Corrupt);
        }
        import.accept(session, start, &packet.data)?;
        number += 1;
    }
    // Packet 0 ends the exchange. The copy is already durable.
    let _ = session.storage_write(file_command("opusfile", 0, sn, 0).into_bytes());
    Ok(())
}
