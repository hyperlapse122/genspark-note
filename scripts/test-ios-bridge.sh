#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

if [[ $# != 2 ]]; then
    printf 'Usage: %s PATH_TO_XCTESTRUN XCODEBUILD_DESTINATION\n' "$0" >&2
    printf 'Example destination: platform=iOS Simulator,name=iPhone 18 Pro\n' >&2
    exit 2
fi
original=$1
destination=$2
[[ -f "$original" ]] || { printf 'Build the iOS tests first with scripts/apple.sh app.\n' >&2; exit 1; }
[[ -x target/debug/note-emulator ]] || cargo build --locked -p note-emulator
umask 077
private=$(mktemp -d "${TMPDIR:-/tmp}/note-ios-test.XXXXXXXX")
run_file="$(dirname "$original")/.note-test-$$.xctestrun"
server_pid=
cleanup() {
    [[ -z "$server_pid" ]] || { kill -TERM "$server_pid" 2>/dev/null || true; wait "$server_pid" 2>/dev/null || true; }
    rm -f -- "$run_file"
    rm -rf -- "$private"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
mkfifo "$private/start"
env -u NOTE_APP_KEY -u NOTE_AUTH_AES_KEY_HEX target/debug/note-emulator --port 0 > "$private/start" 2> "$private/server-error" &
server_pid=$!
if ! IFS= read -r -t 30 startup < "$private/start"; then
    printf 'The host model did not report readiness.\n' >&2
    exit 1
fi
printf '%s\n' "$startup" > "$private/bridge.json"
unset startup
python3 - "$original" "$run_file" "$private/bridge.json" "$private/passed" <<'PY'
import plistlib, sys
from pathlib import Path
original, target, bridge, marker = map(Path, sys.argv[1:])
with original.open('rb') as stream:
    config = plistlib.load(stream)
tests = config['NoteExampleTests']
tests.setdefault('EnvironmentVariables', {})['NOTE_TEST_BRIDGE_FILE'] = str(bridge.resolve())
tests.setdefault('TestingEnvironmentVariables', {})['NOTE_TEST_BRIDGE_FILE'] = str(bridge.resolve())
for env in ('EnvironmentVariables', 'TestingEnvironmentVariables'):
    tests[env]['NOTE_TEST_COMPLETION_FILE'] = str(marker.resolve())
with target.open('wb') as stream:
    plistlib.dump(config, stream)
PY
# Xcode finds a simulator leased from Simlock only in the lease's own device set.
device_set=()
[[ -z "${SIMLOCK_IOS_DEVICE_SET:-}" ]] || device_set=("-DVTSimulatorSetLocation=$SIMLOCK_IOS_DEVICE_SET")
xcodebuild test-without-building -xctestrun "$run_file" \
    ${device_set[@]+"${device_set[@]}"} \
    -destination "$destination" -parallel-testing-enabled NO \
    -only-testing:NoteExampleTests

[[ -f "$private/passed" ]] || { printf 'Host bridge test did not complete.\n' >&2; exit 1; }
