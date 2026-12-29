#if os(iOS)
import Foundation
import NetworkExtension

final class NoteHotspot {
    private enum Association {
        case joining(UUID, String, (Result<Void, Error>) -> Void)
        case abandoned(owner: UUID, attempt: UUID, ssid: String)
        case joined(UUID, String, owned: Bool)
    }

    private static var association: Association?
    private static let manager = NEHotspotConfigurationManager.shared
    private let owner = UUID()

    func join(ssid: String, password: String) throws {
        guard !Thread.isMainThread else { throw NoteError.Busy }
        try waitForResult(
            on: .main, timeout: .seconds(31), onLateSuccess: { (_: Void) in self.releaseConfiguration() }
        ) { finish in
            guard Self.association == nil else { return finish(.failure(NoteError.Busy)) }
            let attempt = UUID()
            Self.association = .joining(attempt, ssid, finish)
            let configuration = password.isEmpty
                ? NEHotspotConfiguration(ssid: ssid)
                : NEHotspotConfiguration(ssid: ssid, passphrase: password, isWEP: false)
            configuration.joinOnce = true
            Self.manager.apply(configuration) { error in
                DispatchQueue.main.async {
                    let problem = error as NSError?
                    let code = problem?.domain == NEHotspotConfigurationErrorDomain
                        ? problem.flatMap { NEHotspotConfigurationError(rawValue: $0.code) }
                        : nil
                    let alreadyAssociated = code == .alreadyAssociated
                    switch Self.association {
                    case .joining(attempt, ssid, let complete):
                        if error == nil || alreadyAssociated {
                            Self.association = .joined(self.owner, ssid, owned: !alreadyAssociated)
                            complete(.success(()))
                        } else {
                            Self.association = nil
                            let issue: NoteError = switch code {
                            case .userDenied, .applicationIsNotInForeground, .systemDenied: .Permission
                            case .invalidSSID, .invalidWPAPassphrase, .invalidWEPPassphrase: .InvalidInput
                            case .pending: .Busy
                            default: .Network
                            }
                            complete(.failure(issue))
                        }
                    case .abandoned(self.owner, attempt, ssid):
                        Self.association = nil
                        if error == nil { Self.manager.removeConfiguration(forSSID: ssid) }
                    default:
                        break
                    }
                }
            }
            DispatchQueue.main.asyncAfter(deadline: .now() + .seconds(30)) {
                guard case .joining(attempt, ssid, let complete) = Self.association else { return }
                Self.association = .abandoned(owner: self.owner, attempt: attempt, ssid: ssid)
                complete(.failure(NoteError.NoReply))
            }
        }
    }

    func leave() throws {
        guard !Thread.isMainThread else { throw NoteError.Busy }
        try waitForResult(
            on: .main, timeout: .seconds(2), runAfterTimeout: true
        ) { (finish: @escaping (Result<Void, Error>) -> Void) in
            switch Self.association {
            case .joined(self.owner, _, _):
                self.releaseConfiguration()
                finish(.success(()))
            case .abandoned(self.owner, _, _):
                finish(.failure(NoteError.Network))
            default:
                finish(.success(()))
            }
        }
    }

    private func releaseConfiguration() {
        guard case .joined(owner, let ssid, let owned) = Self.association else { return }
        Self.association = nil
        if owned { Self.manager.removeConfiguration(forSSID: ssid) }
    }
}
#endif
