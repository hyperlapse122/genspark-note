#!/usr/bin/env python3
"""Explore every state of the Wi-Fi switch in crates/note-desktop/src/wifi.rs.

    check.py            check the working tree
    check.py --mutants  also show that each rule fails on a broken variant

Exit status 0 means that only the known findings are left. The working tree is not changed.
"""

import argparse
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor

HERE = pathlib.Path(__file__).resolve().parent
# This file also runs from the copy that dotagents installs, which is one directory deeper.
ROOT = next(path for path in HERE.parents if (path / "agents.toml").is_file())
WORK = ROOT / "target/wifi-recovery"
WIFI = "crates/note-desktop/src/wifi.rs"
RULES = ["RecordBeforeSwitch", "NetworkRestored", "OneSwitcher",
         "UserChoiceKeptAtRecovery", "UserChoiceKeptAfterImport"]
# Rules that the current code is known to break. SKILL.md describes each finding.
KNOWN: set[str] = set()

RECORD = "        self.record(&record)?;\n"
RELEASE = "        let released = self.driver.release(&record);\n"
RESULT = "        released.and(rejoined)?;\n"
# name: (rules that must fail, text in wifi.rs, its broken replacement)
MUTANTS = {
    "switch before the record is written": (
        ["RecordBeforeSwitch"],
        [
            (RECORD, ""),
            ("        if outcome.is_err() {\n", RECORD + "        if outcome.is_err() {\n"),
        ],
    ),
    "forget the record when restoring fails": (
        ["NetworkRestored"],
        [(RESULT, "        let _ = released.and(rejoined);\n")],
    ),
    "remove the record before restoring": (
        ["NetworkRestored"],
        [
            (
                "        let released = self.driver.release(&record);\n",
                "        fs::remove_file(&path).map_err(|_| NoteError::Io)?;\n"
                "        let released = self.driver.release(&record);\n",
            ),
            ("        fs::remove_file(path).map_err(|_| NoteError::Io)\n", "        Ok(())\n"),
        ],
    ),
    "go on when another process has the lock": (
        ["OneSwitcher"],
        [("        file.try_lock().map_err(|error| match error {\n",
          "        let _ = file.try_lock().map_err(|error| match error {\n"),
         ("            TryLockError::Error(_) => NoteError::Io,\n        })?;\n",
          "            TryLockError::Error(_) => NoteError::Io,\n        });\n")],
    ),
    "leave a network that the user chose": (
        ["UserChoiceKeptAtRecovery", "UserChoiceKeptAfterImport"],
        [("                Ok(true) => Ok(()),\n                Ok(false) =>", "                Ok(_) =>")],
    ),
    "look at the network before leaving the Note": (
        ["UserChoiceKeptAtRecovery", "UserChoiceKeptAfterImport"],
        [
            (RELEASE, "        let elsewhere = self.driver.elsewhere(&record);\n" + RELEASE),
            ("match self.driver.elsewhere(&record) {", "match elsewhere {"),
        ],
    ),
}


def copy(source: str) -> None:
    """Put the workspace with `source` as wifi.rs into the scratch directory."""
    WORK.mkdir(parents=True, exist_ok=True)
    copy = WORK / "tree"
    shutil.rmtree(copy, ignore_errors=True)
    copy.mkdir()
    for name in ("Cargo.toml", "Cargo.lock"):
        shutil.copy2(ROOT / name, copy)
    # copy2 keeps the times, so Cargo rebuilds only what changed.
    shutil.copytree(ROOT / "crates", copy / "crates")
    module = f'\n#[cfg(test)]\n#[path = "{HERE.as_posix()}/explore.rs"]\nmod explore;\n'
    (copy / WIFI).write_text(source + module)


def scratch() -> dict[str, str]:
    """The code syncs its files. Only a file system in memory makes thousands of runs quick."""
    return {"TMPDIR": "/dev/shm"} if os.access("/dev/shm", os.W_OK) else {}


def build(source: str, name: str) -> pathlib.Path:
    copy(source)
    run = subprocess.run(
        ["cargo", "test", "-q", "--locked", "-p", "note-desktop", "--lib", "--no-run", "--message-format=json"],
        cwd=WORK / "tree",
        env={**os.environ, "CARGO_TARGET_DIR": str(WORK / "build")},
        capture_output=True,
        text=True,
    )
    built = [json.loads(line).get("executable") for line in run.stdout.splitlines() if line.startswith("{")]
    if run.returncode or not any(built):
        sys.exit(f"The exploration did not finish.\n{run.stdout[-4000:]}{run.stderr[-4000:]}")
    program = WORK / f"explore-{name.replace(' ', '-')}"
    program.unlink(missing_ok=True)
    shutil.copy2(next(filter(None, built)), program)
    return program


def explore(program: pathlib.Path) -> tuple[str, dict[str, list[str]]]:
    run = subprocess.run(
        [program, "wifi::explore::explore", "--exact", "--nocapture"],
        env={**os.environ, **scratch()},
        capture_output=True,
        text=True,
    )
    if run.returncode or "\nDONE" not in run.stdout:
        sys.exit(f"The exploration did not finish.\n{run.stdout[-4000:]}{run.stderr[-4000:]}")
    broken: dict[str, list[str]] = {}
    for line in run.stdout.splitlines():
        if line.startswith("BROKEN "):
            broken[line.split()[1]] = steps = []
        elif line.startswith("  ") and broken:
            steps.append(line)
    return re.search(r"EXPLORED (.*)", run.stdout)[1], broken


def drift() -> None:
    text = (HERE.parent / "SKILL.md").read_text()
    sync = re.search(r"^Sync commit: `([0-9a-f]+)`", text, re.M)[1]
    files = re.findall(r"^\| `(crates/[^`]+)` \|", text, re.M)
    changed = subprocess.run(
        ["git", "diff", "--name-only", sync, "--", *files],
        cwd=ROOT, capture_output=True, text=True, check=True,
    ).stdout.split()
    for name in changed:
        print(f"CHANGED since {sync}: {name}. Compare it with explore.rs, then move the sync commit.")


def mutate(source: str, name: str) -> str:
    for old, new in MUTANTS[name][1]:
        if source.count(old) != 1:
            sys.exit(f"The mutant '{name}' no longer fits wifi.rs. Update MUTANTS in check.py.")
        source = source.replace(old, new)
    return source


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--mutants", action="store_true", help="also run the broken variants")
    args = parser.parse_args()
    source = (ROOT / WIFI).read_text()
    drift()

    print("Working tree")
    size, broken = explore(build(source, "tree"))
    print(f"  {size}")
    ok = True
    for rule in RULES:
        if rule not in broken:
            fixed = rule in KNOWN
            ok &= not fixed
            print(f"  holds   {rule}" + (" (a known finding is gone: remove it from KNOWN)" if fixed else ""))
            continue
        ok &= rule in KNOWN
        print(f"  {'KNOWN ' if rule in KNOWN else 'BROKEN'}  {rule}")
        print("\n".join("  " + step for step in broken[rule]))

    if args.mutants:
        # Cargo builds one after another. The explorations are independent.
        with ThreadPoolExecutor(min(4, os.cpu_count() or 1)) as pool:
            runs = {name: pool.submit(explore, build(mutate(source, name), name)) for name in MUTANTS}
        for name, (rules, _) in MUTANTS.items():
            size, found = runs[name].result()
            print(f"Mutant: {name}\n  {size}")
            for rule in rules:
                ok &= rule in found
                print(f"  {'caught by' if rule in found else 'MISSED by'} {rule}")
    print("OK" if ok else "FAILED")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
