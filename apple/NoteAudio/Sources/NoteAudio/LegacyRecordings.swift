import Foundation

/// The metadata persisted by older iOS and Android builds beside device recordings.
public struct LegacyCapture: Codable, Sendable {
    public let id: String
    public let ownerId: String
    public let deviceId: String
    public let name: String
    public let sn: Int
    public let startedAt: Int
    public let endedAt: Int?
    public let durationMs: Int?
    public let interruptionReason: String?
    public let disconnectedAt: Int?
    public let pausedAtDisconnect: Bool?
    public let stoppedOffline: Bool?
}

public struct LegacyRecording: Sendable {
    public let url: URL
    public let origin: String
    public let durationMs: Int
    public let capture: LegacyCapture?
    public let interruptionReason: String?
}

/// Resolves the legacy path for one owner and reads completed files and interrupted captures.
public struct LegacyRecordings: Sendable {
    public let directory: URL
    private let ownerID: String

    public init(ownerID: String, applicationSupport: URL = .applicationSupportDirectory) throws {
        let bytes = Data(ownerID.utf8)
        guard (1...180).contains(bytes.count) else { throw CocoaError(.fileReadInvalidFileName) }
        let component = bytes.base64EncodedString()
            .replacingOccurrences(of: "+", with: "-")
            .replacingOccurrences(of: "/", with: "_")
            .replacingOccurrences(of: "=", with: "")
        self.directory = applicationSupport.appending(path: "note-recordings/\(component)", directoryHint: .isDirectory)
        self.ownerID = ownerID
    }

    /// Pass the current writer's URL to skip recovering audio still being recorded.
    public func list(writing: URL? = nil) -> [LegacyRecording] {
        guard let attributes = try? directory.resourceValues(forKeys: [.isDirectoryKey, .isSymbolicLinkKey]),
            attributes.isDirectory == true, attributes.isSymbolicLink == false,
            let owners = try? FileManager.default.contentsOfDirectory(atPath: directory.deletingLastPathComponent().path),
            owners.contains(directory.lastPathComponent)
        else { return [] }
        let contents = NoteRecordingFiles.finished(in: directory, writing: writing) { partial in
            let marker = partial.deletingPathExtension().appendingPathExtension("note")
            return capture(at: marker).map { $0.ownerId.utf8.elementsEqual(ownerID.utf8) } ?? true
        }
        var completedBases: Set<String> = []
        var recordings: [LegacyRecording] = []
        let activeBase = writing?.deletingPathExtension().lastPathComponent

        for file in contents where file.pathExtension == "opus" {
            let parts = file.lastPathComponent.components(separatedBy: ".")
            guard parts.count == 4, ["app", "device"].contains(parts[1]),
                let duration = Int(parts[2]), duration >= 0
            else { continue }
            let base = file.deletingPathExtension().deletingPathExtension()
            let metadata = capture(at: base.appendingPathExtension("note"))
            if let metadata, !metadata.ownerId.utf8.elementsEqual(ownerID.utf8) { continue }
            let status = base.appendingPathExtension("status")
            let reason = metadata == nil && isRegularFile(status)
                ? (try? String(contentsOf: status, encoding: .utf8)).flatMap { $0.isEmpty ? nil : $0 }
                : metadata?.interruptionReason
            completedBases.insert(base.lastPathComponent)
            recordings.append(LegacyRecording(
                url: file, origin: parts[1], durationMs: duration, capture: metadata, interruptionReason: reason))
        }

        for file in contents where file.pathExtension == "note" {
            let base = file.deletingPathExtension()
            guard base.lastPathComponent != activeBase, !completedBases.contains(base.lastPathComponent),
                let metadata = capture(at: file), metadata.ownerId.utf8.elementsEqual(ownerID.utf8),
                let reason = metadata.interruptionReason,
                ["app", "device"].contains(base.pathExtension)
            else { continue }
            recordings.append(LegacyRecording(
                url: file, origin: base.pathExtension, durationMs: 0, capture: metadata, interruptionReason: reason))
        }
        return recordings.sorted { $0.url.lastPathComponent < $1.url.lastPathComponent }
    }

    private func capture(at file: URL) -> LegacyCapture? {
        guard isRegularFile(file), let data = try? Data(contentsOf: file) else { return nil }
        return try? JSONDecoder().decode(LegacyCapture.self, from: data)
    }
}

func isRegularFile(_ url: URL) -> Bool {
    guard let attributes = try? url.resourceValues(forKeys: [.isRegularFileKey, .isSymbolicLinkKey]) else { return false }
    return attributes.isRegularFile == true && attributes.isSymbolicLink == false
}
