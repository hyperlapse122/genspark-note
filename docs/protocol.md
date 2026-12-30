# SecondBrain Note integration notes

The baseline observations cover SKU 602 and **protocol 24**. The firmware version is unknown. The [parser](../crates/note-sdk/src/lib.rs) accepts a SecondBrain Note advertisement with 25 or more manufacturer bytes, a printable three-byte SKU, `NV` at bytes 23–24 and protocol 21 or later. Recognition alone cannot establish compatibility.

| Manufacturer bytes, zero based | Use |
| --- | --- |
| 0–2, 3–8 | SKU and recorder address in wire order. Use the OS handle for GATT. CoreBluetooth may supply an unrelated UUID. |
| 15, 16–19, 20 | Bit 6 indicates registration, then the big-endian ability mask and the protocol byte. |
| 23–24 | Signature checked before offering the recorder. Android restores the two bytes split out by its manufacturer-data API. |

## Connect and record

1. Stop scanning before connecting. Subscribe to notifications and check the maximum write length. The 45-byte key frame must fit in a single write. The [codec](../crates/note-sdk/src/protocol.rs) buffers fragmented headers and binary payloads, including embedded delimiters, and separates successive frames. For legacy short record and button acknowledgements it waits for another header or a receive gap before accepting the shorter form.
2. Provide `NOTE_APP_KEY` as 16 printable ASCII characters and `NOTE_AUTH_AES_KEY_HEX` as 32 hexadecimal characters, without trimming. The app-key payload is a fresh 16-byte IV followed by a single AES-128-CBC block without padding. The encoder retries delimiter collisions. SKU 602 sends switch, appkey, algkey, RTC in seconds and OS type, in that order. The recorder answers the last three with `*DEV#algkey#`, 16 arbitrary bytes and `#`, then `*DEV#rtc#0#<seconds>#` and `*DEV#ostype#`. The client ignores these answers. Request registration only after explicit consent. Reject a negative authentication result separately from missing replies. A missing battery reading and a measured 0% are distinct.
3. Use one directory and owner for the lifetime of a recorder session. The [session](../crates/note-sdk/src/session.rs) persists its unfinished take under hashed owner and device paths. A start or resume is provisional until the first audio arrives. Quality 0, 1 and 2 are wire values. A device button starts a new take and gets a command echo. Link loss preserves the take.
4. Reconnect with the same owner. The SDK compares a live announcement to the saved filename before replaying an offline stop. If another take is active, it withholds the stream and sends neither a stop nor a file-list request. The owner's unresolved take stays on disk. Reconnect once the recorder is quiet so the SDK can check for that take in the latest inventory. An unresolved identity blocks control. A new owner cannot receive the old live stream. Device-side archives carry no owner field. Anyone authorized to read the recorder can see its inventory. Keep local copies separate and restrict physical access accordingly.

The protocol has no reliable unique identifier for an unfinished take across filename reuse. A receive gap during an optional suffix is also ambiguous. Keep these assumptions separate from physical observations. See the [model assumptions](emulator.md) and [radio checklist](https://github.com/hyperlapse122/genspark-note/issues/7).

## Import a stored file

Read a fresh `session.inventory()`. Keep the name, size, recorder start and end in Unix seconds, and CRC together. Use `noteRequestId` only with complete metadata. Pass the entire entry to `download`. The SDK resolves the current file number and commits the byte position after a durable write. BLE and TCP packet numbers are independent.

Verify size and CRC-32 before accepting a file. CRC-32 detects accidental corruption and provides no sender authentication. The SDK preserves the original when the expected CRC is unavailable or incorrect. Explicit deletion requires confirmation and a verified local copy. See [storage and recovery](recordings.md).

The recorder stores raw 20 ms Opus packets. The [audio crate](../crates/note-audio) handles 40-byte mono and 80-byte stereo input, including incorrect frame size hints, and writes Ogg headers, audio pages and the end marker. Keep the source until you have verified and backed up the copy.
