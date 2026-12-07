import EchoLinkKit
import SwiftUI

struct ContentView: View {
    @EnvironmentObject var model: AppModel

    var body: some View {
        switch model.phase {
        case .setup, .signingIn:
            SetupView(asSheet: false)
        case .ready:
            MainView()
        }
    }
}

// MARK: Setup

struct SetupView: View {
    @EnvironmentObject var model: AppModel
    @Environment(\.dismiss) private var dismiss
    let asSheet: Bool
    @State private var password = ""

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text(asSheet ? "Station" : "Sign in to EchoLink")
                .font(.title2.bold())
            Form {
                TextField("Callsign", text: $model.callsign)
                    .disabled(asSheet)
                TextField("Name", text: $model.name)
                TextField("Location", text: $model.location, prompt: Text("City, State"))
                if !asSheet {
                    SecureField("Password", text: $password, prompt: Text(model.hasSavedPassword ? "Saved in Keychain" : ""))
                        .onSubmit(signIn)
                } else {
                    Toggle("Answer incoming calls", isOn: $model.acceptIncoming)
                }
            }
            .formStyle(.columns)

            if let notice = model.notice, !asSheet {
                Text(notice).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true)
            }

            HStack {
                if !asSheet {
                    Text("Your callsign has to be validated at echolink.org before the directory will let you in.")
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer()
                if model.phase == .signingIn { ProgressView().controlSize(.small) }
                if asSheet {
                    Button("Done") {
                        model.applySettings()
                        Task { await model.refresh() }
                        dismiss()
                    }
                    .keyboardShortcut(.defaultAction)
                } else {
                    Button("Sign In", action: signIn)
                        .keyboardShortcut(.defaultAction)
                        .disabled(model.phase == .signingIn || model.callsign.isEmpty || password.isEmpty)
                }
            }
        }
        .padding(24)
        .frame(width: 420)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private func signIn() {
        let entered = password
        Task { await model.signIn(password: entered) }
    }
}

// MARK: Main window

struct MainView: View {
    @EnvironmentObject var model: AppModel
    @State private var showingSettings = false

    var body: some View {
        VStack(spacing: 0) {
            Picker("Show", selection: $model.filter) {
                ForEach(AppModel.Filter.allCases) { Text($0.rawValue).tag($0) }
            }
            .pickerStyle(.segmented)
            .labelsHidden()
            .padding(.horizontal, 12)
            .padding(.vertical, 8)

            if model.viewMode == .map {
                MapPane()
            } else {
                List(model.visibleStations, selection: $model.selection) { station in
                    StationRow(station: station)
                }
                .contextMenu(forSelectionType: Station.ID.self) { _ in
                } primaryAction: { ids in
                    if let id = ids.first, let station = model.stations.first(where: { $0.id == id }) {
                        model.connect(station)
                    }
                }
                .overlay {
                    if model.visibleStations.isEmpty {
                        Text(model.stations.isEmpty ? "No stations yet" : "No stations match")
                            .foregroundStyle(.secondary)
                    }
                }
            }

            Divider()
            SessionBar()
        }
        .searchable(text: $model.search, prompt: "Callsign, place, or node number")
        .toolbar {
            ToolbarItem {
                Picker("View", selection: $model.viewMode) {
                    Label("List", systemImage: "list.bullet").tag(AppModel.ViewMode.list)
                    Label("Map", systemImage: "map").tag(AppModel.ViewMode.map)
                }
                .pickerStyle(.segmented)
                .help("Show stations as a list or on a map")
            }
            ToolbarItem {
                Button {
                    Task { await model.refresh() }
                } label: {
                    Label("Refresh", systemImage: "arrow.clockwise")
                }
                .disabled(model.refreshing)
                .help("Refresh the station list")
            }
            ToolbarItem {
                Button {
                    showingSettings = true
                } label: {
                    Label("Station", systemImage: "person.crop.circle")
                }
                .help("Your station details")
            }
        }
        .sheet(isPresented: $showingSettings) { SetupView(asSheet: true) }
        .navigationSubtitle("\(model.callsign) · \(model.stations.count) stations")
    }
}

struct StationRow: View {
    let station: Station

    var body: some View {
        HStack(spacing: 10) {
            Circle()
                .fill(station.status == .busy ? Color.orange : Color.green)
                .frame(width: 8, height: 8)
                .accessibilityLabel(station.status == .busy ? "Busy" : "Online")
            VStack(alignment: .leading, spacing: 1) {
                Text(station.callsign).font(.body.weight(.semibold))
                if !station.description.isEmpty {
                    Text(station.description).font(.callout).foregroundStyle(.secondary).lineLimit(1)
                }
            }
            Spacer()
            Text(String(station.nodeID)).font(.callout.monospacedDigit()).foregroundStyle(.tertiary)
        }
        .padding(.vertical, 2)
    }
}

