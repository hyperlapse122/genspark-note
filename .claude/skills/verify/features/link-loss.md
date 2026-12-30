# Lost link

The connection drops during a recording. The recorder goes on, the app shows an interrupted recording, and after a reconnect live audio continues in the same file.

## Sub-features

- `loss-reported` ends the poll with `Connection lost` and the phase `interrupted`.
- `loss-reconnect` finds the same recording again.
- `loss-stop` stops it after the reconnect.

## How to get to it (user POV)

- Walk out of range while recording, come back, and choose Reconnect. In code, call `Session.reconnect()`.

## Driving it with note.py

Preconditions: the emulator is up and nothing is recording.

- **Lose the link.** `run link-loss`. After `control {"dropLink":true}`, `!until idle` answers `Connection lost`. `state` answers `connected: false`, `phase: interrupted` and the same `file`.
- **Reconnect.** `reconnect` answers `connected: true` with the same `file`. `until recording 40` shows that new packets arrive.
- **Proof.** After `stop`, `list` has one new recording with that name.

## Gotchas

- `connect` refuses with `Another operation is in progress` while a session is connected.
- The emulator accepts a new connection at once. Real recorders need seconds, and the session retries.
- Losing the link and restarting the app are different. For a restart, end the recipe during the recording and start another one with `connect`.
