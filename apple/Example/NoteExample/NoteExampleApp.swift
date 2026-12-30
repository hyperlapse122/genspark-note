import NoteSDK
import SwiftUI
import UniformTypeIdentifiers

@main
struct NoteExampleApp: App {
    @State private var model = NoteModel()

    var body: some Scene {
        WindowGroup { NoteScreen(model: model) }
    }
}

private struct NoteScreen: View {
    @Bindable var model: NoteModel
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.openURL) private var openURL
    @State private var deviceToBind: Device?
    @State private var setupOpen = false
    @State private var didRestore = false

    var body: some View {
        NavigationStack {
            Form {
                status
                if let notice = model.notice {
                    Section {
                        Label {
                            Text(notice)
                                .fixedSize(horizontal: false, vertical: true)
                        } icon: {
                            Image(systemName: "info.circle")
                        }
                        .accessibilityIdentifier("status-message")
                    }
                }
                if model.activeSource == nil {
                    Section {
                        Button("Try Simulated Note", systemImage: "waveform.path") { model.useMock() }
                            .disabled(model.work != nil)
                        Button("Set Up Connection", systemImage: "link") { setupOpen = true }
                            .disabled(model.work != nil)
                    }
                } else {
                    devices
                    if model.connected || model.phase == "interrupted" {
                        recording
                        deviceFiles
                    }
                    if !model.recordings.isEmpty { savedFiles }
                    if model.activeSource != .device && model.connected { simulatedControls }
                }
            }
            .navigationTitle("SecondBrain Note")
            .toolbar {
                if model.activeSource != nil {
                    ToolbarItem(placement: .topBarTrailing) {
                        Button("Connection", systemImage: "gearshape") { setupOpen = true }
                            .labelStyle(.iconOnly)
                            .disabled(model.work != nil)
                    }
                }
            }
            .sheet(isPresented: $setupOpen) { ConnectionSheet(model: model) }
            .confirmationDialog(
                "Bind this Note?",
                isPresented: Binding(
                    get: { deviceToBind != nil },
                    set: { showing in if !showing { deviceToBind = nil } }
                ),
                titleVisibility: .visible,
                presenting: deviceToBind
            ) { device in
                Button("Bind and Connect") { model.connect(device, bind: true) }
            } message: { _ in
                Text("Binding registers the Note to the owner credentials you entered.")
            }
            .task {
                guard !didRestore else { return }
                didRestore = true
                model.restorePhysicalOwner()
            }
            .task(id: PollingContext(id: model.sessionID, visible: scenePhase == .active)) {
                if scenePhase == .active { await model.pollWhileVisible() }
            }
            .onChange(of: scenePhase) { _, phase in
                if phase == .background { model.sceneChanged(active: false) }
                if phase == .active { model.sceneChanged(active: true) }
            }
            .onChange(of: model.phase) { old, new in
                guard old != new, model.notice == nil else { return }
                AccessibilityNotification.Announcement(String(localized: phaseLabel(new))).post()
            }
            .onChange(of: model.notice.map { String(localized: $0) }) { _, message in
                if let message { AccessibilityNotification.Announcement(message).post() }
            }
        }
    }

    private struct PollingContext: Equatable {
        let id: UUID
        let visible: Bool
    }

    private var status: some View {
        Section {
            VStack(alignment: .leading, spacing: 8) {
                Label {
                    Text(model.connected ? phaseLabel(model.phase) :
                        model.phase == "interrupted" ? "Recording interrupted" : "Disconnected")
                        .font(.title2.weight(.semibold))
                } icon: {
                    Image(systemName: model.connected ? phaseSymbol : "waveform")
                        .foregroundStyle(model.phase == "recording" ? Color.red : Color.accentColor)
                        .accessibilityHidden(true)
                }
                if let owner = model.activeOwner, let source = model.activeSource {
                    Text(connectionLabel(source, owner: owner))
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                }
            }
            .padding(.vertical, 6)
            .accessibilityIdentifier("connection-status")
            if let battery = model.snapshot?.battery, model.connected {
                LabeledContent("Battery", value: Double(battery) / 100, format: .percent)
            }
            if model.work == .setup { ProgressView("Setting up connection…") }
        }
    }

    private var phaseSymbol: String {
        switch model.phase {
        case "recording": "record.circle.fill"
        case "paused": "pause.circle"
        default: "waveform"
        }
    }

    private var devices: some View {
        Section("Device") {
            if model.connected {
                Button("Disconnect", systemImage: "xmark.circle") { model.disconnect() }
                    .disabled(model.work != nil)
            } else {
                if model.work == .scan {
                    ProgressView("Scanning for Notes…")
                } else {
                    Button("Scan for Notes", systemImage: "magnifyingglass") { model.scan() }
                        .disabled(model.work != nil)
                }
                if model.work == .connect {
                    ProgressView("Connecting…")
                } else if model.canReconnect {
                    Button("Reconnect", systemImage: "arrow.clockwise") { model.reconnect() }
                        .disabled(model.work != nil)
                }
                ForEach(model.devices, id: \.handle) { device in
                    Button {
                        if device.bound { model.connect(device, bind: false) }
                        else { deviceToBind = device }
                    } label: {
                        VStack(alignment: .leading, spacing: 3) {
                            Text("SecondBrain Note")
                            Text("Model \(device.sku) · \(device.address)")
                                .font(.footnote)
                                .foregroundStyle(.secondary)
                                .privacySensitive()
                        }
                    }
                    .disabled(model.work != nil)
                }
                if model.didScan && model.devices.isEmpty && model.work == nil {
                    Text("No Notes found. Keep your Note nearby and scan again.")
                        .foregroundStyle(.secondary)
                }
                if model.bluetoothIssue {
                    Button("Open Settings", systemImage: "gear") {
                        if let url = URL(string: UIApplication.openSettingsURLString) { openURL(url) }
                    }
                }
            }
        }
    }

    private var recording: some View {
        Section("Recording") {
            if model.connected {
                if model.phase == "idle" {
                    Picker("Quality", selection: $model.quality) {
                        Text("Low · 0").tag(UInt8(0))
                        Text("Standard · 1").tag(UInt8(1))
                        Text("High · 2").tag(UInt8(2))
                    }
                    .disabled(model.work != nil)
                    Button("Start Recording", systemImage: "record.circle") { model.start() }
                        .disabled(model.work != nil)
                } else if model.phase == "recording" || model.phase == "paused" {
                    if model.phase == "recording" {
                        Button("Pause Recording", systemImage: "pause.circle") { model.pause() }
                            .disabled(model.work != nil)
                    } else {
                        Button("Resume Recording", systemImage: "play.circle") { model.resume() }
                            .disabled(model.work != nil)
                    }
                }
            }
            if model.canStop {
                Button("Stop Recording", systemImage: "stop.circle") { model.stop() }
                    .disabled(model.work != nil)
            }
            if model.isUnconfirmed {
                Text("Could not confirm this recording on the Note. To start a new recording, press the button on the Note.")
                    .foregroundStyle(.secondary)
            }
            if let status = model.snapshot {
                LabeledContent("Opus Packets", value: status.packets, format: .number)
                    .accessibilityIdentifier("opus-packets")
                if let file = status.file {
                    LabeledContent("Current File") { Text(verbatim: file) }
                }
            }
            if model.work == .command { ProgressView("Sending command…") }
        }
    }

    private var deviceFiles: some View {
        Section("On the Note") {
            if model.connected {
                Button("Refresh Recordings", systemImage: "arrow.clockwise") { model.refreshInventory() }
                    .disabled(model.work != nil)
            }
            if let inventory = model.inventory {
                LabeledContent("Free Space", value: Int64(min(inventory.freeKb, UInt64(Int64.max / 1024))) * 1024, format: .byteCount(style: .file))
                if inventory.files.isEmpty { Text("No recordings on the Note.").foregroundStyle(.secondary) }
                ForEach(inventory.files, id: \.self) { file in
                    VStack(alignment: .leading, spacing: 6) {
                        Text(verbatim: file.name).font(.headline)
                        Text(Int64(clamping: file.size), format: .byteCount(style: .file))
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                        Menu("Import", systemImage: "arrow.down.circle") {
                            Button("Import over Bluetooth") { model.download(file, overWifi: false) }
                            Button("Import over Wi-Fi") { model.download(file, overWifi: true) }
                        }
                        .disabled(model.work != nil || !model.connected)
                    }
                    .padding(.vertical, 4)
                }
            }
            if let file = model.importing {
                let bytes = min(model.snapshot?.progress ?? 0, file.size)
                ProgressView(value: Double(bytes), total: Double(max(1, file.size))) {
                    Text("Importing \(file.name)…")
                } currentValueLabel: {
                    Text(Int64(clamping: bytes), format: .byteCount(style: .file))
                }
                Button("Cancel Import", role: .cancel) { model.cancelImport() }
            }
        }
    }

    private var savedFiles: some View {
        Section("Saved on This Device") {
            ForEach(model.recordings) { item in
                VStack(alignment: .leading, spacing: 6) {
                    Text(verbatim: item.title).font(.headline)
                    Text(item.verified ? "Verified" : "Original saved · Unverified")
                        .foregroundStyle(.secondary)
                        .font(.footnote)
                    if item.verified, item.ogg != nil {
                        if model.playing == item.id {
                            Button("Stop Playback", systemImage: "stop.circle") { model.stopPlayback() }
                        } else {
                            Button("Play Recording", systemImage: "play.circle") { model.play(item) }
                                .disabled(model.work != nil)
                        }
                    }
                }
                .padding(.vertical, 4)
            }
        }
    }

    private var simulatedControls: some View {
        Section("Simulated Controls") {
            Button("Press Device Button", systemImage: "button.programmable") { model.pressDeviceButton() }
                .disabled(model.work != nil)
            Button("Drop Connection", systemImage: "xmark.circle") { model.dropLink() }
                .disabled(model.work != nil)
        }
    }
}

