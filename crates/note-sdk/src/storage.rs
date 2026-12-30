mod disk;
#[cfg(test)]
mod tests;
mod wifi;
mod wire;

use crate::{ImportResult, Inventory, NoteError as E, Recording, Session};
use disk::Store;
use std::time::Duration;
use wire::Entry;

#[uniffi::export]
pub fn note_request_id(serial: String, file: Recording) -> Result<String, E> {
    let address = serial.replace([':', '-'], "").to_ascii_lowercase();
    if address.len() != 12
        || !address.bytes().all(|byte| byte.is_ascii_hexdigit())
        || !wire_name(&file.name)
    {
        return Err(E::InvalidInput);
    }
    validate_metadata(&file)?;
    let crc = file.crc.ok_or(E::Unverified)?;
    Ok(format!(
        "note-storage-{address}-{}-{}-{}-{}-{crc}",
        file.start, file.end, file.name, file.size
    ))
}

impl Session {
    pub(crate) fn completed_take(&self, name: &str) -> Result<bool, E> {
        let entries = wire::list(self)?;
        let mut matching = entries.iter().filter(|entry| entry.file.name == name);
        Ok(matching
            .next()
            .is_some_and(|entry| entry.file.size > 0 && entry.file.end >= entry.file.start)
            && matching.next().is_none())
    }
}

#[uniffi::export]
impl Session {
    pub fn inventory(&self) -> Result<Inventory, E> {
        let _operation = self.storage_guard()?;
        let _store = Store::open(self)?;
        fresh_inventory(self)
    }

    pub fn download(&self, file: Recording, wifi: bool) -> Result<ImportResult, E> {
        validate_metadata(&file)?;
        let _operation = self.storage_guard()?;
        let store = Store::open(self)?;
        self.progress(0);
        self.restore_failed(false);
        let mut sn = current_file(self, &file)?;
        if let Some(result) = store.existing(&file)? {
            self.progress(file.size);
            return Ok(result);
        }

        let mut import = store.begin(file.clone())?;
        if import.offset() > 0 {
            self.progress(import.offset());
        }
        if wifi
            && import.offset() < file.size
            && self.device()?.abilities & wifi::ABILITIES == wifi::ABILITIES
        {
            let before = import.offset();
            let transfer = wifi::transfer(self, sn, &mut import);
            match transfer {
                Ok(()) => {
                    let _ = self.recover_link(Duration::ZERO);
                }
                Err(error @ (E::Busy | E::Cancelled)) => return Err(error),
                Err(error) => {
                    let patience = if import.offset() == before {
                        wifi::UNUSED_LIMIT
                    } else {
                        Duration::ZERO
                    };
                    // The file number can change during the AP handoff.
                    let recovered = self.recover_link(patience);
                    self.check_cancelled()?;
                    if error == E::Io {
                        return Err(E::Io);
                    }
                    recovered?;
                    let _ = self.storage_write(b"*APP#wifi#0#".to_vec());
                    sn = current_file(self, &file)?;
                }
            }
        }
        if import.offset() < file.size {
            if let Err(error) = wire::ble_file(self, sn, &mut import) {
                let _ = self.storage_write(b"*APP#filecmd#0#".to_vec());
                return Err(error);
            }
        }
        let mut result = import.finish()?;
        result.restore_failed = self.snapshot().restore_failed;
        Ok(result)
    }

    pub fn delete_recording(&self, file: Recording, confirmed: bool) -> Result<(), E> {
        require_consent(confirmed)?;
        validate_metadata(&file)?;
        if !wire_name(&file.name) || matches!(file.name.as_str(), "." | "..") {
            return Err(E::InvalidInput);
        }
        let _operation = self.storage_guard()?;
        let store = Store::open(self)?;
        if !store.verified_copy(&file)? {
            return Err(E::Unverified);
        }
        let Some(sn) = Entry::lookup(&wire::list(self)?, &file)? else {
            return Ok(());
        };
        let command = format!("*APP#delfile#{sn}#{}#", file.name);
        let ack = format!("*DEV#delfile#0#{sn}#{}#", file.name);
        destructive(self, command, 3_000, |frame| {
            (frame == ack.as_bytes()).then_some(true)
        })?;
        let remaining = wire::list(self).map_err(|_| E::UnknownOutcome)?;
        if remaining.iter().any(|entry| entry.file.name == file.name) {
            return Err(E::UnknownOutcome);
        }
        Ok(())
    }

