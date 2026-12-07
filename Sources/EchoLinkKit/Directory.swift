import Foundation
import Network

public struct Station: Identifiable, Hashable, Sendable {
    public enum Kind: String, Sendable, CaseIterable { case user, link, repeater, conference }
    public enum Status: String, Sendable { case online, busy, unknown }

    public var callsign: String
    public var description: String
    public var status: Status
    public var time: String
    public var nodeID: Int
    public var ip: String

    public init(callsign: String, description: String, status: Status, time: String, nodeID: Int, ip: String) {
        self.callsign = callsign
        self.description = description
        self.status = status
        self.time = time
        self.nodeID = nodeID
        self.ip = ip
    }

    public var id: String { callsign }

    public var kind: Kind {
        if callsign.hasPrefix("*") { return .conference }
        if callsign.hasSuffix("-L") { return .link }
        if callsign.hasSuffix("-R") { return .repeater }
        return .user
    }
}

public struct DirectoryListing: Sendable {
    public var stations: [Station]
    public var message: String
}

public enum DirectoryError: Error, LocalizedError, Equatable {
    case notLoggedIn
    case incorrectPassword
    case rejected(String)
    case badFormat
    case network(String)

    public var errorDescription: String? {
        switch self {
        case .notLoggedIn: return "The directory server does not have you logged in."
        case .incorrectPassword: return "The directory server did not accept that password."
        case .rejected(let reply): return "The directory server refused the sign-in (\(reply))."
        case .badFormat: return "The directory server sent a reply this app could not read."
        case .network(let why): return "Could not reach the directory server: \(why)"
        }
    }
}

public struct DirectoryClient: Sendable {
    public enum Presence: Sendable { case online, busy, offline }

    public var servers = ["servers.echolink.org", "nasouth.echolink.org", "naeast.echolink.org", "backup.echolink.org"]
    public var port: UInt16 = 5200

    public init() {}

    // MARK: Requests

    /// Tell the directory this station is online, busy or offline. The password goes over the
    /// wire in the clear; that is how the EchoLink directory protocol works.
    public func register(callsign: String, password: String, presence: Presence, description: String) async throws {
        let payload = Self.registrationBytes(callsign: callsign, password: password, presence: presence,
                                             description: description, time: Date())
        let reply = try await firstServer { host in
            try await Self.exchange(host: host, port: port, payload: payload) { $0.count >= 2 }
        }
        let text = String(data: reply, encoding: .isoLatin1) ?? ""
        guard text.hasPrefix("OK") else {
            throw DirectoryError.rejected(text.trimmingCharacters(in: .whitespacesAndNewlines))
        }
    }

    public func stations() async throws -> DirectoryListing {
        let reply = try await firstServer { host in
            try await Self.exchange(host: host, port: port, payload: Data("s".utf8)) { data in
                data.count >= 3 && data.suffix(8).range(of: Data("+++".utf8)) != nil
            }
        }
        return try Self.parseListing(reply)
    }

    private func firstServer(_ body: (String) async throws -> Data) async throws -> Data {
        var last: Error = DirectoryError.network("no servers configured")
        for host in servers {
            do { return try await body(host) } catch { last = error }
        }
        throw last
    }

    // MARK: Wire formats

    static func registrationBytes(callsign: String, password: String, presence: Presence,
                                  description: String, time: Date) -> Data {
        let f = DateFormatter()
        f.locale = Locale(identifier: "en_US_POSIX")
        f.dateFormat = "HH:mm"
        let stamp = f.string(from: time)
        let status: String
        switch presence {
        case .online: status = "ONLINE3.38(\(stamp))"
        case .busy: status = "BUSY3.40(\(stamp))"
        case .offline: status = "OFF-V3.40"
        }
        func latin(_ s: String) -> Data { s.data(using: .isoLatin1, allowLossyConversion: true) ?? Data() }
        var d = latin("l" + callsign.uppercased())
        d.append(contentsOf: [0xAC, 0xAC])
        d.append(latin(password))
        d.append(latin("\r" + status + "\r" + String(description.prefix(27)) + "\r"))
        return d
    }

