import CoreBluetooth
import ExpoModulesCore
import Foundation
import NoteKit
import Observation
import UIKit

public final class DeviceNoteModule: Module {
    @MainActor private lazy var controller = DeviceNoteController { [weak self] name, body in
        self?.sendEvent(name, body)
    }

    @MainActor private lazy var wifi = NoteWifi { [weak self] name, body in
        self?.sendEvent(name, body)
    }

    public func definition() -> ModuleDefinition {
        Name("DeviceNote")
        Events("onStateChange", "onDeviceFound", "onRecording", "onRecordingInterrupted", "onStorageFrame", "storageProgress", "onWifiData")

        OnDestroy { [weak self] in
            DispatchQueue.main.async {
                self?.wifi.close()
                self?.controller.shutdown()
            }
        }
        OnCreate { [weak self] in
            DispatchQueue.main.async { _ = self?.wifi }
        }
        OnAppEntersBackground { [weak self] in
            DispatchQueue.main.async { self?.wifi.background() }
        }
        AsyncFunction("prepareWifi") {
            MainActor.assumeIsolated {
                UIApplication.shared.applicationState == .active &&
                    self.controller.central.session?.supportsWifiTransfer == true
            }
        }.runOnQueue(.main)
        AsyncFunction("joinWifi") { (id: String, ssid: String, password: String, promise: Promise) in
            MainActor.assumeIsolated { self.wifi.join(id, ssid: ssid, password: password, promise: promise) }
        }.runOnQueue(.main)
        AsyncFunction("openWifiTcp") { (id: String, host: String, port: UInt16, promise: Promise) in
            MainActor.assumeIsolated { self.wifi.open(id, host: host, port: port, promise: promise) }
        }.runOnQueue(.main)
        AsyncFunction("writeWifiTcp") { (id: String, bytes: [UInt8], promise: Promise) in
            MainActor.assumeIsolated { self.wifi.write(id, bytes: bytes, promise: promise) }
        }.runOnQueue(.main)
        AsyncFunction("closeWifi") { (id: String) in
            MainActor.assumeIsolated { self.wifi.close(id) }
        }.runOnQueue(.main)
        AsyncFunction("setOwner") { (id: String?) in
            try MainActor.assumeIsolated { try self.controller.setOwner(id) }
        }.runOnQueue(.main)
        AsyncFunction("getState") {
            MainActor.assumeIsolated { self.controller.state() }
        }.runOnQueue(.main)
        AsyncFunction("requestPermissions") { (promise: Promise) in
            MainActor.assumeIsolated { self.controller.requestPermissions(promise) }
        }.runOnQueue(.main)
        AsyncFunction("startScan") {
            try MainActor.assumeIsolated { try self.controller.startScan() }
        }.runOnQueue(.main)
        AsyncFunction("stopScan") {
            MainActor.assumeIsolated { self.controller.central.stopScan() }
        }.runOnQueue(.main)
        AsyncFunction("connect") { (id: String) in
            try MainActor.assumeIsolated { try self.controller.connect(id) }
        }.runOnQueue(.main)
        AsyncFunction("disconnect") {
            MainActor.assumeIsolated { self.controller.disconnect() }
        }.runOnQueue(.main)
        AsyncFunction("startRecording") { (quality: Int) in
            try MainActor.assumeIsolated { try self.controller.startRecording(quality) }
        }.runOnQueue(.main)
        AsyncFunction("togglePause") {
            MainActor.assumeIsolated {
                self.controller.togglePause()
            }
        }.runOnQueue(.main)
        AsyncFunction("stopInterrupted") { (owner: String, id: String) in
            try MainActor.assumeIsolated { try self.controller.stopInterrupted(owner: owner, id: id) }
        }.runOnQueue(.main)
        AsyncFunction("stopRecording") {
            MainActor.assumeIsolated { self.controller.central.session?.stopRecording() }
        }.runOnQueue(.main)
        AsyncFunction("beginStorage") { (id: String, formatting: Bool, ownerId: String?, deviceId: String?, deleteName: String?) in
            try MainActor.assumeIsolated {
                try self.controller.beginStorage(id, formatting: formatting, ownerId: ownerId, deviceId: deviceId, deleteName: deleteName)
            }
        }.runOnQueue(.main)
        AsyncFunction("manageNote") { (id: String, owner: String, device: String, action: String) in
            try MainActor.assumeIsolated {
                try self.controller.manageNote(id, owner: owner, device: device, action: action)
            }
        }.runOnQueue(.main)
        AsyncFunction("sendStorage") { (id: String, command: String) in
            try MainActor.assumeIsolated { try self.controller.sendStorage(id, command: command) }
        }.runOnQueue(.main)
        AsyncFunction("endStorage") { (id: String, failed: Bool) in
            MainActor.assumeIsolated { self.controller.endStorage(id, failed: failed) }
        }.runOnQueue(.main)
        AsyncFunction("appendStored") {
            (id: String, bytes: [UInt8], frameSize: Int, name: String, received: Int, total: Int) in
            try MainActor.assumeIsolated {
                try self.controller.appendStored(
                    id, bytes: bytes, frameSize: frameSize, name: name, received: received, total: total)
            }
        }.runOnQueue(.main)
        AsyncFunction("finishStored") { (id: String) in
            try MainActor.assumeIsolated { try self.controller.finishStored(id) }
        }.runOnQueue(.main)
        AsyncFunction("listRecordings") { (ownerId: String?) in
            try MainActor.assumeIsolated { try self.controller.listRecordings(ownerId: ownerId) }
        }.runOnQueue(.main)
    }
}

