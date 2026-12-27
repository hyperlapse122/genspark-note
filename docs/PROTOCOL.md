# Device integration notes

These notes describe the SDK's behavior for SKU 602, protocol 24. Other firmware may report different capabilities. The [wire codec](../packages/protocol/src/protocol.ts) defines the service and characteristic UUIDs, advertisement parser and frame encoders.

## From discovery to recording

1. Scan for advertisements and let the user select a recorder. Use the transport handle to connect. On macOS this handle can be a host-specific UUID. The device address comes from the advertisement.
2. Stop scanning before connecting. Subscribe to session events before the handshake so a recording already in progress can be reconciled with local state. Only request binding with the user's consent.
3. Persist the latest `onUnfinished` value per recorder and supply it as `unfinished` on reconnect. This lets a session distinguish an interrupted take from a new button press.
4. Track recording and pause events from the device. A lost link does not establish that the recorder stopped. Reconnect and check the inventory before discarding local audio.

## Import a stored file

Read a fresh inventory with `session.storage()`. File numbers may change. Keep the file name, size, start and end times, and CRC together. The times are Unix seconds on the recorder's clock. Use `noteRequestId` only with complete metadata.

Pass the inventory entry as `expected` when downloading. Write each packet durably before resolving `onPacket`. Resume with `fromByte` when switching transports. Bluetooth packet numbers do not carry over to Wi-Fi. Keep partial files separate from completed imports.

Verify the final byte count and CRC-32 against the inventory before accepting a file. CRC-32 detects accidental corruption. It does not authenticate the sender. If a checksum is missing, preserve the source until you can verify the import independently.

The device stores raw 20 ms Opus packets. Use `storedPackets` to split the data into 40-byte mono or 80-byte stereo frames. A file extension alone does not turn those frames into an Ogg stream. The [Swift muxer](../packages/react-native/ios/NoteKit/Sources/NoteKit/OggOpusMuxer.swift) writes Ogg headers, audio pages and the end marker.

Keep the original recording until the imported copy is readable and backed up. The SDK exposes explicit deletion and formatting operations. Neither is necessary to download a file.
