#!/usr/bin/env bash
set -euo pipefail

root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"
output="$root/target/apple"
bindings="$root/target/bindings/swift"
export PATH="/usr/bin:$PATH"

usage() {
    cat <<'USAGE'
Usage: scripts/apple.sh [package|test|app|all]
  package  Generate bindings and stage the three prebuilt Swift packages.
  test     Run the separate macOS consumer and audio tests.
  app      Generate and build the iOS Simulator example.
  all      Build the packages and example, then run the macOS tests (default).

Install Xcode, XcodeGen and the Rust targets listed in docs/apple.md.
Run package before test or app.
USAGE
}

build_packages() {
    local cargo_output="${CARGO_TARGET_DIR:-$root/target}"
    mkdir -p -- "$cargo_output"
    export CARGO_TARGET_DIR
    CARGO_TARGET_DIR="$(cd -- "$cargo_output" && pwd)"
    local version
    version="$(awk -F '"' '
        /^\[workspace\.package\]/ { package = 1; next }
        /^\[/ { package = 0 }
        package && /^version[[:space:]]*=/ { print $2; exit }
    ' Cargo.toml)"
    if [[ -z "$version" ]]; then
        printf 'Missing workspace version in Cargo.toml\n' >&2
        return 1
    fi
    MACOSX_DEPLOYMENT_TARGET=14.0 ./scripts/generate.sh
    local target
    for target in aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios; do
        IPHONEOS_DEPLOYMENT_TARGET=17.0 cargo build --locked --release --target "$target" -p note-sdk -p note-bridge
    done
    for target in aarch64-apple-darwin x86_64-apple-darwin; do
        MACOSX_DEPLOYMENT_TARGET=14.0 cargo build --locked --release --target "$target" \
            -p note-sdk -p note-bridge -p note-testing
    done
    stage_package NoteSDK note_sdk mobile "$version"
    stage_package NoteBridge note_bridge mobile "$version"
    stage_package NoteTesting note_testing host "$version"
}

framework() {
    local destination="$1" archive="$2" header="$3" modulemap="$4" platform="$5" version="$6"
    local module="${destination##*/}"
    module="${module%.framework}"
    mkdir -p "$destination/Headers" "$destination/Modules"
    cp "$archive" "$destination/$module"
    cp "$header" "$destination/Headers/"
    sed '1s/^module /framework module /' "$modulemap" > "$destination/Modules/module.modulemap"
    cat > "$destination/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleExecutable</key>
    <string>$module</string>
    <key>CFBundleIdentifier</key>
    <string>dev.h82.note.$module</string>
    <key>CFBundleName</key>
    <string>$module</string>
    <key>CFBundlePackageType</key>
    <string>FMWK</string>
    <key>CFBundleShortVersionString</key>
    <string>$version</string>
    <key>CFBundleVersion</key>
    <string>1</string>
    <key>CFBundleSupportedPlatforms</key>
    <array><string>$platform</string></array>
</dict>
</plist>
PLIST
}

stage_package() {
    local package="$1" crate="$2" scope="$3" version="$4"
    local ffi="${package}FFI" library="lib${crate}.a"
    local work="$output/work/$package"
    local staged="$work/package"
    local source="$bindings/$package.swift"
    local header="$bindings/$ffi.h"
    local modulemap="$bindings/$ffi.modulemap"
    if [[ ! -f "$source" || ! -f "$header" || ! -f "$modulemap" ]]; then
        printf 'Missing generated Swift files for %s in %s\n' "$package" "$bindings" >&2
        return 1
    fi
    rm -rf -- "$staged"
    mkdir -p "$staged/Sources/$package" "$work/ios-simulator" "$work/macos"
    cp "apple/$package/Package.swift" "$staged/Package.swift"
    cp "$root/LICENSE" "$root/THIRD_PARTY_NOTICES.md" "$staged/"
    local swift_file
    for swift_file in "apple/$package/Sources/$package/"*.swift; do
        [[ ! -f "$swift_file" ]] || cp "$swift_file" "$staged/Sources/$package/"
    done
    cp "$source" "$staged/Sources/$package/"
    xcrun lipo -create \
        "$CARGO_TARGET_DIR/aarch64-apple-darwin/release/$library" \
        "$CARGO_TARGET_DIR/x86_64-apple-darwin/release/$library" \
        -output "$work/macos/$library"
    framework "$work/macos/$ffi.framework" "$work/macos/$library" "$header" "$modulemap" MacOSX "$version"
    local args=(-framework "$work/macos/$ffi.framework")
    if [[ "$scope" == mobile ]]; then
        xcrun lipo -create \
            "$CARGO_TARGET_DIR/aarch64-apple-ios-sim/release/$library" \
            "$CARGO_TARGET_DIR/x86_64-apple-ios/release/$library" \
            -output "$work/ios-simulator/$library"
        framework "$work/ios/$ffi.framework" \
            "$CARGO_TARGET_DIR/aarch64-apple-ios/release/$library" "$header" "$modulemap" iPhoneOS "$version"
        framework "$work/ios-simulator/$ffi.framework" "$work/ios-simulator/$library" \
            "$header" "$modulemap" iPhoneSimulator "$version"
        args+=(-framework "$work/ios/$ffi.framework" -framework "$work/ios-simulator/$ffi.framework")
    fi
    xcodebuild -create-xcframework "${args[@]}" -output "$staged/$ffi.xcframework"
    rm -rf -- "${output:?}/${package:?}"
    mv "$staged" "$output/$package"
}

test_packages() {
    xcrun swift test --package-path apple/Consumer --scratch-path "$output/ConsumerBuild"
    xcrun swift test --package-path apple/NoteAudio --scratch-path "$output/AudioBuild"
}

build_app() {
    xcodegen generate --spec apple/Example/project.yml
    xcodebuild build-for-testing \
        -project apple/Example/NoteExample.xcodeproj \
        -scheme NoteExample \
        -destination 'generic/platform=iOS Simulator' \
        -derivedDataPath "$output/DerivedData" \
        CODE_SIGNING_ALLOWED=NO
}

if (( $# > 1 )); then
    usage >&2
    exit 2
fi
case "${1:-all}" in
    package) build_packages ;;
    test) test_packages ;;
    app) build_app ;;
    all) build_packages; build_app; test_packages ;;
    -h|--help) usage ;;
    *) usage >&2; exit 2 ;;
esac
