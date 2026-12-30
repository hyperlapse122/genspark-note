# Import and delete

A user saves a recording to the computer or phone, gets a playable copy, and can then delete the recording from the recorder.

## Sub-features

- `import-ble` saves a raw file whose size and CRC-32 match the recorder, and an Ogg Opus copy.
- `import-again` returns the saved copy without another transfer.
- `import-missing` reports a recording that is not on the recorder.
- `delete-guard` refuses to delete a recording without a verified copy.
- `delete` removes the recording from the recorder and keeps the copy.

## How to get to it (user POV)

- Call `Session.inventory()` and `Session.download(file, false)`, or choose a recording in an example app.
- Call `Session.delete_recording(file, true)`.

## Driving it with note.py

Preconditions: the emulator is up and nothing is recording.

- **Guard.** `run import`. It makes a recording, then `!delete last` answers `No verified local copy`.
- **Import.** `import last` answers `verified: true`, a size equal to the one in `list`, and the paths `raw` and `ogg`.
- **Import again.** The second `import last` answers the same paths.
- **Delete.** `delete last` answers `deleted`. The recording is missing from the `list` and `status` that follow.
- **Proof.** Both paths still exist after the delete. `python3 -c 'import sys,zlib; d=open(sys.argv[1],"rb").read(); print(len(d), zlib.crc32(d))' RAW` prints the size and CRC-32 from `list`.

## Gotchas

- `last` is the newest recording at that moment. After a delete it names another one.
- To show that the second import sent nothing, put `log` before and after it. It has no `opusfile` command.
- Paths are digests of the owner, the recorder and the recording. Take them from the answer.
