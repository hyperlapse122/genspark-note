#if os(macOS)
import Foundation
import NoteKit

guard CommandLine.arguments.count == 3 else {
    print("Usage: note-audit <copied owner directory> <copied UploadQueue>")
    exit(2)
}
do {
    let rows = try LegacyNoteAudit.report(
        recordings: URL(fileURLWithPath: CommandLine.arguments[1]),
        queue: URL(fileURLWithPath: CommandLine.arguments[2]))
    for row in rows { print(row) }
} catch {
    print("Cannot list both input directories. Check the snapshot and permissions.")
    exit(1)
}
#endif
