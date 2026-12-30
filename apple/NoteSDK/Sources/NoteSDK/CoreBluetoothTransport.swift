import CoreBluetooth
import Foundation

/// CoreBluetooth transport for a physical Note. Call blocking methods from a worker queue.
/// Each session needs its own transport. The system Bluetooth UUID is the connection handle.
public final class CoreBluetoothTransport: NSObject, Transport, @unchecked Sendable {
    private enum GATT {
        static let service = CBUUID(string: "06068d0c-6b97-11ef-b864-0240ac120002")
        static let command = CBUUID(string: "06068d1c-6b97-11ef-b864-0241ac120002")
        static let notify = CBUUID(string: "06068d2c-6b97-11ef-b864-0242ac120002")
        static let information = CBUUID(string: "06068d3c-6b97-11ef-b864-0243ac120002")
        static let batteryService = CBUUID(string: "180F")
        static let batteryLevel = CBUUID(string: "2A19")
    }

    private struct Scan {
        let id: UUID
        let duration: DispatchTimeInterval
        let finish: (Result<[ScanResult], Error>) -> Void
        var started = false
        var devices: [UUID: ScanResult] = [:]
    }

    private struct Link {
        let id: UUID
        let peripheral: CBPeripheral
        var connected: ((Result<UInt32, Error>) -> Void)?
        var command: CBCharacteristic?
        var battery: UInt8?
        var information: String?
        var pendingWrite: (
            id: UUID, data: Data, deadline: DispatchTime, finish: (Result<Void, Error>) -> Void
        )?
        var retiring = false
    }

    private let radio = DispatchQueue(label: "dev.h82.note.bluetooth")
    private let inbox = BluetoothInbox()
    private var central: CBCentralManager?
    private var known: [UUID: CBPeripheral] = [:]
    private var scanRequest: Scan?
    private var link: Link?
    private var closing: ((Result<Void, Error>) -> Void)?
    #if os(iOS)
    private let hotspot = NoteHotspot()
    #endif

    public override init() { super.init() }

    public func scan(timeoutMs: UInt32) throws -> [ScanResult] {
        try waitForResult(on: radio, timeout: .milliseconds(Int(timeoutMs) + 6_000)) { finish in
            guard self.scanRequest == nil else { return finish(.failure(NoteError.Busy)) }
            let id = UUID()
            self.scanRequest = Scan(id: id, duration: .milliseconds(Int(timeoutMs)), finish: finish)
            self.activate()
            self.startScanIfReady()
            self.radio.asyncAfter(deadline: .now() + .seconds(5)) {
                guard self.scanRequest?.id == id, self.scanRequest?.started == false else { return }
                self.endScan(error: NoteError.NoReply)
            }
        }
    }

    public func connect(handle: String) throws -> UInt32 {
        guard let identifier = UUID(uuidString: handle) else { throw NoteError.InvalidInput }
        return try waitForResult(
            on: radio, timeout: .seconds(13), onLateSuccess: { _ in self.closeLink(.NoReply) }
        ) { finish in
            guard self.link == nil, self.scanRequest == nil else { return finish(.failure(NoteError.Busy)) }
            self.activate()
            guard let central = self.central, central.state == .poweredOn else {
                return finish(.failure(self.radioError))
            }
            guard let peripheral = self.known[identifier] ??
                central.retrievePeripherals(withIdentifiers: [identifier]).first else {
                return finish(.failure(NoteError.Disconnected))
            }
            let attempt = UUID()
            self.link = Link(id: attempt, peripheral: peripheral, connected: finish)
            central.connect(peripheral)
            self.radio.asyncAfter(deadline: .now() + .seconds(12)) {
                guard self.link?.id == attempt, self.link?.connected != nil else { return }
                self.closeLink(NoteError.NoReply)
            }
        }
    }

