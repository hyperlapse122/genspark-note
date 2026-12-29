#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/.."
fixtures=crates/note-audio/fixtures
manifest="$fixtures/expected.json"
dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
if command -v sha256sum >/dev/null; then
  checksum=(sha256sum)
else
  checksum=(shasum -a 256)
fi

rows=$(jq -er '
  ([.full + {plan: {firstPacket: 0, lastPacket: (.packets - 1)}}] + .chunks)[]
  | [.plan.firstPacket, .plan.lastPacket, .bytes, .sha256] | @tsv
' "$manifest")
ranges=()
while IFS=$'\t' read -r first last _ _
do
  ranges+=("$first:$last")
done <<< "$rows"

cargo run --quiet -p note-audio --example audio_fixture -- \
  "$fixtures/noise.opuspackets" "$dir" "$(jq -er .packets "$manifest")" \
  "$(jq -er .format.channels "$manifest")" "$(jq -er .format.sampleRate "$manifest")" \
  "${ranges[@]:1}"

check_duration() {
  local file=$1 packets=$2 bytes expected
  # 20 ms x 48 kHz x 2 bytes per mono sample.
  bytes=$(ffmpeg -nostdin -v error -xerror -i "$file" -map 0:a:0 -ar 48000 -ac 1 -f s16le - | wc -c)
  expected=$((packets * 960 * 2))
  if (( bytes != expected )); then
    echo "$file decoded to $((bytes / 2)) samples, expected $((expected / 2))." >&2
    return 1
  fi
}

index=0
while IFS=$'\t' read -r first last expected_bytes expected_hash
do
  file="$dir/file$index.opus"
  actual_bytes=$(wc -c < "$file")
  if (( actual_bytes != expected_bytes )); then
    echo "$file contains $actual_bytes bytes, expected $expected_bytes." >&2
    exit 1
  fi
  printf '%s  %s\n' "$expected_hash" "$file" | "${checksum[@]}" -c -
  packets=$((last - first + 1))
  check_duration "$file" "$packets"
  printf 'file%d.opus decoded %d packets (%d ms).\n' "$index" "$packets" "$((packets * 20))"
  index=$((index + 1))
done <<< "$rows"

check_duration "$dir/recovered.partial" 50
printf 'recovered.partial decoded 50 packets (1000 ms).\n'
