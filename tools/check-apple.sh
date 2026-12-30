#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
output="$PWD/target"
xcrun swift test --package-path apple/HostTesting --scratch-path "$output/host-tests"
xcrun swift test --package-path apple --scratch-path "$output/sdk-tests"
xcrun swift run --package-path apple/Consumer --scratch-path "$output/consumer"
xcodegen generate --spec apple/Example/project.yml
example=(-project apple/Example/NoteExample.xcodeproj -scheme NoteExample
  -derivedDataPath "$output/DerivedData")
xcodebuild "${example[@]}" -destination 'generic/platform=iOS' CODE_SIGNING_ALLOWED=NO build
xcodebuild "${example[@]}" -destination 'generic/platform=iOS Simulator' build-for-testing
