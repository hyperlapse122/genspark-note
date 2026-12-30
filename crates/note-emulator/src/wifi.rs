use std::{io, sync::Arc};

use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    task::{JoinHandle, JoinSet},
};

use crate::{
    bind,
    model::{consume, packet_at, packet_header},
    Shared,
};

const MAX_COMMAND: usize = 96;

pub(crate) struct AccessPoint {
    pub(crate) port: u16,
    listener: JoinHandle<()>,
}

impl Drop for AccessPoint {
    fn drop(&mut self) {
        self.listener.abort();
    }
}

pub(crate) fn open(note: Shared) -> io::Result<AccessPoint> {
    let (listener, port) = bind(0)?;
    let listener = TcpListener::from_std(listener)?;
    let listener = tokio::spawn(async move {
        let mut clients = JoinSet::new();
        loop {
            tokio::select! {
                accepted = listener.accept() => {
                    let Ok((socket, _)) = accepted else {
                        break;
                    };
                    let note = note.clone();
                    clients.spawn(async move { let _ = serve(socket, note).await; });
                }
                _ = clients.join_next(), if !clients.is_empty() => {}
            }
        }
    });
    Ok(AccessPoint { port, listener })
}

enum Command {
    Transfer { serial: usize, packet: usize },
    Cancel,
    Off,
}

#[derive(Default)]
struct Parser {
    frame: Vec<u8>,
    marks: usize,
}

impl Parser {
    fn push(&mut self, byte: u8) -> io::Result<Option<Command>> {
        self.frame.push(byte);
        let head = &self.frame[..self.frame.len().min(5)];
        if !b"*APP#".starts_with(head) || self.frame.len() > MAX_COMMAND {
            return Err(invalid_command());
        }
        if byte != b'#' {
            return Ok(None);
        }
        self.marks += 1;
        if self.marks < 3 || (self.frame.starts_with(b"*APP#filect#") && self.marks < 7) {
            return Ok(None);
        }
        let frame = std::str::from_utf8(&self.frame).map_err(|_| invalid_command())?;
        let command = match frame {
            "*APP#filecmd#0#" => Command::Cancel,
            "*APP#wifi#0#" => Command::Off,
            _ => {
                let parts: Vec<_> = frame.split('#').collect();
                let ["*APP", "filect", status, serial, packet, delete, offset, ""] =
                    parts.as_slice()
                else {
                    return Err(invalid_command());
                };
                if [status, serial, packet, delete, offset]
                    .iter()
                    .any(|field| {
                        field.is_empty() || !field.bytes().all(|byte| byte.is_ascii_digit())
                    })
                {
                    return Err(invalid_command());
                }
                Command::Transfer {
                    serial: serial.parse().map_err(|_| invalid_command())?,
                    packet: packet
                        .parse::<usize>()
                        .map_err(|_| invalid_command())?
                        .max(1),
                }
            }
        };
        self.frame.clear();
        self.marks = 0;
        Ok(Some(command))
    }
}

fn invalid_command() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "Invalid Note TCP command.")
}

struct Transfer {
    serial: usize,
    bytes: Arc<[u8]>,
    next: usize,
    total: usize,
    sent: usize,
    packet_bytes: usize,
    disconnect_after: Option<usize>,
    stall_after: Option<usize>,
}

impl Transfer {
    fn new(note: &Shared, serial: usize, packet: usize) -> Option<Self> {
        let mut note = note.lock().unwrap();
        if consume(&mut note.faults.ignored_wifi_requests) {
            return None;
        }
        let bytes = note.wifi_file(serial)?;
        let packet_bytes = note.wifi_bytes;
        let total = bytes.len().div_ceil(packet_bytes);
        Some(Self {
            serial,
            bytes,
            next: packet,
            total,
            sent: 0,
            packet_bytes,
            disconnect_after: note.faults.disconnect_wifi_after_packets,
            stall_after: note.faults.stall_wifi_after_packets,
        })
    }

    fn packet(&mut self, note: &Shared) -> Option<Vec<u8>> {
        let body = packet_at(&self.bytes, self.packet_bytes, self.next)?;
        let mut message =
            packet_header("filect", self.serial, self.total, self.next, body).into_bytes();
        let head_len = message.len();
        message.extend_from_slice(body);
        if consume(&mut note.lock().unwrap().faults.damaged_wifi_packets) {
            message[head_len] ^= 0xff;
        }
        self.next += 1;
        self.sent += 1;
        Some(message)
    }
}

async fn serve(mut socket: TcpStream, note: Shared) -> io::Result<()> {
    socket.set_nodelay(true)?;
    let (mut reader, mut writer) = socket.split();
    writer.write_all(b"*DEV#filecmd#1#").await?;

    let mut parser = Parser::default();
    let mut transfer: Option<Transfer> = None;
    let mut input = [0; 1024];
    let mut pending = Vec::new();
    let mut written = 0;

    loop {
        if written == pending.len() {
            pending.clear();
            written = 0;
            if let Some(transfer) = transfer.as_mut() {
                if transfer.disconnect_after == Some(transfer.sent) {
                    return Ok(());
                }
                if transfer.stall_after != Some(transfer.sent) {
                    pending = transfer.packet(&note).unwrap_or_default();
                }
            }
        }

        tokio::select! {
            biased;
            count = reader.read(&mut input) => {
                let count = count?;
                if count == 0 {
                    return Ok(());
                }
                for &byte in &input[..count] {
                    transfer = match parser.push(byte)? {
                        Some(Command::Transfer { serial, packet }) => Transfer::new(&note, serial, packet),
                        Some(Command::Cancel) => None,
                        Some(Command::Off) => {
                            note.lock().unwrap().stop_wifi();
                            return Ok(());
                        }
                        None => continue,
                    };
                    if written == 0 {
                        pending.clear();
                    }
                }
            }
            count = writer.write(&pending[written..]), if written < pending.len() => {
                let count = count?;
                if count == 0 {
                    return Ok(());
                }
                written += count;
            }
        }
    }
}
