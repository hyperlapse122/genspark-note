use std::{
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::Duration,
};

use axum::{
    body::{self, Body},
    extract::{
        ws::{CloseFrame, Message, WebSocket},
        FromRequestParts, Request, State, WebSocketUpgrade,
    },
    http::{header, Method, StatusCode},
    response::{IntoResponse, Response},
    Router,
};
use base64::Engine;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use tokio::{
    sync::{mpsc, watch},
    time::Interval,
};

use crate::{
    control,
    model::{COMMAND, NOTIFY},
    wifi, Shared, MAX_MESSAGE,
};

const MAX_SAFE_ID: i64 = 9_007_199_254_740_991;

struct Bridge {
    note: Shared,
    token: [u8; 32],
    next_socket: AtomicU64,
}

pub(crate) fn router(note: Shared, token: [u8; 32]) -> Router {
    Router::new().fallback(request).with_state(Arc::new(Bridge {
        note,
        token,
        next_socket: AtomicU64::new(1),
    }))
}

async fn request(State(bridge): State<Arc<Bridge>>, request: Request<Body>) -> Response {
    let (mut parts, body) = request.into_parts();
    let query = form_urlencoded::parse(parts.uri.query().unwrap_or_default().as_bytes());
    let bearer = parts
        .headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .filter(|value| !value.is_empty());
    let parameter = || {
        query
            .clone()
            .find(|(key, _)| key == "token")
            .map(|(_, value)| value)
    };
    let supplied = bearer.map(std::borrow::Cow::Borrowed).or_else(parameter);
    let allowed = supplied.is_some_and(|token| {
        let digest: [u8; 32] = Sha256::digest(token.as_bytes()).into();
        bool::from(digest.ct_eq(&bridge.token))
    });
    if !allowed {
        return error(StatusCode::UNAUTHORIZED, "Missing or wrong token.");
    }

    if parts.headers.contains_key(header::UPGRADE) {
        return match WebSocketUpgrade::from_request_parts(&mut parts, &()).await {
            Ok(ws) => ws
                .max_frame_size(MAX_MESSAGE)
                .max_message_size(MAX_MESSAGE)
                .on_upgrade(move |socket| serve(bridge, socket)),
            Err(rejection) => rejection.into_response(),
        };
    }

    match (&parts.method, parts.uri.path()) {
        (&Method::GET, "/status") => reply(StatusCode::OK, bridge.note.lock().unwrap().status()),
        (&Method::GET, "/events") => {
            let since = query
                .filter(|(key, _)| key == "since")
                .map(|(_, value)| value)
                .next()
                .map_or(Ok(0), |value| {
                    if value.is_empty() {
                        Ok(0)
                    } else {
                        value.parse()
                    }
                });
            match since {
                Ok(since) => reply(StatusCode::OK, bridge.note.lock().unwrap().events(since)),
                Err(_) => error(
                    StatusCode::BAD_REQUEST,
                    "since must be an unsigned integer.",
                ),
            }
        }
        (&Method::POST, "/control") => {
            let Ok(bytes) = body::to_bytes(body, MAX_MESSAGE).await else {
                return error(
                    StatusCode::BAD_REQUEST,
                    "The request is unreadable or too large.",
                );
            };
            match control(&bridge.note, &bytes) {
                Ok(status) => reply(StatusCode::OK, status),
                Err(message) => error(StatusCode::BAD_REQUEST, message),
            }
        }
        _ => error(StatusCode::NOT_FOUND, "No such route."),
    }
}

fn reply(status: StatusCode, json: Value) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, "application/json")],
        format!("{json}\n"),
    )
        .into_response()
}

fn error(status: StatusCode, message: impl Into<String>) -> Response {
    reply(status, json!({"error": message.into()}))
}

#[derive(Clone)]
pub(crate) struct Outbound {
    queue: mpsc::Sender<Value>,
    full: watch::Sender<bool>,
}

