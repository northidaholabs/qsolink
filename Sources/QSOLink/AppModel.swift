import AVFoundation
import CoreLocation
import EchoLinkKit
import SwiftUI

@MainActor
final class AppModel: ObservableObject {
    enum Phase { case setup, signingIn, ready }
    enum Session: Equatable {
        case idle
        case connecting(String)
        case connected
    }
    enum Filter: String, CaseIterable, Identifiable {
        case all = "All", repeaters = "Repeaters", links = "Links", conferences = "Conferences", users = "Users"
        var id: String { rawValue }
    }

    enum ViewMode: String { case list, map }

    static let echoTest = "*ECHOTEST*"
    static let maxTalkSeconds: TimeInterval = 180

    @Published var phase: Phase = .setup
    @Published var stations: [Station] = []
    @Published var serverMessage = ""
    @Published var notice: String?
    @Published var session: Session = .idle
    @Published var remoteCallsign = ""
    @Published var remoteName = ""
    @Published var remoteInfo = ""
    @Published var chat: [String] = []
    @Published var receiving = false
    @Published var transmitting = false
    @Published var level: Float = 0
    @Published var search = ""
    @Published var filter: Filter = .all
    @Published var selection: Station.ID?
    @Published var refreshing = false

    @AppStorage("callsign") var callsign = ""
    @AppStorage("name") var name = ""
    @AppStorage("location") var location = ""
    @AppStorage("acceptIncoming") var acceptIncoming = false
    @AppStorage("viewMode") var viewMode: ViewMode = .list
    @AppStorage("homeText") private var homeText = ""
    @AppStorage("homeLat") private var homeLat = 0.0
    @AppStorage("homeLon") private var homeLon = 0.0

    /// Where links and repeaters are, keyed by callsign.
    @Published var links: [String: LinkInfo] = [:]
    @Published var loadingLinks = false
    /// The user's own location, from the Location text, for distances and the map's starting view.
    @Published var home: CLLocationCoordinate2D?

    private var password = ""
    private var node: EchoLinkNode?
    private let audio = AudioIO()
    private let directory = DirectoryClient()
    private var refreshTask: Task<Void, Never>?
    private var talkLimit: Task<Void, Never>?

    init() {
        audio.onLevel = { [weak self] peak in self?.level = peak }
        if let demo = ProcessInfo.processInfo.environment["QSOLINK_DEMO"] {
            loadDemo(connected: demo == "connected")
            return
        }
        if !callsign.isEmpty, let saved = Keychain.password(for: callsign.uppercased()) {
            password = saved
            Task { await signIn(password: saved) }
        }
    }

    var hasSavedPassword: Bool { !password.isEmpty }

