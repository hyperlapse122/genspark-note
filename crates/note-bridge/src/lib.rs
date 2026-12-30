//! Synchronous test client for the Note emulator's local GATT bridge.

mod wire;

use std::{
    fmt,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::{Arc, Mutex},
};

use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use tungstenite::http::{HeaderValue, Uri};
use wire::{Connection, IO_TIMEOUT, MAX_MESSAGE};

uniffi::setup_scaffolding!();

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Error)]
pub enum BridgeError {
    Connection,
}

impl fmt::Display for BridgeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Could not communicate with the Note emulator.")
    }
}

impl std::error::Error for BridgeError {}

#[derive(Clone, Debug, uniffi::Record)]
pub struct BridgeScan {
    pub handle: String,
    pub name: String,
    pub manufacturer: Vec<u8>,
    pub rssi: i32,
}

#[derive(uniffi::Object)]
pub struct Bridge {
    address: SocketAddr,
    authorization: HeaderValue,
    http: ureq::Agent,
    connection: Mutex<Option<Connection>>,
    _model: Option<note_emulator::Server>,
}

#[uniffi::export]
impl Bridge {
    #[uniffi::constructor]
    pub fn new(url: String, token: String) -> Result<Arc<Self>, BridgeError> {
        let model = if url == "mock://local" && token.is_empty() {
            Some(note_emulator::start().map_err(|_| BridgeError::Connection)?)
        } else {
            None
        };
        let (url, token) = match &model {
            Some(host) => (host.url(), host.token()),
            None => (url, token),
        };
        let address = local_address(&url)?;
        if token.is_empty() || token.trim() != token {
            return Err(BridgeError::Connection);
        }
        let mut authorization = HeaderValue::from_str(&format!("Bearer {token}"))
            .map_err(|_| BridgeError::Connection)?;
        if authorization.to_str().is_err() {
            return Err(BridgeError::Connection);
        }
        authorization.set_sensitive(true);
        let http = ureq::Agent::config_builder()
            .proxy(None)
            .max_redirects(0)
            .timeout_global(Some(IO_TIMEOUT))
            .build()
            .into();
        Ok(Arc::new(Self {
            address,
            authorization,
            http,
            connection: Mutex::new(None),
            _model: model,
        }))
    }

    pub fn scan(&self, timeout_ms: u32) -> Result<Vec<BridgeScan>, BridgeError> {
        self.with_connection(true, |connection| connection.scan(timeout_ms))
    }

    pub fn connect(&self, handle: String) -> Result<u32, BridgeError> {
        self.with_connection(true, |connection| connection.connect(handle))
    }

    pub fn write(&self, data: Vec<u8>) -> Result<(), BridgeError> {
        if data.len() >= MAX_MESSAGE {
            return Err(BridgeError::Connection);
        }
        self.with_connection(false, |connection| {
            connection.gatt(json!({
                "op": "write",
                "characteristic": wire::COMMAND,
                "data": STANDARD.encode(data),
            }))?;
            Ok(())
        })
    }

    pub fn receive(&self, timeout_ms: u32) -> Result<Option<Vec<u8>>, BridgeError> {
        let notification =
            self.with_connection(false, |connection| connection.receive(timeout_ms))?;
        if cfg!(target_os = "android") && self.address.ip() == Ipv4Addr::new(10, 0, 2, 2) {
            return Ok(notification.map(android_host_address));
        }
        Ok(notification)
    }

    pub fn battery(&self) -> Option<u8> {
        self.read(wire::BATTERY)?.first().copied()
    }

    pub fn info(&self) -> Option<String> {
        String::from_utf8(self.read(wire::INFO)?).ok()
    }

    pub fn disconnect(&self) {
        if let Ok(mut socket) = self.connection.lock() {
            if let Some(mut connection) = socket.take() {
                let _ = connection.disconnect();
            }
        }
    }

    /// The emulator's access point is already reachable through the host.
    pub fn join_wifi(&self, ssid: String, password: String) -> Result<(), BridgeError> {
        let _ = (ssid, password);
        Ok(())
    }