    public func write(data: Data) throws {
        try waitForResult(on: radio, timeout: .seconds(5)) { (finish: @escaping (Result<Void, Error>) -> Void) in
            guard let link = self.link, !link.retiring, link.connected == nil, let command = link.command
            else { return finish(.failure(NoteError.Disconnected)) }
            guard link.pendingWrite == nil else { return finish(.failure(NoteError.Busy)) }
            guard data.count <= link.peripheral.maximumWriteValueLength(for: .withoutResponse) else {
                return finish(.failure(NoteError.InvalidInput))
            }
            if link.peripheral.canSendWriteWithoutResponse {
                link.peripheral.writeValue(data, for: command, type: .withoutResponse)
                return finish(.success(()))
            }
            let attempt = UUID()
            let deadline = DispatchTime.now() + .seconds(4)
            self.link?.pendingWrite = (attempt, data, deadline, finish)
            self.radio.asyncAfter(deadline: deadline) {
                guard self.link?.pendingWrite?.id == attempt else { return }
                self.link?.pendingWrite = nil
                finish(.failure(NoteError.NoReply))
            }
        }
    }

    public func receive(timeoutMs: UInt32) throws -> Data? { try inbox.receive(timeoutMs: timeoutMs) }
    public func battery() -> UInt8? {
        try? waitForResult(on: radio, timeout: .seconds(1)) { $0(.success(self.link?.battery)) }
    }

    public func info() -> String? {
        try? waitForResult(on: radio, timeout: .seconds(1)) { $0(.success(self.link?.information)) }
    }

    public func disconnect() {
        _ = try? waitForResult(on: radio, timeout: .seconds(4), runAfterTimeout: true) {
            (finish: @escaping (Result<Void, Error>) -> Void) in
            self.closeLink(.Disconnected)
            guard self.link != nil, self.closing == nil else { return finish(.success(())) }
            self.closing = finish
        }
    }

    public func joinWifi(ssid: String, password: String) throws {
        #if os(iOS)
        try hotspot.join(ssid: ssid, password: password)
        #else
        throw NoteError.Incompatible
        #endif
    }

    /// Ends a Wi-Fi join that is still waiting for the recorder's network or for the user.
    public func cancelPendingWifiJoin() {
        #if os(iOS)
        hotspot.cancelPendingJoin()
        #endif
    }

    public func leaveWifi() throws {
        #if os(iOS)
        try hotspot.leave()
        #endif
    }

    private var radioError: NoteError {
        switch central?.state {
        case .unauthorized, .poweredOff: return .Permission
        case .unsupported: return .Incompatible
        default: return .Disconnected
        }
    }

    private func activate() {
        if central == nil {
            central = CBCentralManager(delegate: self, queue: radio)
        }
    }

    private func startScanIfReady() {
        guard let request = scanRequest, !request.started, let central else { return }
        switch central.state {
        case .unknown, .resetting:
            return
        case .poweredOn:
            scanRequest?.started = true
            known.removeAll(keepingCapacity: true)
            central.scanForPeripherals(
                withServices: nil,
                options: [CBCentralManagerScanOptionAllowDuplicatesKey: true]
            )
            radio.asyncAfter(deadline: .now() + request.duration) {
                guard self.scanRequest?.id == request.id else { return }
                self.endScan(error: nil)
            }
        default:
            endScan(error: radioError)
        }
    }

    private func endScan(error: Error?) {
        guard let request = scanRequest else { return }
        scanRequest = nil
        if request.started { central?.stopScan() }
        if let error { request.finish(.failure(error)) }
        else { request.finish(.success(request.devices.values.sorted { $0.rssi > $1.rssi })) }
    }

    private func closeLink(_ error: NoteError) {
        guard let link, !link.retiring else { return }
        self.link?.retiring = true
        self.link?.connected = nil
        self.link?.pendingWrite = nil
        self.link?.battery = nil
        self.link?.information = nil
        inbox.close(error)
        link.connected?(.failure(error))
        link.pendingWrite?.finish(.failure(error))
        let state = link.peripheral.state
        if central?.state == .poweredOn && state != .disconnected {
            central?.cancelPeripheralConnection(link.peripheral)
            let attempt = link.id
            radio.asyncAfter(deadline: .now() + .seconds(3)) { [weak self] in
                guard let self, self.link?.id == attempt, self.link?.retiring == true else { return }
                self.endScan(error: NoteError.Disconnected)
                self.link?.peripheral.delegate = nil
                self.central?.delegate = nil
                self.central = nil
                self.known.removeAll()
                self.finishDisconnect()
            }
        } else {
            finishDisconnect()
        }
    }

    private func finishDisconnect() {
        self.link = nil
        let completion = closing
        closing = nil
        completion?(.success(()))
    }

    private func accepts(_ peripheral: CBPeripheral) -> Bool {
        link?.peripheral === peripheral && link?.retiring == false
    }
}

