use std::collections::HashMap;
use std::ffi::CStr;
use std::time::{Duration, Instant};

use note_sdk::NoteError;
use zbus::blocking::{connection::Builder, Connection, Proxy};
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};

use super::{check_cancelled, wait_until, Adapter, Driver, Prior, Recovery, WAIT};

const NM: &str = "org.freedesktop.NetworkManager";
const ROOT: &str = "/org/freedesktop/NetworkManager";
const SETTINGS_PATH: &str = "/org/freedesktop/NetworkManager/Settings";
const SETTINGS: &str = "org.freedesktop.NetworkManager.Settings";
const DEVICE: &str = "org.freedesktop.NetworkManager.Device";
const WIRELESS: &str = "org.freedesktop.NetworkManager.Device.Wireless";
const AP: &str = "org.freedesktop.NetworkManager.AccessPoint";
const ACTIVE: &str = "org.freedesktop.NetworkManager.Connection.Active";
const PROFILE: &str = "org.freedesktop.NetworkManager.Settings.Connection";

#[derive(Default)]
pub(crate) struct SystemWifi {
    // NetworkManager drops the activation when this connection dies.
    held: Option<Connection>,
    // The adapter was on another network, or on its way to one, before the last release.
    moved: bool,
}

impl Driver for SystemWifi {
    fn adapters(&mut self) -> Result<Vec<Adapter>, NoteError> {
        let conn = bus()?;
        let root = proxy(&conn, ROOT, NM)?;
        let devices: Vec<OwnedObjectPath> = root.call("GetDevices", &()).map_err(nm_error)?;
        let mut adapters = Vec::new();
        for path in devices {
            let device = proxy(&conn, path.as_str(), DEVICE)?;
            let kind: u32 = device.get_property("DeviceType").map_err(nm_error)?;
            if kind != 2 {
                continue;
            }
            let state: u32 = device.get_property("State").map_err(nm_error)?;
            if state < 30 {
                continue;
            }
            let prior = current_uuid(&conn, &device);
            adapters.push(Adapter {
                id: device.get_property("Interface").map_err(nm_error)?,
                prior: match prior {
                    Ok(None) if state == 30 => Prior::Disconnected,
                    Ok(Some(uuid)) if state == 100 => Prior::Connected(uuid.into_bytes()),
                    _ => Prior::Unknown,
                },
            });
        }
        Ok(adapters)
    }

