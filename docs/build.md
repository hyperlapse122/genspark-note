# Build the SDK from source

Use this guide to change the SDK, or to use it before the first release. To add a published release to an app, follow a [quickstart](../README.md#install-the-sdk).

## Set up a checkout

Run this command from the repository root after you clone, and again when `mise.toml`, `agents.toml` or a file in `skills` changes. It needs [mise](https://mise.jdx.dev). It installs the pinned Rust, Java, Node.js and [dotagents](https://github.com/getsentry/dotagents), copies the project skills for Claude Code and Codex, and downloads the crates. T3 Code runs the same command when it creates a worktree.

```sh
mise trust -y && mise install -y && mise exec -- dotagents --project install && cargo fetch --locked
```

Keep the `--project` flag, because without it dotagents changes your global skills.

## Install the build tools

- Install Python 3.11 or later, Rust with Cargo and rustup, and a C build toolchain. Linux also needs `pkg-config` and the D-Bus development headers. The audio check needs `jq` and FFmpeg with ffprobe.
- For Apple builds, select a full Xcode installation. If a different compiler shadows Apple's tools, put `/usr/bin` first on `PATH`. The example app also needs [XcodeGen](https://github.com/yonaskolb/XcodeGen). Install the Rust targets for macOS, iOS devices, and iOS simulators.

  ```sh
  rustup target add aarch64-apple-darwin x86_64-apple-darwin aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios
  ```

  Without `x86_64-apple-darwin`, the macOS libraries contain only Apple silicon and fail the package check. The deployment targets are macOS 14 and iOS 17.
- For Android, install JDK 21, Android SDK Platform 36, Build Tools 36.0.0, and NDK `29.0.14206865`. Set `ANDROID_HOME` or `ANDROID_SDK_ROOT` to the SDK directory, or set `ANDROID_NDK_HOME` to the NDK directory. The native build uses Android API 29. Install the Rust targets for the four Android ABIs.

  ```sh
  rustup target add aarch64-linux-android armv7-linux-androideabi i686-linux-android x86_64-linux-android
  ```

## Generate the libraries and bindings

The binding generator builds the Rust crates with `Cargo.lock` and generates Swift and Kotlin sources with the workspace's UniFFI version. The generated files are local build outputs.

On macOS, run `python3 tools/bindings.py` to build all platforms. The command uses Cargo's release profile by default. For a single package group, use one of these commands. On Linux, use `android` or `host`.

| Command | Generated inputs |
| --- | --- |
| `python3 tools/bindings.py android` | `target/dist/android/` for the Android SDK and `target/dist/testing/` for Android test support. Each contains `kotlin/` and `jniLibs/` for `arm64-v8a`, `armeabi-v7a`, `x86`, and `x86_64`. |
| `python3 tools/bindings.py apple` | `apple/Generated/NoteSDK/` and `apple/Generated/NoteTesting/` contain Swift sources. `NoteSDKFFI.xcframework` and `NoteTestingFFI.xcframework` in `apple/Generated/` contain iOS device, iOS simulator, and macOS slices. |
| `python3 tools/bindings.py host` | `target/dist/host/` contains `kotlin/` and the SDK, testing and host libraries for the JVM test package. On macOS, `apple/HostTesting/Generated/` contains `NoteHost.swift` and `NoteHostFFI.xcframework`. |

Use `--debug` for unoptimized libraries. For local mobile development on arm64, add `--arm64-only` to a debug build. It replaces the generated mobile outputs for the selected platform, so rebuild without the flag before you hand off the outputs.

```sh
python3 tools/bindings.py android --debug --arm64-only
python3 tools/bindings.py apple --debug --arm64-only
```

## Build the native packages

After generation, publish the Android AARs and the JVM JAR to `android/build/maven`, and build the Swift packages with the selected Xcode toolchain.

```sh
android/gradlew -p android :sdk:publish :testing:publish :host-testing:publish
xcrun swift build --package-path apple
xcrun swift build --package-path apple/HostTesting
```

## Release the SDK

Development builds use `apple/Package.swift` and the local Maven directory. [Knope](https://knope.tech) handles the workspace as a single package. It reads the change files and updates `workspace.package.version`. The maintainer chooses the exact version.

Before the first release, enable **Allow GitHub Actions to create and approve pull requests** in the repository's Actions settings. **Prepare release** cannot open its PR without it. Always start with **Prepare release**, because it writes the release notes and accepts only a new version.

1. Include a Markdown file in `.changeset/` with YAML front matter such as `default: minor` between two lines of `---`, followed by the release note.
2. Run **Prepare release** on `main`. Enter a version such as `0.4.0-next.0` or `0.4.0`. Prereleases retain the change files. The workflow opens a PR with the changelog, workspace version, lockfiles, README, quickstarts, example app and both Gradle consumer versions. It dispatches the commit check and CI, merges the tested head if `main` has stayed put, then starts CI and the mirror on `main`.
3. After CI succeeds on `main`, run **Publish SDK** on that commit. The workflow checks for successful CI on the exact commit, then runs the Rust tests and the Android and Apple release builds in parallel on macOS arm64. Each build scans its packages before it uploads them. The packaging job checks the source and all packages together. These scans need the repository secrets `NOTE_APP_KEY` and `NOTE_AUTH_AES_KEY_HEX`, because they reject a file that contains either key.

   The publish job adds the root manifest, checksums and generated Swift sources in a child commit that only the version tag reaches. It publishes the XCFramework ZIPs on GitHub Releases and the Maven files on GitHub Packages. The published host JAR contains only the macOS arm64 libraries. Afterwards, separate jobs build the Swift and Android consumers and run each quickstart in an empty project.
4. If publishing or installation fails, choose **Re-run failed jobs** on the same run. Publishing reuses the packages that the packaging job checked. Never move a published tag or replace different bytes under the same version. For a code change after publication, prepare a new version.

To retest a published version after fixing a consumer check, run **Verify published SDK** on a branch whose workspace version matches the release. The jobs have read access only. On a pull request, the workflow skips these jobs until the version is published.

To run one quickstart page yourself, pass its language. The command creates the project in a temporary directory, runs every step on the page, and checks the output. The Kotlin page needs a connected device and a GitHub token.

```sh
python3 tools/check-quickstart.py rust
```
