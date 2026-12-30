# Sessions

Use one session per owner and recorder. Run blocking calls on a worker, poll for device buttons between operations, and call cancel from another task before releasing the transport.

```kotlin
val session = Session(transport, owner, privateDir, appKey, authKeyHex)
try {
    val devices = session.scan(5000u)
    session.connect(select(devices), false)
    session.start(1u)
    session.stop()
    val file = session.inventory().files.single()
    val copy = session.download(file, false)
    check(copy.verified)
} finally {
    session.disconnect()
    session.close()
}
```

```swift
let session = try Session(transport: transport, owner: owner, directory: privateDir,
                          appKey: appKey, authKeyHex: authKeyHex)
defer { session.disconnect() }
let devices = try session.scan(timeoutMs: 5000)
_ = try session.connect(device: select(devices), bind: false)
_ = try session.start(quality: 1)
_ = try session.stop()
if let file = try session.inventory().files.first {
    let copy = try session.download(file: file, wifi: false)
    guard copy.verified else { return }
}
```

## Event and error handling

One operation at a time owns a session's transport. Use a serial worker, call `poll` between commands and drain `nextEvent` from a worker. Each `poll` handles at most one message, and a live recording sends about 50 a second. Do not pause between polls while the session is connected, because unread messages pile up until the transport closes the link. Send UI updates to the main actor or main dispatcher. Calling `start` requests cancellation of an existing import. The new operation takes the lock after the previous operation exits. A platform operation that is waiting on the OS may finish before cancellation is observed. Network restoration can take longer.

Subscribe before the action you want to observe. Event sequence numbers increase within a session. Adjacent progress updates can coalesce. The queue holds 256 entries and marks a lost prefix with `overflow`. Treat that signal as an audio gap and recover the full recording from the inventory. A phase change may precede delivery of the corresponding audio event. Only `recording` or `deviceRecording` after a packet confirms start. Unsubscribe clears pending events and wakes waiting consumers. Stop polling before disposing of a session. Kotlin closes the generated handle explicitly. Swift releases it via ARC.

Handle `RejectedKey`, `NoReply`, `NoAudio`, `Permission`, `Incompatible` and `Disconnected` separately. For `UnknownOutcome`, reconcile state before making a new request. Never automatically repeat a destructive command. Retry a cancelled import with the original inventory entry. See [file storage](recordings.md) for CRC and ownership checks.

## Test clients

Use [the Kotlin consumer](../android/host-consumer/src/test/kotlin/dev/h82/note/consumer/PublishedSdkTest.kt) and [the Swift host tests](../apple/HostTesting/Tests/NoteHostTests/BridgeTests.swift) as executable examples. Their `TestDevice` instances expose a private URL and token for `BridgeTransport`, plus `status`, `control` and `shutdown`. For a mobile test use the separate [Android](../android/README.md) or [Apple](../apple/README.md#use-the-test-packages) `note-testing` package. A standalone model uses `BridgeTransport("mock://local", "")` on Kotlin or `try BridgeTransport(url: "mock://local", token: "")` on Swift. It starts fresh when the transport is recreated. To keep a recorder alive across app launches, use a separate host.