    static func parseListing(_ data: Data) throws -> DirectoryListing {
        guard let text = String(data: data, encoding: .isoLatin1) else { throw DirectoryError.badFormat }
        var lines = text.components(separatedBy: "\n")[...]
        guard lines.popFirst() == "@@@", lines.popFirst() != nil else { throw DirectoryError.badFormat }

        var stations: [Station] = []
        var message: [String] = []
        while lines.count >= 4 {
            let call = lines.removeFirst()
            if call.hasPrefix("+++") { break }
            if call == "." { continue }
            let dataLine = lines.removeFirst()
            let id = Int(lines.removeFirst().trimmingCharacters(in: .whitespaces)) ?? 0
            let ip = lines.removeFirst().trimmingCharacters(in: .whitespaces)
            if call == " " {
                message.append(dataLine.trimmingCharacters(in: .whitespaces))
                continue
            }
            var description = dataLine
            var status = Station.Status.unknown
            var time = ""
            if let bracket = dataLine.lastIndex(of: "[") {
                description = String(dataLine[..<bracket])
                let tail = dataLine[dataLine.index(after: bracket)...]
                if tail.contains("ON") { status = .online } else if tail.contains("BUSY") { status = .busy }
                if let space = tail.firstIndex(of: " ") {
                    time = String(tail[tail.index(after: space)...].prefix(5))
                }
            }
            stations.append(Station(callsign: call.trimmingCharacters(in: .whitespaces),
                                    description: description.trimmingCharacters(in: .whitespaces),
                                    status: status, time: time, nodeID: id, ip: ip))
        }

        let joined = message.filter { !$0.isEmpty }.joined(separator: " ")
        if joined.hasPrefix("INCORRECT PASSWORD") { throw DirectoryError.incorrectPassword }
        if stations.isEmpty && joined.hasPrefix("NOT LOGGED IN") { throw DirectoryError.notLoggedIn }
        return DirectoryListing(stations: stations, message: joined)
    }

    // MARK: TCP

    /// Open a connection, send `payload`, and collect the reply until `done` says so or the server closes.
    static func exchange(host: String, port: UInt16, payload: Data, timeout: TimeInterval = 15,
                         done: @escaping @Sendable (Data) -> Bool) async throws -> Data {
        let connection = NWConnection(host: NWEndpoint.Host(host), port: NWEndpoint.Port(rawValue: port)!, using: .tcp)
        let box = ExchangeBox(connection: connection)
        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { (cont: CheckedContinuation<Data, Error>) in
                box.run(payload: payload, timeout: timeout, done: done, continuation: cont)
            }
        } onCancel: {
            connection.cancel()
        }
    }
}

private final class ExchangeBox: @unchecked Sendable {
    private let connection: NWConnection
    private let queue = DispatchQueue(label: "echolink.directory")
    private var buffer = Data()
    private var continuation: CheckedContinuation<Data, Error>?

    init(connection: NWConnection) { self.connection = connection }

    func run(payload: Data, timeout: TimeInterval, done: @escaping @Sendable (Data) -> Bool,
             continuation: CheckedContinuation<Data, Error>) {
        queue.async {
            self.continuation = continuation
            self.connection.stateUpdateHandler = { [weak self] state in
                guard let self else { return }
                switch state {
                case .ready:
                    self.connection.send(content: payload, completion: .contentProcessed { error in
                        if let error { self.finish(.failure(DirectoryError.network(error.localizedDescription))) }
                    })
                    self.receive(done)
                case .failed(let error), .waiting(let error):
                    self.finish(.failure(DirectoryError.network(error.localizedDescription)))
                case .cancelled:
                    self.finish(.failure(DirectoryError.network("cancelled")))
                default:
                    break
                }
            }
            self.connection.start(queue: self.queue)
            self.queue.asyncAfter(deadline: .now() + timeout) {
                self.finish(.failure(DirectoryError.network("timed out")))
            }
        }
    }

    private func receive(_ done: @escaping @Sendable (Data) -> Bool) {
        connection.receive(minimumIncompleteLength: 1, maximumLength: 65536) { [weak self] data, _, complete, error in
            guard let self else { return }
            if let data { self.buffer.append(data) }
            if done(self.buffer) || complete {
                self.finish(self.buffer.isEmpty ? .failure(DirectoryError.network("empty reply")) : .success(self.buffer))
            } else if let error {
                self.finish(.failure(DirectoryError.network(error.localizedDescription)))
            } else {
                self.receive(done)
            }
        }
    }

    private func finish(_ result: Result<Data, Error>) {
        guard let cont = continuation else { return }
        continuation = nil
        connection.stateUpdateHandler = nil
        connection.cancel()
        cont.resume(with: result)
    }
}
