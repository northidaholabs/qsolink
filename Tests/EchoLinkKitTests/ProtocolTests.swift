import XCTest
@testable import EchoLinkKit

final class PacketTests: XCTestCase {
    func testByeIsTheKnown24Bytes() {
        let expected: [UInt8] = [0xC0, 201, 0, 1, 0, 0, 0, 0, 0xC1, 203, 0, 3, 0, 0, 0, 0, 7] + Array("jan2002".utf8)
        XCTAssertEqual([UInt8](Packets.bye()), expected)
        XCTAssertEqual(Packets.classifyControl(Packets.bye()), .bye)
    }

    func testSdesLayoutAndRoundTrip() {
        let p = [UInt8](Packets.sdes(callsign: "N0CALL", name: "Pat"))
        XCTAssertEqual(Array(p[0..<8]), [0xC0, 201, 0, 1, 0, 0, 0, 0])
        XCTAssertEqual(Array(p[8..<10]), [0xC1, 202])
        XCTAssertEqual(p.count % 4, 0)
        XCTAssertEqual((Int(p[10]) << 8 | Int(p[11]) + 1) * 4, p.count - 8)
        XCTAssertEqual(Array(p[16..<26]), [1, 8] + Array("CALLSIGN".utf8))
        XCTAssertEqual(p[26], 2)
        XCTAssertEqual(String(bytes: p[28..<(28 + Int(p[27]))], encoding: .ascii), "N0CALL         Pat")
        XCTAssertEqual(Packets.classifyControl(Data(p)), .sdes(callsign: "N0CALL", name: "Pat"))
    }

    func testVoicePacket() {
        let gsm = [UInt8](repeating: 0xD5, count: 132)
        let p = Packets.voice(sequence: 0x0102, gsm: gsm)
        XCTAssertEqual(p.count, 144)
        XCTAssertEqual([UInt8](p.prefix(4)), [0xC0, 3, 1, 2])
        XCTAssertEqual(Packets.classifyAudio(p), .gsm(sequence: 0x0102, frames: gsm))
    }

    func testInfoAndChat() {
        XCTAssertEqual(Packets.classifyAudio(Packets.info("Station N0CALL\nAnytown, ID")), .info("Station N0CALL\nAnytown, ID"))
        XCTAssertEqual(Packets.classifyAudio(Packets.chat(callsign: "N0CALL", message: "hello")), .chat("N0CALL>hello"))
        XCTAssertEqual(Packets.classifyAudio(Data("garbage".utf8)), .other)
    }
}

final class DirectoryTests: XCTestCase {
    func testRegistrationBytes() {
        let t = Calendar.current.date(from: DateComponents(year: 2026, month: 12, day: 7, hour: 7, minute: 5))!
        let d = DirectoryClient.registrationBytes(callsign: "n0call", password: "pw", presence: .online,
                                                  description: "Anytown, ID", time: t)
        XCTAssertEqual([UInt8](d), Array("lN0CALL".utf8) + [0xAC, 0xAC] + Array("pw\rONLINE3.38(07:05)\rAnytown, ID\r".utf8))
        let off = DirectoryClient.registrationBytes(callsign: "N0CALL", password: "pw", presence: .offline,
                                                    description: "x", time: t)
        XCTAssertEqual([UInt8](off), Array("lN0CALL".utf8) + [0xAC, 0xAC] + Array("pw\rOFF-V3.40\rx\r".utf8))
    }

    func testNotLoggedInReplyAsTheRealServerSendsIt() {
        // Captured from nasouth.echolink.org on 2026-12-07 (first two message entries).
        let reply = "@@@\n7\n \nNOT LOGGED IN                        \n    \n127.0.0.1\n \n                                     \n    \n127.0.0.1\n+++"
        XCTAssertThrowsError(try DirectoryClient.parseListing(Data(reply.utf8))) {
            XCTAssertEqual($0 as? DirectoryError, .notLoggedIn)
        }
    }

    func testListing() throws {
        let reply = "@@@\n4\n \nWelcome\n    \n127.0.0.1\n*ECHOTEST*\nConference [BUSY 07:01]\n9999\n10.0.0.1\nW1DEMO-R\nSample City, CT [ON 06:59]\n123456\n10.0.0.2\nN0CALL\nAnytown [x] ID [ON 07:02]\n654321\n10.0.0.3\n+++"
        let l = try DirectoryClient.parseListing(Data(reply.utf8))
        XCTAssertEqual(l.message, "Welcome")
        XCTAssertEqual(l.stations.map(\.callsign), ["*ECHOTEST*", "W1DEMO-R", "N0CALL"])
        XCTAssertEqual(l.stations.map(\.kind), [.conference, .repeater, .user])
        XCTAssertEqual(l.stations[0].status, .busy)
        XCTAssertEqual(l.stations[1].status, .online)
        XCTAssertEqual(l.stations[1].time, "06:59")
        XCTAssertEqual(l.stations[1].nodeID, 123456)
        XCTAssertEqual(l.stations[2].description, "Anytown [x] ID")
        XCTAssertEqual(l.stations[2].ip, "10.0.0.3")
    }

