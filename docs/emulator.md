# SecondBrain Note emulator

The Rust model simulates a SecondBrain Note SKU 602 with protocol 24. It exposes
the legacy GATT bridge, HTTP controls, and Wi-Fi file server. For the status of the environment
that runs a manufacturer image, see the [firmware guide](firmware.md).

## Start a session

Run the CLI from the workspace root. Use `--port 0` for parallel tests.

```sh
cargo run -p note-emulator -- --port 0
```

The CLI prints one JSON object to stdout when the bridge is ready. The fields
match the previous emulator CLI.

```json
{"url":"ws://127.0.0.1:47821/","controlUrl":"http://127.0.0.1:47821/","token":"…","address":"02:00:00:00:00:01","keys":"test"}
```

Give the client the `url` and `token`. A connection uses the public test
credentials by default. Set both `NOTE_APP_KEY` and `NOTE_AUTH_AES_KEY_HEX` to
change them. The CLI reports the credential source as `test` or `environment`.

| Flag | Effect |
| --- | --- |
| `--port NUMBER` | Bridge port. Defaults to 47821. Use 0 for a free port. |
| `--token TEXT` | Set a token of at least 16 characters. The default is random. |
| `--file PATH` | Preload a recording. Repeat the flag for multiple files. The CLI uses the filename and modification time for its metadata. |
| `--audio PATH` | Repeat the supplied raw 40-byte mono Opus packets as microphone input. |
| `--battery NUMBER` | Set the battery level from 0 to 100. Defaults to 87. |
| `--unbound` | Start without an account binding. |
| `--help` | Print usage and exit. |

The CLI releases its sockets on SIGINT or SIGTERM on Unix and on Ctrl+C
or console close on Windows. Files added with `--file` remain untouched
on the host. The model keeps its recording and transfer state in memory.

## Control a session in Rust

`note_emulator::start()` starts an isolated session with an ephemeral
port and the public test credentials. `start_with(Options)` also accepts
preloaded recordings, microphone input, storage capacity, a custom device
address, transport packet sizes, and manual time. The server can be shared across threads.

```rust
fn main() -> Result<(), String> {
    let note = note_emulator::start_with(note_emulator::Options {
        virtual_time: true,
        ..Default::default()
    })?;

    note.control(r#"{"press":"start"}"#.into())?;
    note.control(r#"{"advanceMs":1000}"#.into())?;
    note.control(r#"{"press":"stop"}"#.into())?;
    let bytes = note.recording("REC00001.raw").unwrap();
    assert_eq!(bytes.len(), 2000);
    note.stop();
    Ok(())
}
```

`url()` and `token()` supply the values for the SDK's bridge client.
`status()` and `events(since)` return JSON. Calling `stop()` more than once
has the same effect as calling it once. Dropping the server also stops it.

The public test keys are `TEST_APP_KEY` and `TEST_AUTH_AES_KEY_HEX`. Their
values match the legacy test keys, `0123456789abcdef` and
`000102030405060708090a0b0c0d0e0f`.

## HTTP control

Use the startup token in the `Authorization: Bearer TOKEN` header or in a
URL-encoded `token` query parameter. The HTTP listener binds to `127.0.0.1`.

```sh
curl -H "Authorization: Bearer $TOKEN" "${CONTROL_URL}status"
curl -H "Authorization: Bearer $TOKEN" "${CONTROL_URL}events?since=12"
curl -H "Authorization: Bearer $TOKEN" -d '{"press":"start"}' "${CONTROL_URL}control"
```

`GET /status` reports the link, recording, battery, binding, Wi-Fi state, and
stored files. It also reports `capacityKB`, `freeKB`, `clockMs`, `virtualTime`,
and the remaining fault settings. `GET /events?since=12` returns events with
a sequence greater than 12. Omit `since` to read the available history. The
session retains its latest 1,000 events. A command event omits the binary
arguments to the authentication commands. On a test bridge instance named
`control`, use `control.events(0u)` in Kotlin or `control.events(since: 0)`
in Swift. Pass the last observed sequence number to request newer events.
An empty array means the client is up to date. A failed request returns a
JSON object containing an `error` field.

`POST /control` takes one command in each JSON object and returns the new
status. The Rust `control(String)` method uses the same commands.

