# Recorder storage and imports

Call `Session.inventory()` on a worker thread after connecting to an idle recorder. It returns capacity in kilobytes and reads a fresh file list. `Recording.start` and `Recording.end` use Unix seconds from the recorder. App timestamps can use Unix milliseconds. Multiply the recorder times by 1,000 before comparing them with app timestamps in milliseconds.

Keep the entire `Recording` returned by the inventory. Pass it to `Session.download(file, wifi)`. The SDK resolves the current file number using the name, byte count, start and end times, and CRC-32. A missing or changed entry returns `Changed`. An ambiguous entry returns `Corrupt`. `note_request_id(serial, file)` returns the same ID as the TypeScript `noteRequestId` for valid input. It requires a recording CRC and a 12-digit hexadecimal recorder address.

## Transfer and recovery

`wifi = true` prefers Wi-Fi when the recorder advertises both required abilities. The platform transport joins the access point and releases it afterward. On Apple platforms the system chooses the next network. On Linux and Windows the transport restores the previous one. Rust connects to the endpoint in the Wi-Fi reply. The test bridge adapts that endpoint when the emulator runs on a different host. If Wi-Fi drops, the SDK tries to reconnect over Bluetooth and resolves the file number again before requesting more data. If reconnection takes longer, reconnect and call `download` again with the same inventory entry. A verified, complete Wi-Fi import is available even if Bluetooth reconnection fails.

Use progress events or `Snapshot.progress` to read the durable byte count. `Session.cancel()` can run concurrently. A device button start takes priority when the SDK receives it over Bluetooth. When the access point temporarily disables Bluetooth, the recorder controls what is visible until Bluetooth returns. Network restoration failures are available through `ImportResult.restore_failed`, the session snapshot, and the `restoreFailed` event.

The SDK stores partial raw files in the session's private owner and recorder directory. A checkpoint records the synced byte count and a rolling CRC-32. Restarting discards any bytes after that checkpoint. Bluetooth and TCP packet widths can differ. On resume, the SDK requests packet 1 to learn the packet width. If the first unsaved byte falls in a later packet, the SDK requests that packet directly. It checks overlapping bytes against the partial file and appends only new bytes. File numbers can change without invalidating a checkpoint. The name, size, times, and CRC must still match. Files without an inventory CRC start fresh on a later call.

The SDK checks the full length and CRC before publishing a verified raw file. CRC-32 checks for accidental corruption. Missing CRC leaves a size-checked raw copy with `verified = false`. A CRC mismatch returns `Corrupt` and the next attempt begins at byte zero. Valid, fixed-width Opus packets also produce an Ogg Opus file when the raw copy is verified. An unsupported Opus layout can still produce a CRC-verified raw copy. The SDK syncs files before publication and also syncs directory entries on Unix.

## Recorder changes

Supply explicit consent to each operation. Use an authenticated, idle session for the selected owner and recorder.

| Operation | Checks |
| --- | --- |
| `delete_recording(file, confirmed)` | Rechecks the local copy's size and CRC in the active owner and recorder directory. Resolves the selected entry again, then confirms its absence in a new list after the delete acknowledgement. |
| `format_storage(confirmed)` | Waits for the format status and capacity in the success response. |
| `unbind(confirmed)`, `factory_reset(confirmed)` | Require an empty, freshly queried inventory and a bound SKU 602 recorder with protocol 24. Discover the recorder again after a confirmed or unknown outcome. |

Downloads preserve the recorder's files. If an operation may have reached the recorder and confirmation is lost, the SDK reports `UnknownOutcome`. Check the recorder before deciding whether to send a new command.

## Verification

Run `cargo test -p note-sdk storage::tests`. The suite uses synthetic recordings, a mock BLE adapter, and a loopback TCP server. It exercises the public session API and compares imported bytes with the source data. Destructive command tests use the mock recorder only. Physical radio behavior and platform network restoration require separate device testing.
