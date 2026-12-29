# Audio and existing recordings

## Device recordings

Use `note_audio::ogg_from_raw(&bytes)` to prepare a verified device download for playback. It wraps packets in Ogg Opus without transcoding. Keep the device file for transfer integrity checks and resume.

The Note stores one 20 ms frame per packet. A mono packet is 40 bytes and a stereo packet is 80 bytes. Some firmware reports a different `frame_size` in the file listing. The Rust reader uses the first Opus TOC byte to choose a width, then checks the duration and channel bit of every packet at that width. Incomplete and inconsistent inputs return an error. The Ogg header uses the legacy import rate of 32 kHz. Ogg granules and duration use the 48 kHz Opus clock.

For live device packets that have already been separated by the protocol parser, pass the negotiated channel count and input rate to `PartialRecording::create` and call `append` for each packet. The writer syncs complete pages to disk. On restart, `seal_partial` can repair an inactive `.partial` file up to the last complete packet on a page with a valid CRC. It adds an end-of-stream page and returns the saved duration. A file with headers and zero saved audio stays in place. The caller owns the recording path and any rename after recovery.

The iOS and Android SDKs previously wrote a mono Opus header on device imports even for stereo payloads. Rust writes the channel count detected from the stored packets. Existing Ogg files retain their original headers.

## Apple microphone

Add the `NoteAudio` Swift package from `apple/NoteAudio`. Its deployment targets are iOS 17 and macOS 14, the same as the original standalone NoteKit package. The old Expo module and its bundled NoteKit pod targeted iOS 27. The new microphone adapter is available on iOS. Encoder, file, CAF, and audit tests can run on macOS.

Set `NSMicrophoneUsageDescription` in the iOS app. If the app records while the screen is locked, enable its audio background mode. The adapter keeps the audio session during a user pause, rebuilds the input graph after a route change, and follows the system resume hint after an interruption. A paused recording remains paused across route changes and interruptions.

```swift
import Foundation
import NoteAudio

@MainActor
func startPhoneRecording(in directory: URL, stem: String) async throws
    -> (recorder: PhoneRecorder, files: PhoneRecordingFileSink)? {
    let microphone = MicrophonePCMSource()
    guard await MicrophonePCMSource.requestPermission() else { return nil }
    let files = PhoneRecordingFileSink(directory: directory, stem: stem)
    let recorder = PhoneRecorder(source: microphone, sink: files)
    try recorder.start()
    return (recorder, files)
}
```

Keep the recorder while recording and call `stop()` to release its audio session. Use a unique stem for each recording. The file sink starts a new chunk after each 60 minutes of new audio and copies 30 seconds of packets into the next chunk. A channel count change starts a fresh chunk with its own header and pre-skip. After stopping, read `chunks`, `anchors`, and `finishError` from the sink. Use a `PhoneRecordingSink` implementation to persist anchors as they arrive.

Set `recorder.listener` to a retained `PhoneAudioListener` to receive the 16 kHz PCM stream on the main actor. The listener receives the first channel on a stereo input and counts samples relative to the recording. Anchors pair the recording sample clock at 48 kHz with wall time and monotonic uptime in milliseconds. Both recording clocks exclude pauses and interruptions. Use `OggOpusRemux.caf(fromOgg:to:)` when a player needs CAF's seek table. The conversion preserves the encoded packets.

## Legacy Apple files

Use `LegacyRecordings(ownerID:applicationSupport:)` with the original owner identifier and the app's original Application Support directory or an authorized copy. It resolves `note-recordings/<base64url-owner>` using the same unpadded UTF-8 Base64URL component as the Expo SDK. Lists include finalized `<token>.<origin>.<milliseconds>.opus` files with their `.note` capture metadata or `.status` sidecar. Interrupted device captures may have only a `.note` file. Pass the active writer URL to `list(writing:)` while recording. Listing can seal inactive `.partial` files and rename them to the legacy finished name.

For phone chunks, `ChunkedOggRecorder.recover(directory:stem:overlapMs:)` reads the original `<stem>.<index>.opus` layout. Supply the overlap used by that recording. Existing chunk indexes without an `overlapMs` field decode with zero overlap.

Run the read-only audit on copies of the owner directory and upload queue on macOS.

```sh
xcrun swift run --package-path apple/NoteAudio note-audit /path/to/copied-owner /path/to/copied-UploadQueue
```

The TSV contains the duration from the filename, the duration calculated from packets and checked against the final granule, and a status. Queue removal markers take precedence over reading the audio. Invalid recordings and ambiguous queue entries report `unknown`.

## Verification

```sh
cargo test -p note-audio
bash scripts/check-audio.sh
xcrun swift test --package-path apple/NoteAudio
(cd apple/NoteAudio && xcodebuild -scheme NoteAudio -destination 'generic/platform=iOS Simulator' build)
```

The shell check requires `jq`, `ffmpeg`, and `sha256sum` or `shasum`. It uses the unchanged `noise.opuspackets` and `expected.json` from the original NoteKit package. It compares the Rust output size and SHA-256 for the 3,201-packet recording and four fixture chunks, then counts the samples FFmpeg decodes. It also decodes a recovered recording with a deliberately torn final page. The Apple tests cover Opus encoding, PCM timing, pause and interruption handling with an injected PCM source, overlapping chunks, legacy recovery, audit, and CAF seeking.
