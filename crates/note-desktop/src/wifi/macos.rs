use std::ffi::{c_char, c_int, CStr, CString};

use note_sdk::NoteError;

use super::{check_cancelled, wait_until, Adapter, Driver, Prior, Recovery, WAIT};

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Interface {
    name: [c_char; 32],
    active: c_int,
    ssid_len: usize,
    ssid: [u8; 32],
}

extern "C" {
    fn note_wlan_interfaces(out: *mut Interface, capacity: usize) -> usize;
    fn note_wlan_has_profile(iface: *const c_char, ssid: *const u8, len: usize) -> c_int;
    fn note_wlan_join(
        iface: *const c_char,
        ssid: *const u8,
        len: usize,
        password: *const c_char,
    ) -> c_int;
    fn note_wlan_leave(
        iface: *const c_char,
        ssid: *const u8,
        len: usize,
        keep_profile: c_int,
    ) -> c_int;
    fn note_wlan_rejoin(iface: *const c_char, ssid: *const u8, len: usize) -> c_int;
    fn note_wlan_current(iface: *const c_char, ssid: *const u8, len: usize) -> c_int;
}

#[derive(Default)]
pub(crate) struct SystemWifi;

impl Driver for SystemWifi {
    fn adapters(&mut self) -> Result<Vec<Adapter>, NoteError> {
        let mut raw = [Interface::default(); 16];
        // The helper writes at most capacity entries and NUL-terminates every interface name.
        let size = unsafe { note_wlan_interfaces(raw.as_mut_ptr(), raw.len()) };
        raw.get(..size)
            .ok_or(NoteError::Network)?
            .iter()
            .map(|item| {
                let id = unsafe { CStr::from_ptr(item.name.as_ptr()) }
                    .to_str()
                    .map_err(|_| NoteError::Network)?;
                let ssid = item.ssid.get(..item.ssid_len).ok_or(NoteError::Network)?;
                Ok(Adapter {
                    id: id.into(),
                    prior: if !ssid.is_empty() {
                        Prior::Connected(ssid.to_vec())
                    } else if item.active != 0 {
                        Prior::Unknown
                    } else {
                        Prior::Disconnected
                    },
                })
            })
            .collect()
    }

    fn has_profile(&mut self, adapter: &str, ssid: &str) -> Result<bool, NoteError> {
        let iface = interface(adapter)?;
        // Both input buffers stay live for the synchronous call.
        match unsafe { note_wlan_has_profile(iface.as_ptr(), ssid.as_ptr(), ssid.len()) } {
            0 => Ok(false),
            1 => Ok(true),
            code => status(code).map(|()| false),
        }
    }

    fn join(
        &mut self,
        record: &Recovery,
        password: &str,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(), NoteError> {
        check_cancelled(cancelled)?;
        let iface = interface(&record.adapter)?;
        let password = CString::new(password).map_err(|_| NoteError::InvalidInput)?;
        let ssid = record.ssid.as_bytes();
        // CoreWLAN's association is synchronous. Let it settle before any release.
        let result =
            unsafe { note_wlan_join(iface.as_ptr(), ssid.as_ptr(), ssid.len(), password.as_ptr()) };
        check_cancelled(cancelled)?;
        status(result)
    }

    fn release(&mut self, record: &Recovery) -> Result<(), NoteError> {
        let iface = interface(&record.adapter)?;
        let ssid = record.ssid.as_bytes();
        // The helper disassociates only if the selected interface is on the Note.
        status(unsafe {
            note_wlan_leave(
                iface.as_ptr(),
                ssid.as_ptr(),
                ssid.len(),
                record.preexisting_profile.into(),
            )
        })
    }

    fn elsewhere(&mut self, record: &Recovery) -> Result<bool, NoteError> {
        let adapters = self.adapters()?;
        let adapter = adapters
            .iter()
            .find(|adapter| adapter.id == record.adapter)
            .ok_or(NoteError::Network)?;
        match &adapter.prior {
            Prior::Connected(ssid) => Ok(ssid != record.ssid.as_bytes()),
            Prior::Disconnected => Ok(false),
            Prior::Unknown => Err(NoteError::Permission),
        }
    }

    fn rejoin(&mut self, record: &Recovery, previous: &[u8]) -> Result<(), NoteError> {
        let iface = interface(&record.adapter)?;
        // CoreWLAN can restore directly using a saved password. If it could not
        // associate, macOS may still rejoin the preferred network itself.
        let attempt =
            unsafe { note_wlan_rejoin(iface.as_ptr(), previous.as_ptr(), previous.len()) };
        let result = wait_until(WAIT, &|| false, || {
            match unsafe { note_wlan_current(iface.as_ptr(), previous.as_ptr(), previous.len()) } {
                1 => Ok(true),
                0 => Ok(false),
                code => status(code).map(|()| false),
            }
        });
        result.or_else(|error| status(attempt).and(Err(error)))
    }
}

fn interface(name: &str) -> Result<CString, NoteError> {
    CString::new(name).map_err(|_| NoteError::Corrupt)
}

fn status(code: c_int) -> Result<(), NoteError> {
    match code {
        0 => Ok(()),
        -2 => Err(NoteError::Permission),
        _ => Err(NoteError::Network),
    }
}