private struct ConnectionSheet: View {
    let model: NoteModel
    @Environment(\.dismiss) private var dismiss
    @State private var source: NoteModel.Source
    @State private var owner: String
    @State private var appKey = ""
    @State private var authKey = ""
    @State private var importOpen = false
    @State private var setupIssue: LocalizedStringResource?

    init(model: NoteModel) {
        self.model = model
        _source = State(initialValue: model.activeSource ?? .host)
        _owner = State(initialValue: model.activeOwner ?? "example")
    }

    var body: some View {
        NavigationStack {
            Form {
                Section("Connection") {
                    Picker("Source", selection: $source) {
                        Text("Bluetooth").tag(NoteModel.Source.device)
                        Text("Simulated Note").tag(NoteModel.Source.mock)
                        Text("Host Bridge").tag(NoteModel.Source.host)
                    }
                    LabeledField(label: "Owner") {
                        TextField("Owner", text: $owner, prompt: Text(verbatim: ""))
                    }
                }
                switch source {
                case .device: physical
                case .host: bridge
                case .mock:
                    Section {
                        Button("Use Simulated Note", systemImage: "waveform.path") { model.useMock(owner: owner) }
                    }
                }
                if let setupIssue {
                    Text(setupIssue).foregroundStyle(.secondary)
                }
                if model.work == .setup {
                    ProgressView("Setting up connection…")
                } else if let notice = model.notice {
                    Text(notice).foregroundStyle(.secondary)
                }
            }
            .navigationTitle("Connection")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Close") { dismiss() } }
            }
            .disabled(model.work != nil)
            .interactiveDismissDisabled(model.work == .setup)
            .onChange(of: model.sessionID) { _, _ in dismiss() }
            .fileImporter(isPresented: $importOpen, allowedContentTypes: [.json]) { result in
                switch result {
                case .success(let url): loadFile(url)
                case .failure: setupIssue = "Could not open the selected file."
                }
            }
        }
    }

    private var physical: some View {
        Section {
            LabeledField(label: "App Key") {
                SecureField("App Key", text: $appKey, prompt: Text(verbatim: ""))
                    .privacySensitive()
            }
            LabeledField(label: "Authentication Key (Hex)") {
                SecureField("Authentication Key (Hex)", text: $authKey, prompt: Text(verbatim: ""))
                    .privacySensitive()
            }
            Button("Use Bluetooth", systemImage: "antenna.radiowaves.left.and.right") {
                setupIssue = nil
                model.useDevice(owner: owner, appKey: appKey, authKey: authKey)
            }
        } footer: {
            Text("Leave both keys blank to use keys previously saved for this owner.")
        }
    }

    private var bridge: some View {
        Section {
            Button("Load Bridge Details", systemImage: "tray.and.arrow.down") {
                loadFile(URL.documentsDirectory.appendingPathComponent("bridge.json"))
            }
            Button("Choose Ready JSON", systemImage: "doc") { importOpen = true }
            PasteButton(payloadType: String.self) { values in
                if let value = values.first { loadData(Data(value.utf8)) }
            }
        } footer: {
            Text("Use the ready JSON from a host model running with public test keys.")
            Text("The firmware emulator has no Bluetooth or Wi-Fi, so this app cannot connect to it.")
        }
    }

    private func loadFile(_ url: URL) {
        load { try BridgeDetails.read(url) }
    }

    private func loadData(_ data: Data) {
        load { try BridgeDetails(data: data) }
    }

    private func load(_ read: () throws -> BridgeDetails) {
        do {
            setupIssue = nil
            let details = try read()
            model.useBridge(details, owner: owner)
        } catch {
            setupIssue = "Could not load the bridge details. Choose the ready JSON from your host."
        }
    }
}

/// Keeps a field's name visible and spoken after the field has a value.
private struct LabeledField<Field: View>: View {
    let label: LocalizedStringResource
    @ViewBuilder let field: Field

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(label)
                .font(.footnote)
                .foregroundStyle(.secondary)
                .accessibilityHidden(true)
            field
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .accessibilityLabel(Text(label))
        }
    }
}

func phaseLabel(_ phase: String) -> LocalizedStringResource {
    switch phase {
    case "starting": "Starting recording"
    // Korean and Japanese name the section and the state differently.
    case "recording": LocalizedStringResource("status.recording", defaultValue: "Recording")
    case "paused": "Recording paused"
    case "ending": "Stopping recording"
    case "interrupted": "Recording interrupted"
    default: "Ready to record"
    }
}


private func connectionLabel(_ source: NoteModel.Source, owner: String) -> LocalizedStringResource {
    switch source {
    case .device: "Bluetooth · \(owner)"
    case .mock: "Simulated Note · \(owner)"
    case .host: "Host Bridge · \(owner)"
    }
}
