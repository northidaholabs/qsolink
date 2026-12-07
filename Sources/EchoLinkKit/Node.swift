import Foundation

public struct Peer: Equatable, Sendable {
    public var ip: String
    public var audioPort: UInt16
    public var controlPort: UInt16

    public init(ip: String, basePort: UInt16 = 5198) {
        self.ip = ip
        audioPort = basePort
        controlPort = basePort + 1
    }
}

/// One EchoLink station: owns the two UDP ports and holds at most one contact at a time.
public final class EchoLinkNode {
    public enum State: Equatable, Sendable {
        case idle
        case connecting(Peer)
        case connected(Peer)
    }

    public enum EndReason: Equatable, Sendable {
        case local          // we hung up
        case remote         // the other station hung up or refused
        case noAnswer       // nothing came back while connecting
        case timedOut       // the other station went quiet
    }

    public struct Identity: Sendable {
        public var callsign: String
        public var name: String
        public var info: String
        public init(callsign: String, name: String, info: String) {
            self.callsign = callsign
            self.name = name
            self.info = info
        }
    }

    // Callbacks, delivered on `callbackQueue`.
    public var onState: ((State, EndReason?) -> Void)?
    public var onRemoteStation: ((_ callsign: String, _ name: String) -> Void)?
    public var onInfo: ((String) -> Void)?
    public var onChat: ((String) -> Void)?
    public var onAudio: (([Int16]) -> Void)?
    public var onReceiving: ((Bool) -> Void)?

    public static let connectRetryInterval: TimeInterval = 2
    public static let keepAliveInterval: TimeInterval = 10
    public static let connectTimeout: TimeInterval = 20
    public static let silenceTimeout: TimeInterval = 50

    private let queue = DispatchQueue(label: "echolink.node")
    private let callbackQueue: DispatchQueue
    private let basePort: UInt16
    private let incomingBasePort: UInt16
    private var audioSocket: UDPSocket?
    private var controlSocket: UDPSocket?
    private var timer: DispatchSourceTimer?

    private var identity: Identity
    private var acceptIncoming = false
    private var state: State = .idle
    private var connectStarted: TimeInterval = 0
    private var lastSdesSent: TimeInterval = 0
    private var lastHeard: TimeInterval = 0
    private var lastAudio: TimeInterval = 0
    private var receiving = false
    private var txSequence: UInt16 = 0
    private var encoder = GSMEncoder()
    private var decoder = GSMDecoder()

    /// `incomingBasePort` is where replies to an incoming caller go; the protocol fixes it at 5198.
    public init(identity: Identity, basePort: UInt16 = 5198, incomingBasePort: UInt16 = 5198,
                callbackQueue: DispatchQueue = .main) {
        self.identity = identity
        self.basePort = basePort
        self.incomingBasePort = incomingBasePort
        self.callbackQueue = callbackQueue
    }

    private var now: TimeInterval { ProcessInfo.processInfo.systemUptime }

    // MARK: Public API (safe from any thread)

    public func start() throws {
        try queue.sync {
            guard audioSocket == nil else { return }
            let audio = try UDPSocket(port: basePort, queue: queue)
            let control: UDPSocket
            do {
                control = try UDPSocket(port: basePort + 1, queue: queue)
            } catch {
                audio.close()
                throw error
            }
            audio.onReceive = { [weak self] data, ip, _ in self?.audioReceived(data, from: ip) }
            control.onReceive = { [weak self] data, ip, _ in self?.controlReceived(data, from: ip) }
            audioSocket = audio
            controlSocket = control

            let t = DispatchSource.makeTimerSource(queue: queue)
            t.schedule(deadline: .now() + 0.1, repeating: 0.1)
            t.setEventHandler { [weak self] in self?.tick() }
            t.resume()
            timer = t
        }
    }

    public func stop() {
        queue.sync {
            if case .connected(let p) = state { sendBye(p) }
            if case .connecting(let p) = state { sendBye(p) }
            state = .idle
            timer?.cancel()
            timer = nil
            audioSocket?.close()
            controlSocket?.close()
            audioSocket = nil
            controlSocket = nil
        }
    }

    public func setIdentity(_ identity: Identity) { queue.async { self.identity = identity } }
    public func setAcceptIncoming(_ accept: Bool) { queue.async { self.acceptIncoming = accept } }

    public func connect(to peer: Peer) {
        queue.async {
            guard self.state == .idle, self.controlSocket != nil else { return }
            self.connectStarted = self.now
            self.setState(.connecting(peer), nil)
            self.sendSdes(peer)
        }
    }

    public func disconnect() {
        queue.async {
            switch self.state {
            case .idle: return
            case .connecting(let p), .connected(let p):
                self.sendBye(p)
                self.sendBye(p)
                self.setState(.idle, .local)
            }
        }
    }

