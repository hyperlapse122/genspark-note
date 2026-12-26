#!/usr/bin/env bash
set -euo pipefail
dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
swiftc ios/NoteKit/Sources/NoteKit/OggOpusMuxer.swift scripts/check-audio/main.swift -o "$dir/check"
"$dir/check" "$dir"
jq -r '.full.sha256, .chunks[].sha256' ios/NoteKit/Fixtures/expected.json |
  awk -v dir="$dir" '{print $1 "  " dir "/file" NR-1}' |
  sha256sum -c -