    fn join(
        &mut self,
        record: &Recovery,
        password: &str,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(), NoteError> {
        let conn = bus()?;
        let root = proxy(&conn, ROOT, NM)?;
        let device = device_path(&root, &record.adapter)?;
        let wireless = proxy(&conn, device.as_str(), WIRELESS)?;
        let access = find_ap(&conn, &wireless, record.ssid.as_bytes(), cancelled)?;
        let uuid = record.profile.to_string();
        let permission = vec![format!("user:{}:", username()?)];
        let settings = HashMap::from([
            (
                "connection",
                HashMap::from([
                    ("id", Value::new("note-desktop")),
                    ("uuid", Value::new(uuid.as_str())),
                    ("type", Value::new("802-11-wireless")),
                    ("autoconnect", Value::new(false)),
                    ("permissions", Value::new(permission)),
                ]),
            ),
            (
                "802-11-wireless",
                HashMap::from([("ssid", Value::new(record.ssid.as_bytes().to_vec()))]),
            ),
            (
                "802-11-wireless-security",
                HashMap::from([
                    ("key-mgmt", Value::new("wpa-psk")),
                    ("psk", Value::new(password)),
                ]),
            ),
            (
                "ipv4",
                HashMap::from([
                    ("method", Value::new("auto")),
                    ("never-default", Value::new(true)),
                    ("ignore-auto-dns", Value::new(true)),
                ]),
            ),
            ("ipv6", HashMap::from([("method", Value::new("disabled"))])),
        ]);
        let options = HashMap::from([
            ("persist", Value::new("volatile")),
            ("bind-activation", Value::new("dbus-client")),
        ]);
        check_cancelled(cancelled)?;
        let (_, active, _): (
            OwnedObjectPath,
            OwnedObjectPath,
            HashMap<String, OwnedValue>,
        ) = root
            .call(
                "AddAndActivateConnection2",
                &(settings, &device, access, options),
            )
            .map_err(nm_error)?;
        self.held = Some(conn.clone());
        wait_active(&conn, &active, cancelled)
    }

    fn release(&mut self, record: &Recovery) -> Result<(), NoteError> {
        let conn = bus();
        // After the release NetworkManager can start to connect to any saved network by itself.
        // Before it, a connection in progress is one that the user asked for.
        self.moved = conn
            .as_ref()
            .is_ok_and(|conn| other_network(conn, record, &[1, 2]).unwrap_or(false));
        // Drop before the delete, so that a failed one cannot keep the Note's activation alive.
        self.held = None;
        let conn = conn?;
        if let Some(path) = profile(&conn, &record.profile.to_string())? {
            let profile = proxy(&conn, path.as_str(), PROFILE)?;
            match profile.call::<_, _, ()>("Delete", &()) {
                Ok(()) => (),
                Err(error) if missing(&error) => (),
                Err(error) => return Err(nm_error(error)),
            }
        }
        Ok(())
    }

    fn elsewhere(&mut self, record: &Recovery) -> Result<bool, NoteError> {
        Ok(self.moved || other_network(&bus()?, record, &[2])?)
    }

    fn rejoin(&mut self, record: &Recovery, previous: &[u8]) -> Result<(), NoteError> {
        let previous = std::str::from_utf8(previous).map_err(|_| NoteError::Corrupt)?;
        let conn = bus()?;
        let root = proxy(&conn, ROOT, NM)?;
        let device = device_path(&root, &record.adapter)?;
        let device_proxy = proxy(&conn, device.as_str(), DEVICE)?;
        if current_uuid(&conn, &device_proxy)?.as_deref() == Some(previous) {
            return Ok(());
        }
        let profile = profile(&conn, previous)?.ok_or(NoteError::Network)?;
        let any_ap = ObjectPath::try_from("/").map_err(|_| NoteError::Io)?;
        let active: OwnedObjectPath = root
            .call("ActivateConnection", &(profile, &device, any_ap))
            .map_err(nm_error)?;
        wait_active(&conn, &active, &|| false)
    }
}

fn bus() -> Result<Connection, NoteError> {
    let builder = Builder::system().map_err(nm_error)?;
    builder
        .method_timeout(Duration::from_secs(5))
        .build()
        .map_err(nm_error)
}

fn proxy<'a>(bus: &Connection, path: &'a str, interface: &'a str) -> Result<Proxy<'a>, NoteError> {
    Proxy::new(bus, NM, path, interface).map_err(nm_error)
}

fn device_path(root: &Proxy<'_>, adapter: &str) -> Result<OwnedObjectPath, NoteError> {
    root.call("GetDeviceByIpIface", &(adapter,))
        .map_err(nm_error)
}

fn current_uuid(conn: &Connection, device: &Proxy<'_>) -> Result<Option<String>, NoteError> {
    let active: OwnedObjectPath = device.get_property("ActiveConnection").map_err(nm_error)?;
    if active.as_str() == "/" {
        return Ok(None);
    }
    let active = proxy(conn, active.as_str(), ACTIVE)?;
    active.get_property("Uuid").map(Some).map_err(nm_error)
}

/// Whether the adapter has a connection other than the Note's in one of these states. 1 is
/// activating and 2 is activated. A new connection is listed here before the old one is gone.
fn other_network(conn: &Connection, record: &Recovery, states: &[u32]) -> Result<bool, NoteError> {
    let root = proxy(conn, ROOT, NM)?;
    let device = device_path(&root, &record.adapter)?;
    let note = record.profile.to_string();
    let active: Vec<OwnedObjectPath> = root.get_property("ActiveConnections").map_err(nm_error)?;
    Ok(active.iter().any(|path| {
        // A connection can end while this loop runs.
        let matches = || -> zbus::Result<bool> {
            let active = Proxy::new(conn, NM, path.as_str(), ACTIVE)?;
            Ok(active
                .get_property::<Vec<OwnedObjectPath>>("Devices")?
                .contains(&device)
                && states.contains(&active.get_property("State")?)
                && active.get_property::<String>("Uuid")? != note)
        };
        matches().unwrap_or(false)
    }))
}

fn profile(conn: &Connection, uuid: &str) -> Result<Option<OwnedObjectPath>, NoteError> {
    match proxy(conn, SETTINGS_PATH, SETTINGS)?.call("GetConnectionByUuid", &(uuid,)) {
        Ok(path) => Ok(Some(path)),
        Err(error) if missing(&error) => Ok(None),
        Err(error) => Err(nm_error(error)),
    }
}

fn find_ap(
    conn: &Connection,
    wireless: &Proxy<'_>,
    ssid: &[u8],
    cancelled: &dyn Fn() -> bool,
) -> Result<OwnedObjectPath, NoteError> {
    let mut requested: Option<Instant> = None;
    let mut result = None;
    wait_until(WAIT, cancelled, || {
        if requested.is_none_or(|time| time.elapsed() >= Duration::from_secs(4)) {
            requested = Some(Instant::now());
            let options = HashMap::from([("ssids", Value::new(vec![ssid.to_vec()]))]);
            // A scan already underway serves the same purpose.
            let _ = wireless.call::<_, _, ()>("RequestScan", &(options,));
        }
        let paths: Vec<OwnedObjectPath> =
            wireless.call("GetAllAccessPoints", &()).map_err(nm_error)?;
        for path in paths {
            let visible = proxy(conn, path.as_str(), AP)?
                .get_property::<Vec<u8>>("Ssid")
                .is_ok_and(|value| value == ssid);
            if visible {
                result = Some(path);
                return Ok(true);
            }
        }
        Ok(false)
    })?;
    result.ok_or(NoteError::Network)
}

fn wait_active(
    conn: &Connection,
    active: &OwnedObjectPath,
    cancelled: &dyn Fn() -> bool,
) -> Result<(), NoteError> {
    let active = proxy(conn, active.as_str(), ACTIVE)?;
    wait_until(WAIT, cancelled, || {
        match active.get_property::<u32>("State").map_err(nm_error)? {
            2 => Ok(true),
            3.. => Err(NoteError::Network),
            _ => Ok(false),
        }
    })
}

fn missing(error: &zbus::Error) -> bool {
    matches!(error, zbus::Error::MethodError(name, ..) if {
        let name = name.as_str();
        name.ends_with(".InvalidConnection") || name.ends_with(".UnknownConnection") || name.ends_with(".UnknownObject")
    })
}

fn nm_error(error: zbus::Error) -> NoteError {
    match error {
        zbus::Error::MethodError(name, ..)
            if matches!(
                name.as_str().rsplit('.').next(),
                Some("PermissionDenied" | "AccessDenied" | "NotAuthorized")
            ) =>
        {
            NoteError::Permission
        }
        _ => NoteError::Network,
    }
}

fn username() -> Result<String, NoteError> {
    let mut storage = vec![0; 16384];
    let mut user = std::mem::MaybeUninit::<libc::passwd>::uninit();
    let mut result = std::ptr::null_mut();
    // getpwuid_r fills user and references nul-terminated strings in storage on success.
    let status = unsafe {
        libc::getpwuid_r(
            libc::geteuid(),
            user.as_mut_ptr(),
            storage.as_mut_ptr(),
            storage.len(),
            &mut result,
        )
    };
    if status != 0 || result.is_null() {
        return Err(NoteError::Permission);
    }
    let name = unsafe { CStr::from_ptr(user.assume_init().pw_name) };
    name.to_str()
        .map(str::to_owned)
        .map_err(|_| NoteError::Permission)
}