    pub fn leave_wifi(&self) -> Result<(), BridgeError> {
        Ok(())
    }

    /// Sends a JSON control command. A failed request returns a JSON error object.
    pub fn control(&self, json: String) -> String {
        if json.len() > MAX_MESSAGE {
            return control_error();
        }
        let response = self
            .http
            .post(format!("http://{}/control", self.address))
            .header("Authorization", self.authorization.clone())
            .header("Content-Type", "application/json")
            .send(json.as_bytes());
        read_http(response, Value::is_object)
    }

    /// Fetches the emulator's JSON status. A failed request returns a JSON error object.
    pub fn status(&self) -> String {
        let response = self
            .http
            .get(format!("http://{}/status", self.address))
            .header("Authorization", self.authorization.clone())
            .call();
        read_http(response, Value::is_object)
    }

    /// Fetches events after a sequence number, or a JSON error object on failure.
    pub fn events(&self, since: u64) -> String {
        let response = self
            .http
            .get(format!("http://{}/events?since={since}", self.address))
            .header("Authorization", self.authorization.clone())
            .call();
        read_http(response, Value::is_array)
    }
}

impl Bridge {
    fn with_connection<T>(
        &self,
        open: bool,
        operation: impl FnOnce(&mut Connection) -> Result<T, BridgeError>,
    ) -> Result<T, BridgeError> {
        let mut slot = self
            .connection
            .lock()
            .map_err(|_| BridgeError::Connection)?;
        let mut connection = match slot.take() {
            Some(connection) => connection,
            None if open => Connection::open(self.address, self.authorization.clone())?,
            None => return Err(BridgeError::Connection),
        };
        let result = operation(&mut connection);
        if result.is_ok() {
            *slot = Some(connection);
        }
        result
    }

    fn read(&self, characteristic: &str) -> Option<Vec<u8>> {
        self.with_connection(false, |connection| {
            let reply =
                connection.gatt(json!({ "op": "read", "characteristic": characteristic }))?;
            STANDARD
                .decode(reply.data.ok_or(BridgeError::Connection)?)
                .map_err(|_| BridgeError::Connection)
        })
        .ok()
    }
}

fn android_host_address(frame: Vec<u8>) -> Vec<u8> {
    if let Some(rest) = frame.strip_prefix(b"*DEV#wifi#1#127.0.0.1#") {
        return [b"*DEV#wifi#1#10.0.2.2#".as_slice(), rest].concat();
    }
    frame
}

fn local_address(url: &str) -> Result<SocketAddr, BridgeError> {
    let uri: Uri = url.parse().map_err(|_| BridgeError::Connection)?;
    if uri.scheme_str() != Some("ws")
        || uri.path() != "/"
        || uri.query().is_some()
        || url.contains(['@', '#'])
    {
        return Err(BridgeError::Connection);
    }
    let host = uri.host().ok_or(BridgeError::Connection)?;
    let ip = if host.eq_ignore_ascii_case("localhost") {
        IpAddr::V4(Ipv4Addr::LOCALHOST)
    } else {
        host.trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<IpAddr>()
            .map_err(|_| BridgeError::Connection)?
    };
    // Android's emulator maps this address to the host's IPv4 loopback interface.
    let android_host = cfg!(target_os = "android") && ip == Ipv4Addr::new(10, 0, 2, 2);
    if !ip.is_loopback() && !android_host {
        return Err(BridgeError::Connection);
    }
    Ok(SocketAddr::new(ip, uri.port_u16().unwrap_or(80)))
}

fn read_http(
    response: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
    expected: fn(&Value) -> bool,
) -> String {
    let Ok(mut response) = response else {
        return control_error();
    };
    if !response.status().is_success() {
        return control_error();
    }
    match response.body_mut().read_to_string() {
        Ok(body) if serde_json::from_str::<Value>(&body).is_ok_and(|value| expected(&value)) => {
            body
        }
        _ => control_error(),
    }
}

fn control_error() -> String {
    r#"{"error":"Could not complete the emulator request."}"#.into()
}
