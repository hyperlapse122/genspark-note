import CoreBluetooth
import Foundation
import NoteKit

/// `NotePeripheralTransport` over a connected `CBPeripheral`. All delegate callbacks arrive on the
/// main queue because the central manager is created with it.
@MainActor
final class CoreBluetoothTransport: NSObject, NotePeripheralTransport {
    @MainActor private enum ID {
        static let primary = CBUUID(string: NoteProtocol.primaryService)
        static let command = CBUUID(string: NoteProtocol.commandCharacteristic)
        static let notify = CBUUID(string: NoteProtocol.notifyCharacteristic)
        static let info = CBUUID(string: NoteProtocol.deviceInfoCharacteristic)
        static let batteryService = CBUUID(string: NoteProtocol.batteryService)
        static let batteryLevel = CBUUID(string: NoteProtocol.batteryLevelCharacteristic)
    }

    let peripheral: CBPeripheral
    var onEvent: (@MainActor (PeripheralEvent) -> Void)?

    private var command: CBCharacteristic?
    private var notify: CBCharacteristic?
    private var info: CBCharacteristic?
    private var battery: CBCharacteristic?
    private var servicesLeft = 0
    private let cancelConnection: @MainActor () -> Void

    init(peripheral: CBPeripheral, cancelConnection: @escaping @MainActor () -> Void) {
        self.peripheral = peripheral
        self.cancelConnection = cancelConnection
        super.init()
        peripheral.delegate = self
    }

    /// iOS negotiates the ATT MTU itself; this is what it settled on.
    var maximumWriteLength: Int { peripheral.maximumWriteValueLength(for: .withoutResponse) }
    var canSendWriteWithoutResponse: Bool { peripheral.canSendWriteWithoutResponse }

    func discoverAndEnableNotify() {
        peripheral.discoverServices([ID.primary, ID.batteryService])
    }

    func writeWithoutResponse(_ data: Data) {
        guard let command else { return }
        peripheral.writeValue(data, for: command, type: .withoutResponse)
    }

    func readDeviceInfo() {
        if let info { peripheral.readValue(for: info) }
    }

    func readBattery() {
        if let battery { peripheral.readValue(for: battery) }
    }

    /// Does not unsubscribe first. iOS can keep the link up after the cancel, and a Note whose
    /// notifications went off and on again on one link answers nothing until that link closes.
    /// CoreBluetooth may drop writes still pending at the cancel.
    func disconnect() {
        cancelConnection()
    }
}

extension CoreBluetoothTransport: @preconcurrency CBPeripheralDelegate {
    func peripheral(_ peripheral: CBPeripheral, didDiscoverServices error: Error?) {
        if let error { return fail(String(localized: "서비스를 찾지 못했어요: \(error.localizedDescription)")) }
        let services = peripheral.services ?? []
        guard services.contains(where: { $0.uuid == ID.primary }) else {
            return fail(String(localized: "Genspark Note가 아닌 기기예요."))
        }
        servicesLeft = services.count
        for service in services { peripheral.discoverCharacteristics(nil, for: service) }
    }

    func peripheral(
        _ peripheral: CBPeripheral, didDiscoverCharacteristicsFor service: CBService, error: Error?
    ) {
        if let error { return fail(String(localized: "특성을 찾지 못했어요: \(error.localizedDescription)")) }
        for c in service.characteristics ?? [] {
            switch c.uuid {
            case ID.command: command = c
            case ID.notify: notify = c
            case ID.info: info = c
            case ID.batteryLevel:
                battery = c
                // Follow the level for the whole connection, not just the one read at the start.
                if c.properties.contains(.notify) { peripheral.setNotifyValue(true, for: c) }
            default: break
            }
        }
        servicesLeft -= 1
        guard servicesLeft == 0 else { return }
        guard let command, let notify else { return fail(String(localized: "필요한 특성이 없어요.")) }
        // The command characteristic takes write-without-response only. A default write is refused.
        guard command.properties.contains(.writeWithoutResponse) else {
            return fail(String(localized: "명령 특성이 응답 없는 쓰기를 지원하지 않아요."))
        }
        peripheral.setNotifyValue(true, for: notify)
    }

    func peripheral(
        _ peripheral: CBPeripheral, didUpdateNotificationStateFor characteristic: CBCharacteristic, error: Error?
    ) {
        if let error { return fail(String(localized: "알림을 켜지 못했어요: \(error.localizedDescription)")) }
        if characteristic.uuid == ID.notify, characteristic.isNotifying { onEvent?(.notifyEnabled) }
    }

    func peripheral(
        _ peripheral: CBPeripheral, didUpdateValueFor characteristic: CBCharacteristic, error: Error?
    ) {
        guard error == nil, let value = characteristic.value else { return }
        switch characteristic.uuid {
        case ID.notify: onEvent?(.notification(value))
        case ID.info: onEvent?(.deviceInfo(value))
        case ID.batteryLevel: if let level = value.first { onEvent?(.batteryLevel(Int(level))) }
        default: break
        }
    }

    func peripheralIsReady(toSendWriteWithoutResponse peripheral: CBPeripheral) {
        onEvent?(.readyToWrite)
    }

    private func fail(_ message: String) {
        onEvent?(.failed(message))
    }
}