    /// Send 640 samples (80 ms at 8 kHz) as one voice packet.
    public func sendAudio(_ samples: [Int16]) {
        queue.async {
            guard case .connected(let p) = self.state, samples.count == Packets.samplesPerPacket else { return }
            var gsm: [UInt8] = []
            gsm.reserveCapacity(132)
            for f in 0..<Packets.framesPerPacket {
                gsm += self.encoder.encode(Array(samples[(f * 160)..<(f * 160 + 160)]))
            }
            self.audioSocket?.send(Packets.voice(sequence: self.txSequence, gsm: gsm), to: p.ip, port: p.audioPort)
            self.txSequence &+= 1
        }
    }

    public func sendChat(_ message: String) {
        queue.async {
            guard case .connected(let p) = self.state else { return }
            self.audioSocket?.send(Packets.chat(callsign: self.identity.callsign, message: message),
                                   to: p.ip, port: p.audioPort)
        }
    }

    // MARK: Internals (all on `queue`)

    private func setState(_ new: State, _ reason: EndReason?) {
        state = new
        if new == .idle {
            if receiving { receiving = false; callbackQueue.async { self.onReceiving?(false) } }
            encoder = GSMEncoder()
            decoder = GSMDecoder()
        }
        callbackQueue.async { self.onState?(new, reason) }
    }

    private func sendSdes(_ p: Peer) {
        controlSocket?.send(Packets.sdes(callsign: identity.callsign, name: identity.name), to: p.ip, port: p.controlPort)
        lastSdesSent = now
    }

    private func sendBye(_ p: Peer) {
        controlSocket?.send(Packets.bye(), to: p.ip, port: p.controlPort)
    }

    private func becomeConnected(_ p: Peer, callsign: String, name: String) {
        lastHeard = now
        txSequence = 0
        setState(.connected(p), nil)
        callbackQueue.async { self.onRemoteStation?(callsign, name) }
        audioSocket?.send(Packets.info(identity.info), to: p.ip, port: p.audioPort)
    }

    private func controlReceived(_ data: Data, from ip: String) {
        let packet = Packets.classifyControl(data)
        switch state {
        case .connecting(let p) where p.ip == ip:
            switch packet {
            case .sdes(let call, let name): becomeConnected(p, callsign: call, name: name)
            case .bye: setState(.idle, .remote)
            case .other: break
            }
        case .connected(let p) where p.ip == ip:
            switch packet {
            case .sdes(let call, let name):
                lastHeard = now
                callbackQueue.async { self.onRemoteStation?(call, name) }
            case .bye: setState(.idle, .remote)
            case .other: break
            }
        case .idle:
            guard case .sdes(let call, let name) = packet else { return }
            let caller = Peer(ip: ip, basePort: incomingBasePort)
            if acceptIncoming {
                sendSdes(caller)
                becomeConnected(caller, callsign: call, name: name)
            } else {
                sendBye(caller)
            }
        default:
            // Busy with someone else: turn the caller away.
            if case .sdes = packet { sendBye(Peer(ip: ip, basePort: incomingBasePort)) }
        }
    }

    private func audioReceived(_ data: Data, from ip: String) {
        guard case .connected(let p) = state, p.ip == ip else { return }
        switch Packets.classifyAudio(data) {
        case .gsm(_, let frames):
            var pcm: [Int16] = []
            pcm.reserveCapacity(Packets.samplesPerPacket)
            for f in 0..<Packets.framesPerPacket {
                pcm += decoder.decode(frames[(f * 33)..<(f * 33 + 33)]) ?? [Int16](repeating: 0, count: 160)
            }
            lastAudio = now
            if !receiving {
                receiving = true
                callbackQueue.async { self.onReceiving?(true) }
            }
            callbackQueue.async { self.onAudio?(pcm) }
        case .info(let text):
            callbackQueue.async { self.onInfo?(text) }
        case .chat(let text):
            callbackQueue.async { self.onChat?(text) }
        case .unsupportedVoice, .other:
            break
        }
    }

    private func tick() {
        let t = now
        switch state {
        case .idle:
            break
        case .connecting(let p):
            if t - connectStarted > Self.connectTimeout {
                setState(.idle, .noAnswer)
            } else if t - lastSdesSent >= Self.connectRetryInterval {
                sendSdes(p)
            }
        case .connected(let p):
            if t - lastHeard > Self.silenceTimeout {
                sendBye(p)
                setState(.idle, .timedOut)
                return
            }
            if t - lastSdesSent >= Self.keepAliveInterval { sendSdes(p) }
            if receiving && t - lastAudio > 0.3 {
                receiving = false
                decoder = GSMDecoder()
                callbackQueue.async { self.onReceiving?(false) }
            }
        }
    }
}