extension CoreBluetoothTransport: CBCentralManagerDelegate {
    public func centralManagerDidUpdateState(_ central: CBCentralManager) {
        guard self.central === central else { return }
        if central.state != .poweredOn {
            known.removeAll()
            if scanRequest?.started == true { endScan(error: radioError) }
            if link?.retiring == true { finishDisconnect() }
            else { closeLink(radioError) }
        }
        startScanIfReady()
    }

    public func centralManager(
        _ central: CBCentralManager,
        didDiscover peripheral: CBPeripheral,
        advertisementData: [String: Any],
        rssi: NSNumber
    ) {
        guard self.central === central, scanRequest?.started == true,
              let manufacturer = advertisementData[CBAdvertisementDataManufacturerDataKey] as? Data
        else { return }
        let name = advertisementData[CBAdvertisementDataLocalNameKey] as? String ?? peripheral.name ?? ""
        let result = ScanResult(
            handle: peripheral.identifier.uuidString, name: name, manufacturer: manufacturer, rssi: rssi.int32Value
        )
        known[peripheral.identifier] = peripheral
        scanRequest?.devices[peripheral.identifier] = result
    }

    public func centralManager(_ central: CBCentralManager, didConnect peripheral: CBPeripheral) {
        guard self.central === central else { return }
        guard accepts(peripheral) else {
            central.cancelPeripheralConnection(peripheral)
            return
        }
        peripheral.delegate = self
        peripheral.discoverServices([GATT.service, GATT.batteryService])
    }

    public func centralManager(
        _ central: CBCentralManager, didFailToConnect peripheral: CBPeripheral, error: Error?
    ) {
        centralManager(central, didDisconnectPeripheral: peripheral, error: error)
    }

    public func centralManager(
        _ central: CBCentralManager, didDisconnectPeripheral peripheral: CBPeripheral, error: Error?
    ) {
        guard self.central === central, link?.peripheral === peripheral else { return }
        closeLink(.Disconnected)
        finishDisconnect()
    }
}

extension CoreBluetoothTransport: CBPeripheralDelegate {
    public func peripheral(_ peripheral: CBPeripheral, didDiscoverServices error: Error?) {
        guard accepts(peripheral) else { return }
        guard error == nil else { return closeLink(.Io) }
        guard let service = peripheral.services?.first(where: { $0.uuid == GATT.service }) else {
            return closeLink(.Incompatible)
        }
        peripheral.discoverCharacteristics([GATT.command, GATT.notify, GATT.information], for: service)
        if let battery = peripheral.services?.first(where: { $0.uuid == GATT.batteryService }) {
            peripheral.discoverCharacteristics([GATT.batteryLevel], for: battery)
        }
    }

    public func peripheral(_ peripheral: CBPeripheral, didDiscoverCharacteristicsFor service: CBService, error: Error?) {
        guard accepts(peripheral) else { return }
        let characteristics = service.characteristics ?? []
        if service.uuid == GATT.batteryService {
            if error == nil, let battery = characteristics.first(where: { $0.uuid == GATT.batteryLevel }) {
                if battery.properties.contains(.read) { peripheral.readValue(for: battery) }
                if battery.properties.contains(.notify) { peripheral.setNotifyValue(true, for: battery) }
            }
            return
        }
        guard error == nil else { return closeLink(.Io) }
        guard let command = characteristics.first(where: { $0.uuid == GATT.command }),
              command.properties.contains(.writeWithoutResponse),
              let notify = characteristics.first(where: { $0.uuid == GATT.notify }),
              notify.properties.contains(.notify) || notify.properties.contains(.indicate)
        else { return closeLink(.Incompatible) }
        link?.command = command
        if let information = characteristics.first(where: { $0.uuid == GATT.information }),
           information.properties.contains(.read) {
            peripheral.readValue(for: information)
        }
        inbox.open()
        peripheral.setNotifyValue(true, for: notify)
    }

    public func peripheral(
        _ peripheral: CBPeripheral, didUpdateNotificationStateFor characteristic: CBCharacteristic, error: Error?
    ) {
        guard accepts(peripheral), characteristic.uuid == GATT.notify else { return }
        guard error == nil, characteristic.isNotifying else { return closeLink(.Io) }
        let finish = link?.connected
        link?.connected = nil
        finish?(.success(UInt32(peripheral.maximumWriteValueLength(for: .withoutResponse))))
    }

