use std::ffi::c_void;
use std::fmt::Write as _;
use std::ptr::{null, null_mut, NonNull};

use note_sdk::NoteError;
use uuid::Uuid;
use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_INVALID_STATE, ERROR_NOT_FOUND, ERROR_SUCCESS, HANDLE,
};
use windows_sys::Win32::NetworkManagement::WiFi::*;

use super::{check_cancelled, wait_until, Adapter, Driver, Prior, Recovery, WAIT};

#[derive(Default)]
pub(crate) struct SystemWifi {
    joining: Option<Uuid>,
}

impl Driver for SystemWifi {
    fn adapters(&mut self) -> Result<Vec<Adapter>, NoteError> {
        let wlan = Wlan::open()?;
        let mut list = null_mut();
        // WLAN allocates the list. WlanBuffer frees it after iteration.
        status(unsafe { WlanEnumInterfaces(wlan.0, null(), &mut list) })?;
        let list = WlanBuffer::new(list)?;
        let header = list.0.as_ptr();
        // InterfaceInfo is the first element of the array following the list header.
        let interfaces = unsafe {
            std::slice::from_raw_parts(
                std::ptr::addr_of!((*header).InterfaceInfo).cast::<WLAN_INTERFACE_INFO>(),
                (*header).dwNumberOfItems as usize,
            )
        };
        Ok(interfaces
            .iter()
            .filter_map(|iface| {
                let id = iface.InterfaceGuid;
                let prior = if iface.isState == wlan_interface_state_disconnected {
                    Prior::Disconnected
                } else if iface.isState == wlan_interface_state_connected {
                    match wlan.current(&id) {
                        Ok(Some(name)) => {
                            Prior::Connected(name.into_iter().flat_map(u16::to_le_bytes).collect())
                        }
                        _ => Prior::Unknown,
                    }
                } else {
                    return None;
                };
                Some(Adapter {
                    id: Uuid::from_fields(id.data1, id.data2, id.data3, &id.data4).to_string(),
                    prior,
                })
            })
            .collect())
    }

    fn join(
        &mut self,
        record: &Recovery,
        password: &str,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(), NoteError> {
        let wlan = Wlan::open()?;
        let adapter = guid(&record.adapter)?;
        let profile = record.profile_name();
        let name = wide(&profile);
        let xml = wide(&profile_xml(&profile, &record.ssid, password));
        check_cancelled(cancelled)?;
        let mut reason = 0;
        // WLAN_PROFILE_USER and overwrite=false limit the profile to this user
        // and keep any preexisting profile. The password stays in the API call.
        status(unsafe {
            WlanSetProfile(
                wlan.0,
                &adapter,
                WLAN_PROFILE_USER,
                xml.as_ptr(),
                null(),
                0,
                null(),
                &mut reason,
            )
        })?;
        check_cancelled(cancelled)?;
        wlan.connect(&adapter, &name)?;
        self.joining = Some(record.profile);
        wait_until(WAIT, cancelled, || {
            Ok(wlan.current(&adapter)?.as_deref() == Some(without_nul(&name)))
        })?;
        self.joining = None;
        Ok(())
    }

    fn release(&mut self, record: &Recovery) -> Result<(), NoteError> {
        let wlan = Wlan::open()?;
        let adapter = guid(&record.adapter)?;
        let name = wide(&record.profile_name());
        let current = wlan.current(&adapter);
        let pending = self.joining.take() == Some(record.profile);
        let disconnect = match current {
            Ok(Some(active)) if active == without_nul(&name) => wlan.disconnect(&adapter),
            Ok(None) if pending => wlan.disconnect(&adapter),
            _ => Ok(()),
        };
        // Even if querying or disconnecting failed, remove only our UUID-named profile.
        let deleted = unsafe { WlanDeleteProfile(wlan.0, &adapter, name.as_ptr(), null()) };
        if deleted != ERROR_NOT_FOUND {
            status(deleted)?;
        }
        disconnect?;
        wait_until(WAIT, &|| false, || {
            Ok(wlan.current(&adapter)?.as_deref() != Some(without_nul(&name)))
        })
    }

    fn elsewhere(&mut self, record: &Recovery) -> Result<bool, NoteError> {
        let current = Wlan::open()?.current(&guid(&record.adapter)?)?;
        let note = wide(&record.profile_name());
        Ok(current.is_some_and(|name| name != without_nul(&note)))
    }

    fn rejoin(&mut self, record: &Recovery, previous: &[u8]) -> Result<(), NoteError> {
        let (pairs, rest) = previous.as_chunks::<2>();
        if pairs.is_empty() || !rest.is_empty() || pairs.len() > 255 {
            return Err(NoteError::Corrupt);
        }
        let prev: Vec<_> = pairs.iter().copied().map(u16::from_le_bytes).collect();
        if prev.contains(&0) {
            return Err(NoteError::Corrupt);
        }
        let wlan = Wlan::open()?;
        let adapter = guid(&record.adapter)?;
        if wlan.current(&adapter)?.as_deref() == Some(prev.as_slice()) {
            return Ok(());
        }
        let mut name = prev;
        name.push(0);
        wlan.connect(&adapter, &name)?;
        wait_until(WAIT, &|| false, || {
            Ok(wlan.current(&adapter)?.as_deref() == Some(without_nul(&name)))
        })
    }
}

struct Wlan(HANDLE);

impl Wlan {
    fn open() -> Result<Self, NoteError> {
        let mut handle = null_mut();
        let mut version = 0;
        // Output pointers refer to initialized values valid for this synchronous call.
        status(unsafe { WlanOpenHandle(2, null(), &mut version, &mut handle) })?;
        Ok(Self(handle))
    }

