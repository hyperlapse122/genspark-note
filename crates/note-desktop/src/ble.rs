use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::time::Duration;

use btleplug::api::{
    Central, CentralEvent, CentralState, Manager as _, Peripheral as _, ScanFilter,
};
use btleplug::platform::{Adapter, Manager, Peripheral};
use futures::StreamExt;
use note_sdk::{NoteError, ScanResult};
use tokio::runtime::{Builder, Runtime};
use tokio::time::timeout;

#[cfg(target_os = "linux")]
#[path = "ble/linux.rs"]
mod platform;
#[cfg(not(target_os = "linux"))]
#[path = "ble/gatt.rs"]
mod platform;

use platform::Link;

const CONTROL: Duration = Duration::from_secs(8);
const PROMPT: Duration = Duration::from_secs(60);
const CLOSE: Duration = Duration::from_secs(3);
const NAME: &str = "SecondBrain Note";

pub(crate) struct Bluetooth {
    runtime: Runtime,
    manager: Option<Manager>,
    found: HashMap<String, (Adapter, Peripheral)>,
    link: Option<Link>,
}

impl Bluetooth {
    pub(crate) fn new() -> Result<Self, NoteError> {
        let runtime = Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .map_err(|_| NoteError::Io)?;
        Ok(Self {
            runtime,
            manager: None,
            found: HashMap::new(),
            link: None,
        })
    }

    pub(crate) fn scan(&mut self, timeout_ms: u32) -> Result<Vec<ScanResult>, NoteError> {
        let manager = match &self.manager {
            Some(manager) => manager,
            None => self
                .manager
                .insert(self.runtime.block_on(deadline(Manager::new()))?),
        };
        self.runtime.block_on(async {
            // On macOS this waits for the user to answer the first Bluetooth prompt.
            let adapters = if cfg!(target_os = "macos") {
                timeout(PROMPT, manager.adapters())
                    .await
                    .map_err(|_| NoteError::Permission)?
                    .map_err(ble_error)?
            } else {
                deadline(manager.adapters()).await?
            };
            let mut adapter = None;
            let mut denied = false;
            for candidate in adapters {
                match deadline(candidate.adapter_state()).await {
                    Ok(CentralState::PoweredOn) => {
                        adapter = Some(candidate);
                        break;
                    }
                    Err(NoteError::Permission) => denied = true,
                    // CoreBluetooth reports a refused prompt this way.
                    Ok(CentralState::Unknown) if cfg!(target_os = "macos") => denied = true,
                    _ => (),
                }
            }
            let adapter = adapter.ok_or(if denied {
                NoteError::Permission
            } else {
                NoteError::Disconnected
            })?;
            let mut events = deadline(adapter.events()).await?;
            if let Err(error) = deadline(adapter.start_scan(ScanFilter::default())).await {
                let _ = timeout(CLOSE, adapter.stop_scan()).await;
                return Err(error);
            }

            let mut seen = HashSet::new();
            let collect = async {
                while let Some(event) = events.next().await {
                    match event {
                        CentralEvent::DeviceDiscovered(id)
                        | CentralEvent::DeviceUpdated(id)
                        | CentralEvent::ManufacturerDataAdvertisement { id, .. }
                        | CentralEvent::RssiUpdate { id, .. } => {
                            seen.insert(id);
                        }
                        CentralEvent::StateUpdate(CentralState::PoweredOff) => {
                            return Err(NoteError::Disconnected);
                        }
                        _ => (),
                    }
                }
                Err::<(), _>(NoteError::Disconnected)
            };
            let collected = timeout(Duration::from_millis(timeout_ms.into()), collect).await;
            // BlueZ clears the signal strength of every device when the scan stops.
            let mut properties = Vec::new();
            if collected.is_err() {
                for id in seen {
                    let Ok(peripheral) = deadline(adapter.peripheral(&id)).await else {
                        continue;
                    };
                    if let Ok(Some(found)) = deadline(peripheral.properties()).await {
                        properties.push((id, peripheral, found));
                    }
                }
            }
            let stopped = deadline(adapter.stop_scan()).await;
            if let Ok(result) = collected {
                result?;
            }
            stopped?;

            let mut results = Vec::new();
            for (id, peripheral, properties) in properties {
                let name = properties.advertisement_name.or(properties.local_name);
                if name.as_deref() != Some(NAME) {
                    continue;
                }
                let Some(rssi) = properties.rssi.filter(|rssi| *rssi != 0 && *rssi != 127) else {
                    continue;
                };
                let Some(manufacturer) = manufacturer_bytes(properties.manufacturer_data) else {
                    continue;
                };
                let handle = id.to_string();
                self.found
                    .insert(handle.clone(), (adapter.clone(), peripheral));
                results.push(ScanResult {
                    handle,
                    name: NAME.into(),
                    manufacturer,
                    rssi: rssi.into(),
                });
            }
            results.sort_by(|a, b| b.rssi.cmp(&a.rssi).then_with(|| a.handle.cmp(&b.handle)));
            Ok(results)
        })
    }

