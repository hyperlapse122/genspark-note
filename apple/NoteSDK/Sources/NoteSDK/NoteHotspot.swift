#if os(iOS)
import Darwin
import Foundation
import NetworkExtension

final class NoteHotspot {
    /// iOS looks for the network once when the configuration is applied, so the recorder's
    /// network must be on before that.
    private static let networkStart: TimeInterval = 3
    private static let addressLimit: TimeInterval = 8
    /// Includes the time that the user takes to answer the prompt of iOS.
    private static let joinLimit = 60

    /// Used on the main queue only.
    private final class Attempt {
        let ssid: String
        let configuration: NEHotspotConfiguration
        let previousAddress = NoteHotspot.wifiAddress()
        var finish: ((Result<Void, Error>) -> Void)?
        var applying = false
        var owned = false

        init(
            ssid: String, configuration: NEHotspotConfiguration,
            finish: @escaping (Result<Void, Error>) -> Void
        ) {
            self.ssid = ssid
            self.configuration = configuration
            self.finish = finish
        }
    }

    private static var holder: NoteHotspot?
    private static let manager = NEHotspotConfigurationManager.shared
    private var active: Attempt?

    func join(ssid: String, password: String) throws {
        guard !Thread.isMainThread else { throw NoteError.Busy }
        try waitForResult(
            on: .main, timeout: .seconds(Self.joinLimit + 1),
            onLateSuccess: { (_: Void) in if let attempt = self.active { self.release(attempt) } }
        ) { finish in
            guard Self.holder == nil else { return finish(.failure(NoteError.Busy)) }
            let configuration = password.isEmpty
                ? NEHotspotConfiguration(ssid: ssid)
                : NEHotspotConfiguration(ssid: ssid, passphrase: password, isWEP: false)
            configuration.joinOnce = true
            let attempt = Attempt(ssid: ssid, configuration: configuration, finish: finish)
            Self.holder = self
            self.active = attempt
            self.after(Self.networkStart, attempt) { self.apply(attempt) }
            self.after(TimeInterval(Self.joinLimit), attempt) { self.fail(attempt, .NoReply) }
        }
    }

    func cancelPendingJoin() {
        DispatchQueue.main.async {
            if let attempt = self.active, attempt.finish != nil { self.fail(attempt, .Cancelled) }
        }
    }

    func leave() throws {
        guard !Thread.isMainThread else { throw NoteError.Busy }
        try waitForResult(
            on: .main, timeout: .seconds(2), runAfterTimeout: true
        ) { (finish: @escaping (Result<Void, Error>) -> Void) in
            guard let attempt = self.active else { return finish(.success(())) }
            // iOS has not answered the last request yet. Its answer releases the configuration.
            if attempt.applying { return finish(.failure(NoteError.Network)) }
            self.release(attempt)
            finish(.success(()))
        }
    }

    private func apply(_ attempt: Attempt) {
        attempt.applying = true
        Self.manager.apply(attempt.configuration) { error in
            DispatchQueue.main.async {
                attempt.applying = false
                let problem = error as NSError?
                let code = problem?.domain == NEHotspotConfigurationErrorDomain
                    ? problem.flatMap { NEHotspotConfigurationError(rawValue: $0.code) }
                    : nil
                if error == nil { attempt.owned = true }
                guard attempt.finish != nil else { return self.release(attempt) }
                if code == .alreadyAssociated {
                    self.succeed(attempt)
                } else if error == nil {
                    self.waitForAddress(attempt, until: Date() + Self.addressLimit)
                } else {
                    let issue: NoteError = switch code {
                    case .userDenied, .applicationIsNotInForeground, .systemDenied: .Permission
                    case .invalidSSID, .invalidWPAPassphrase, .invalidWEPPassphrase: .InvalidInput
                    case .pending: .Busy
                    default: .Network
                    }
                    self.fail(attempt, issue)
                }
            }
        }
    }

    /// iOS reports success when it has saved the configuration, even if it did not join.
    private func waitForAddress(_ attempt: Attempt, until deadline: Date) {
        if let address = Self.wifiAddress(), address != attempt.previousAddress {
            succeed(attempt)
        } else if Date() < deadline {
            after(0.25, attempt) { self.waitForAddress(attempt, until: deadline) }
        } else {
            // If iOS did join and gave out the same address as before, it answers alreadyAssociated.
            apply(attempt)
        }
    }

    private func after(_ delay: TimeInterval, _ attempt: Attempt, _ work: @escaping () -> Void) {
        DispatchQueue.main.asyncAfter(deadline: .now() + delay) {
            if attempt.finish != nil { work() }
        }
    }

    private func succeed(_ attempt: Attempt) {
        let finish = attempt.finish
        attempt.finish = nil
        finish?(.success(()))
    }

    private func fail(_ attempt: Attempt, _ error: NoteError) {
        let finish = attempt.finish
        attempt.finish = nil
        if !attempt.applying { release(attempt) }
        finish?(.failure(error))
    }

    private func release(_ attempt: Attempt) {
        guard active === attempt else { return }
        active = nil
        Self.holder = nil
        if attempt.owned { Self.manager.removeConfiguration(forSSID: attempt.ssid) }
    }

    /// The IPv4 address of the Wi-Fi interface, without link-local addresses.
    private static func wifiAddress() -> in_addr_t? {
        var list: UnsafeMutablePointer<ifaddrs>?
        guard getifaddrs(&list) == 0 else { return nil }
        defer { freeifaddrs(list) }
        var next = list
        while let interface = next?.pointee {
            next = interface.ifa_next
            guard let address = interface.ifa_addr,
                String(cString: interface.ifa_name) == "en0",
                address.pointee.sa_family == sa_family_t(AF_INET)
            else { continue }
            let value = address.withMemoryRebound(to: sockaddr_in.self, capacity: 1) {
                $0.pointee.sin_addr.s_addr
            }
            if UInt32(bigEndian: value) >> 16 != 0xA9FE { return value }
        }
        return nil
    }
}
#endif
