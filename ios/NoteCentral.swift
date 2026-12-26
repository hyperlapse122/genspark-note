import CoreBluetooth
import Foundation
import NoteKit
import Observation

/// A Note seen while scanning.
struct NoteCandidate: Identifiable, Equatable {
    let id: UUID
    var advertisement: NoteAdvertisement
    var rssi: Int
}

/// Connects only to the candidate selected during the current scan.
@MainActor
@Observable
final class NoteCentral: NSObject {
    private static let savedPeripheralKey = "note.peripheral"
    private static let savedAdvertisementKey = "note.manufacturerData"
    private static let savedNameKey = "note.name"

    private(set) var bluetooth: CBManagerState = .unknown
    private(set) var isScanning = false
    private(set) var candidates: [NoteCandidate] = []
    private(set) var session: NoteSession?
    private(set) var notice: String?

    typealias SessionFactory = @MainActor (NoteAdvertisement, any NotePeripheralTransport) -> NoteSession
    private let makeSession: SessionFactory
    private let defaults: UserDefaults

    private var manager: CBCentralManager?
    private var peripherals: [UUID: CBPeripheral] = [:]
    private var advertisementData: [UUID: Data] = [:]
    private var transport: CoreBluetoothTransport?
    private var wanted: UUID?
    private var userDisconnected = false
    private var scanRequested = false

    init(defaults: UserDefaults = .standard, makeSession: @escaping SessionFactory) {
        self.defaults = defaults
        self.makeSession = makeSession
        super.init()
        clearSavedDevice()
    }

    var hasSavedDevice: Bool { wanted != nil }

    /// Creates the central manager. Idempotent.
    func activate() {
        guard manager == nil else { return }
        manager = CBCentralManager(delegate: self, queue: .main)
    }

    func startScan() {
        activate()
        scanRequested = true
        scanIfPossible()
    }

    func stopScan() {
        scanRequested = false
        guard isScanning else { return }
        manager?.stopScan()
        isScanning = false
    }

    func connect(_ candidate: NoteCandidate) {
        guard let peripheral = peripherals[candidate.id], let manager else { return }
        stopScan()
        userDisconnected = false
        wanted = candidate.id
        notice = nil
        manager.connect(peripheral)
    }

    /// Disconnects and stops reconnecting until the user connects again.
    func disconnect() {
        userDisconnected = true
        if let session {
            session.disconnect()
            detach(reason: nil)
        } else if let id = wanted, let peripheral = peripherals[id] {
            manager?.cancelPeripheralConnection(peripheral)
        }
    }

    /// The app is exiting. Ends the link cleanly instead of leaving iOS to drop it with the process.
    func appWillTerminate() {
        stopScan()
        session?.appWillTerminate()
    }

    func forget() {
        disconnect()
        clearSavedDevice()
    }

    private func clearSavedDevice() {
        wanted = nil
        for key in [Self.savedPeripheralKey, Self.savedAdvertisementKey, Self.savedNameKey] {
            defaults.removeObject(forKey: key)
        }
    }

    // MARK: Internals

    private func scanIfPossible() {
        guard let manager, manager.state == .poweredOn, scanRequested, !isScanning else { return }
        candidates = []
        manager.scanForPeripherals(withServices: nil, options: [CBCentralManagerScanOptionAllowDuplicatesKey: true])
        isScanning = true
    }

    private func attach(_ peripheral: CBPeripheral) {
        guard session == nil else { return }
        let advertisement = savedAdvertisement(for: peripheral)
        guard let advertisement else {
            notice = String(localized: "기기 정보를 알 수 없어요. 기기를 다시 검색해 주세요.")
            manager?.cancelPeripheralConnection(peripheral)
            return
        }
        let transport = CoreBluetoothTransport(peripheral: peripheral) { [weak self] in
            self?.manager?.cancelPeripheralConnection(peripheral)
        }
        self.transport = transport
        let session = makeSession(advertisement, transport)
        session.onBound = { [weak self, id = peripheral.identifier] in
            guard let self, self.wanted == id,
                var data = self.advertisementData[id]
            else { return }
            AdParser.markBound(&data)
            self.advertisementData[id] = data
        }
        self.session = session
        session.begin()
    }

    private func savedAdvertisement(for peripheral: CBPeripheral) -> NoteAdvertisement? {
        let data = advertisementData[peripheral.identifier]
        let name = peripheral.name ?? candidates.first(where: { $0.id == peripheral.identifier })?.advertisement.name
        return data.flatMap { AdParser.parse(manufacturerData: $0, localName: name) }
    }

    private func detach(reason: String?) {
        transport?.onEvent?(.disconnected(reason))
        if let session, !userDisconnected {
            switch session.auth {
            case .droppedBeforeApproval:
                notice = String(localized: "승인되기 전에 기기가 연결을 끊었어요. 기기 앱에서 승인 상태를 확인해 주세요.")
            case .bindingRejected:
                clearSavedDevice()
                notice = session.auth.bindingError
            default:
                notice = nil
            }
        }
        transport = nil
        session = nil
    }
}

extension NoteCentral: @preconcurrency CBCentralManagerDelegate {
    func centralManagerDidUpdateState(_ central: CBCentralManager) {
        bluetooth = central.state
        switch central.state {
        case .poweredOn:
            scanIfPossible()
        default:
            wanted = nil
            isScanning = false
            if session != nil { detach(reason: String(localized: "블루투스가 꺼졌어요.")) }
        }
    }

    func centralManager(
        _ central: CBCentralManager, didDiscover peripheral: CBPeripheral,
        advertisementData data: [String: Any], rssi RSSI: NSNumber
    ) {
        guard let manufacturer = data[CBAdvertisementDataManufacturerDataKey] as? Data else { return }
        let name = data[CBAdvertisementDataLocalNameKey] as? String ?? peripheral.name
        guard let ad = AdParser.parse(manufacturerData: manufacturer, localName: name), ad.isSecondBrainNote
        else { return }
        peripherals[peripheral.identifier] = peripheral
        advertisementData[peripheral.identifier] = manufacturer
        let candidate = NoteCandidate(id: peripheral.identifier, advertisement: ad, rssi: RSSI.intValue)
        if let i = candidates.firstIndex(where: { $0.id == candidate.id }) {
            if candidates[i].advertisement != ad || abs(candidates[i].rssi - candidate.rssi) >= 3 { candidates[i] = candidate }
        } else {
            candidates.append(candidate)
        }
        candidates.sort { $0.rssi > $1.rssi }
    }

    func centralManager(_ central: CBCentralManager, didConnect peripheral: CBPeripheral) {
        guard peripheral.identifier == wanted, !userDisconnected else { central.cancelPeripheralConnection(peripheral); return }
        attach(peripheral)
    }

    func centralManager(
        _ central: CBCentralManager, didFailToConnect peripheral: CBPeripheral, error: Error?
    ) {
        guard wanted == peripheral.identifier else { return }
        notice = String(localized: "기기에 연결하지 못했어요. 다시 시도해 주세요.")
        wanted = nil
    }

    func centralManager(
        _ central: CBCentralManager, didDisconnectPeripheral peripheral: CBPeripheral, error: Error?
    ) {
        guard wanted == nil || wanted == peripheral.identifier else { return }
        detach(reason: error?.localizedDescription)
        wanted = nil
    }
}