    fn current(&self, adapter: &GUID) -> Result<Option<Vec<u16>>, NoteError> {
        let mut bytes = 0;
        let mut info: *mut c_void = null_mut();
        // The current-connection opcode returns a WLAN_CONNECTION_ATTRIBUTES allocation.
        let code = unsafe {
            WlanQueryInterface(
                self.0,
                adapter,
                wlan_intf_opcode_current_connection,
                null(),
                &mut bytes,
                &mut info,
                null_mut(),
            )
        };
        if code == ERROR_INVALID_STATE {
            return Ok(None);
        }
        status(code)?;
        let info = WlanBuffer::new(info.cast::<WLAN_CONNECTION_ATTRIBUTES>())?;
        if (bytes as usize) < std::mem::size_of::<WLAN_CONNECTION_ATTRIBUTES>() {
            return Err(NoteError::Network);
        }
        // The output length is checked above, and the allocation remains owned by info.
        let info = unsafe { info.0.as_ref() };
        let name_end = info
            .strProfileName
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(info.strProfileName.len());
        if name_end == 0 || info.isState != wlan_interface_state_connected {
            return Ok(None);
        }
        Ok(Some(info.strProfileName[..name_end].to_vec()))
    }

    fn connect(&self, adapter: &GUID, name: &[u16]) -> Result<(), NoteError> {
        let config = WLAN_CONNECTION_PARAMETERS {
            wlanConnectionMode: wlan_connection_mode_profile,
            strProfile: name.as_ptr(),
            dot11BssType: dot11_BSS_type_infrastructure,
            ..Default::default()
        };
        // config and the NUL-terminated profile name remain live for the call.
        status(unsafe { WlanConnect(self.0, adapter, &config, null()) })
    }

    fn disconnect(&self, adapter: &GUID) -> Result<(), NoteError> {
        match unsafe { WlanDisconnect(self.0, adapter, null()) } {
            ERROR_INVALID_STATE => Ok(()),
            code => status(code),
        }
    }
}

impl Drop for Wlan {
    fn drop(&mut self) {
        // This handle came from WlanOpenHandle and is closed once.
        unsafe { WlanCloseHandle(self.0, null()) };
    }
}

struct WlanBuffer<T>(NonNull<T>);

impl<T> WlanBuffer<T> {
    fn new(raw: *mut T) -> Result<Self, NoteError> {
        NonNull::new(raw).map(Self).ok_or(NoteError::Network)
    }
}

impl<T> Drop for WlanBuffer<T> {
    fn drop(&mut self) {
        // WlanEnumInterfaces and WlanQueryInterface allocate with WLAN's allocator.
        unsafe { WlanFreeMemory(self.0.as_ptr().cast()) };
    }
}

fn status(code: u32) -> Result<(), NoteError> {
    match code {
        ERROR_SUCCESS => Ok(()),
        ERROR_ACCESS_DENIED => Err(NoteError::Permission),
        _ => Err(NoteError::Network),
    }
}

fn guid(id: &str) -> Result<GUID, NoteError> {
    let uuid = Uuid::parse_str(id).map_err(|_| NoteError::Corrupt)?;
    let (data1, data2, data3, data4) = uuid.as_fields();
    Ok(GUID {
        data1,
        data2,
        data3,
        data4: *data4,
    })
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}

fn without_nul(value: &[u16]) -> &[u16] {
    &value[..value.len() - 1]
}

fn profile_xml(profile: &str, ssid: &str, password: &str) -> String {
    let hex = ssid.bytes().fold(String::new(), |mut hex, byte| {
        let _ = write!(hex, "{byte:02X}");
        hex
    });
    let escaped = password
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let key_type = if password.len() == 64 {
        "networkKey"
    } else {
        "passPhrase"
    };
    format!(
        r#"<?xml version="1.0"?>
<WLANProfile xmlns="http://www.microsoft.com/networking/WLAN/profile/v1">
  <name>{profile}</name>
  <SSIDConfig><SSID><hex>{hex}</hex></SSID></SSIDConfig>
  <connectionType>ESS</connectionType>
  <connectionMode>manual</connectionMode>
  <MSM><security>
    <authEncryption><authentication>WPA2PSK</authentication><encryption>AES</encryption><useOneX>false</useOneX></authEncryption>
    <sharedKey><keyType>{key_type}</keyType><protected>false</protected><keyMaterial>{escaped}</keyMaterial></sharedKey>
  </security></MSM>
</WLANProfile>"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_user_profile_stores_exact_ssid_octets_and_escapes_password() {
        let xml = profile_xml("note-desktop-test", "북<&", "pass<&>word");
        assert!(xml.contains("<hex>EBB6813C26</hex>"));
        assert!(xml.contains("<keyMaterial>pass&lt;&amp;&gt;word</keyMaterial>"));
        assert!(xml.contains("<connectionMode>manual</connectionMode>"));
    }
}
