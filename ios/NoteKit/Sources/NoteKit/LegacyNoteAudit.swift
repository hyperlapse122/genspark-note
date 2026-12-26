#if SWIFT_PACKAGE && os(macOS)
import Foundation

package enum LegacyNoteAudit {
    package static func report(recordings: URL, queue: URL) throws -> [String] {
        let manager = FileManager.default
        let jobs = Dictionary(grouping: try manager.contentsOfDirectory(atPath: queue.path)) { $0.lowercased() }
        let names = try manager.contentsOfDirectory(atPath: recordings.path)
        var rows = ["file\tnamed_ms\tactual_ms\tstatus"]
        for name in names.sorted() {
            let parts = name.components(separatedBy: ".")
            guard parts.count == 4, UUID(uuidString: parts[0]) != nil,
                ["app", "device"].contains(parts[1]), parts[3] == "opus",
                parts[2].utf8.allSatisfy({ (48...57).contains($0) }), let named = Int(parts[2])
            else { continue }

            let job = "note-" + name
            let prefix = "\(name)\t\(named)\t"
            do {
                let directory = queue.appending(path: job)
                let matches = jobs[job.lowercased()] ?? []
                guard matches.count <= 1 else { throw CocoaError(.fileReadUnknown) }
                // Resolve names on the snapshot volume. Only a confirmed absence permits inspection.
                if let type = try itemType(directory) {
                    guard type == .typeDirectory else { throw CocoaError(.fileReadUnknown) }
                    let entries = try manager.contentsOfDirectory(atPath: directory.path)
                    if try itemType(directory.appending(path: "removed")) != nil
                        || entries.contains(where: { $0.lowercased() == "removed" }) {
                        rows.append(prefix + "-\tremoved")
                        continue
                    }
                } else if !matches.isEmpty {
                    throw CocoaError(.fileReadUnknown)
                }
                let file = recordings.appending(path: name)
                let info = try file.resourceValues(forKeys: [.isRegularFileKey, .isSymbolicLinkKey])
                guard info.isRegularFile == true, info.isSymbolicLink == false else {
                    throw CocoaError(.fileReadUnknown)
                }
                let actual = try duration(Data(contentsOf: file))
                let status = actual > named ? "longer" : actual == named ? "match" : "shorter"
                rows.append(prefix + "\(actual)\t\(status)")
            } catch {
                rows.append(prefix + "-\tunknown")
            }
        }
        return rows
    }

    private static func itemType(_ url: URL) throws -> FileAttributeType? {
        do {
            let attributes = try FileManager.default.attributesOfItem(atPath: url.path)
            guard let type = attributes[.type] as? FileAttributeType else { throw CocoaError(.fileReadUnknown) }
            return type
        } catch CocoaError.fileReadNoSuchFile {
            return nil
        }
    }

    private static func duration(_ data: Data) throws -> Int {
        let (pages, valid) = OggPageReader.pages(in: data)
        let corrupt = CocoaError(.fileReadCorruptFile)
        guard valid == data.count, pages.count >= 3,
            pages[0].flags == 2, pages[0].granule == 0, pages[0].lacing == [19],
            let head = OpusHead(pages[0].body), pages[0].body[8] == 1,
            (1...2).contains(pages[0].body[9]), pages[0].body.suffix(3) == Data([0, 0, 0]),
            pages[1].body.starts(with: "OpusTags".utf8), let last = pages.last, last.isEndOfStream
        else { throw corrupt }

        // Cross-check the writer's final granule against complete packets, including across pages.
        var samples = 0
        var packet = Data()
        for (index, page) in pages.enumerated() {
            guard page.serial == pages[0].serial, page.sequence == index,
                page.isEndOfStream == (index == pages.count - 1)
            else { throw corrupt }
            if index < 2 { continue }
            var offset = 0
            for lace in page.lacing {
                let end = offset + Int(lace)
                packet.append(page.body[offset..<end])
                offset = end
                if lace < 255 {
                    let count = try OpusTOC.samples(packet)
                    guard count > 0, count <= 5760 else { throw corrupt }
                    samples += count
                    packet.removeAll(keepingCapacity: true)
                }
            }
        }
        guard packet.isEmpty, samples > 0, last.granule == UInt64(samples + head.preSkip) else { throw corrupt }
        return samples / 48
    }
}
#endif
