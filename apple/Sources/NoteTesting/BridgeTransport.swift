import Foundation
import NoteSDK

/// A test-only Note transport backed by a host's authenticated loopback bridge.
public final class BridgeTransport: Transport, Sendable {
    private let bridge: Bridge

    public init(url: String, token: String) throws {
        bridge = try Bridge(url: url, token: token)
    }

    public func scan(timeoutMs: UInt32) throws -> [ScanResult] {
        try call(failure: .Network) {
            try bridge.scan(timeoutMs: timeoutMs).map {
                ScanResult(handle: $0.handle, name: $0.name, manufacturer: $0.manufacturer, rssi: $0.rssi)
            }
        }
    }

    public func connect(handle: String) throws -> UInt32 { try call { try bridge.connect(handle: handle) } }
    public func write(data: Data) throws { try call { try bridge.write(data: data) } }
    public func receive(timeoutMs: UInt32) throws -> Data? { try call { try bridge.receive(timeoutMs: timeoutMs) } }
    public func battery() -> UInt8? { bridge.battery() }
    public func info() -> String? { bridge.info() }
    public func disconnect() { bridge.disconnect() }
    public func joinWifi(ssid: String, password: String) throws {
        try call { try bridge.joinWifi(ssid: ssid, password: password) }
    }
    public func leaveWifi() throws { try call { try bridge.leaveWifi() } }

    public func control(json: String) -> String { bridge.control(json: json) }
    public func status() -> String { bridge.status() }
    public func events(since: UInt64) -> String { bridge.events(since: since) }

    private func call<T>(
        failure: NoteError = .Disconnected, _ work: () throws -> T
    ) throws -> T {
        do { return try work() }
        catch is BridgeError { throw failure }
    }

}

public enum NoteTestKeys {
    public static let appKey = "0123456789abcdef"
    public static let authKeyHex = "000102030405060708090a0b0c0d0e0f"
}
