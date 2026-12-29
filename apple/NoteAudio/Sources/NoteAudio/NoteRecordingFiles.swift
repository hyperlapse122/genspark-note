import Foundation

/// The Note recordings of one account on disk. `<token>.<origin>.partial` is still being written, or was left
/// behind by a crash. `<token>.<origin>.<duration in ms>.opus` is finished.
public enum NoteRecordingFiles {
    /// Names a sealed `.partial` file as finished.
    public static func finalize(_ partial: URL, durationMs: Int) throws -> URL {
        let output = partial.deletingPathExtension().appendingPathExtension("\(durationMs).opus")
        try FileManager.default.moveItem(at: partial, to: output)
        return output
    }

    /// Every finished recording in `directory`, after sealing what a crash left behind. `writing` is the file of
    /// the recording under way, which stays as it is.
    public static func finished(in directory: URL, writing: URL?) -> [URL] {
        finished(in: directory, writing: writing, canRecover: { _ in true })
    }

    static func finished(in directory: URL, writing: URL?, canRecover: (URL) -> Bool) -> [URL] {
        let files = (try? FileManager.default.contentsOfDirectory(at: directory, includingPropertiesForKeys: nil)) ?? []
        return files.compactMap { file in
            guard isRegularFile(file) else { return nil }
            guard file.pathExtension == "partial" else { return file }
            // By name, since the system lists a file in `/var` under `/private/var`, which is another URL.
            guard file.lastPathComponent != writing?.lastPathComponent,
                canRecover(file),
                let duration = try? OggOpusFileWriter.seal(url: file), duration > 0
            else { return nil }
            return try? finalize(file, durationMs: duration)
        }
    }
}
