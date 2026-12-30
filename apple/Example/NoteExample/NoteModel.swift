import AVFoundation
import CoreBluetooth
import Foundation
import NoteAudio
import NoteTesting
import NoteSDK
import Observation
import UIKit

@MainActor
@Observable
final class NoteModel: NSObject, AVAudioPlayerDelegate {
    enum Source: String, CaseIterable, Identifiable {
        case device, mock, host
        var id: Self { self }
    }

    enum Work {
        case setup, scan, connect, command, inventory, importing, playback
    }

    private struct Active {
        let source: Source
        let owner: String
        let session: Session
        let transport: any Transport
        let local: LocalRecordings
        let bridge: BridgeTransport?
    }

    var quality: UInt8 = 1
    var notice: LocalizedStringResource?
    private(set) var work: Work?
    private(set) var snapshot: Snapshot?
    private(set) var devices: [Device] = []
    private(set) var inventory: Inventory?
    private(set) var recordings: [LocalRecording] = []
    private(set) var activeSource: Source?
    private(set) var activeOwner: String?
    private(set) var playing: String?
    private(set) var importing: Recording?
    private(set) var sessionID = UUID()
    private(set) var bluetoothIssue = false
    private(set) var didScan = false
    private(set) var canReconnect = false

    @ObservationIgnored private let worker = DispatchQueue(label: "dev.h82.note.example.session")
    @ObservationIgnored private let progressReader = DispatchQueue(label: "dev.h82.note.example.progress")
    @ObservationIgnored private var active: Active?
    @ObservationIgnored private var player: AVAudioPlayer?
    @ObservationIgnored private var playbackFile: URL?
    @ObservationIgnored private var backgroundTask = UIBackgroundTaskIdentifier.invalid
    @ObservationIgnored private var lastEvent: UInt64?

    var connected: Bool { snapshot?.connected == true }
    var phase: String { snapshot?.phase ?? "idle" }
    var canStop: Bool { ["recording", "paused", "interrupted"].contains(phase) }
    /// The Note is connected but reported neither this recording nor a finished file for it.
    var isUnconfirmed: Bool { connected && phase == "interrupted" }

    func restorePhysicalOwner() {
        guard active == nil, let saved = UserDefaults.standard.string(forKey: "physical-owner") else { return }
        setUp(source: .device, owner: saved, keys: nil, details: nil)
    }

    func useDevice(owner: String, appKey: String, authKey: String) {
        let keys = appKey.isEmpty && authKey.isEmpty ? nil : OwnerKeys(appKey: appKey, authKeyHex: authKey)
        setUp(source: .device, owner: owner, keys: keys, details: nil)
    }

    func useBridge(_ details: BridgeDetails, owner: String) {
        setUp(source: .host, owner: owner, keys: nil, details: details)
    }

    func useMock(owner: String = "example") {
        setUp(source: .mock, owner: owner, keys: nil, details: nil)
    }

    private func setUp(source: Source, owner: String, keys: OwnerKeys?, details: BridgeDetails?) {
        let previous = active
        let owner = owner.trimmingCharacters(in: .whitespacesAndNewlines)
        execute(.setup, perform: {
            let local = try LocalRecordings(owner: owner, source: source.rawValue)
            let transport: any Transport
            let credentials: OwnerKeys
            let bridge: BridgeTransport?
            switch source {
            case .device:
                credentials = try keys ?? OwnerKeys.load(for: owner)
                transport = CoreBluetoothTransport()
                bridge = nil
            case .mock, .host:
                let adapter: BridgeTransport
                if source == .mock {
                    adapter = try BridgeTransport(url: "mock://local", token: "")
                } else {
                    guard let details else { throw AppIssue.bridgeDetails }
                    adapter = try BridgeTransport(url: details.url, token: details.token)
                }
                transport = adapter
                credentials = OwnerKeys(appKey: NoteTestKeys.appKey, authKeyHex: NoteTestKeys.authKeyHex)
                bridge = adapter
            }
            let session = try Session(
                transport: transport, owner: owner, directory: local.directory.path,
                appKey: credentials.appKey, authKeyHex: credentials.authKeyHex
            )
            if let keys { try keys.save(for: owner) }
            session.subscribe()
            var initial: Snapshot?
            if source == .mock {
                guard let device = try session.scan(timeoutMs: 250).first else { throw NoteError.Disconnected }
                initial = try session.connect(device: device, bind: false)
            }
            previous?.session.unsubscribe()
            previous?.session.disconnect()
            let connection = Active(source: source, owner: owner, session: session, transport: transport, local: local, bridge: bridge)
            return (connection, local.list(), initial)
        }, apply: { result in
            self.stopPlayback()
            self.active = result.0
            self.activeSource = source
            self.activeOwner = owner
            self.recordings = result.1
            self.devices = []
            self.inventory = nil
            self.snapshot = result.2
            self.lastEvent = nil
            self.sessionID = UUID()
            self.bluetoothIssue = false
            self.didScan = false
            self.canReconnect = result.2 != nil
            if source == .device {
                UserDefaults.standard.set(owner, forKey: "physical-owner")
            } else {
                UserDefaults.standard.removeObject(forKey: "physical-owner")
            }
        })
    }

