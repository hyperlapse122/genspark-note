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
