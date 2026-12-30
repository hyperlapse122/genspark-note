//! Native desktop transport for [note_sdk::Session].
#![cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]

mod ble;
mod wifi;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use note_sdk::{NoteError, ScanResult, Transport};

/// One Bluetooth link and at most one temporary Wi-Fi activation.
///
/// Construct and use this transport on a worker thread. Only one process per user can
/// switch networks at a time. A Wi-Fi activation can be recovered after a crash.
pub struct DesktopTransport {
    ble: Mutex<ble::Bluetooth>,
    wifi: Mutex<wifi::Switcher<wifi::SystemWifi>>,
    wifi_cancel: AtomicU64,
}

impl DesktopTransport {
    pub fn new() -> Result<Self, NoteError> {
        Ok(Self {
            ble: Mutex::new(ble::Bluetooth::new()?),
            wifi: Mutex::new(wifi::Switcher::new(
                wifi::state_directory()?,
                Default::default(),
            )),
            wifi_cancel: AtomicU64::new(0),
        })
    }

    /// Restore a previous run's network, if a recovery record exists.
    ///
    /// Call this at startup and report its result separately from any file transfer.
    /// Returns Busy if another transport is currently switching networks.
    pub fn recover_wifi(&self) -> Result<(), NoteError> {
        self.wifi.lock().map_err(|_| NoteError::Io)?.recover()
    }

    /// Interrupt a Wi-Fi join already in progress. Also call Session::cancel
    /// to cancel the transfer itself.
    pub fn cancel_pending_wifi_join(&self) {
        self.wifi_cancel.fetch_add(1, Ordering::Relaxed);
    }
}

impl Transport for DesktopTransport {
    fn scan(&self, timeout_ms: u32) -> Result<Vec<ScanResult>, NoteError> {
        self.ble.lock().map_err(|_| NoteError::Io)?.scan(timeout_ms)
    }

    fn connect(&self, handle: String) -> Result<u32, NoteError> {
        self.ble.lock().map_err(|_| NoteError::Io)?.connect(&handle)
    }

    fn write(&self, data: Vec<u8>) -> Result<(), NoteError> {
        self.ble.lock().map_err(|_| NoteError::Io)?.write(&data)
    }

    fn receive(&self, timeout_ms: u32) -> Result<Option<Vec<u8>>, NoteError> {
        self.ble
            .lock()
            .map_err(|_| NoteError::Io)?
            .receive(timeout_ms)
    }

    fn info(&self) -> Option<String> {
        self.ble.lock().ok()?.info()
    }

    fn battery(&self) -> Option<u8> {
        self.ble.lock().ok()?.battery()
    }

    fn disconnect(&self) {
        if let Ok(mut ble) = self.ble.lock() {
            ble.disconnect();
        }
    }

    fn join_wifi(&self, ssid: String, password: String) -> Result<(), NoteError> {
        let generation = self.wifi_cancel.load(Ordering::Relaxed);
        let cancelled = || self.wifi_cancel.load(Ordering::Relaxed) != generation;
        self.wifi
            .lock()
            .map_err(|_| NoteError::Io)?
            .join(ssid, &password, &cancelled)
    }

    fn leave_wifi(&self) -> Result<(), NoteError> {
        self.wifi.lock().map_err(|_| NoteError::Io)?.leave()
    }
}
