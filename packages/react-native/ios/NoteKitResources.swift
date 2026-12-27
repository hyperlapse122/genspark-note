import Foundation

private final class NoteKitBundleToken {}

extension Bundle {
    static let module: Bundle = {
        let framework = Bundle(for: NoteKitBundleToken.self)
        for location in [framework, Bundle.main] {
            if let url = location.url(forResource: "NoteKit", withExtension: "bundle"),
                let resources = Bundle(url: url)
            {
                return resources
            }
        }
        return framework
    }()
}