private struct NoteBridgeError: LocalizedError {
    let errorDescription: String?
    init(_ message: String) { errorDescription = message }
}

private struct NoteCapture: Codable {
    let id: String
    let ownerId: String
    let deviceId: String
    let name: String
    let sn: Int
    let startedAt: Int
    var endedAt: Int?
    var durationMs: Int?
    var interruptionReason: String?
    var disconnectedAt: Int?
    var pausedAtDisconnect: Bool?
    var stoppedOffline: Bool?

    var file: [String: Any] {
        var result: [String: Any] = [
            "id": id, "ownerId": ownerId, "deviceId": deviceId, "name": name, "sn": sn, "startedAt": startedAt,
        ]
        result["endedAt"] = endedAt
        result["durationMs"] = durationMs
        return result
    }
}

@MainActor
private final class DeviceNoteController: NoteRecordingSink {
    private let emit: (String, [String: Any]) -> Void
    private let credentials = NoteCredentials(appKey: ExpoNoteSecrets.appKey, aesKeyHex: ExpoNoteSecrets.aesKeyHex)
    private let emptyCredentials = NoteCredentials(appKey: "0000000000000000", aesKeyHex: String(repeating: "0", count: 32))!
    private static let rememberedOwnerKey = "expoNote.owner"
    private let recordingsDirectory = URL.applicationSupportDirectory.appending(path: "note-recordings", directoryHint: .isDirectory)
    private var owner: String?
    private var ownerId: String?
    private var directory: URL? { owner.map { recordingsDirectory.appending(path: $0, directoryHint: .isDirectory) } }
    private var selectedID: String?
    private var permissionRequests: [Promise] = []
    private var lastState: [String: Any] = [:]
    private var lastCandidates: [NoteCandidate] = []
    private var availableCandidates: Set<UUID> = []
    private var switchingOwner = false
    private var storageID: String?
    private var importWriter: OggOpusFileWriter?
    private var writer: OggOpusFileWriter?
    private var capture: NoteCapture?
    private var captureReason: NoteInterruption?
    private var recordingBase: URL?
    private var writeFailed = false
    private var recordingError: String?
    private var closed = false

    lazy var central = NoteCentral { [unowned self] advertisement, transport in
        NoteSession(
            advertisement: advertisement, transport: transport,
            credentials: credentials ?? emptyCredentials, sink: self)
    }

