#!/usr/bin/env bash
set -euo pipefail
dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
react_native=packages/react-native
swiftc "$react_native"/ios/NoteKit/Sources/NoteKit/OggOpusMuxer.swift scripts/check-audio/main.swift -o "$dir/check"
(cd "$react_native" && "$dir/check" "$dir")
jq -r '.full.sha256, .chunks[].sha256' "$react_native"/ios/NoteKit/Fixtures/expected.json |
  awk -v dir="$dir" '{print $1 "  " dir "/file" NR-1}' |
  sha256sum -c -
