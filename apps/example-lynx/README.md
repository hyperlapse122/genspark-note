# Lynx example

From the repository root, install the workspace with `pnpm install --frozen-lockfile` and build its SDK dependencies with `pnpm --filter example-lynx... build`.

- Android requires JDK 17, Android SDK 36 with Build Tools 36.0.0, and NDK 28.2.13676358. Run `pnpm --filter example-lynx android`. Install `android/app/build/outputs/apk/debug/app-debug.apk` on the target.
- iOS requires Xcode, XcodeGen, and CocoaPods. Run `pnpm --filter example-lynx ios`, open `ios/NoteExampleLynx.xcworkspace` and run the `NoteExampleLynx` scheme. Configure signing for a physical phone.

Choose **Connect mock recorder** to try recording controls, the live packet counter, and downloading `sample.raw`. For a physical Note, enter its authorized app key and authentication key, scan, and select your device. The example keeps the entered keys in memory.

Downloads are raw bytes. The example buffers files up to 16 MiB before saving. On Android it prints the app-specific Downloads path. On iOS open **Files › On My iPhone › Note Example Lynx**. The mock payloads exercise the protocol and file transfer.
