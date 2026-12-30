use serde::{Deserialize, Serialize};

uniffi::setup_scaffolding!();

mod protocol;
mod session;
mod storage;
pub use session::{Clock, Session};
pub use storage::note_request_id;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum NoteError {
    #[error("Invalid credentials, owner, file or argument")]
    InvalidInput,
    #[error("Permission or consent required")]
    Permission,
    #[error("Incompatible recorder or write limit")]
    Incompatible,
    #[error("Recorder rejected authentication or binding")]
    RejectedKey,
    #[error("Recorder did not reply")]
    NoReply,
    #[error("No audio arrived")]
    NoAudio,
    #[error("Connection lost")]
    Disconnected,
    #[error("Another operation is in progress")]
    Busy,
    #[error("Operation cancelled")]
    Cancelled,
    #[error("Recording changed")]
    Changed,
    #[error("Invalid frame or corrupt data")]
    Corrupt,
    #[error("No verified local copy")]
    Unverified,
    #[error("Outcome unknown. Check the device before retrying")]
    UnknownOutcome,
    #[error("Network unavailable")]
    Network,
    #[error("Local file operation failed")]
    Io,
}

impl From<uniffi::UnexpectedUniFFICallbackError> for NoteError {
    fn from(_: uniffi::UnexpectedUniFFICallbackError) -> Self {
        Self::Disconnected
    }
}

#[derive(Clone, uniffi::Record)]
pub struct ScanResult {
    pub handle: String,
    pub name: String,
    pub manufacturer: Vec<u8>,
    pub rssi: i32,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Device {
    pub handle: String,
    pub address: String,
    pub sku: String,
    pub protocol: u8,
    pub abilities: u32,
    pub bound: bool,
    pub rssi: i32,
}

#[uniffi::export]
pub fn parse_device(scan: ScanResult) -> Result<Device, NoteError> {
    let b = &scan.manufacturer;
    if scan.name != "SecondBrain Note"
        || scan.handle.is_empty()
        || b.len() < 25
        || &b[23..25] != b"NV"
        || b[20] < 21
        || !b[..3].iter().all(|v| (32..=126).contains(v))
    {
        return Err(NoteError::Incompatible);
    }
    Ok(Device {
        handle: scan.handle,
        address: b[3..9]
            .iter()
            .map(|v| format!("{v:02X}"))
            .collect::<Vec<_>>()
            .join(":"),
        sku: String::from_utf8_lossy(&b[..3]).into_owned(),
        protocol: b[20],
        abilities: u32::from_be_bytes(b[16..20].try_into().unwrap()),
        bound: b[15] & 0x40 != 0,
        rssi: scan.rssi,
    })
}

#[uniffi::export(rust, foreign)]
pub trait Transport: Send + Sync {
    fn scan(&self, timeout_ms: u32) -> Result<Vec<ScanResult>, NoteError>;
    fn connect(&self, handle: String) -> Result<u32, NoteError>;
    fn write(&self, data: Vec<u8>) -> Result<(), NoteError>;
    fn receive(&self, timeout_ms: u32) -> Result<Option<Vec<u8>>, NoteError>;
    fn battery(&self) -> Option<u8>;
    fn info(&self) -> Option<String>;
    fn disconnect(&self);
    fn join_wifi(&self, ssid: String, password: String) -> Result<(), NoteError>;
    fn leave_wifi(&self) -> Result<(), NoteError>;
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, uniffi::Record)]
pub struct Recording {
    pub name: String,
    pub size: u64,
    pub start: u64,
    pub end: u64,
    pub crc: Option<u32>,
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct Inventory {
    pub free_kb: u64,
    pub total_kb: u64,
    pub files: Vec<Recording>,
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct Snapshot {
    pub connected: bool,
    pub battery: Option<u8>,
    pub label: Option<String>,
    pub phase: String,
    pub quality: u8,
    pub file: Option<String>,
    pub packets: u64,
    pub progress: u64,
    pub restore_failed: bool,
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct NoteEvent {
    pub sequence: u64,
    pub kind: String,
    pub snapshot: Snapshot,
    pub audio: Vec<Vec<u8>>,
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct ImportResult {
    pub raw_path: String,
    pub ogg_path: Option<String>,
    pub size: u64,
    pub verified: bool,
    pub restore_failed: bool,
}