    /// Sample data for looking at the window without signing in (QSOLINK_DEMO=1 or =connected).
    private func loadDemo(connected: Bool) {
        callsign = "N0CALL"
        // (callsign, place, status, node, latitude, longitude, MHz, tone); made-up stations.
        let located: [(String, String, Station.Status, Int, Double, Double, Double, Double?)] = [
            ("K7DEMO-R", "Moscow, ID", .online, 482113, 46.801, -116.868, 146.82, 103.5),
            ("W7DEMO-R", "Lewiston, ID", .online, 390442, 46.458, -117.099, 444.9, 100.0),
            ("N7DEMO-L", "Pullman, WA", .busy, 771204, 46.731, -117.179, 147.555, nil),
            ("KD7DEMO-R", "Colfax, WA", .online, 615220, 46.880, -117.364, 146.74, 110.9),
            ("AA7DEMO-L", "Potlatch, ID", .online, 248817, 46.922, -116.897, 446.05, 88.5),
            ("KE7DEMO-R", "Deary, ID", .online, 730164, 46.800, -116.556, 53.35, 100.0),
            ("WA7DEMO-R", "Orofino, ID", .busy, 559031, 46.479, -116.255, 147.02, 103.5),
            ("NB7DEMO-L", "St. Maries, ID", .online, 804412, 47.314, -116.562, 223.94, nil),
            ("W1DEMO-R", "Hartford, CT", .online, 123456, 41.764, -72.685, 145.45, 127.3),
        ]
        let others: [(String, String, Station.Status, Int)] = [
            ("*ECHOTEST*", "Conference Server", .online, 9999),
            ("*DEMO*", "Sample conference", .busy, 531091),
            ("VK3DEMO", "Melbourne, Australia", .online, 664531),
        ]
        stations = others.map { Station(callsign: $0.0, description: $0.1, status: $0.2, time: "07:00", nodeID: $0.3, ip: "192.0.2.1") }
            + located.map { Station(callsign: $0.0, description: "\($0.1) \(String(format: "%.3f", $0.6))", status: $0.2, time: "07:00", nodeID: $0.3, ip: "192.0.2.1") }
        phase = .ready
        home = CLLocationCoordinate2D(latitude: 46.7324, longitude: -117.0002)
        links = Dictionary(uniqueKeysWithValues: located.map {
            ($0.0, LinkInfo(callsign: $0.0, nodeID: $0.3, latitude: $0.4, longitude: $0.5, place: $0.1,
                            frequencyMHz: $0.6, toneHz: $0.7, powerW: 50, haatM: 300, antenna: "6dB omni"))
        })
        if connected {
            session = .connected
            remoteCallsign = "K7DEMO-R"
            remoteName = "Moscow Repeater"
            remoteInfo = "Station K7DEMO-R\nMoscow, ID 146.820 -600 PL 103.5"
            chat = ["K7DEMO-R>Welcome to the repeater"]
            receiving = true
        } else {
            selection = "K7DEMO-R"
        }
    }

    var visibleStations: [Station] {
        let needle = search.trimmingCharacters(in: .whitespaces).lowercased()
        return stations.filter { s in
            switch filter {
            case .all: break
            case .repeaters: if s.kind != .repeater { return false }
            case .links: if s.kind != .link { return false }
            case .conferences: if s.kind != .conference { return false }
            case .users: if s.kind != .user { return false }
            }
            if needle.isEmpty { return true }
            return s.callsign.lowercased().contains(needle) || s.description.lowercased().contains(needle)
                || String(s.nodeID) == needle
        }
    }

    var selectedStation: Station? { stations.first { $0.id == selection } }

    // MARK: Locations

    struct MappedStation: Identifiable, Equatable {
        let station: Station
        let link: LinkInfo
        var id: String { station.callsign }
        var coordinate: CLLocationCoordinate2D { .init(latitude: link.latitude, longitude: link.longitude) }
    }

    /// Stations that are online now, pass the current filter and search, and have a known position.
    var mappedStations: [MappedStation] {
        visibleStations.compactMap { s in links[s.callsign].map { MappedStation(station: s, link: $0) } }
    }

    private static var linksCache: URL {
        let dir = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("QSOLink", isDirectory: true)
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        return dir.appendingPathComponent("links.json")
    }

    /// Load link positions from the cache, and fetch fresh ones if the cache is over 12 hours old.
    func loadLinks(force: Bool = false) async {
        guard !loadingLinks else { return }
        let cache = Self.linksCache
        var age = TimeInterval.infinity
        if let data = try? Data(contentsOf: cache), let saved = try? JSONDecoder().decode([LinkInfo].self, from: data) {
            if links.isEmpty { links = Dictionary(saved.map { ($0.callsign, $0) }, uniquingKeysWith: { a, _ in a }) }
            let modified = (try? cache.resourceValues(forKeys: [.contentModificationDateKey]))?.contentModificationDate
            age = modified.map { Date().timeIntervalSince($0) } ?? .infinity
        }
        guard force || age > 12 * 3600 else { return }
        loadingLinks = true
        defer { loadingLinks = false }
        do {
            let fresh = try await LinkStatusPage.fetchAll()
            guard !fresh.isEmpty else { return }
            links = Dictionary(fresh.map { ($0.callsign, $0) }, uniquingKeysWith: { a, _ in a })
            try? JSONEncoder().encode(fresh).write(to: cache, options: .atomic)
        } catch {
            if links.isEmpty { notice = "Could not load station locations from echolink.org." }
        }
    }