// MARK: The bar at the bottom: always the one next thing to do

struct SessionBar: View {
    @EnvironmentObject var model: AppModel
    @State private var showDetails = false
    @State private var draft = ""
    @FocusState private var talkFocus: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            if let notice = model.notice {
                HStack(alignment: .top) {
                    Text(notice).font(.callout).fixedSize(horizontal: false, vertical: true)
                    Spacer()
                    Button {
                        model.notice = nil
                    } label: {
                        Image(systemName: "xmark.circle.fill")
                    }
                    .buttonStyle(.plain)
                    .foregroundStyle(.secondary)
                    .accessibilityLabel("Dismiss")
                }
            }

            switch model.session {
            case .idle: idle
            case .connecting(let who): connecting(who)
            case .connected: connected
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(.bar)
    }

    @ViewBuilder private var idle: some View {
        if let station = model.selectedStation {
            Button {
                model.connect(station)
            } label: {
                Text("Connect to \(station.callsign)").frame(maxWidth: .infinity)
            }
            .controlSize(.large)
            .buttonStyle(.borderedProminent)
        } else {
            HStack {
                Text("Pick a station to connect.").foregroundStyle(.secondary)
                Spacer()
                Button("Test My Audio") { model.connectEchoTest() }
                    .help("Connects to the EchoLink echo server, which plays back what you say")
            }
        }
    }

    private func connecting(_ who: String) -> some View {
        HStack {
            ProgressView().controlSize(.small)
            Text("Calling \(who)…")
            Spacer()
            Button("Cancel") { model.disconnect() }
        }
    }

    private var connected: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .firstTextBaseline) {
                Text(model.remoteCallsign).font(.title3.bold())
                Text(model.remoteName).foregroundStyle(.secondary)
                Spacer()
                if model.receiving {
                    Label("Receiving", systemImage: "waveform").foregroundStyle(.green)
                }
                Button("Disconnect") { model.disconnect() }
            }

            TalkButton(active: model.transmitting, level: model.level,
                       onDown: model.startTalking, onUp: model.stopTalking)

            DisclosureGroup("Details and chat", isExpanded: $showDetails) {
                VStack(alignment: .leading, spacing: 8) {
                    if !model.remoteInfo.isEmpty {
                        ScrollView {
                            Text(model.remoteInfo)
                                .font(.callout.monospaced())
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .textSelection(.enabled)
                        }
                        .frame(maxHeight: 110)
                    }
                    ForEach(Array(model.chat.suffix(6).enumerated()), id: \.offset) { _, line in
                        Text(line).font(.callout)
                    }
                    TextField("Message", text: $draft)
                        .textFieldStyle(.roundedBorder)
                        .onSubmit {
                            model.sendChat(draft)
                            draft = ""
                        }
                }
                .padding(.top, 6)
            }
        }
        .focusable()
        .focusEffectDisabled()
        .focused($talkFocus)
        .onKeyPress(.space, phases: .down) { _ in
            model.toggleTalking()
            return .handled
        }
        .onAppear { talkFocus = true }
    }
}

struct TalkButton: View {
    let active: Bool
    let level: Float
    let onDown: () -> Void
    let onUp: () -> Void
    @State private var held = false

    var body: some View {
        ZStack(alignment: .leading) {
            RoundedRectangle(cornerRadius: 10)
                .fill(active ? Color.red : Color.accentColor)
            if active {
                GeometryReader { geo in
                    RoundedRectangle(cornerRadius: 10)
                        .fill(Color.white.opacity(0.25))
                        .frame(width: geo.size.width * CGFloat(min(1, level * 1.5)))
                        .animation(.linear(duration: 0.08), value: level)
                }
            }
            Text(active ? "Transmitting" : "Hold to Talk  (or tap Space)")
                .font(.headline)
                .foregroundStyle(.white)
                .frame(maxWidth: .infinity)
        }
        .frame(height: 46)
        .contentShape(Rectangle())
        .gesture(
            DragGesture(minimumDistance: 0)
                .onChanged { _ in
                    if !held {
                        held = true
                        onDown()
                    }
                }
                .onEnded { _ in
                    held = false
                    onUp()
                }
        )
        .accessibilityElement()
        .accessibilityAddTraits(.isButton)
        .accessibilityLabel(active ? "Stop transmitting" : "Talk")
        .accessibilityAction { active ? onUp() : onDown() }
    }
}
