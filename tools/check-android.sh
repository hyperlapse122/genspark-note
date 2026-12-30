#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
android/gradlew -p android :sdk:publish :testing:publish :host-testing:publish :app:testDebugUnitTest :app:assembleDebug :app:assembleDebugAndroidTest
android/gradlew -p android/host-consumer test -PnoteRepository="$PWD/android/build/maven"
android/gradlew -p android/consumer assembleDebug assembleDebugAndroidTest -PnoteRepository="$PWD/android/build/maven"
python3 scripts/verification/mobile/alignment.py
