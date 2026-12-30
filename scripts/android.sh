#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/.."
root=$PWD

if [[ ${1:-} == --help ]]; then
    cat <<'HELP'
Usage: scripts/android.sh [--reuse-native]

Cross-compile the Note libraries, publish the local Maven artifacts, build the
Android consumer APKs, and run the separate JVM consumer tests. Set
NOTE_ANDROID_ABIS to a space-separated subset of the four Android ABIs to
shorten a local build. With --reuse-native, reuse target/android staged inputs.
HELP
    exit
fi
if (( $# > 1 )) || [[ -n ${1:-} && $1 != --reuse-native ]]; then
    printf 'Usage: scripts/android.sh [--reuse-native]\n' >&2
    exit 2
fi

sdk=${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}
if [[ -z $sdk && -d $HOME/Library/Android/sdk ]]; then
    sdk="$HOME/Library/Android/sdk"
fi
if [[ -z $sdk ]]; then
    printf 'Set ANDROID_HOME to the Android SDK directory.\n' >&2
    exit 1
fi
export ANDROID_HOME="$sdk"

stage="$root/target/android"
if [[ ${1:-} != --reuse-native ]]; then
    export PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH"
    if ! command -v cargo-ndk >/dev/null; then
        printf 'Install cargo-ndk first: cargo install cargo-ndk --version 4.1.2 --locked\n' >&2
        exit 1
    fi
    export ANDROID_NDK_HOME="${ANDROID_NDK_HOME:-$sdk/ndk/28.2.13676358}"
    if [[ ! -f $ANDROID_NDK_HOME/source.properties ]]; then
        printf 'Install NDK 28.2.13676358 or set ANDROID_NDK_HOME.\n' >&2
        exit 1
    fi

    scripts/generate.sh
    mkdir -p "$stage"
    temp_stage=$(mktemp -d "$stage/native.XXXXXX")
    trap 'rm -rf "$temp_stage"' EXIT
    rust_artifacts=${CARGO_TARGET_DIR:-"$root/target"}

    read -r -a abis <<< "${NOTE_ANDROID_ABIS:-arm64-v8a armeabi-v7a x86_64 x86}"
    ndk_targets=()
    for abi in "${abis[@]}"; do
        case "$abi" in
            arm64-v8a|armeabi-v7a|x86_64|x86) ndk_targets+=(-t "$abi") ;;
            *) printf 'Unsupported Android ABI: %s\n' "$abi" >&2; exit 2 ;;
        esac
    done
    cargo ndk "${ndk_targets[@]}" -P 29 -o "$temp_stage/jniLibs" build --locked --release -p note-sdk -p note-bridge
    cargo build --locked --release -p note-sdk -p note-bridge -p note-testing

    case "$(uname -s)" in
        Darwin) platform=darwin; prefix=lib; suffix=dylib ;;
        Linux) platform=linux; prefix=lib; suffix=so ;;
        *) printf 'Unsupported JVM build host.\n' >&2; exit 1 ;;
    esac
    case "$(uname -m)" in
        arm64|aarch64) arch=aarch64 ;;
        x86_64|amd64) arch=x86-64 ;;
        *) printf 'Unsupported JVM build host architecture.\n' >&2; exit 1 ;;
    esac

    mkdir -p "$temp_stage/host/resources/$platform-$arch"
    for crate in sdk bridge testing; do
        cp "$rust_artifacts/release/${prefix}note_$crate.$suffix" "$temp_stage/host/resources/$platform-$arch/"
        package="dev/h82/note"
        case "$crate" in
            sdk) module=sdk ;;
            bridge) module=bridge; package="$package/bridge" ;;
            testing) module=host; package="$package/testing" ;;
        esac
        mkdir -p "$temp_stage/$module/kotlin/$package"
        cp "$root/target/bindings/kotlin/$package/note_$crate.kt" "$temp_stage/$module/kotlin/$package/"
    done
    for abi in "${abis[@]}"; do
        for module in sdk bridge; do
            mkdir -p "$temp_stage/$module/jniLibs/$abi"
            cp "$temp_stage/jniLibs/$abi/libnote_$module.so" "$temp_stage/$module/jniLibs/$abi/"
        done
    done
    for module in sdk bridge host; do
        rm -rf "${stage:?}/${module:?}"
        mv "$temp_stage/$module" "$stage/$module"
    done
fi

version=$(awk -F'"' '/^\[workspace.package\]/{pkg=1;next} /^\[/{pkg=0} pkg && /^version *=/{print $2;exit}' Cargo.toml)
if [[ -z $version ]]; then
    printf 'The Cargo workspace version is missing.\n' >&2
    exit 1
fi
repository="$root/android/build/maven"
sdk_artifact="$repository/dev/h82/note/note-sdk/$version/note-sdk-$version.aar"
bridge_artifact="$repository/dev/h82/note/note-bridge/$version/note-bridge-$version.aar"
host_artifact="$repository/dev/h82/note/note-host-testing/$version/note-host-testing-$version.jar"
gradle="$root/android/gradlew"
"$gradle" -p android :sdk:publish :bridge:publish :host-testing:publish
staged_abis=()
for abi_dir in "$stage/sdk/jniLibs/"*; do
    staged_abis+=("${abi_dir##*/}")
done
app_abis=$(IFS=,; printf '%s' "${staged_abis[*]}")

consumer_status=0
"$gradle" -p android/app assembleDebug assembleDebugAndroidTest testDebugUnitTest \
    "-PnoteRepository=$repository" "-PnoteVersion=$version" "-PnoteAbis=$app_abis" || consumer_status=$?
"$gradle" -p android/host-consumer test \
    "-PnoteRepository=$repository" "-PnoteVersion=$version" || consumer_status=$?
if (( consumer_status != 0 )); then
    exit "$consumer_status"
fi

for abi_dir in "$stage/sdk/jniLibs/"*; do
    abi=${abi_dir##*/}
    unzip -Z1 "$sdk_artifact" "jni/$abi/libnote_sdk.so"
    unzip -Z1 "$bridge_artifact" "jni/$abi/libnote_bridge.so"
    for library in note_sdk note_bridge jnidispatch; do
        unzip -Z1 "$root/android/app/build/outputs/apk/debug/app-debug.apk" "lib/$abi/lib$library.so"
    done
done
if unzip -Z1 "$sdk_artifact" | grep -E 'libnote_(bridge|testing)'; then
    printf 'A test library leaked into the production SDK.\n' >&2
    exit 1
fi
for crate in sdk bridge testing; do
    unzip -Z1 "$host_artifact" "*/libnote_$crate.*"
done
printf 'Local Maven repository: %s\n' "$repository"