    /// Turn the Location text into coordinates (Apple's geocoder), once per distinct text.
    func locateHome() async {
        let text = location.trimmingCharacters(in: .whitespaces)
        if text.isEmpty {
            home = nil
            return
        }
        if text == homeText, homeLat != 0 || homeLon != 0 {
            home = CLLocationCoordinate2D(latitude: homeLat, longitude: homeLon)
            return
        }
        guard let place = try? await CLGeocoder().geocodeAddressString(text).first?.location?.coordinate else { return }
        homeText = text
        homeLat = place.latitude
        homeLon = place.longitude
        home = place
    }

    func prepareMap() {
        guard ProcessInfo.processInfo.environment["QSOLINK_DEMO"] == nil else { return }
        Task { await loadLinks() }
        Task { await locateHome() }
    }

    // MARK: Directory

    func signIn(password newPassword: String) async {
        callsign = callsign.trimmingCharacters(in: .whitespaces).uppercased()
        guard !callsign.isEmpty, !newPassword.isEmpty else {
            notice = "Enter your callsign and EchoLink password."
            return
        }
        phase = .signingIn
        notice = nil
        do {
            try await directory.register(callsign: callsign, password: newPassword, presence: .online, description: location)
            let listing = try await directory.stations()
            password = newPassword
            Keychain.setPassword(newPassword, for: callsign)
            apply(listing)
            try startNode()
            phase = .ready
            startRefreshing()
        } catch {
            phase = .setup
            notice = describe(error)
        }
    }

    func refresh() async {
        guard phase == .ready, !refreshing else { return }
        refreshing = true
        defer { refreshing = false }
        do {
            try await directory.register(callsign: callsign, password: password,
                                         presence: session == .idle ? .online : .busy, description: location)
            apply(try await directory.stations())
        } catch {
            notice = describe(error)
        }
    }

    private func apply(_ listing: DirectoryListing) {
        stations = listing.stations.sorted { $0.callsign.localizedStandardCompare($1.callsign) == .orderedAscending }
        serverMessage = listing.message
        // Debugging aid: QSOLINK_DUMP=<path> writes the list as received (no addresses) to a local file.
        if let path = ProcessInfo.processInfo.environment["QSOLINK_DUMP"] {
            let lines = stations.map { "\($0.callsign)\t\($0.description)\t\($0.status)\t\($0.time)\t\($0.nodeID)" }
            try? lines.joined(separator: "\n").write(toFile: path, atomically: true, encoding: .utf8)
        }
    }

