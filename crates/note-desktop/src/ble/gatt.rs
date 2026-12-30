use std::pin::Pin;
use std::time::Duration;

use btleplug::api::{
    Central, CentralEvent, CharPropFlags, Characteristic, Peripheral as _, ValueNotification,
    WriteType,
};
use btleplug::platform::{Adapter, Peripheral};
use futures::{Stream, StreamExt};
use note_sdk::NoteError;
use tokio::runtime::Runtime;
use tokio::time::timeout;
use uuid::{uuid, Uuid};

use super::{ble_error, deadline, CLOSE, CONTROL};

const SERVICE: Uuid = uuid!("06068d0c-6b97-11ef-b864-0240ac120002");
const COMMAND: Uuid = uuid!("06068d1c-6b97-11ef-b864-0241ac120002");
const NOTIFY: Uuid = uuid!("06068d2c-6b97-11ef-b864-0242ac120002");
const INFO: Uuid = uuid!("06068d3c-6b97-11ef-b864-0243ac120002");
const BATTERY: Uuid = uuid!("00002a19-0000-1000-8000-00805f9b34fb");

pub(super) struct Link {
    peripheral: Peripheral,
    command: Characteristic,
    notify: Characteristic,
    info: Characteristic,
    battery: Option<Characteristic>,
    notifications: Pin<Box<dyn Stream<Item = ValueNotification> + Send>>,
    events: Pin<Box<dyn Stream<Item = CentralEvent> + Send>>,
}

impl Link {
    pub(super) fn open(
        runtime: &Runtime,
        adapter: Adapter,
        peripheral: Peripheral,
    ) -> Result<Self, NoteError> {
        runtime.block_on(async {
            let result = async {
                let events = deadline(adapter.events()).await?;
                peripheral
                    .connect_with_timeout(CONTROL)
                    .await
                    .map_err(ble_error)?;
                deadline(peripheral.discover_services()).await?;
                let traits = peripheral.characteristics();
                let required = |id, prop| {
                    traits
                        .iter()
                        .find(|item| {
                            item.service_uuid == SERVICE
                                && item.uuid == id
                                && item.properties.intersects(prop)
                        })
                        .cloned()
                        .ok_or(NoteError::Incompatible)
                };
                let command = required(COMMAND, CharPropFlags::WRITE_WITHOUT_RESPONSE)?;
                let notify = required(NOTIFY, CharPropFlags::NOTIFY)?;
                let info = required(INFO, CharPropFlags::READ)?;
                let battery = traits
                    .iter()
                    .find(|item| {
                        item.uuid == BATTERY && item.properties.contains(CharPropFlags::READ)
                    })
                    .cloned();
                let notifications = deadline(peripheral.notifications()).await?;
                deadline(peripheral.subscribe(&notify)).await?;
                Ok(Link {
                    peripheral: peripheral.clone(),
                    command,
                    notify,
                    info,
                    battery,
                    notifications,
                    events,
                })
            }
            .await;
            if result.is_err() {
                let _ = timeout(CLOSE, peripheral.disconnect()).await;
            }
            result
        })
    }

    pub(super) fn max_write(&self) -> u32 {
        u32::from(self.peripheral.mtu().max(23) - 3)
    }

    pub(super) fn write(&self, runtime: &Runtime, data: &[u8]) -> Result<(), NoteError> {
        runtime.block_on(deadline(self.peripheral.write(
            &self.command,
            data,
            WriteType::WithoutResponse,
        )))
    }

    pub(super) fn receive(
        &mut self,
        runtime: &Runtime,
        timeout_ms: u32,
    ) -> Result<Option<Vec<u8>>, NoteError> {
        let id = self.peripheral.id();
        runtime.block_on(async {
            let read = async {
                loop {
                    tokio::select! {
                        biased;
                        value = self.notifications.next() => match value {
                            Some(value) if value.uuid == self.notify.uuid => return Ok(Some(value.value)),
                            None => return Err(NoteError::Disconnected),
                            _ => (),
                        },
                        event = self.events.next() => match event {
                            Some(CentralEvent::DeviceDisconnected(peer)) if peer == id => return Err(NoteError::Disconnected),
                            None => return Err(NoteError::Disconnected),
                            _ => (),
                        }
                    }
                }
            };
            match timeout(Duration::from_millis(timeout_ms.into()), read).await {
                Ok(value) => value,
                Err(_) => Ok(None),
            }
        })
    }

    pub(super) fn info(&self, runtime: &Runtime) -> Option<String> {
        let bytes = runtime
            .block_on(deadline(self.peripheral.read(&self.info)))
            .ok()?;
        Some(String::from_utf8_lossy(&bytes).into_owned())
    }

    pub(super) fn battery(&self, runtime: &Runtime) -> Option<u8> {
        let value = runtime
            .block_on(deadline(self.peripheral.read(self.battery.as_ref()?)))
            .ok()?;
        value.first().copied().filter(|level| *level <= 100)
    }

    pub(super) fn close(self, runtime: &Runtime) {
        runtime.block_on(async {
            let _ = timeout(CLOSE, self.peripheral.unsubscribe(&self.notify)).await;
            let _ = timeout(CLOSE, self.peripheral.disconnect()).await;
        });
    }
}