    init(emit: @escaping (String, [String: Any]) -> Void) {
        self.emit = emit
        observe()
    }

    func setOwner(_ id: String?) throws {
        let next = try id.map { value in
            let bytes = Data(value.utf8)
            guard (1...180).contains(bytes.count) else { throw NoteBridgeError("Invalid Note recording owner.") }
            return bytes.base64EncodedString()
                .replacingOccurrences(of: "+", with: "-")
                .replacingOccurrences(of: "/", with: "_")
                .replacingOccurrences(of: "=", with: "")
        }
        let defaults = UserDefaults.standard
        let previous = defaults.string(forKey: Self.rememberedOwnerKey)
        guard next != owner || previous != next else { return }
        if previous != next || credentials == nil {
            switchingOwner = true
            central.stopScan()
            disconnect()
            switchingOwner = false
            defaults.set(next, forKey: Self.rememberedOwnerKey)
        }
        owner = next
        ownerId = id
        lastCandidates = []
        availableCandidates.removeAll()
        recordingError = nil
        publish()
    }

    func shutdown() {
        closed = true
        central.appWillTerminate()
        for promise in permissionRequests { promise.resolve(bluetoothStatus()) }
        permissionRequests.removeAll()
    }

    func requestPermissions(_ promise: Promise) {
        if credentials == nil && central.hasSavedDevice { central.forget() }
        central.activate()
        let status = bluetoothStatus()
        if status == "unknown" {
            permissionRequests.append(promise)
        } else {
            promise.resolve(status)
        }
    }

    func startScan() throws {
        guard owner != nil else { throw NoteBridgeError("Sign in before scanning for a Note.") }
        guard bluetoothStatus() == "available" || bluetoothStatus() == "unknown" else {
            throw NoteBridgeError("Bluetooth is unavailable.")
        }
        if credentials == nil && central.hasSavedDevice { central.forget() }
        central.startScan()
    }

    func connect(_ id: String) throws {
        guard owner != nil else { throw NoteBridgeError("Sign in before connecting to a Note.") }
        guard selectedID != nil || central.session == nil else {
            throw NoteBridgeError("Wait for the current Note to disconnect.")
        }
        guard credentials != nil else { throw NoteBridgeError("Note credentials are missing from this build.") }
        guard bluetoothStatus() == "available" else { throw NoteBridgeError("Bluetooth is unavailable.") }
        guard let identifier = UUID(uuidString: id), availableCandidates.contains(identifier),
            let candidate = central.candidates.first(where: { $0.id == identifier })
        else {
            throw NoteBridgeError("Scan for this Note before connecting.")
        }
        if let selectedID, selectedID != id {
            throw NoteBridgeError("Disconnect the current Note first.")
        }
        selectedID = id
        recordingError = nil
        central.connect(candidate)
        publish()
    }

    func disconnect() {
        selectedID = nil
        central.forget()
        recordingEnded()
        publish()
    }

    func startRecording(_ quality: Int) throws {
        guard owner != nil, selectedID != nil, let session = central.session,
            session.link == .ready, session.recording == .idle, !session.storageFormatting
        else {
            throw NoteBridgeError("Connect to an idle Note before recording.")
        }
        guard let quality = RecordQuality(rawValue: quality) else {
            throw NoteBridgeError("Unsupported Note recording quality.")
        }
        recordingError = nil
        session.startRecording(quality: quality)
    }

    func stopInterrupted(owner: String, id: String) throws {
        guard owner == ownerId, let directory, let selectedID else {
            throw NoteBridgeError("The Note recording owner or device changed.")
        }
        let records = captureFiles(in: directory).compactMap { url -> (URL, NoteCapture)? in
            guard let record = loadCapture(url), record.id == id else { return nil }
            return (url, record)
        }
        guard let (url, first) = records.first(where: { ($0.1.disconnectedAt ?? 0) > 0 }),
            NoteInterruption.allowsOfflineStop(records.map { ($0.1.interruptionReason, $0.1.disconnectedAt) }),
            records.allSatisfy({ _, record in
                record.ownerId == owner && record.deviceId == selectedID && record.endedAt == nil &&
                    record.name == first.name && record.startedAt == first.startedAt
            }) else { throw NoteBridgeError("The interrupted recording changed.") }
        var stopped = first
        stopped.stoppedOffline = true
        try JSONEncoder().encode(stopped).write(to: url, options: .atomic)
        if capture?.id == id {
            capture?.stoppedOffline = true
            central.session?.stopRecording()
        }
    }

