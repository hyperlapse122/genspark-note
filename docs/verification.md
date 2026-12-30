# Native verification

Use this page to test the SDK from source. To check that a published release works in your project, follow a [quickstart](../README.md#install-the-sdk). The [verification results](verification-results.md) record what ran and where.

## Reproduce the build without a device or credentials

Use the [build prerequisites](build.md) and a clean checkout. The tests use synthetic recordings and public test keys.

```sh
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
bash tools/check-audio.sh
python3 -m unittest discover -s scripts
python3 tools/coverage.py --baseline
python3 scripts/public-check.py --history
python3 tools/notices.py --check
python3 tools/check-sdk.py
```

The baseline option requires the original commit in Git. Use `python3 tools/coverage.py` to check the inventory in an archive. The history scan includes every local ref. Run it in an isolated clone of the branch to check the history to be pushed. A checkout with private tool snapshots can report extra objects.

The tests that need the owner's keys are ignored by default. CI runs one of them on `main` and on pull requests from this repository.

## Check the Android and Apple packages

On a Mac with Android and Apple tools, generate all bindings and run the native checks. On Linux, generate `host` and `android` separately, run the Android script, and use `--android-packages`.

```sh
python3 tools/bindings.py all --debug
bash tools/check-android.sh
bash tools/check-apple.sh
python3 tools/check-sdk.py --packages
```

The Android script publishes to the repository-local Maven directory, runs the JVM consumer and the app's unit tests, compiles the standalone Android app and checks ARM64 ELF load alignment. The Apple script runs the host, SDK and audio tests and the consumer on macOS, and builds the example for iOS devices and simulators. The package check inspects every AAR, JAR and XCFramework, the Maven metadata and the Swift sources. It writes `target/dist/NoteSwiftPackages.zip`.

## Run the apps against a host model

`tools/test-mobile.py` starts a fresh, loopback-only model, passes its address and token to the app tests, and stops it afterwards. It never prints the token. Build the packages first, then pass a disposable Android emulator or an iOS simulator.

```sh
cargo build --locked -p note-emulator
python3 tools/test-mobile.py android emulator-5554
python3 tools/test-mobile.py ios SIMULATOR_UDID
```

[Android](../android/VERIFICATION.md) and [Apple](../apple/VERIFICATION.md) describe what these tests cover and what needs a physical device.

## Combine the results

Checks can write JSON reports to `.verification/`, which Git ignores. `python3 scripts/verification/matrix.py .verification/*.json` combines them into one matrix. A missing result stays `NOT TESTED`.

## Check the SDK with the manufacturer firmware or a real recorder

The [firmware guide](firmware.md#verify-execution) runs the SDK against a local copy of the manufacturer's firmware. The [desktop guide](desktop.md) covers a physical recorder. Both need the owner's credentials. Neither runs in CI.