| Command | Effect |
| --- | --- |
| `{"press":"start"}` | Press a button. Also accepts `pause`, `resume`, or `stop`. |
| `{"battery":0}` | Set the value returned on the next GATT battery read. |
| `{"bound":false}` | Change the account binding indicated in advertising data. |
| `{"dropLink":true}` | Close the Bluetooth link. An active recording continues. |
| `{"capacityKB":8}` | Change the storage capacity in 1,024-byte units. |
| `{"audio":"…"}` | Replace the microphone input with Base64-encoded raw 40-byte mono Opus packets. |
| `{"clock":"manual"}` | Pause advancement of the model clock. Use `"realtime"` to resume it. |
| `{"advanceMs":1000}` | Enter manual time and advance the model by the supplied number of milliseconds. |
| `{"faults":{"damagedFilePackets":1}}` | Replace the fault settings. Use an empty `faults` object to clear them. |

Manual time advances recording, the 20-second authentication deadline, and
the one-second button echo deadline. If you start a session with
`virtual_time: true`, time begins at Unix time 1,700,000,000 seconds. One command can advance up
to one hour. Low-level network events such as WebSocket scan delivery and
TCP I/O use the host clock. The device RTC command sets the time used for
file metadata. Event times follow the session clock. If a client consumes live audio during
manual time, advance in batches and let it read notifications between batches.

Set these fault fields inside the `faults` object.

| Field | Effect |
| --- | --- |
| `ignoredRecordCommands` | Ignore this many upcoming record commands. |
| `ignoredFileRequests` | Ignore this many upcoming BLE packet requests. |
| `damagedFilePackets` | Alter this many upcoming BLE packet bodies after calculating their CRC. |
| `duplicateFilePackets` | Send the preceding BLE packet again before this many requests for packet 2 or later. |
| `ignoredWifiRequests` | Ignore this many upcoming Wi-Fi transfer requests. |
| `damagedWifiPackets` | Alter this many upcoming Wi-Fi packet bodies after calculating their CRC. |
| `disconnectWifiAfterPackets` | Close the TCP connection after this many packets in a transfer. |
| `stallWifiAfterPackets` | Leave the TCP connection open and stop sending after this many packets in a transfer. |
| `muteStream` | Suppress live audio notifications while retaining the audio in storage. |

## Bridge and file protocol

The WebSocket accepts the same token as HTTP. Each JSON request carries
an integer `id` and an `op` of `scan`, `stopScan`, `connect`, `disconnect`,
`subscribe`, `read`, or `write`. Answers return the same `id`. The bridge
pushes `advertisement`, `notification`, and `disconnected` events. GATT
values use standard Base64. The bridge sends the write acknowledgement before
the corresponding notifications. A stalled client that fills its output queue
loses the socket and its GATT link.

The model provides the SKU 602 advertising bytes, the legacy AES app-key
handshake, information and battery reads, device button notifications,
recording commands, binding, and storage commands. The file list returns
a decimal CRC string and declares an 80-byte frame size, as the legacy
model did. The default microphone records 40-byte mono packets. Use the
packet bytes to identify the actual format.

The GATT Wi-Fi command opens a TCP listener on a separate loopback port.
It returns that endpoint in the legacy Wi-Fi reply and normally drops the
GATT link. When a client connects, TCP sends `*DEV#filecmd#1#`. A
`*APP#filect#STATUS#SERIAL#PACKET#DELETE#OFFSET#` request sends numbered
`*DEV#filect#` headers and CRC-checked packet bodies. Packet numbering
starts at 1. Cancel with `*APP#filecmd#0#` and turn Wi-Fi off with
`*APP#wifi#0#`. The client resumes by requesting the packet containing the
saved byte position and discarding its already saved prefix. Packet sizes
default to 8,192 bytes over TCP and 1,024 bytes over GATT.

The access point is a local TCP listener. It leaves the host's wireless
network alone. Device tests outside the host loopback namespace need a
forward for the bridge and, for Wi-Fi downloads, a route or forward for
the separately advertised TCP port.

## Model assumptions

- The existing model assumes the recorder acts alone if a connected app
  fails to echo a button press within one second. It also assumes full
  storage stops a recording and a factory reset removes the binding.
- Generated filenames and default transfer packet sizes are model choices.
  The bundled microphone input repeats the previous emulator's synthetic
  440 Hz tone. Recording quality options 0, 1, and 2 all use the same mono
  fixture and wire format.
- The model allows one active GATT link and uses the same synthetic address
  in each isolated session. Real radio conditions, Wi-Fi association, and
  platform network restoration require separate tests.

On authentication the model reports a paused take with a named pause frame.
The SDK uses this model assumption to test an offline stop. A silent recorder
leaves the outcome unresolved until the same file appears in a fresh inventory.