    func recordingDisconnected(paused: Bool) {
        capture?.disconnectedAt = Int(Date().timeIntervalSince1970 * 1000)
        capture?.pausedAtDisconnect = paused
    }

    func togglePause() {
        guard let session = central.session else { return }
        switch session.recording {
        case .recording: session.pauseRecording()
        case .paused: session.resumeRecording()
        default: return
        }
        publish()
    }

    private func bluetoothStatus() -> String {
        switch CBManager.authorization {
        case .denied, .restricted: return "denied"
        default: break
        }
        switch central.bluetooth {
        case .poweredOn: return "available"
        case .poweredOff: return "off"
        case .unauthorized: return "denied"
        case .unsupported: return "unsupported"
        default: return "unknown"
        }
    }

    func state() -> [String: Any] {
        var connection = selectedID == nil ? "disconnected" : "connecting"
        var recording = "idle"
        var error = recordingError ?? central.notice
        let bluetooth = bluetoothStatus()
        if bluetooth == "off" || bluetooth == "denied" || bluetooth == "unsupported" {
            connection = "disconnected"
        }
        let session = central.session
        if let session, selectedID != nil {
            switch session.link {
            case .ready:
                connection = "ready"
                error = recordingError  // the notice is about an earlier attempt to connect
            case .connecting: connection = "connecting"
            case .disconnected: connection = "disconnected"
            }
            switch session.recording {
            case .idle: recording = "idle"
            case .starting: recording = "starting"
            case .recording: recording = "recording"
            case .paused: recording = "paused"
            }
            if let problem = session.lastError { error = String(describing: problem) }
            if case .rejected = session.auth { error = "The Note rejected authentication." }
        }
        var result: [String: Any] = [
            "bluetooth": bluetooth, "scanning": central.isScanning, "connection": connection, "recording": recording,
        ]
        if let selectedID { result["deviceId"] = selectedID }
        if let ownerId { result["ownerId"] = ownerId }
        if let capture { result["noteFile"] = capture.file }
        if selectedID != nil, let level = session?.batteryPercent { result["batteryPercent"] = level }
        if let error { result["error"] = error }
        return result
    }

    private func observe() {
        guard !closed else { return }
        if !central.hasSavedDevice { selectedID = nil }
        let snapshot = withObservationTracking {
            (state(), central.candidates)
        } onChange: { [weak self] in
            Task { @MainActor in self?.observe() }
        }
        publish(snapshot.0)
        for candidate in snapshot.1
        where owner != nil && central.isScanning && !lastCandidates.contains(candidate) {
            availableCandidates.insert(candidate.id)
            emit("onDeviceFound", [
                "id": candidate.id.uuidString, "name": candidate.advertisement.name,
                "serial": candidate.advertisement.address, "bound": candidate.advertisement.isBound, "rssi": candidate.rssi,
            ])
        }
        lastCandidates = snapshot.1
        if bluetoothStatus() != "unknown", !permissionRequests.isEmpty {
            for request in permissionRequests { request.resolve(bluetoothStatus()) }
            permissionRequests.removeAll()
        }
    }

    private func publish(_ snapshot: [String: Any]? = nil) {
        let snapshot = snapshot ?? state()
        guard !closed, !switchingOwner, !(lastState as NSDictionary).isEqual(to: snapshot) else { return }
        lastState = snapshot
        emit("onStateChange", snapshot)
    }