    func scan() {
        guard let session = active?.session else { return }
        if activeSource == .device && !checkBluetoothAccess(CBManager.authorization) { return }
        bluetoothIssue = false
        execute(.scan, perform: { try session.scan(timeoutMs: 2_800) }, apply: {
            self.devices = $0
            self.didScan = true
        })
    }

    func connect(_ device: Device, bind: Bool) {
        canReconnect = true
        change(.connect) { try $0.connect(device: device, bind: bind) }
    }

    func reconnect() { change(.connect) { try $0.reconnect() } }

    func disconnect() {
        guard let session = active?.session else { return }
        execute(.command, perform: {
            session.disconnect()
            return session.snapshot()
        }, apply: {
            self.snapshot = $0
            self.inventory = nil
        })
    }

    func start() {
        let choice = quality
        change(.command) { try $0.start(quality: choice) }
    }

    func pause() { change(.command) { try $0.pause() } }
    func resume() { change(.command) { try $0.resume() } }
    func stop() { change(.command) { try $0.stop() } }

    private func change(_ kind: Work, _ operation: @escaping (Session) throws -> Snapshot) {
        guard let session = active?.session else { return }
        execute(kind, perform: { try operation(session) }, apply: {
            self.snapshot = $0
            if kind == .connect { self.inventory = nil }
        })
    }

    func refreshInventory() {
        guard let session = active?.session else { return }
        execute(.inventory, perform: { try session.inventory() }, apply: { self.inventory = $0 })
    }

    func download(_ file: Recording, overWifi: Bool) {
        guard let active, work == nil else { return }
        importing = file
        execute(.importing, perform: {
            let result = try active.session.download(file: file, wifi: overWifi)
            return (result, try active.local.record(result, originalName: file.name))
        }, apply: { result, recordings in
            self.recordings = recordings
            if result.restoreFailed {
                self.notice = "Recording saved. Check your Wi-Fi connection in Settings."
            } else if !result.verified {
                self.notice = "Original saved. The Note did not provide a verified checksum."
            } else {
                self.notice = "Recording downloaded and verified."
            }
        })
    }

    func cancelImport() {
        guard work == .importing, let active else { return }
        progressReader.async {
            active.session.cancel()
            (active.transport as? CoreBluetoothTransport)?.cancelPendingWifiJoin()
        }
    }

    @discardableResult
    func checkBluetoothAccess(_ authorization: CBManagerAuthorization) -> Bool {
        if authorization == .denied || authorization == .restricted {
            devices = []
            didScan = false
            bluetoothIssue = true
            notice = Self.message(NoteError.Permission)
            return false
        }
        if bluetoothIssue {
            bluetoothIssue = false
            notice = nil
        }
        // Let CoreBluetooth ask for authorization on the first scan.
        return true
    }

    func sceneChanged(active isActive: Bool) {
        if isActive {
            if activeSource == .device { checkBluetoothAccess(CBManager.authorization) }
        } else if work == .importing && backgroundTask == .invalid {
            backgroundTask = UIApplication.shared.beginBackgroundTask(withName: "Finish Note import cleanup") { [weak self] in
                Task { @MainActor in self?.endBackgroundTask() }
            }
            cancelImport()
        }
    }

    private func endBackgroundTask() {
        guard backgroundTask != .invalid else { return }
        UIApplication.shared.endBackgroundTask(backgroundTask)
        backgroundTask = .invalid
    }

    func pollWhileVisible() async {
        guard let session = active?.session else { return }
        let id = sessionID
        while !Task.isCancelled, id == sessionID {
            do {
                if work == .importing {
                    let status = try await background(on: progressReader) { session.snapshot() }
                    if !Task.isCancelled, id == sessionID, work == .importing { snapshot = status }
                } else if work == nil && connected {
                    let (result, status, sequence) = try await background(on: worker) {
                        let status = Result { try session.poll(timeoutMs: 100) }
                        var newest: UInt64?
                        for _ in 0..<32 {
                            guard let event = try session.nextEvent(timeoutMs: 0) else { break }
                            newest = event.sequence
                        }
                        return (status, session.snapshot(), newest)
                    }
                    guard !Task.isCancelled, id == sessionID else { return }
                    if work == nil {
                        if let sequence, lastEvent.map({ sequence > $0 }) ?? true {
                            lastEvent = sequence
                        }
                        if case .failure(let error) = result { notice = Self.message(error) }
                        snapshot = status
                    }
                }
                if work != nil || !connected {
                    try await Task.sleep(for: .milliseconds(200))
                }
            } catch is CancellationError {
                return
            } catch {
                if work == nil { notice = Self.message(error) }
                return
            }
        }
    }

