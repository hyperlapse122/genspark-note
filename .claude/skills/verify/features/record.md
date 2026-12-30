# Record

A user starts a recording from the app or with the recorder's button, sees live audio arrive, pauses, resumes and stops. The recorder keeps the file.

## Sub-features

- `record-app` starts, pauses, resumes and stops through `Session`.
- `record-button` follows the recorder's button.
- `record-busy` refuses a second start.
- `record-events` reports the phases in order.

## How to get to it (user POV)

- Call `Session.start(quality)`, or tap Record in an example app.
- Press the recorder's button while the app polls.

## Driving it with note.py

Preconditions: the emulator is up and nothing is recording.

- **Record from the app.** `run record`. `start 1` answers with the phase `recording` and a file name. `pause` answers `paused`, `resume` answers `recording`, and `stop` answers `idle`.
- **Refuse a second start.** The same recipe has `!start 1` during the pause. It answers `Another operation is in progress`.
- **Follow the button.** `run import` begins with `control {"press":"start"}` and `control {"press":"stop"}`. `until recording 60` and `until idle` show that the session followed.
- **Proof.** `events` shows `starting`, `recording`, `packets`, `resuming`, `ending` and `stopped` in that order. `list` and `status` name the same file with the same size and CRC-32.

## Gotchas

- `stop` clears `file` and `packets` in the snapshot. Read the packet count before it.
- The packets of the snapshot are those the app received. The file can hold more, because the recorder also stores audio around a pause or a stop.
- The emulator records in real time, 50 packets a second.
