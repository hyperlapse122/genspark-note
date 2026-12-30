import Foundation
import NoteSDK
import NoteTesting

let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
defer { try? FileManager.default.removeItem(at: directory) }

let session = try Session(
    transport: BridgeTransport(url: "mock://local", token: ""),
    owner: "consumer", directory: directory.path,
    appKey: NoteTestKeys.appKey, authKeyHex: NoteTestKeys.authKeyHex
)
defer { session.disconnect() }
guard let device = try session.scan(timeoutMs: 500).first else { fatalError("No simulated Note") }
_ = try session.connect(device: device, bind: !device.bound)
_ = try session.start(quality: 1)
_ = try session.stop()
let files = try session.inventory().files
guard files.count == 1, try session.download(file: files[0], wifi: false).verified else {
    fatalError("The simulated recording was not verified")
}
print("Note SDK loaded. Verified recordings: \(files.count)")
