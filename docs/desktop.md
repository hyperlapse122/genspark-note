# Use a SecondBrain Note from Rust on desktop

The `note-desktop` crate supplies the native transport for `note_sdk::Session`. Build it on Linux, macOS, or Windows with a Bluetooth LE adapter. Enable Wi-Fi on the same computer for imports that use the Note's access point. The recorder used as the migration reference is SecondBrain Note SKU 602, protocol 24. Windows is not a first-tier platform. CI builds and tests it, but it has not been tested with a real recorder.

## Install the platform prerequisites

| Platform | Build requirements | Runtime requirements |
| --- | --- | --- |
| Linux | Rust, a C toolchain, `pkg-config`, and the D-Bus development library | A running BlueZ daemon, an enabled Bluetooth LE adapter, and permission to use BlueZ on the system bus. For Wi-Fi imports, NetworkManager with `AddAndActivateConnection2` support must manage the Wi-Fi adapter, and the signed-in user must be allowed to activate private connections. |
| Windows | Rust with the MSVC target and the Visual Studio C++ Build Tools with a Windows SDK | Windows 10 or 11 with Bluetooth LE enabled. For Wi-Fi imports, start WLAN AutoConfig. On Windows versions that gate WLAN access, enable Location services and allow desktop apps to access location in Settings. |
| macOS | Rust and Xcode or the Command Line Tools | Allow Bluetooth access for the application or terminal when macOS prompts. Allow Location Services for Wi-Fi imports so CoreWLAN can read the current network. Updating the preferred network list may require administrator authorization if macOS saved a profile for the Note. |

