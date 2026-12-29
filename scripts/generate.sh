#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
out="$PWD/target/bindings"
tools="${CARGO_TARGET_DIR:-$PWD/target}/debug"
case "$(uname -s)" in
    Darwin) suffix=dylib ;;
    Linux) suffix=so ;;
    *) echo 'Generate mobile packages on macOS or Linux.' >&2; exit 1 ;;
esac
cargo build --locked -p note-bindgen -p note-sdk -p note-bridge -p note-testing
mkdir -p "$out"
temp=$(mktemp -d "$out/stage.XXXXXXXX")
trap 'rm -rf -- "$temp"' EXIT
for crate in note_sdk note_bridge note_testing; do
    for lang in kotlin swift; do
        "$tools/note-bindgen" generate --metadata-no-deps --no-format --crate "$crate" \
            --language "$lang" --out-dir "$temp/$lang" "$tools/lib$crate.$suffix"
    done
done
for module in NoteSDK NoteBridge NoteTesting; do
    test -s "$temp/swift/$module.swift"
    test -s "$temp/swift/${module}FFI.modulemap"
    test -s "$temp/swift/${module}FFI.h"
done
test "$(find "$temp/kotlin" -name '*.kt' | wc -l)" -eq 3
cp -R "$temp/kotlin" "$temp/swift" "$out/"
