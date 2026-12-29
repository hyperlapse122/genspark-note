use std::{
    collections::{BTreeMap, VecDeque},
    io::ErrorKind,
    net::{SocketAddr, TcpStream},
    time::{Duration, Instant},
};

use base64::{engine::general_purpose::STANDARD, Engine};
use serde::Deserialize;
use serde_json::{json, Value};
use tungstenite::{
    client::{client_with_config, IntoClientRequest},
    http::HeaderValue,
    protocol::WebSocketConfig,
    Error, Message, WebSocket,
};

use crate::{BridgeError, BridgeScan};

pub(crate) const COMMAND: &str = "06068d1c-6b97-11ef-b864-0241ac120002";
const NOTIFY: &str = "06068d2c-6b97-11ef-b864-0242ac120002";
pub(crate) const INFO: &str = "06068d3c-6b97-11ef-b864-0243ac120002";
pub(crate) const BATTERY: &str = "2a19";
pub(crate) const IO_TIMEOUT: Duration = Duration::from_secs(5);
pub(crate) const MAX_MESSAGE: usize = 64 * 1024;
const MAX_QUEUED_BYTES: usize = 4 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(untagged)]
enum Packet {
    Event(Event),
    Reply(Reply),
}

#[derive(Deserialize)]
#[serde(tag = "event", rename_all = "camelCase")]
enum Event {
    Advertisement {
        handle: String,
        name: String,
        data: String,
        rssi: i32,
    },
    Notification {
        connection: u32,
        characteristic: String,
        data: String,
    },
    Disconnected {
        connection: u32,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Reply {
    id: u64,
    error: Option<String>,
    connection: Option<u32>,
    max_write: Option<u32>,
    pub(crate) data: Option<String>,
}

struct Link {
    id: u32,
    notifications: VecDeque<Vec<u8>>,
    queued_bytes: usize,
}

pub(crate) struct Connection {
    ws: WebSocket<TcpStream>,
    next_id: u64,
    scan: Option<BTreeMap<String, BridgeScan>>,
    link: Option<Link>,
}

impl Connection {
    pub(crate) fn open(
        address: SocketAddr,
        authorization: HeaderValue,
    ) -> Result<Self, BridgeError> {
        let mut request = format!("ws://{address}/")
            .into_client_request()
            .map_err(|_| BridgeError::Connection)?;
        request.headers_mut().insert("Authorization", authorization);
        let stream = TcpStream::connect_timeout(&address, IO_TIMEOUT)
            .map_err(|_| BridgeError::Connection)?;
        stream
            .set_read_timeout(Some(IO_TIMEOUT))
            .map_err(|_| BridgeError::Connection)?;
        stream
            .set_write_timeout(Some(IO_TIMEOUT))
            .map_err(|_| BridgeError::Connection)?;
        let config = WebSocketConfig::default()
            .max_message_size(Some(MAX_MESSAGE))
            .max_frame_size(Some(MAX_MESSAGE));
        let (ws, _) = client_with_config(request, stream, Some(config))
            .map_err(|_| BridgeError::Connection)?;
        Ok(Self {
            ws,
            next_id: 1,
            scan: None,
            link: None,
        })
    }

    pub(crate) fn scan(&mut self, timeout_ms: u32) -> Result<Vec<BridgeScan>, BridgeError> {
        self.scan = Some(BTreeMap::new());
        self.request(json!({ "op": "scan" }))?;
        let deadline = deadline(timeout_ms);
        while let Some(packet) = self.read_before(deadline)? {
            if let Packet::Event(event) = packet {
                self.handle(event)?;
            }
        }
        self.request(json!({ "op": "stopScan" }))?;
        Ok(self
            .scan
            .take()
            .into_iter()
            .flat_map(BTreeMap::into_values)
            .collect())
    }

    pub(crate) fn connect(&mut self, handle: String) -> Result<u32, BridgeError> {
        self.disconnect()?;
        let reply = self.request(json!({ "op": "connect", "handle": handle }))?;
        let id = reply.connection.ok_or(BridgeError::Connection)?;
        let max_write = reply
            .max_write
            .filter(|size| *size > 0)
            .ok_or(BridgeError::Connection)?;
        self.link = Some(Link {
            id,
            notifications: VecDeque::new(),
            queued_bytes: 0,
        });
        self.gatt(json!({ "op": "subscribe", "characteristic": NOTIFY }))?;
        Ok(max_write)
    }

    pub(crate) fn disconnect(&mut self) -> Result<(), BridgeError> {
        if let Some(link) = self.link.take() {
            self.request(json!({ "op": "disconnect", "connection": link.id }))?;
        }
        Ok(())
    }

    pub(crate) fn gatt(&mut self, mut request: Value) -> Result<Reply, BridgeError> {
        let link = self.link.as_ref().ok_or(BridgeError::Connection)?;
        request["connection"] = json!(link.id);
        let reply = self.request(request)?;
        self.link.as_ref().ok_or(BridgeError::Connection)?;
        Ok(reply)
    }

    pub(crate) fn receive(&mut self, timeout_ms: u32) -> Result<Option<Vec<u8>>, BridgeError> {
        let deadline = deadline(timeout_ms);
        loop {
            let link = self.link.as_mut().ok_or(BridgeError::Connection)?;
            if let Some(data) = link.notifications.pop_front() {
                link.queued_bytes -= data.len().max(1);
                return Ok(Some(data));
            }
            match self.read_before(deadline)? {
                Some(Packet::Event(event)) => self.handle(event)?,
                Some(Packet::Reply(_)) => {}
                None => return Ok(None),
            }
        }
    }

    fn request(&mut self, mut request: Value) -> Result<Reply, BridgeError> {
        let id = self.next_id;
        self.next_id += 1;
        request["id"] = json!(id);
        let data = request.to_string();
        if data.len() > MAX_MESSAGE {
            return Err(BridgeError::Connection);
        }
        self.ws
            .send(Message::Text(data.into()))
            .map_err(|_| BridgeError::Connection)?;
        let deadline = Instant::now() + IO_TIMEOUT;
        while let Some(packet) = self.read_before(deadline)? {
            match packet {
                Packet::Reply(reply) if reply.id == id => {
                    return if reply.error.is_none() {
                        Ok(reply)
                    } else {
                        Err(BridgeError::Connection)
                    };
                }
                Packet::Reply(_) => {}
                Packet::Event(event) => self.handle(event)?,
            }
        }
        Err(BridgeError::Connection)
    }

    fn read_before(&mut self, deadline: Instant) -> Result<Option<Packet>, BridgeError> {
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Ok(None);
            }
            self.ws
                .get_ref()
                .set_read_timeout(Some(remaining))
                .map_err(|_| BridgeError::Connection)?;
            match self.ws.read() {
                Ok(Message::Text(text)) => {
                    return serde_json::from_str(&text)
                        .map(Some)
                        .map_err(|_| BridgeError::Connection);
                }
                Ok(Message::Ping(_) | Message::Pong(_)) => {}
                Err(Error::Io(error))
                    if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
                {
                    return Ok(None);
                }
                _ => return Err(BridgeError::Connection),
            }
        }
    }