    public func peripheral(
        _ peripheral: CBPeripheral, didUpdateValueFor characteristic: CBCharacteristic, error: Error?
    ) {
        guard accepts(peripheral) else { return }
        if characteristic.uuid == GATT.notify {
            guard error == nil, let data = characteristic.value, inbox.append(data) else { return closeLink(.Io) }
        } else if error == nil, let data = characteristic.value {
            switch characteristic.uuid {
            case GATT.batteryLevel: link?.battery = data.first
            case GATT.information: link?.information = String(data: data, encoding: .utf8)
            default: break
            }
        }
    }

    public func peripheralIsReady(toSendWriteWithoutResponse peripheral: CBPeripheral) {
        guard accepts(peripheral), peripheral.canSendWriteWithoutResponse,
              let command = link?.command, let write = link?.pendingWrite else { return }
        link?.pendingWrite = nil
        guard DispatchTime.now() < write.deadline else { return write.finish(.failure(NoteError.NoReply)) }
        peripheral.writeValue(write.data, for: command, type: .withoutResponse)
        write.finish(.success(()))
    }
}

private final class BluetoothInbox: @unchecked Sendable {
    private let condition = NSCondition()
    private var chunks: [Data] = []
    private var nextChunk = 0
    private var size = 0
    private var failure: NoteError? = .Disconnected

    func open() {
        condition.lock()
        defer { condition.unlock() }
        failure = nil
    }

    func close(_ error: NoteError) {
        condition.lock()
        defer { condition.unlock() }
        failure = error
        chunks.removeAll(keepingCapacity: true)
        nextChunk = 0
        size = 0
        condition.broadcast()
    }

    func append(_ data: Data) -> Bool {
        condition.lock()
        defer { condition.unlock() }
        guard failure == nil, size + data.count <= 8 * 1024 * 1024 else { return false }
        guard !data.isEmpty else { return true }
        chunks.append(data)
        size += data.count
        condition.signal()
        return true
    }

    func receive(timeoutMs: UInt32) throws -> Data? {
        condition.lock()
        defer { condition.unlock() }
        let deadline = Date(timeIntervalSinceNow: Double(timeoutMs) / 1000)
        while nextChunk == chunks.count && failure == nil {
            if !condition.wait(until: deadline) { break }
        }
        if let failure { throw failure }
        guard nextChunk < chunks.count else { return nil }
        let data = chunks[nextChunk]
        chunks[nextChunk] = Data()
        nextChunk += 1
        size -= data.count
        if nextChunk == chunks.count {
            chunks.removeAll(keepingCapacity: true)
            nextChunk = 0
        } else if nextChunk >= 256 && nextChunk >= chunks.count / 2 {
            chunks.removeFirst(nextChunk)
            nextChunk = 0
        }
        return data
    }
}

private final class BlockingReply<Value>: @unchecked Sendable {
    private let semaphore = DispatchSemaphore(value: 0)
    private let lock = NSLock()
    private var result: Result<Value, Error>?
    private var retired = false

    var isWaiting: Bool {
        lock.lock()
        defer { lock.unlock() }
        return !retired
    }

    func complete(_ value: Result<Value, Error>) -> Bool {
        lock.lock()
        defer { lock.unlock() }
        guard !retired, result == nil else { return false }
        result = value
        semaphore.signal()
        return true
    }

    func value(until deadline: DispatchTime) throws -> Value {
        _ = semaphore.wait(timeout: deadline)
        lock.lock()
        defer { lock.unlock() }
        retired = true
        guard let result else { throw NoteError.NoReply }
        return try result.get()
    }
}

func waitForResult<Value>(
    on queue: DispatchQueue,
    timeout: DispatchTimeInterval,
    runAfterTimeout: Bool = false,
    onLateSuccess: ((Value) -> Void)? = nil,
    _ start: @escaping (@escaping (Result<Value, Error>) -> Void) -> Void
) throws -> Value {
    dispatchPrecondition(condition: .notOnQueue(queue))
    let reply = BlockingReply<Value>()
    let deadline = DispatchTime.now() + timeout
    queue.async {
        guard runAfterTimeout || reply.isWaiting else { return }
        start { value in
            if !reply.complete(value), case .success(let result) = value { onLateSuccess?(result) }
        }
    }
    return try reply.value(until: deadline)
}