    func recordingBegan(quality: RecordQuality, origin: RecordingOrigin) {
        guard origin == .app else { return }
        guard let directory, selectedID != nil else { return }
        writeFailed = false
        let base = recordingBase ?? newRecordingBase(in: directory, origin: origin)
        recordingBase = base
        saveLiveStatus(at: base, reason: captureReason ?? .connectionLost)
        let url = base.appendingPathExtension("partial")
        do {
            writer = try OggOpusFileWriter(url: url, format: OpusStreamFormat(sampleRate: quality.sampleRate))
        } catch {
            recordingError = "Could not open the Note recording file."
            recordingInterrupted(.transportLoss)
            publish()
        }
    }

    private func newRecordingBase(in directory: URL, origin: RecordingOrigin) -> URL {
        directory.appending(path: "\(UUID().uuidString).\(origin == .app ? "app" : "device")")
    }

    func recordingIdentified(name: String, serial: Int, startedAt: Date, origin: RecordingOrigin, continuing: Bool) {
        guard origin == .app else { return }
        guard let directory, let ownerId, let selectedID else { return }
        let base = recordingBase ?? newRecordingBase(in: directory, origin: origin)
        recordingBase = base
        let estimate = Int(startedAt.timeIntervalSince1970 * 1000)
        let records = continuing ? captureFiles(in: directory).compactMap(loadCapture) : []
        let closed = Set(records.filter { $0.endedAt != nil }.map { $0.id })
        let matches = records.filter {
            $0.deviceId == selectedID && $0.name == name && $0.interruptionReason != nil && !closed.contains($0.id) &&
                $0.ownerId == ownerId && abs($0.startedAt - estimate) <= 5000
        }
        let previous = Set(matches.map { $0.id }).count == 1 ? matches.first : nil
        if continuing {
            if let previous, let reason = previous.interruptionReason.flatMap(NoteInterruption.init(rawValue:)) {
                if matches.contains(where: { $0.interruptionReason == NoteInterruption.unknownOwner.rawValue }) {
                    captureReason = .unknownOwner
                } else if matches.contains(where: { $0.interruptionReason == NoteInterruption.controlUncertain.rawValue }) {
                    captureReason = .controlUncertain
                } else if captureReason == nil { captureReason = reason }
            } else {
                captureReason = .unknownOwner
            }
        }
        capture = NoteCapture(
            id: previous?.id ?? UUID().uuidString, ownerId: ownerId, deviceId: selectedID, name: name, sn: serial,
            startedAt: previous?.startedAt ?? estimate, endedAt: nil, durationMs: nil,
            interruptionReason: (captureReason ?? .connectionLost).rawValue)
        let stop = previous != nil && captureReason != .unknownOwner && captureReason != .controlUncertain &&
            matches.contains { $0.stoppedOffline == true } &&
            NoteInterruption.allowsOfflineStop(matches.map { ($0.interruptionReason, $0.disconnectedAt) })
        capture?.stoppedOffline = stop
        saveCapture()
        if stop { central.session?.stopRecording() }
        publish()
    }

    func recordingInterrupted(_ reason: NoteInterruption) {
        guard captureReason != .unknownOwner, captureReason == nil || reason == .controlUncertain && captureReason != reason else { return }
        captureReason = reason
        capture?.interruptionReason = reason.rawValue
        saveCapture()
        if let capture, !closed, !switchingOwner {
            emit("onRecordingInterrupted", ["file": capture.file, "reason": reason.rawValue])
        }
    }

    func recordingStopConfirmed(at: Date, durationMs: Int?) {
        guard captureReason != .controlUncertain, captureReason != .unknownOwner else { return }
        capture?.endedAt = Int(at.timeIntervalSince1970 * 1000)
        capture?.durationMs = durationMs
        saveCapture()
    }

    private func captureFiles(in directory: URL) -> [URL] {
        let files = (try? FileManager.default.contentsOfDirectory(at: directory, includingPropertiesForKeys: nil)) ?? []
        return files.filter { $0.pathExtension == "note" }
    }