impl Outbound {
    pub(crate) fn push(&self, message: Value) -> bool {
        match self.queue.try_send(message) {
            Ok(()) => true,
            Err(mpsc::error::TrySendError::Full(_)) => {
                self.full.send_replace(true);
                false
            }
            Err(mpsc::error::TrySendError::Closed(_)) => false,
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
enum Operation {
    Scan,
    StopScan,
    Connect {
        handle: String,
    },
    Disconnect {
        connection: u64,
    },
    Subscribe {
        connection: u64,
        characteristic: String,
    },
    Read {
        connection: u64,
        characteristic: String,
    },
    Write {
        connection: u64,
        characteristic: String,
        data: String,
    },
}

struct Client {
    socket: u64,
    next_connection: u64,
    scanning: bool,
    scan_timer: Interval,
    outbound: Outbound,
    note: Shared,
}

async fn serve(bridge: Arc<Bridge>, mut socket: WebSocket) {
    let (queue, mut requests) = mpsc::channel(4096);
    let (full, mut overloaded) = watch::channel(false);
    let mut scan_timer = tokio::time::interval(Duration::from_millis(500));
    scan_timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut client = Client {
        socket: bridge.next_socket.fetch_add(1, Ordering::Relaxed),
        next_connection: 1,
        scanning: false,
        scan_timer,
        outbound: Outbound { queue, full },
        note: bridge.note.clone(),
    };

    loop {
        tokio::select! {
            biased;
            _ = overloaded.changed() => break,
            Some(message) = requests.recv() => {
                let send = socket.send(Message::Text(message.to_string().into()));
                if !matches!(tokio::time::timeout(Duration::from_secs(5), send).await, Ok(Ok(()))) {
                    break;
                }
            }
            message = socket.recv() => {
                let valid = match message {
                    Some(Ok(Message::Text(text))) => client.handle(text.as_bytes()),
                    Some(Ok(Message::Binary(bytes))) => client.handle(&bytes),
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                    _ => break,
                };
                if !valid {
                    let _ = tokio::time::timeout(Duration::from_secs(1), socket.send(Message::Close(Some(CloseFrame {
                        code: 1008,
                        reason: "Send JSON requests with an integer id.".into(),
                    })))).await;
                    break;
                }
            }
            _ = client.scan_timer.tick(), if client.scanning => client.advertise(),
        }
    }
    client.note.lock().unwrap().disconnect(client.socket, None);
}

impl Client {
    fn advertise(&self) {
        if let Some(message) = self.note.lock().unwrap().advertisement() {
            self.outbound.push(message);
        }
    }

    fn handle(&mut self, bytes: &[u8]) -> bool {
        let Ok(json) = serde_json::from_slice::<Value>(bytes) else {
            return false;
        };
        let Some(id) = json
            .get("id")
            .and_then(Value::as_i64)
            .filter(|id| (-MAX_SAFE_ID..=MAX_SAFE_ID).contains(id))
        else {
            return false;
        };
        let operation = match serde_json::from_value::<Operation>(json) {
            Ok(operation) => operation,
            Err(_) => {
                self.outbound
                    .push(json!({"id": id, "error": "Unknown or malformed request."}));
                return true;
            }
        };

        let mut note = self.note.lock().unwrap();
        note.tick();
        let response = match operation {
            Operation::Scan => {
                self.scanning = true;
                self.scan_timer.reset();
                if let Some(message) = note.advertisement() {
                    self.outbound.push(message);
                }
                Ok(json!({}))
            }
            Operation::StopScan => {
                self.scanning = false;
                Ok(json!({}))
            }
            Operation::Connect { handle } if handle != note.handle => {
                Err("The Note is out of range.")
            }
            Operation::Connect { .. } => {
                let connection = self.next_connection;
                let result = note.connect(self.socket, connection, self.outbound.clone());
                result.map(|max_write| {
                    self.next_connection += 1;
                    json!({"connection": connection, "maxWrite": max_write})
                })
            }
            Operation::Disconnect { connection } => {
                note.disconnect(self.socket, Some(connection));
                Ok(json!({}))
            }
            Operation::Subscribe { characteristic, .. } if characteristic != NOTIFY => {
                Err("That characteristic does not notify.")
            }
            Operation::Subscribe { connection, .. } => {
                note.subscribe(self.socket, connection).map(|_| json!({}))
            }
            Operation::Read {
                connection,
                characteristic,
            } => note
                .read(self.socket, connection, &characteristic)
                .map(|data| json!({"data": data})),
            Operation::Write { characteristic, .. } if characteristic != COMMAND => {
                Err("That characteristic cannot be written.")
            }
            Operation::Write {
                connection, data, ..
            } => match decode_gatt(&data) {
                Ok(frame) => match note.check_write(self.socket, connection, &frame) {
                    Ok(()) => {
                        self.outbound.push(json!({"id": id}));
                        note.receive(&frame, || wifi::open(self.note.clone()));
                        return true;
                    }
                    Err(message) => Err(message),
                },
                Err(message) => Err(message),
            },
        };
        let mut answer = response.unwrap_or_else(|message| json!({"error": message}));
        answer["id"] = id.into();
        self.outbound.push(answer);
        true
    }
}

fn decode_gatt(data: &str) -> Result<Vec<u8>, &'static str> {
    use base64::{
        alphabet,
        engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig},
    };
    const GATT_BASE64: GeneralPurpose = GeneralPurpose::new(
        &alphabet::STANDARD,
        GeneralPurposeConfig::new()
            .with_decode_padding_mode(DecodePaddingMode::Indifferent)
            .with_decode_allow_trailing_bits(true),
    );
    let bytes: Vec<_> = data
        .bytes()
        .filter(|byte| !matches!(byte, b' ' | b'\n' | b'\t' | b'\r' | 0x0c))
        .collect();
    GATT_BASE64
        .decode(bytes)
        .map_err(|_| "The GATT value must be Base64.")
}