    func testGarbageIsRejected() {
        XCTAssertThrowsError(try DirectoryClient.parseListing(Data("HTTP/1.1 400".utf8)))
    }
}

/// Two stations on this machine, on test ports, having a real contact over UDP.
final class LoopbackTests: XCTestCase {
    func testConnectTalkChatAndHangUp() throws {
        let q = DispatchQueue(label: "test.callbacks")
        let a = EchoLinkNode(identity: .init(callsign: "TEST1", name: "Alice", info: "Station TEST1"),
                             basePort: 25198, callbackQueue: q)
        let b = EchoLinkNode(identity: .init(callsign: "TEST2", name: "Bob", info: "Station TEST2\nSecond line"),
                             basePort: 26198, incomingBasePort: 25198, callbackQueue: q)
        b.setAcceptIncoming(true)
        try a.start()
        try b.start()
        defer { a.stop(); b.stop() }

        let aConnected = expectation(description: "A connected")
        let bConnected = expectation(description: "B connected")
        let aSawRemote = expectation(description: "A learned who answered")
        let aGotInfo = expectation(description: "A got B's info")
        let bGotChat = expectation(description: "B got chat")
        let bGotAudio = expectation(description: "B got audio")
        let bEnded = expectation(description: "B saw the hang-up")
        aSawRemote.assertForOverFulfill = false
        bGotAudio.assertForOverFulfill = false

        var received: [Int16] = []
        a.onState = { s, _ in if case .connected = s { aConnected.fulfill() } }
        a.onRemoteStation = { call, name in
            XCTAssertEqual(call, "TEST2"); XCTAssertEqual(name, "Bob"); aSawRemote.fulfill()
        }
        a.onInfo = { XCTAssertEqual($0, "Station TEST2\nSecond line"); aGotInfo.fulfill() }
        b.onState = { s, reason in
            if case .connected = s { bConnected.fulfill() }
            if s == .idle { XCTAssertEqual(reason, .remote); bEnded.fulfill() }
        }
        b.onChat = { XCTAssertEqual($0, "TEST1>hello there"); bGotChat.fulfill() }
        b.onAudio = { received += $0; if received.count >= 640 * 10 { bGotAudio.fulfill() } }

        a.connect(to: Peer(ip: "127.0.0.1", basePort: 26198))
        wait(for: [aConnected, bConnected, aSawRemote, aGotInfo], timeout: 5)

        a.sendChat("hello there")
        var sent: [Int16] = []
        for p in 0..<10 {
            let block = (0..<640).map { n in Int16(8000 * sin(2 * Double.pi * 700 * Double(p * 640 + n) / 8000)) }
            sent += block
            a.sendAudio(block)
        }
        wait(for: [bGotChat, bGotAudio], timeout: 5)

        func rms(_ x: ArraySlice<Int16>) -> Double { sqrt(x.reduce(0.0) { $0 + Double($1) * Double($1) } / Double(x.count)) }
        let ratio = q.sync { rms(received[1600..<6400]) } / rms(sent[1600..<6400])
        XCTAssertGreaterThan(ratio, 0.6)
        XCTAssertLessThan(ratio, 1.6)

        a.disconnect()
        wait(for: [bEnded], timeout: 5)
    }

    func testCallerIsTurnedAwayWhenNotAccepting() throws {
        let q = DispatchQueue(label: "test.callbacks2")
        let a = EchoLinkNode(identity: .init(callsign: "TEST1", name: "A", info: ""), basePort: 27198, callbackQueue: q)
        let b = EchoLinkNode(identity: .init(callsign: "TEST2", name: "B", info: ""), basePort: 28198,
                             incomingBasePort: 27198, callbackQueue: q)
        try a.start()
        try b.start()
        defer { a.stop(); b.stop() }
        let refused = expectation(description: "refused")
        a.onState = { s, reason in if s == .idle { XCTAssertEqual(reason, .remote); refused.fulfill() } }
        a.connect(to: Peer(ip: "127.0.0.1", basePort: 28198))
        wait(for: [refused], timeout: 5)
    }
}