Debian and Ubuntu use the package names `build-essential`, `pkg-config`, `libdbus-1-dev`, `bluez`, and `network-manager`. Fedora uses `gcc`, `pkgconf-pkg-config`, `dbus-devel`, `bluez`, and `NetworkManager`. Use the desktop session that owns the active Wi-Fi connection. On Windows, see [Microsoft's Wi-Fi access and location documentation](https://learn.microsoft.com/en-us/windows/win32/nativewifi/wi-fi-access-location-changes).

## Scan, record, and import

Run these commands from the repository root. Set `NOTE_APP_KEY` and `NOTE_AUTH_AES_KEY_HEX` in your environment to the recorder owner's authorized values before connecting. Scanning and recovering Wi-Fi use no device credentials.

```sh
cargo run -p note-desktop --example note -- scan
cargo run -p note-desktop --example note -- record --seconds 5 --quality 1 --pause-seconds 2
cargo run -p note-desktop --example note -- list
cargo run -p note-desktop --example note -- import --file RECORDING_NAME
cargo run -p note-desktop --example note -- import --file RECORDING_NAME --wifi
```

Pass `--device` with an address printed by `scan` if more than one Note is nearby. Pass `--bind` only when you consent to registering an unbound Note. Use `--directory` to choose a local recording directory and `--owner` to keep different owners' sessions and files apart. The example stops a recording or cancels a download when you press Ctrl+C.

The example requests Location Services on macOS when you explicitly choose Wi-Fi. If macOS requires a registered app for the permission, build and sign the example as a local app bundle, then start the bundle with `open`. macOS hides Wi-Fi names from an executable that you start directly in a terminal, even if the app has the permission. Bluetooth-only commands also work from the terminal.

```sh
cargo build -p note-desktop --example note
app="target/Note Desktop Example.app"
mkdir -p "$app/Contents/MacOS"
cp crates/note-desktop/examples/Info.plist "$app/Contents/Info.plist"
cp target/debug/examples/note "$app/Contents/MacOS/note"
codesign --force --sign - "$app"
"$app/Contents/MacOS/note" scan
open -W --stdout note.log --stderr note.log "$app" --args import --file RECORDING_NAME --wifi
```

The [Rust example](../crates/note-desktop/examples/note.rs) passes an `Arc<DesktopTransport>` to `Session::new`. In your own desktop application, call `recover_wifi()` at startup, call `Session` operations on a worker thread, and give users the choice to switch Wi-Fi for an import. To cancel a pending Wi-Fi join, call both `Session::cancel()` and `DesktopTransport::cancel_pending_wifi_join()` from another thread. CoreWLAN completes its current native association call before cleanup starts.

## Wi-Fi switching and recovery

The adapter prefers a disconnected Wi-Fi interface. If it would have to take over a connected interface whose network it cannot read, it declines the switch. The SDK manages the TCP connection, file validation, and BLE fallback. Check `ImportResult::restore_failed` after a successful download and `Snapshot::restore_failed` after an error. If restoration fails after the file was saved, the example reports both outcomes.

A recovery record is written before the switch. It contains the interface, temporary profile identifier, and previous network identity. The Note's Wi-Fi password goes directly to the OS API. When the operation ends, the adapter releases the temporary connection. On Linux and Windows it then tries to restore the previous network. macOS chooses the next network itself. If you connected that interface to another network in the meantime, the adapter keeps your choice. The record stays on disk if either step fails, so a new process can retry. Startup recovery and the explicit recovery command use the same record.

```sh
cargo run -p note-desktop --example note -- recover-wifi
```

| OS | Recovery directory | What the adapter restores |
| --- | --- | --- |
| Linux | `${XDG_STATE_HOME:-$HOME/.local/state}/note-desktop` | A volatile NetworkManager profile is tied to the requesting D-Bus connection. Recovery removes that profile by UUID if it still exists, then reactivates the prior connection by UUID. The Note profile does not become the IPv4 default route. |
| Windows | `%LOCALAPPDATA%\note-desktop` | WLAN activates a per-user manual profile with a unique name and deletes that profile during cleanup. It then reconnects the prior saved profile on the same adapter. |
| macOS | `~/Library/Application Support/note-desktop` | CoreWLAN associates with the Note and disassociates from it at cleanup. It removes a new preferred profile for that SSID if macOS saved one, keeps a pre-existing profile, and leaves the choice of the next network to macOS. It never reads a saved Wi-Fi password. If auto-join is off for the network you used before, select it again in the Wi-Fi menu. |

The Linux transport scans via BlueZ and connects using an LE fixed-channel L2CAP socket. It performs ATT discovery, exchanges MTUs, subscribes to the Note, then asks BlueZ to disconnect after closing the socket. Windows uses WinRT GATT. macOS uses CoreBluetooth and connects with its opaque peripheral identifier. The advertised address remains the stable device identity used by the SDK.

## Verify without a Note

```sh
cargo fmt -p note-desktop -- --check
cargo test -p note-desktop --all-targets
cargo clippy -p note-desktop --all-targets --no-deps -- -D warnings
cargo run -p note-desktop --example note -- --help
```

The tests use synthetic ATT packets and a fake Wi-Fi driver. They exercise association failure, cancellation, recovery after another process exits without cleanup, repeated recovery, a concurrent switch attempt, restoration failure, and a network that the user chose during or after an import. The Windows tests also check the WLAN profile XML. These commands require no recorder or network switching.

## Verify with a Note

Use a development machine and networks you are authorized to switch. On each desktop OS, scan for the Note, connect, confirm recording start from received audio, pause, resume, and stop. Import the completed file once through BLE and once with Wi-Fi into a fresh directory for each run. Compare verified file bytes and confirm afterward that the previous Wi-Fi network is active on Linux and Windows, and that the interface has left the Note on macOS.

Repeat an import with an unavailable Note AP and again with Ctrl+C during the transfer. Confirm the same, and that the temporary profile is gone. Finally, interrupt the process while the Note AP is active and run `recover-wifi` twice from a new process. On Linux, confirm the Note becomes connectable from a second host after disconnect. On macOS, use `Session::scan` to compare `Device::handle` with `Device::address` locally. Keep both identifiers out of shared test logs.
