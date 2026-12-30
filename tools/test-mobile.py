#!/usr/bin/env python3
"""Run native project tests against a fresh, loopback-only SecondBrain Note model.

Build the app tests first with tools/check-android.sh or tools/check-apple.sh.
"""

import argparse
import json
import os
from pathlib import Path
import re
import selectors
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory

ROOT = Path(__file__).resolve().parents[1]
APP = "dev.h82.note.example"
BRIDGE = "files/note-bridge.json"
APK = ROOT / "android/app/build/outputs/apk"


def run(command, env, private):
    output = []
    with subprocess.Popen(command, cwd=ROOT, env=env, stdout=subprocess.PIPE,
                          stderr=subprocess.STDOUT, text=True, errors="replace") as test:
        for line in test.stdout:
            line = line.replace(private, "[redacted]")
            output.append(line)
            print(line, end="", flush=True)
        if test.wait():
            sys.exit("The mobile test runner returned a failure.")
    return "".join(output)


def android(device, startup, token, env):
    if not re.fullmatch("emulator-[0-9]+", device):
        sys.exit("Choose an Android emulator serial.")
    adb = [shutil.which("adb") or sys.exit("adb is not on PATH."), "-s", device]
    shell = [*adb, "shell"]
    if subprocess.check_output([*shell, "getprop", "ro.kernel.qemu"], text=True).strip() != "1":
        sys.exit("The instrumentation suite requires an isolated Android emulator.")
    for package in ("debug/app-debug.apk", "androidTest/debug/app-debug-androidTest.apk"):
        run([*adb, "install", "-r", APK / package], env, token)
    subprocess.run([*shell, "run-as", APP, "mkdir", "-p", "files"], check=True)
    if subprocess.run([*shell, "run-as", APP, "test", "-f", BRIDGE], check=False).returncode == 0:
        sys.exit("An existing host configuration is present. Select a fresh emulator.")
    try:
        # The connection details go through standard input, so they never appear in a process list.
        subprocess.run([*shell, "-T", f'run-as {APP} sh -c "cat > {BRIDGE}"'], input=startup, text=True, check=True)
        result = run([*shell, "am", "instrument", "-w", f"{APP}.test/androidx.test.runner.AndroidJUnitRunner"],
                     env, token)
    finally:
        subprocess.run([*shell, "run-as", APP, "rm", "-f", BRIDGE], check=False)
    # Instrumentation exits with status 0 when a test fails or a class does not load.
    if "OK (3 tests)" not in result:
        sys.exit("The instrumentation suite did not pass all 3 tests.")
    run(["android/gradlew", f"-Pandroid.injected.device.serial={device}", "-p", "android/consumer",
         "connectedDebugAndroidTest"], {**env, "ANDROID_SERIAL": device}, token)


def ios(device, startup, token, env):
    if not re.fullmatch("[0-9a-fA-F-]{36}", device):
        sys.exit("Choose an iOS Simulator UDID.")
    with TemporaryDirectory() as directory:
        bridge = Path(directory).resolve() / "bridge.json"
        bridge.touch(mode=0o600)
        bridge.write_text(startup)
        passed = bridge.with_name("passed")
        env = {**env, "TEST_RUNNER_NOTE_TEST_BRIDGE_FILE": str(bridge),
               "TEST_RUNNER_NOTE_TEST_COMPLETION_FILE": str(passed)}
        # Xcode finds a simulator leased from Simlock only in the lease's own device set.
        location = env.get("SIMLOCK_IOS_DEVICE_SET")
        simulator_set = [f"-DVTSimulatorSetLocation={location}"] if location else []
        run(["xcodebuild", *simulator_set, "-project", "apple/Example/NoteExample.xcodeproj",
             "-scheme", "NoteExample", "-destination", f"platform=iOS Simulator,id={device}",
             "-derivedDataPath", str(ROOT / "target/DerivedData"),
             "-parallel-testing-enabled", "NO", "test"], env, token)
        # A skipped host test also exits with status 0.
        if not passed.is_file():
            sys.exit("The host bridge test did not complete.")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("platform", choices=("android", "ios"))
    parser.add_argument("device", help="Android emulator serial or iOS Simulator UDID")
    args = parser.parse_args()
    binary = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")) / "debug/note-emulator"
    if not binary.is_file():
        sys.exit("Run cargo build --locked -p note-emulator first.")
    env = {key: value for key, value in os.environ.items() if key not in {"NOTE_APP_KEY", "NOTE_AUTH_AES_KEY_HEX"}}
    with subprocess.Popen([binary, "--port", "0"], env=env, stdout=subprocess.PIPE, text=True) as server:
        try:
            with selectors.DefaultSelector() as ready:
                ready.register(server.stdout, selectors.EVENT_READ)
                if not ready.select(timeout=30):
                    sys.exit("The test server did not report a listening address.")
            startup = server.stdout.readline()
            if not startup:
                sys.exit("The test server stopped before accepting connections.")
            suite = {"android": android, "ios": ios}[args.platform]
            suite(args.device, startup, json.loads(startup)["token"], env)
        finally:
            server.terminate()
            try:
                server.wait(timeout=5)
            except subprocess.TimeoutExpired:
                server.kill()


if __name__ == "__main__":
    main()