    pub(crate) fn connect(&mut self, handle: &str) -> Result<u32, NoteError> {
        self.disconnect();
        // BlueZ forgets an unpaired device soon after its link ends, and the old handle then never connects.
        let known = self.found.get(handle).is_some_and(|(_, peripheral)| {
            self.runtime
                .block_on(deadline(peripheral.properties()))
                .is_ok()
        });
        if !known {
            self.found.remove(handle);
            self.scan(4000)?;
        }
        let (adapter, peripheral) = self
            .found
            .get(handle)
            .cloned()
            .ok_or(NoteError::Disconnected)?;
        // On macOS btleplug drops a peripheral when its link ends, and the old one then never
        // connects, although its properties can still be read. Scan again for the next link.
        if cfg!(target_os = "macos") {
            self.found.remove(handle);
        }
        let link = Link::open(&self.runtime, adapter, peripheral)?;
        let max_write = link.max_write();
        self.link = Some(link);
        Ok(max_write)
    }

    pub(crate) fn disconnect(&mut self) {
        if let Some(link) = self.link.take() {
            link.close(&self.runtime);
        }
    }

    pub(crate) fn write(&mut self, data: &[u8]) -> Result<(), NoteError> {
        let link = self.link.as_mut().ok_or(NoteError::Disconnected)?;
        if data.is_empty() || data.len() > link.max_write() as usize {
            return Err(NoteError::InvalidInput);
        }
        link.write(&self.runtime, data)
    }

    pub(crate) fn receive(&mut self, timeout_ms: u32) -> Result<Option<Vec<u8>>, NoteError> {
        self.link
            .as_mut()
            .ok_or(NoteError::Disconnected)?
            .receive(&self.runtime, timeout_ms)
    }

    pub(crate) fn battery(&mut self) -> Option<u8> {
        self.link.as_mut()?.battery(&self.runtime)
    }

    pub(crate) fn info(&mut self) -> Option<String> {
        self.link.as_mut()?.info(&self.runtime)
    }
}

impl Drop for Bluetooth {
    fn drop(&mut self) {
        self.disconnect();
    }
}

fn manufacturer_bytes(data: HashMap<u16, Vec<u8>>) -> Option<Vec<u8>> {
    let mut candidates = data.into_iter().filter_map(|(id, data)| {
        // The transport's manufacturer map removes the two leading AD bytes.
        // The Note protocol interprets these two bytes as the start of its SKU.
        let mut full = id.to_le_bytes().to_vec();
        full.extend(data);
        (full.len() >= 25 && full[23..25] == *b"NV").then_some(full)
    });
    // Multiple plausible payloads for the same device cannot be identified safely.
    let payload = candidates.next()?;
    candidates.next().is_none().then_some(payload)
}

async fn deadline<T>(future: impl Future<Output = btleplug::Result<T>>) -> Result<T, NoteError> {
    timeout(CONTROL, future)
        .await
        .map_err(|_| NoteError::NoReply)?
        .map_err(ble_error)
}

fn ble_error(error: btleplug::Error) -> NoteError {
    use btleplug::Error::*;
    match error {
        PermissionDenied => NoteError::Permission,
        TimedOut(_) => NoteError::NoReply,
        NoSuchCharacteristic | UnexpectedCharacteristic | NotSupported(_) => {
            NoteError::Incompatible
        }
        _ => NoteError::Disconnected,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manufacturer_id_is_the_first_two_sku_bytes() {
        let payload = b"602\x01\x02\x03\x04\x05\x06\0\0\0\0\0\0\0\x00\x00\x00\x04\x18\0\0NV";
        let data = HashMap::from([(0x3036, payload[2..].into()), (42, vec![0; 28])]);
        assert_eq!(
            manufacturer_bytes(data).as_deref(),
            Some(payload.as_slice())
        );
    }
}
