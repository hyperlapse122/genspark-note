#!/usr/bin/env python3
"""Run a disposable note-emulator and drive the real SDK session against it.

    note.py up            build, start an emulator, print its run directory
    note.py doctor        check that the emulator of the latest run answers
    note.py run FILE      run the commands in FILE ("-" for standard input)
    note.py down          stop the emulator. The evidence stays

NOTE_VERIFY_RUN names the run, so several can exist side by side. The default is "default".
"""

import json
import os
import pathlib
import signal
import subprocess
import sys
import time
import urllib.request

# This file also runs from the copy that dotagents installs, which is one directory deeper.
ROOT = next(path for path in pathlib.Path(__file__).resolve().parents if (path / "agents.toml").is_file())
BUILD = ROOT / "target/verify/build"
RUN = ROOT / "target/verify" / os.environ.get("NOTE_VERIFY_RUN", "default")
DRIVER = ROOT / "skills/verify/driver/Cargo.toml"


def revision() -> str:
    git = lambda *args: subprocess.check_output(["git", *args], cwd=ROOT, text=True).strip()
    return git("rev-parse", "--short", "HEAD") + ("+changes" if git("status", "--porcelain", "crates") else "")


def build() -> None:
    env = {**os.environ, "CARGO_TARGET_DIR": str(BUILD)}
    for manifest, name in ((ROOT / "Cargo.toml", "note-emulator"), (DRIVER, "note-drive")):
        subprocess.run(
            ["cargo", "build", "-q", "--locked", "--manifest-path", manifest, "-p", name], env=env, check=True
        )


def live() -> dict:
    try:
        return json.loads((RUN / "emulator.json").read_text())
    except FileNotFoundError:
        sys.exit("No emulator in this run. Start one with: note.py up")


def ours(pid: int) -> bool:
    """The process still is the emulator that this run started."""
    listed = subprocess.run(["ps", "-o", "command=", "-p", str(pid)], capture_output=True, text=True).stdout
    return str(BUILD) in listed


def up() -> None:
    if (RUN / "emulator.json").exists():
        sys.exit(f"{RUN} already has an emulator. Stop it with: note.py down")
    build()
    RUN.mkdir(parents=True, exist_ok=True)
    env = {k: v for k, v in os.environ.items() if k not in ("NOTE_APP_KEY", "NOTE_AUTH_AES_KEY_HEX")}
    with open(RUN / "emulator.err", "w") as errors:
        process = subprocess.Popen(
            [BUILD / "debug/note-emulator", "--port", "0"],
            stdout=subprocess.PIPE, stderr=errors, text=True, env=env, start_new_session=True,
        )
    ready = process.stdout.readline()
    if not ready:
        sys.exit((RUN / "emulator.err").read_text())
    state = RUN / "emulator.json"
    state.touch(mode=0o600)
    state.write_text(json.dumps({**json.loads(ready), "pid": process.pid, "revision": revision()}))
    print(f"ready  {RUN}")


def doctor() -> None:
    note = live()
    if not ours(note["pid"]):
        sys.exit("The emulator of this run is gone. Run: note.py down, then note.py up")
    request = urllib.request.Request(note["controlUrl"] + "status", headers={"Authorization": f"Bearer {note['token']}"})
    status = json.load(urllib.request.urlopen(request, timeout=5))
    if note["revision"] != revision():
        sys.exit(f"The emulator runs {note['revision']}, but the checkout is {revision()}. Restart it")
    print(json.dumps({"revision": note["revision"], "keys": note["keys"], "status": status}))


def run(source: str) -> int:
    note = live()
    commands = sys.stdin.read() if source == "-" else pathlib.Path(source).read_text()
    name = "stdin" if source == "-" else pathlib.Path(source).stem
    evidence = RUN / "evidence" / f"{time.strftime('%H%M%S')}-{name}.jsonl"
    evidence.parent.mkdir(exist_ok=True)
    result = subprocess.run(
        [BUILD / "debug/note-drive", note["url"], RUN / "recordings"],
        input=commands, capture_output=True, text=True, env={**os.environ, "NOTE_DRIVE_TOKEN": note["token"]},
    )
    evidence.write_text(result.stdout)
    print(result.stdout, end="")
    print(result.stderr, end="", file=sys.stderr)
    print(f"exit {result.returncode}, evidence {evidence}")
    return result.returncode


def down() -> None:
    note = live()
    if ours(note["pid"]):
        os.kill(note["pid"], signal.SIGTERM)
        limit = time.monotonic() + 10
        while ours(note["pid"]):
            if time.monotonic() > limit:
                sys.exit(f"The emulator, process {note['pid']}, did not stop")
            time.sleep(0.05)
    (RUN / "emulator.json").unlink()
    print(f"stopped. Evidence and saved recordings stay in {RUN}")


if __name__ == "__main__":
    match sys.argv[1:]:
        case ["up"]:
            up()
        case ["doctor"]:
            doctor()
        case ["run", source]:
            sys.exit(run(source))
        case ["down"]:
            down()
        case _:
            sys.exit(__doc__)
