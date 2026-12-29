import Foundation
import NoteSDK

struct LocalRecording: Codable, Identifiable {
    let raw: String
    let ogg: String?
    let size: UInt64
    let verified: Bool
    let originalName: String?

    var id: String { raw }
    var title: String { originalName ?? URL(fileURLWithPath: raw).lastPathComponent }

    func audio(in directory: URL) throws -> URL {
        guard verified, let ogg else { throw AppIssue.playback }
        let file = directory.appendingPathComponent(ogg).resolvingSymlinksInPath()
        guard file.path.hasPrefix(directory.resolvingSymlinksInPath().path + "/"),
              FileManager.default.isReadableFile(atPath: file.path)
        else { throw AppIssue.playback }
        return file
    }
}

struct LocalRecordings {
    let directory: URL
    private var catalog: URL { directory.appendingPathComponent("example-imports.json") }

    init(owner: String, source: String) throws {
        guard !owner.isEmpty, owner.utf8.count <= 100 else { throw NoteError.InvalidInput }
        let name = owner.utf8.map { String(format: "%02x", $0) }.joined()
        let base = try FileManager.default.url(
            for: .applicationSupportDirectory, in: .userDomainMask,
            appropriateFor: nil, create: true
        )
        directory = base.appendingPathComponent(source, isDirectory: true)
            .appendingPathComponent(name, isDirectory: true)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    }

    func list() -> [LocalRecording] {
        guard let data = try? Data(contentsOf: catalog),
              let items = try? JSONDecoder().decode([LocalRecording].self, from: data) else { return [] }
        return items.filter {
            let path = directory.appendingPathComponent($0.raw).resolvingSymlinksInPath().path
            return path.hasPrefix(directory.resolvingSymlinksInPath().path + "/") &&
                FileManager.default.isReadableFile(atPath: path)
        }
    }

    func record(_ result: ImportResult, originalName: String) throws -> [LocalRecording] {
        let item = LocalRecording(
            raw: try relativePath(result.rawPath), ogg: try result.oggPath.map(relativePath),
            size: result.size, verified: result.verified, originalName: originalName
        )
        var items = list()
        items.removeAll { $0.id == item.id }
        items.insert(item, at: 0)
        try JSONEncoder().encode(items).write(to: catalog, options: .atomic)
        return items
    }

    private func relativePath(_ path: String) throws -> String {
        let prefix = directory.resolvingSymlinksInPath().path + "/"
        let saved = URL(fileURLWithPath: path).resolvingSymlinksInPath().path
        guard saved.hasPrefix(prefix) else { throw AppIssue.localImport }
        return String(saved.dropFirst(prefix.count))
    }
}
