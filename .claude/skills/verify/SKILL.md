---
name: verify
description: Drives the SecondBrain Note SDK the way an app does. It starts a disposable note-emulator, runs scan, connect, record, import and delete through the public Rust Session, and keeps the transcript as evidence. Use it to prove a change in crates/note-sdk, note-bridge, note-emulator or note-audio, and to choose the right check for the desktop CLI, the mobile apps and the firmware emulator.
---

# Verify the Note SDK

This repository is an SDK. Its users are apps that call `Session`: scan for a recorder, connect, record, list and import. Unit tests cover the parts. This skill runs whole sessions against `note-emulator`, a model of the recorder on the loopback interface, with public test keys. It needs no recorder, no Bluetooth and no private keys.

Read [`features/README.md`](features/README.md) before you drive, then the file of the feature that you changed.

## Launch

Run every command from the repository root.

```sh
.claude/skills/verify/scripts/note.py up
```

It builds `note-emulator` and the driver into `target/verify/build`, starts the emulator on a free port and prints `ready` with the run directory. The emulator is empty, bound to an owner and at 87% battery. The first build takes one or two minutes, later ones a few seconds.

Set `NOTE_VERIFY_RUN=<name>` for each run that you want beside others. Every run has its own emulator, port, token and recordings in `target/verify/<name>`.

After you change code, stop the emulator and start it again. `up` builds both programs from the working tree.

## Doctor

```sh
.claude/skills/verify/scripts/note.py doctor
```

It fails when the emulator is gone or when it was started from another commit. Otherwise it prints the revision and the recorder's state. `+changes` in the revision means that `crates` had uncommitted changes. It cannot see that you edited code again after `up`, so restart in that case.

## Drive

```sh
.claude/skills/verify/scripts/note.py run .claude/skills/verify/features/record.txt
printf 'scan\nconnect\nlist\n' | .claude/skills/verify/scripts/note.py run -
```

A recipe has one command per line. Each prints one line of JSON with `ok` or `error`. A line that starts with `!` must fail. The run stops with status 1 at the first line that does not do what it should.

| Command | Session call |
| --- | --- |
| `scan`, `connect`, `disconnect`, `reconnect` | The same calls. `connect` takes the Note that `scan` found. |
| `start 0`, `start 1`, `start 2`, `pause`, `resume`, `stop`, `state` | The same calls, `state` is `snapshot` |
| `until PHASE [PACKETS]` | `poll` until the phase is reached and that many packets arrived, for at most 20 s |
| `list`, `import NAME [wifi]`, `delete NAME` | `inventory`, `download`, `delete_recording` with consent. `last` stands for the newest recording. |
| `events` | Kinds from `next_event` since the last call |
| `control JSON` | What a person or the environment does: the recorder's button, a lost link, a fault. [All commands](../../../docs/emulator.md#http-control) |
| `log`, `status` | The recorder's own view |

One recipe is one app process. Recordings on the emulator and saved files last until `down`, so a second recipe acts like a restarted app.

## Evidence

`run` writes each transcript to `target/verify/<run>/evidence/<time>-<recipe>.jsonl` and prints the path. Saved recordings are in `target/verify/<run>/recordings`.

A proof has these parts:

- The commands go through `Session`, as an app does. `control` is only for what happens outside the app.
- The transcript shows the action and the state after it. For example, `list` after `delete`.
- The recorder agrees. Compare `status` or `log` with what the session says.
- Files exist. For an import, check the size and CRC-32 of the `raw` file against `list`, and decode the `ogg` file if audio code changed.

The emulator is a model that this project wrote. It proves the SDK's behavior against that model and says nothing about the manufacturer's firmware or real radio.

## Clean up

```sh
.claude/skills/verify/scripts/note.py down
```

It stops only the emulator that this run started, and keeps the evidence and recordings. Run it after a failed attempt too.

## Other surfaces

| Surface | Check |
| --- | --- |
| Rust desktop CLI, `cargo run -p note-desktop --example note` | It uses real Bluetooth. `-- --help` is safe. Other commands start with Wi-Fi recovery and can switch networks. Drive a real recorder only when its owner asks. For Wi-Fi switching, use the `wifi-recovery` skill. |
| Android app | `scripts/test-android-bridge.sh`, see [`docs/android.md`](../../../docs/android.md) |
| iOS app | `scripts/test-ios-bridge.sh`, see [`docs/ios-bridge-test.md`](../../../docs/ios-bridge-test.md) |
| Manufacturer's firmware | The protocol tests in [`docs/firmware.md`](../../../docs/firmware.md#verify-execution). They need private files and keys, and several minutes. |

Run `/maintain-verification-skill` when commands, features or the emulator changed.