    private func loadCapture(_ url: URL) -> NoteCapture? {
        guard let bytes = try? Data(contentsOf: url) else { return nil }
        return try? JSONDecoder().decode(NoteCapture.self, from: bytes)
    }

    private func saveCapture() {
        guard let capture, let base = recordingBase else { return }
        do {
            try FileManager.default.createDirectory(at: base.deletingLastPathComponent(), withIntermediateDirectories: true)
            try JSONEncoder().encode(capture).write(to: base.appendingPathExtension("note"), options: .atomic)
        } catch {
            recordingError = "Could not save the Note recovery information."
            publish()
        }
    }

    private func saveLiveStatus(at base: URL, reason: NoteInterruption?) {
        try? FileManager.default.createDirectory(at: base.deletingLastPathComponent(), withIntermediateDirectories: true)
        try? Data((reason?.rawValue ?? "").utf8).write(to: base.appendingPathExtension("status"), options: .atomic)
    }

    func recordingReceived(frame: Data) {
        guard let writer, !writeFailed, capture?.stoppedOffline != true else { return }
        do {
            try writer.append(frame)
        } catch {
            writeFailed = true
            recordingError = "Could not write Note audio."
            recordingInterrupted(.transportLoss)
            publish()
        }
    }

    func recordingEnded() {
        var output: URL?
        if let writer, !writeFailed {
            do {
                try writer.finish()
                let duration = writer.audioSamples / 48
                if duration > 0 { output = try NoteRecordingFiles.finalize(writer.url, durationMs: duration) }
            } catch {
                recordingError = "Could not finalize the Note recording."
                recordingInterrupted(.transportLoss)
            }
        }
        writer = nil
        let marker = recordingBase?.appendingPathExtension("note")
        if output == nil, capture != nil { recordingInterrupted(.transportLoss) }
        capture?.interruptionReason = captureReason?.rawValue
        saveCapture()
        if let base = recordingBase { saveLiveStatus(at: base, reason: captureReason) }
        let payload = output.flatMap(recordingPayload)
            ?? marker.flatMap { url in capture.flatMap { capturePayload(url, capture: $0) } }
        capture = nil
        captureReason = nil
        recordingBase = nil
        if let payload, !closed, !switchingOwner { emit("onRecording", payload) }
        publish()
    }

    private func recordingPayload(_ url: URL) -> [String: Any]? {
        let parts = url.lastPathComponent.split(separator: ".")
        guard parts.count == 4, parts[3] == "opus", let duration = Int(parts[2]) else { return nil }
        var payload: [String: Any] = ["uri": url.absoluteString, "origin": String(parts[1]), "durationMs": duration]
        let base = url.deletingPathExtension().deletingPathExtension()
        if let capture = loadCapture(base.appendingPathExtension("note")) {
            addCapture(capture, to: &payload)
        } else if let text = try? String(contentsOf: base.appendingPathExtension("status"), encoding: .utf8),
            let reason = NoteInterruption(rawValue: text) {
            payload["interrupted"] = true
            payload["interruptionReason"] = reason.rawValue
        }
        return payload
    }

    private func capturePayload(_ url: URL, capture: NoteCapture) -> [String: Any]? {
        guard capture.interruptionReason != nil else { return nil }
        let origin = url.deletingPathExtension().pathExtension
        var payload: [String: Any] = ["uri": url.absoluteString, "origin": origin, "durationMs": 0]
        addCapture(capture, to: &payload)
        return payload
    }

    private func addCapture(_ capture: NoteCapture, to payload: inout [String: Any]) {
        payload["noteFile"] = capture.file
        payload["disconnectedAt"] = capture.disconnectedAt
        payload["pausedAtDisconnect"] = capture.pausedAtDisconnect
        payload["stoppedOffline"] = capture.stoppedOffline
        if let reason = capture.interruptionReason {
            payload["interrupted"] = true
            payload["interruptionReason"] = reason
        }
    }

