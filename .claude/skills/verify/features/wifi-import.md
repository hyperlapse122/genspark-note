# Wi-Fi import

A user imports a large recording over the recorder's access point. If Wi-Fi fails, the import finishes over Bluetooth without starting over.

## Sub-features

- `wifi-transfer` moves the file over the access point.
- `wifi-resume` continues over Bluetooth from the last saved packet.
- `wifi-off` turns the access point off afterwards.

## How to get to it (user POV)

- Call `Session.download(file, true)`, or turn on Wi-Fi for the import in an example app.

## Driving it with note.py

Preconditions: the emulator is up and nothing is recording.

- **Interrupted transfer.** `run wifi-import`. It records about nine seconds, so the file has more than one Wi-Fi packet, and cuts the transfer after the first one. `import last wifi` answers `verified: true` with the size from the inventory.
- **Proof.** The second `log` shows `wifi` with `on: true`, then `on: false`, then `opusfile` requests for packet 1 and next for packet 9. Packet 1 tells the SDK the packet size, and 9 is the first one that it does not have.
- **Whole transfer.** `printf 'connect\ncontrol {"faults":{}}\nstart 1\nuntil recording 60\nstop\nlog\nimport last wifi\nlog\n' | .claude/skills/verify/scripts/note.py run -`. The second `log` has no `opusfile` request.

## Gotchas

- The fault stays set after the recipe. Clear it with `control {"faults":{}}`.
- A file up to 8,192 bytes fits in one Wi-Fi packet and cannot show a resume.
- The emulator's access point is a loopback port. Joining it switches no network. The `wifi-recovery` skill covers the switch.
