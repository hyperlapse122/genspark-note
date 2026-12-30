#if os(macOS)
import Foundation
import NoteAudio

let usage = "Usage: note-audit <copied owner directory> <copied UploadQueue>"
if CommandLine.arguments.count == 2, ["-h", "--help"].contains(CommandLine.arguments[1]) {
    print(usage)
    exit(0)
}
guard CommandLine.arguments.count == 3 else {
    FileHandle.standardError.write(Data((usage + "\n").utf8))
    exit(2)
}
do {
    let rows = try LegacyNoteAudit.report(
        recordings: URL(fileURLWithPath: CommandLine.arguments[1]),
        queue: URL(fileURLWithPath: CommandLine.arguments[2]))
    for row in rows { print(row) }
} catch {
    FileHandle.standardError.write(Data("Cannot list both input directories. Check the snapshot and permissions.\n".utf8))
    exit(1)
}
#endif