    func pressDeviceButton() {
        guard let bridge = active?.bridge, connected else { return }
        let next = phase == "recording" || phase == "paused" ? "stop" : "start"
        execute(.command, perform: {
            let response = bridge.control(json: #"{"press":"\#(next)"}"#)
            return try Self.controlResponse(response)
        }, apply: { _ in })
    }

    func dropLink() {
        guard let bridge = active?.bridge else { return }
        execute(.command, perform: {
            try Self.controlResponse(bridge.control(json: #"{"dropLink":true}"#))
        }, apply: { _ in })
    }

    nonisolated private static func controlResponse(_ response: String) throws {
        guard let json = try JSONSerialization.jsonObject(with: Data(response.utf8)) as? [String: Any],
              json["error"] == nil else { throw AppIssue.deviceControl }
    }

    func play(_ recording: LocalRecording) {
        if playing == recording.id { stopPlayback(); return }
        guard let local = active?.local else { return }
        execute(.playback, perform: {
            let original = try recording.audio(in: local.directory)
            let playable = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString + ".caf")
            do {
                try OggOpusRemux.caf(fromOgg: Data(contentsOf: original, options: .mappedIfSafe), to: playable)
                return playable
            } catch {
                try? FileManager.default.removeItem(at: playable)
                throw AppIssue.playback
            }
        }, apply: { url in
            self.stopPlayback()
            self.playbackFile = url
            do {
                try AVAudioSession.sharedInstance().setCategory(.playback)
                let player = try AVAudioPlayer(contentsOf: url)
                player.delegate = self
                guard player.play() else { throw AppIssue.playback }
                self.player = player
                self.playing = recording.id
            } catch {
                self.stopPlayback()
                self.notice = Self.message(AppIssue.playback)
            }
        })
    }

    func stopPlayback() {
        player?.stop()
        player = nil
        playing = nil
        if let playbackFile { try? FileManager.default.removeItem(at: playbackFile) }
        playbackFile = nil
    }

    nonisolated func audioPlayerDidFinishPlaying(_ player: AVAudioPlayer, successfully: Bool) {
        let identifier = ObjectIdentifier(player)
        Task { @MainActor [weak self] in
            guard let self, self.player.map(ObjectIdentifier.init) == identifier else { return }
            self.stopPlayback()
            if !successfully { self.notice = Self.message(AppIssue.playback) }
        }
    }

    private func execute<T>(
        _ kind: Work, perform: @escaping () throws -> T, apply: @escaping (T) -> Void
    ) {
        guard work == nil else { return }
        work = kind
        notice = nil
        Task {
            do {
                apply(try await background(on: worker, perform))
            } catch {
                if let session = active?.session {
                    let status = try? await background(on: worker) { session.snapshot() }
                    if let status { snapshot = status }
                }
                notice = Self.message(error)
                bluetoothIssue = kind == .scan && activeSource == .device && (error as? NoteError).map {
                    if case .Permission = $0 { return true }
                    return false
                } == true
            }
            if kind == .importing {
                if let session = active?.session {
                    let status = try? await background(on: worker) { session.snapshot() }
                    if let status { snapshot = status }
                }
                importing = nil
                endBackgroundTask()
            }
            work = nil
        }
    }

    private static func message(_ error: Error) -> LocalizedStringResource {
        switch error {
        case let problem as AppIssue:
            switch problem {
            case .bridgeDetails: "Could not load the bridge details. Choose the ready JSON from your host."
            case .missingKeys: "Enter both owner keys to set up this device."
            case .keychain: "Could not access the Keychain. Unlock this device and try again."
            case .playback: "Could not play the verified recording."
            case .localImport: "Could not add the saved recording to your library."
            case .deviceControl: "The host rejected the device command."
            }
        case let problem as NoteError:
            switch problem {
            case .InvalidInput: "Check the owner and the format of both keys."
            case .Permission: "Allow the connection in Settings or approve it on the device."
            case .Incompatible: "This device or connection is incompatible."
            case .RejectedKey: "The Note rejected the keys or the binding request."
            case .NoReply: "The Note did not reply. Check the connection before retrying."
            case .NoAudio: "No audio arrived from the Note. Check whether it is recording."
            case .Disconnected: "Connection lost. Reconnect to check the recording."
            case .Busy: "The Note is still busy. Try again in a moment."
            case .Cancelled: "Import cancelled. Import the same recording to resume."
            case .Changed: "The recording changed. Refresh the file list."
            case .Corrupt: "The Note sent invalid data. The original remains on the device."
            case .Unverified: "Could not verify the recording."
            case .UnknownOutcome: "Check the Note before retrying. It may have received the command."
            case .Network: "Could not reach the Note over the network."
            case .Io: "A device or file operation failed."
            }
        case is BridgeError:
            "Could not load the bridge details. Choose the ready JSON from your host."
        default:
            "Could not complete the action."
        }
    }
}

private func background<T>(on queue: DispatchQueue, _ body: @escaping () throws -> T) async throws -> T {
    try await withCheckedThrowingContinuation { continuation in
        queue.async { continuation.resume(with: Result(catching: body)) }
    }
}