    func beginStorage(_ id: String, formatting: Bool, ownerId: String?, deviceId: String?, deleteName: String?) throws {
        guard ownerId == nil || ownerId == self.ownerId,
            deviceId == nil || deviceId == selectedID
        else { throw NoteBridgeError("The Note recording owner or device changed.") }
        guard !closed, owner != nil, selectedID != nil, storageID == nil, let session = central.session,
            deleteName == nil || (ownerId != nil && deviceId != nil),
            session.beginStorage(
                formatting: formatting, deleteName: deleteName,
                onNotification: { [weak self] data in self?.emit("onStorageFrame", ["id": id, "bytes": Array(data)]) },
                onInterrupted: { [weak self] message in
                    self?.endStorage(id, failed: false)
                    self?.emit("onStorageFrame", ["id": id, "error": message])
                })
        else { throw NoteBridgeError("Connect to an idle Note with no storage operation in progress.") }
        storageID = id
    }

    func manageNote(_ id: String, owner: String, device: String, action: String) throws {
        guard !owner.isEmpty, owner == ownerId, device == selectedID, storageID == id,
              central.session?.manageNote(action) == true else {
            throw NoteBridgeError("Note management is unavailable.")
        }
    }

    func sendStorage(_ id: String, command: String) throws {
        guard storageID == id, central.session?.sendStorage(command) == true else {
            throw NoteBridgeError("Could not send the Note storage command.")
        }
    }

    func endStorage(_ id: String, failed: Bool) {
        guard storageID == id else { return }
        storageID = nil
        central.session?.endStorage(cancel: failed)
        if let url = importWriter?.url {
            importWriter = nil
            try? FileManager.default.removeItem(at: url)
        }
    }

    func appendStored(_ id: String, bytes: [UInt8], frameSize: Int, name: String, received: Int, total: Int) throws {
        guard storageID == id, let owner, (frameSize == 40 || frameSize == 80), bytes.count % frameSize == 0 else {
            throw NoteBridgeError("The Note import is no longer available.")
        }
        if importWriter == nil, !bytes.isEmpty {
            let directory = URL.cachesDirectory.appending(path: "note-imports/\(owner)", directoryHint: .isDirectory)
            let url = directory.appending(path: "\(UUID().uuidString).importing")
            do {
                importWriter = try OggOpusFileWriter(
                    url: url, format: OpusStreamFormat(sampleRate: 32_000))
            } catch {
                try? FileManager.default.removeItem(at: url)
                throw error
            }
        }
        for offset in stride(from: 0, to: bytes.count, by: frameSize) {
            try importWriter?.append(Data(bytes[offset..<(offset + frameSize)]))
        }
        emit("storageProgress", ["name": name, "received": received, "total": total])
    }

    func finishStored(_ id: String) throws -> [String: Any] {
        guard storageID == id, let writer = importWriter, writer.audioSamples > 0 else {
            throw NoteBridgeError("The Note import is no longer available.")
        }
        try writer.finish()
        let output = try NoteRecordingFiles.finalize(writer.url, durationMs: writer.audioSamples / 48)
        importWriter = nil
        return ["uri": output.absoluteString, "durationMs": writer.audioSamples / 48]
    }

    func listRecordings(ownerId: String?) throws -> [[String: Any]] {
        guard ownerId == nil || ownerId == self.ownerId else {
            throw NoteBridgeError("The Note recording owner changed.")
        }
        guard let directory else { return [] }
        let finished = NoteRecordingFiles.finished(in: directory, writing: writer?.url)
        let markers = Set(finished.map {
            $0.deletingPathExtension().deletingPathExtension().appendingPathExtension("note").lastPathComponent
        })
        let active = recordingBase?.appendingPathExtension("note").lastPathComponent
        return finished.compactMap(recordingPayload) + captureFiles(in: directory).compactMap { file in
            guard file.lastPathComponent != active, !markers.contains(file.lastPathComponent),
                let capture = loadCapture(file)
            else { return nil }
            return capturePayload(file, capture: capture)
        }
    }
}