    private func startRefreshing() {
        refreshTask?.cancel()
        refreshTask = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(300))
                await self?.refresh()
            }
        }
    }

    private func describe(_ error: Error) -> String {
        if let e = error as? POSIXError, e.code == .EADDRINUSE {
            return "UDP ports 5198 and 5199 are in use. Quit any other EchoLink program and try again."
        }
        if error is DirectoryError, case .notLoggedIn = error as! DirectoryError {
            return "The directory did not log you in. Check the password, and that your callsign is validated at echolink.org."
        }
        return (error as? LocalizedError)?.errorDescription ?? error.localizedDescription
    }

    /// Tell the directory we are gone. Called while quitting.
    func signOff() async {
        refreshTask?.cancel()
        node?.stop()
        guard phase == .ready else { return }
        try? await directory.register(callsign: callsign, password: password, presence: .offline, description: location)
    }

    // MARK: Contacts

    private var identity: EchoLinkNode.Identity {
        let lines = ["Station \(callsign)", name, location, "QSOLink for Mac"].filter { !$0.isEmpty }
        return .init(callsign: callsign, name: name, info: lines.joined(separator: "\n") + "\n")
    }

    private func startNode() throws {
        if let node {
            node.setIdentity(identity)
            node.setAcceptIncoming(acceptIncoming)
            return
        }
        let n = EchoLinkNode(identity: identity)
        n.setAcceptIncoming(acceptIncoming)
        n.onState = { [weak self] state, reason in self?.nodeChanged(state, reason) }
        n.onRemoteStation = { [weak self] call, name in
            self?.remoteCallsign = call
            self?.remoteName = name
        }
        n.onInfo = { [weak self] in self?.remoteInfo = $0.trimmingCharacters(in: .whitespacesAndNewlines) }
        n.onChat = { [weak self] in self?.chat.append($0) }
        n.onReceiving = { [weak self] in self?.receiving = $0 }
        n.onAudio = { [weak self] samples in
            guard let self, !self.transmitting else { return }
            self.audio.play(samples)
        }
        try n.start()
        node = n
    }

    func applySettings() {
        node?.setIdentity(identity)
        node?.setAcceptIncoming(acceptIncoming)
        if viewMode == .map { Task { await locateHome() } }
    }

    func connect(_ station: Station) {
        guard session == .idle, let node else { return }
        notice = nil
        remoteCallsign = station.callsign
        remoteName = ""
        remoteInfo = ""
        chat = []
        session = .connecting(station.callsign)
        node.connect(to: Peer(ip: station.ip))
    }

    func connectEchoTest() {
        if let station = stations.first(where: { $0.callsign == Self.echoTest }) {
            connect(station)
        } else {
            notice = "The echo test server is not in the station list right now."
        }
    }

    func disconnect() {
        stopTalking()
        node?.disconnect()
    }

    private func nodeChanged(_ state: EchoLinkNode.State, _ reason: EchoLinkNode.EndReason?) {
        switch state {
        case .connecting:
            break
        case .connected:
            if session == .idle { chat = []; remoteInfo = "" }   // incoming call
            session = .connected
            Task { await refresh() }
        case .idle:
            let who = remoteCallsign.isEmpty ? "The station" : remoteCallsign
            let wasConnecting = { if case .connecting = self.session { return true } else { return false } }()
            stopTalking()
            audio.stopPlayback()
            session = .idle
            level = 0
            switch reason {
            case .noAnswer:
                notice = "No answer from \(who). If this happens with every station, your router is probably blocking UDP ports 5198 and 5199."
            case .remote:
                notice = wasConnecting ? "\(who) is not taking calls right now." : "\(who) disconnected."
            case .timedOut:
                notice = "Lost contact with \(who)."
            case .local, .none:
                break
            }
            Task { await refresh() }
        }
    }

    func sendChat(_ text: String) {
        let message = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard session == .connected, !message.isEmpty else { return }
        node?.sendChat(message)
        chat.append("\(callsign)>\(message)")
    }

    // MARK: Talking

    func startTalking() {
        guard session == .connected, !transmitting else { return }
        Task {
            guard await AVCaptureDevice.requestAccess(for: .audio) else {
                notice = "QSOLink needs the microphone. Allow it in System Settings, Privacy & Security, Microphone."
                return
            }
            guard session == .connected, !transmitting, let node else { return }
            do {
                audio.stopPlayback()
                try audio.startCapture { block in node.sendAudio(block) }
                transmitting = true
                talkLimit = Task { [weak self] in
                    try? await Task.sleep(for: .seconds(Self.maxTalkSeconds))
                    if !Task.isCancelled { self?.stopTalking() }
                }
            } catch {
                notice = "Could not start the microphone."
            }
        }
    }

    func stopTalking() {
        guard transmitting else { return }
        talkLimit?.cancel()
        audio.stopCapture()
        transmitting = false
        level = 0
    }

    func toggleTalking() {
        if transmitting { stopTalking() } else { startTalking() }
    }
}