    pub fn format_storage(&self, confirmed: bool) -> Result<(), E> {
        require_consent(confirmed)?;
        let _operation = self.storage_guard()?;
        let _store = Store::open(self)?;
        destructive(self, "*APP#format#", 30_000, format_ack)
    }

    pub fn unbind(&self, confirmed: bool) -> Result<(), E> {
        self.manage(confirmed, "*APP#unbound#1#", b"*DEV#unbound#0#0#")
    }

    pub fn factory_reset(&self, confirmed: bool) -> Result<(), E> {
        self.manage(confirmed, "*APP#default#", b"*DEV#default#0#")
    }
}

impl Session {
    fn manage(&self, confirmed: bool, command: &str, ack: &[u8]) -> Result<(), E> {
        require_consent(confirmed)?;
        let _operation = self.storage_guard()?;
        let _store = Store::open(self)?;
        let device = self.device()?;
        if device.sku != "602" || device.protocol != 24 {
            return Err(E::Incompatible);
        }
        if !device.bound {
            return Err(E::Permission);
        }
        if !fresh_inventory(self)?.files.is_empty() {
            return Err(E::Busy);
        }
        let result = destructive(self, command, 8_000, |frame| (frame == ack).then_some(true));
        if matches!(result, Ok(()) | Err(E::UnknownOutcome)) {
            self.management_finished();
        }
        result
    }
}

fn fresh_inventory(session: &Session) -> Result<Inventory, E> {
    let (free_kb, total_kb) = wire::capacity(session)?;
    let files = wire::list(session)?
        .into_iter()
        .map(|entry| entry.file)
        .collect();
    Ok(Inventory {
        free_kb,
        total_kb,
        files,
    })
}

fn current_file(session: &Session, expected: &Recording) -> Result<u64, E> {
    Entry::lookup(&wire::list(session)?, expected)?.ok_or(E::Changed)
}

fn validate_metadata(file: &Recording) -> Result<(), E> {
    if file.name.is_empty()
        || file.size == 0
        || file.start == 0
        || file.end < file.start
        || file.end > wire::MAX_SAFE_INTEGER
        || file.size > wire::MAX_SAFE_INTEGER
    {
        return Err(E::InvalidInput);
    }
    Ok(())
}

fn wire_name(name: &str) -> bool {
    (1..=60).contains(&name.len())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte))
}

fn require_consent(confirmed: bool) -> Result<(), E> {
    if !confirmed {
        return Err(E::Permission);
    }
    Ok(())
}

fn destructive(
    session: &Session,
    command: impl Into<Vec<u8>>,
    timeout_ms: u32,
    acknowledgement: impl FnMut(&[u8]) -> Option<bool>,
) -> Result<(), E> {
    wire::wait(session, 1, |_| None::<()>)?;
    session.check_cancelled()?;
    session
        .storage_write(command.into())
        .map_err(|error| match error {
            E::Incompatible => error,
            _ => E::UnknownOutcome,
        })?;
    match wire::wait(session, timeout_ms, acknowledgement) {
        Ok(Some(true)) => Ok(()),
        Ok(Some(false)) => Err(E::Permission),
        _ => Err(E::UnknownOutcome),
    }
}

fn format_ack(frame: &[u8]) -> Option<bool> {
    let ([status], rest) = wire::numbers(frame, b"*DEV#fmtret#")?;
    let has_capacity = wire::numbers::<2>(rest, b"").is_some_and(|(_, remainder)| {
        remainder.is_empty()
            || wire::numbers::<3>(remainder, b"").is_some_and(|(_, tail)| tail.is_empty())
    });
    if status == 0 {
        has_capacity.then_some(true)
    } else {
        (rest.is_empty() || has_capacity).then_some(false)
    }
}