    fn handle(&mut self, event: Event) -> Result<(), BridgeError> {
        match event {
            Event::Advertisement {
                handle,
                name,
                data,
                rssi,
            } => {
                if let Some(scan) = &mut self.scan {
                    let manufacturer =
                        STANDARD.decode(data).map_err(|_| BridgeError::Connection)?;
                    scan.insert(
                        handle.clone(),
                        BridgeScan {
                            handle,
                            name,
                            manufacturer,
                            rssi,
                        },
                    );
                }
            }
            Event::Notification {
                connection,
                characteristic,
                data,
            } if characteristic == NOTIFY => {
                if let Some(link) = self.link.as_mut().filter(|link| link.id == connection) {
                    let data = STANDARD.decode(data).map_err(|_| BridgeError::Connection)?;
                    link.queued_bytes += data.len().max(1);
                    if link.queued_bytes > MAX_QUEUED_BYTES {
                        return Err(BridgeError::Connection);
                    }
                    link.notifications.push_back(data);
                }
            }
            Event::Disconnected { connection } => {
                if self.link.as_ref().is_some_and(|link| link.id == connection) {
                    self.link = None;
                }
            }
            Event::Notification { .. } => {}
        }
        Ok(())
    }
}

fn deadline(timeout_ms: u32) -> Instant {
    Instant::now() + Duration::from_millis(u64::from(timeout_ms.max(1)))
}
