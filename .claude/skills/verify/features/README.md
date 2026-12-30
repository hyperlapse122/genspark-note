# Note SDK verification map

This directory is the maintained source for verifying what an app can do with the SDK. Read this index, then use the file of the feature as the recipe.

## Baseline preconditions

- `note.py up` printed `ready` and `note.py doctor` passes. Both are in `.claude/skills/verify/scripts`.
- The emulator belongs to this run. Never drive an emulator that something else started.
- The recipes work on an emulator with or without earlier recordings.

## Driving conventions

- Below, `run NAME` means `.claude/skills/verify/scripts/note.py run .claude/skills/verify/features/NAME.txt`.
- Wait with `until`, not with a pause.
- Clear faults with `control {"faults":{}}` before the next recipe.

## Proof and skip reporting

- Keep the `.jsonl` transcript and give its path.
- Confirm each change from a second view: `list`, `status`, `log`, or the file on disk.
- Report a path that you could not reach with the command and its error. Do not count another path in its place.

## Features

- [Record](./record.md): start, pause, resume and stop from the app or with the recorder's button.
- [Import and delete](./import.md): save a verified copy over Bluetooth, then remove the recording from the recorder.
- [Lost link](./link-loss.md): lose the connection during a recording and continue.
- [Wi-Fi import](./wifi-import.md): transfer over the access point and fall back to Bluetooth.
