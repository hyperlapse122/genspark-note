import ExpoModulesCore
import Foundation
import Network
import NetworkExtension
import UIKit

@MainActor
final class NoteWifi {
    private struct Transfer {
        let id: String
        let ssid: String
        var ownsConfiguration = true
        var join: Promise?
        var open: Promise?
        var socket: NWConnection?
    }

    private static let temporarySSID = "expoNote.temporaryWifiSSID"
    private let manager = NEHotspotConfigurationManager.shared
    private let emit: (String, [String: Any]) -> Void
    private var active: Transfer?
    private var pendingSSID: String?

    init(emit: @escaping (String, [String: Any]) -> Void) {
        self.emit = emit
        if let stale = UserDefaults.standard.string(forKey: Self.temporarySSID) {
            manager.removeConfiguration(forSSID: stale)
            UserDefaults.standard.removeObject(forKey: Self.temporarySSID)
        }
    }

    func join(_ id: String, ssid: String, password: String, promise: Promise) {
        guard active == nil, pendingSSID == nil, UIApplication.shared.applicationState == .active else {
            promise.reject("NOTE_WIFI", "The Note's Wi-Fi is unavailable.")
            return
        }
        active = Transfer(id: id, ssid: ssid, join: promise)
        pendingSSID = ssid
        UserDefaults.standard.set(ssid, forKey: Self.temporarySSID)
        let configuration = NEHotspotConfiguration(ssid: ssid, passphrase: password, isWEP: false)
        configuration.joinOnce = true
        manager.apply(configuration) { error in
            DispatchQueue.main.async {
                self.pendingSSID = nil
                let problem = error as NSError?
                let alreadyAssociated = problem?.domain == NEHotspotConfigurationErrorDomain &&
                    problem?.code == NEHotspotConfigurationError.alreadyAssociated.rawValue
                guard self.active?.id == id else {
                    if !alreadyAssociated { self.manager.removeConfiguration(forSSID: ssid) }
                    UserDefaults.standard.removeObject(forKey: Self.temporarySSID)
                    return
                }
                if alreadyAssociated {
                    self.active?.ownsConfiguration = false
                    UserDefaults.standard.removeObject(forKey: Self.temporarySSID)
                }
                guard error == nil || alreadyAssociated else {
                    self.close(id)
                    return
                }
                self.active?.join = nil
                promise.resolve()
            }
        }
    }

    func open(_ id: String, host: String, port: UInt16, promise: Promise) {
        guard active?.id == id, active?.socket == nil, let port = NWEndpoint.Port(rawValue: port),
            UIApplication.shared.applicationState != .background
        else {
            promise.reject("NOTE_WIFI", "The Note's Wi-Fi is unavailable.")
            return
        }
        let parameters = NWParameters.tcp
        parameters.requiredInterfaceType = .wifi
        let socket = NWConnection(host: NWEndpoint.Host(host), port: port, using: parameters)
        active?.socket = socket
        active?.open = promise
        socket.stateUpdateHandler = { [weak self, weak socket] state in
            MainActor.assumeIsolated {
                guard let self, let socket, self.active?.socket === socket else { return }
                switch state {
                case .ready:
                    self.active?.open?.resolve()
                    self.active?.open = nil
                    self.receive(socket, id: id)
                case .failed, .cancelled:
                    if let open = self.active?.open {
                        self.active?.open = nil
                        self.active?.socket = nil
                        socket.cancel()
                        open.reject("NOTE_WIFI", "Could not connect to the Note over Wi-Fi.")
                    } else {
                        self.close(id)
                    }
                default:
                    break
                }
            }
        }
        socket.start(queue: .main)
    }

    private func receive(_ socket: NWConnection, id: String) {
        socket.receive(minimumIncompleteLength: 1, maximumLength: 16_384) { [weak self, weak socket] data, _, done, error in
            MainActor.assumeIsolated {
                guard let self, let socket, self.active?.socket === socket else { return }
                if let data, !data.isEmpty {
                    self.emit("onWifiData", ["id": id, "bytes": Array(data)])
                }
                if done || error != nil { self.close(id) }
                else { self.receive(socket, id: id) }
            }
        }
    }

    func write(_ id: String, bytes: [UInt8], promise: Promise) {
        guard active?.id == id, let socket = active?.socket else {
            promise.reject("NOTE_WIFI", "The Note connection is closed.")
            return
        }
        socket.send(content: Data(bytes), completion: .contentProcessed { error in
            if error == nil { promise.resolve() }
            else { promise.reject("NOTE_WIFI", "Could not write to the Note.") }
        })
    }

    func background() {
        guard let transfer = active else { return }
        guard let socket = transfer.socket, transfer.open == nil else {
            close(transfer.id)
            return
        }
        socket.send(content: Data("*APP#filecmd#0#".utf8), completion: .idempotent)
        socket.send(content: Data("*APP#wifi#0#".utf8), completion: .idempotent)
        DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(200)) {
            self.close(transfer.id)
        }
    }

    func close(_ id: String? = nil) {
        guard let transfer = active, id == nil || transfer.id == id else { return }
        active = nil
        transfer.join?.reject("NOTE_WIFI", "Could not join the Note's Wi-Fi.")
        transfer.open?.reject("NOTE_WIFI", "Could not connect to the Note over Wi-Fi.")
        transfer.socket?.cancel()
        if transfer.ownsConfiguration {
            manager.removeConfiguration(forSSID: transfer.ssid)
            if pendingSSID == nil { UserDefaults.standard.removeObject(forKey: Self.temporarySSID) }
        }
        emit("onWifiData", ["id": transfer.id])
    }
}
