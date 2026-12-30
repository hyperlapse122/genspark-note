---
name: wifi-recovery
description: Exhaustively checks that note-desktop gives the user's Wi-Fi network back after an import, in every order of crashes, failures, cancellations and a second process. Use it before and after a change to crates/note-desktop/src/wifi.rs, to a file in crates/note-desktop/src/wifi/, or to join_wifi, leave_wifi or recover_wifi, and when a report says that Wi-Fi was not restored.
---

# Wi-Fi recovery

To import a recording quickly, `note-desktop` moves the computer from the user's Wi-Fi network to the Note's access point and back. It writes a recovery record, `wifi-recovery.json`, before it switches. If the way back is lost, the user's computer stays offline and nothing tells them why.

`scripts/check.py` runs the real `Switcher` from `wifi.rs` on a fake operating system. It starts from every state that the program can reach and tries every answer the system can give. There is no hand-written copy of the logic, so a change to `wifi.rs` is checked as it is.

## Run

```sh
.claude/skills/wifi-recovery/scripts/check.py             # after each change, seconds once it is built
.claude/skills/wifi-recovery/scripts/check.py --mutants   # after a change to the rules, the harness or wifi.rs's structure
```

It needs only the repository's Rust toolchain and Python 3. It works in `target/wifi-recovery` and does not touch the working tree, the network or real recovery records. The first run compiles the dependencies, which takes about two minutes on a busy computer.

- `OK`, status 0: every rule holds, except those listed as known findings.
- `FAILED`, status 1: read the rule marked `BROKEN` and its numbered steps. They are the shortest path from a fresh start.
- `The exploration did not finish`: the code did not compile, panicked, or no longer fits the harness.

## Rules

| Rule | Meaning | Harm when it breaks |
| --- | --- | --- |
| `RecordBeforeSwitch` | The computer is never on the Note's network, or about to join it, without a recovery record. | After a crash nothing knows the way back. |
| `NetworkRestored` | When no record is left and no process is switching, the computer is on the network the user had. | The user is offline or on the wrong network, and no later run repairs it. |
| `OneSwitcher` | While one process is switching, another process gets `Busy` and changes nothing. | One import cuts off the other or overwrites its record. |
| `UserChoiceKeptAtRecovery` | Recovery of an earlier run does not take the computer off a network that the user chose since. | The next start moves the user off a working network, and can leave them offline when the old one is out of range. |
| `UserChoiceKeptAfterImport` | The end of an import does not take the computer off a network that the user chose during it. | The user's own switch is undone. |

## Known findings

There are none. If you find a break that you are not asked to fix, add the rule to `KNOWN` in `check.py` and describe the steps here. The check then prints `KNOWN` for it, and fails when a fix makes the rule hold again. A new way to break a rule that is already in `KNOWN` is not reported separately.

## Does my change touch this?

Sync commit: `bce37a5`

| Covered file | What to compare |
| --- | --- |
| `crates/note-desktop/src/wifi.rs` | `Switcher::{join, leave, recover, restore, record, lock}` and `Drop` run in the check. `state_directory`, `wait_until` and the validation of the SSID and password do not. |
| `crates/note-desktop/src/wifi/linux.rs` | `impl Driver`. The check does not run it. Compare it with `impl Driver for Os` in `explore.rs`. |
| `crates/note-desktop/src/wifi/macos.rs` | `join` and `release`. macOS chooses the next network, so `elsewhere` is always true and `rejoin` does nothing. |
| `crates/note-desktop/src/wifi/windows.rs` | The same |
| `crates/note-desktop/src/wifi/core_wlan.m` | The macOS half of the driver |
| `crates/note-desktop/src/lib.rs` | `recover_wifi`, `join_wifi` and `leave_wifi` forward to `Switcher`. |

`check.py` prints `CHANGED since …` for each covered file that differs from the sync commit. Move the sync commit only after you have confirmed that the fake system in `explore.rs` still allows everything that the drivers at the new commit can do.

## A real bug or an error in the harness?

Follow the printed steps in `wifi.rs` one by one. Each step is one call of a public method or one event outside the program, and the parts after it are the answers of the system in order.

- If each answer is possible with a real driver, it is a bug. Report it with the steps. Do not remove the answer from `Os` and do not add the rule to `KNOWN` to get a pass.
- If a driver cannot give that answer, correct `Os` and cite the driver code that rules it out.

When you change the behavior on purpose, change the rule in `World::check` or in `Os` with it. When you add a rule, add a mutant to `MUTANTS` that breaks it. When `check.py` says that a mutant no longer fits, update its text to the new code.

## What the fake system allows

- Joining succeeds, fails with the old network kept, fails offline, or reports an error although the computer is on the Note.
- Leaving fails or succeeds. The look at the current network succeeds or is refused. Rejoining succeeds, fails with no change, or fails offline.
- The process is killed before or after any driver call, or between two operations. The user can cancel at every cancellation check.
- The user switches networks between any two operations and once within an operation. The system can reconnect to the user's network on its own.
- A second process can start any operation between the operations of the first, and tries to recover inside each driver call.

## Not covered

- **A switch in the instant between `elsewhere` and `rejoin`.** No system offers a connect that applies only if nothing changed, so the harness does not count it.
- **A connection that is still being set up.** On Windows, `elsewhere` counts only an established connection. On Linux, it also counts a connection that was in progress when `release` was called. One that starts after the release does not count, because NetworkManager can connect to any saved network by itself.
- **The network after the Note on macOS.** The operating system chooses it, so `NetworkRestored` and the two `UserChoiceKept` rules say nothing about macOS beyond leaving the Note.
- **Power loss.** The order of `sync_all` calls is not checked, and `restore` does not sync the directory after it removes the record.
- **File errors.** A full disk or a damaged record is not simulated.
- **The drivers themselves**, NetworkManager, CoreWLAN and WLAN. The harness assumes that a join in progress ends with its process.
- **Several adapters.** There is one adapter. Choosing between adapters is covered by the unit tests in `wifi.rs`.
- **Time.** Timeouts are failures that can happen at any moment.
