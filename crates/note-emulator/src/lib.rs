//! Genspark SecondBrain Note protocol model with a loopback bridge.
//! Each server owns its storage, clock, listeners and connection state.

mod bridge;
mod model;
mod wifi;

use std::{
    io,
    net::{Ipv4Addr, TcpListener},
    sync::{Arc, Mutex},
    thread::{self, JoinHandle},
    time::Duration,
};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::sync::oneshot;

pub use model::{Keys, Recording, TEST_APP_KEY, TEST_AUTH_AES_KEY_HEX};

pub const ADDRESS: &str = "02:00:00:00:00:01";

const HOST: Ipv4Addr = Ipv4Addr::LOCALHOST;
const MAX_MESSAGE: usize = 64 * 1024;

type Shared = Arc<Mutex<model::Note>>;

pub struct Options {
    pub port: u16,
    pub token: Option<String>,
    pub keys: Keys,
    pub address: String,
    pub bound: bool,
    pub battery: u8,
    pub mtu: u16,
    pub capacity_kb: u32,
    pub recordings: Vec<Recording>,
    pub audio: Option<Vec<u8>>,
    pub ble_packet_bytes: usize,
    pub wifi_packet_bytes: usize,
    pub wifi_drops_link: bool,
    pub virtual_time: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            port: 0,
            token: None,
            keys: Keys::public_test(),
            address: ADDRESS.into(),
            bound: true,
            battery: 87,
            mtu: 517,
            capacity_kb: 64_000_000,
            recordings: Vec::new(),
            audio: None,
            ble_packet_bytes: 1024,
            wifi_packet_bytes: 8192,
            wifi_drops_link: true,
            virtual_time: false,
        }
    }
}

pub struct Server {
    note: Shared,
    url: String,
    control_url: String,
    token: String,
    run: Mutex<Option<Running>>,
}

struct Running {
    shutdown: oneshot::Sender<()>,
    thread: JoinHandle<()>,
}

/// Starts a session on an ephemeral loopback port with the public test keys.
pub fn start() -> Result<Server, String> {
    start_with(Options::default())
}

pub fn start_with(mut options: Options) -> Result<Server, String> {
    let token = match options.token.take() {
        Some(token) if token.encode_utf16().count() >= 16 => token,
        Some(_) => return Err("The bridge token needs at least 16 characters.".into()),
        None => {
            let mut bytes = [0; 24];
            getrandom::fill(&mut bytes).map_err(|error| error.to_string())?;
            URL_SAFE_NO_PAD.encode(bytes)
        }
    };
    let port = options.port;
    let note = Arc::new(Mutex::new(model::Note::new(options)?));
    let (listener, port) =
        bind(port).map_err(|error| format!("Could not start the bridge: {error}"))?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?;
    let listener = {
        let _guard = runtime.enter();
        tokio::net::TcpListener::from_std(listener).map_err(|error| error.to_string())?
    };
    let app = bridge::router(note.clone(), Sha256::digest(token.as_bytes()).into());
    let ticker = note.clone();
    let (shutdown, stopped) = oneshot::channel();
    let thread = thread::Builder::new()
        .name("note-emulator".into())
        .spawn(move || {
            runtime.block_on(async move {
                let mut interval = tokio::time::interval(Duration::from_millis(10));
                interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                tokio::select! {
                    _ = stopped => {}
                    _ = axum::serve(listener, app) => {}
                    _ = async {
                        loop {
                            interval.tick().await;
                            ticker.lock().unwrap().tick();
                        }
                    } => {}
                }
            });
        })
        .map_err(|error| error.to_string())?;

    Ok(Server {
        note,
        url: format!("ws://{HOST}:{port}/"),
        control_url: format!("http://{HOST}:{port}/"),
        token,
        run: Mutex::new(Some(Running { shutdown, thread })),
    })
}

impl Server {
    pub fn url(&self) -> String {
        self.url.clone()
    }

    pub fn token(&self) -> String {
        self.token.clone()
    }

    pub fn control_url(&self) -> String {
        self.control_url.clone()
    }

    /// Applies the same JSON command as HTTP POST /control and returns the resulting status.
    pub fn control(&self, json: String) -> Result<String, String> {
        control(&self.note, json.as_bytes()).map(|status| status.to_string())
    }

    pub fn status(&self) -> String {
        self.note.lock().unwrap().status().to_string()
    }

    pub fn events(&self, since: u64) -> String {
        self.note.lock().unwrap().events(since).to_string()
    }

    pub fn recording(&self, name: &str) -> Option<Vec<u8>> {
        self.note.lock().unwrap().recording(name)
    }

    /// Stops listeners and connected sockets and waits for their release.
    pub fn stop(&self) {
        let mut run = self.run.lock().unwrap();
        if let Some(Running { shutdown, thread }) = run.take() {
            self.note.lock().unwrap().close();
            let _ = shutdown.send(());
            let _ = thread.join();
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop();
    }
}

fn control(note: &Shared, body: &[u8]) -> Result<Value, String> {
    if body.len() > MAX_MESSAGE {
        return Err("The request is too large.".into());
    }
    let action = serde_json::from_slice(body)
        .map_err(|error| format!("Invalid control command: {error}"))?;
    note.lock().unwrap().control(action)
}

fn bind(port: u16) -> io::Result<(TcpListener, u16)> {
    let listener = TcpListener::bind((HOST, port))?;
    listener.set_nonblocking(true)?;
    let port = listener.local_addr()?.port();
    Ok((listener, port))
}
