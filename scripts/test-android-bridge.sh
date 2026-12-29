#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
umask 077
device=(adb -e)
if [[ -n ${ANDROID_SERIAL:-} ]]; then
    [[ $ANDROID_SERIAL == emulator-* ]] || { echo "Select a test emulator." >&2; exit 2; }
    device=(adb -s "$ANDROID_SERIAL")
fi
[[ $( "${device[@]}" shell getprop ro.kernel.qemu | tr -d '\r' ) == 1 ]] || {
    echo "The instrumentation suite requires an isolated Android emulator." >&2
    exit 1
}
app=dev.h82.note.example
"${device[@]}" install -r android/app/build/outputs/apk/debug/app-debug.apk
"${device[@]}" install -r android/app/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk
"${device[@]}" shell run-as "$app" mkdir -p files
if "${device[@]}" shell run-as "$app" test -f files/note-bridge.json; then
    echo "An existing host configuration is present. Select a fresh emulator." >&2
    exit 1
fi
cargo build --locked -p note-emulator
work=$(mktemp -d)
server=
cleanup() {
    if [[ -n $server ]]; then
        kill -TERM "$server" 2>/dev/null || true
        wait "$server" || true
    fi
    "${device[@]}" shell run-as "$app" rm -f files/note-bridge.json
    rm -rf "$work"
}
trap cleanup EXIT
mkfifo "$work/ready"
env -u NOTE_APP_KEY -u NOTE_AUTH_AES_KEY_HEX "${CARGO_TARGET_DIR:-target}/debug/note-emulator" --port 0 > "$work/ready" &
server=$!
IFS= read -r -t 30 startup < "$work/ready"
printf '%s\n' "$startup" | "${device[@]}" shell -T 'run-as dev.h82.note.example sh -c "cat > files/note-bridge.json"'
unset startup
"${device[@]}" shell am instrument -w "$app.test/androidx.test.runner.AndroidJUnitRunner" | tee "$work/result"
grep -F 'OK (2 tests)' "$work/result"
