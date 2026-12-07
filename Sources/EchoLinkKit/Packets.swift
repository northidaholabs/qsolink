// EchoLink wire formats for the two UDP channels.
// Control (port 5199) carries RTCP-style SDES and BYE packets, with RTP version 3.
// Audio (port 5198) carries voice packets and "oNDATA" text packets.

import Foundation

public enum Packets {
    static let rtcpRR: UInt8 = 201
    static let rtcpSDES: UInt8 = 202
    static let rtcpBYE: UInt8 = 203

    /// Empty receiver report that leads every control packet.
    private static let rrHeader: [UInt8] = [0xC0, rtcpRR, 0x00, 0x01, 0, 0, 0, 0]

    // MARK: Control channel

    public static func sdes(callsign: String, name: String) -> Data {
        var chunk: [UInt8] = [0xC1, rtcpSDES, 0, 0, 0, 0, 0, 0]
        func item(_ type: UInt8, _ text: String) {
            let bytes = Array((text.data(using: .isoLatin1, allowLossyConversion: true) ?? Data()).prefix(255))
            chunk.append(type)
            chunk.append(UInt8(bytes.count))
            chunk.append(contentsOf: bytes)
        }
        let padded = callsign.count < 15 ? callsign.padding(toLength: 15, withPad: " ", startingAt: 0) : callsign
        item(1, "CALLSIGN")
        item(2, padded + name)
        item(3, "CALLSIGN")
        item(4, "08:30")
        chunk.append(0)
        chunk.append(0)
        while chunk.count % 4 != 0 { chunk.append(0) }
        let words = chunk.count / 4 - 1
        chunk[2] = UInt8(words >> 8)
        chunk[3] = UInt8(words & 0xFF)
        return Data(rrHeader + chunk)
    }

    public static func bye() -> Data {
        Data(rrHeader + [0xC1, rtcpBYE, 0x00, 0x03, 0, 0, 0, 0, 0x07] + Array("jan2002".utf8))
    }

    public enum Control: Equatable {
        case sdes(callsign: String, name: String)
        case bye
        case other
    }

    public static func classifyControl(_ data: Data) -> Control {
        let b = [UInt8](data)
        guard b.count >= 4 else { return .other }
        let version = b[0] >> 6
        guard version == 3 || version == 1, b[0] & 0x20 == 0, b[1] == 200 || b[1] == rtcpRR else { return .other }

        var sdes: Control?
        var sawBye = false
        var off = 0
        while off + 4 <= b.count {
            if off > 0 && b[off] >> 6 != 3 { break }
            let length = (Int(b[off + 2]) << 8 | Int(b[off + 3])) * 4 + 4
            let end = min(off + length, b.count)
            if b[off + 1] == rtcpBYE { sawBye = true }
            if b[off + 1] == rtcpSDES, sdes == nil, b[off] & 0x1F > 0 {
                sdes = parseSdesChunk(Array(b[off..<end]))
            }
            off += length
        }
        if sawBye { return .bye }
        return sdes ?? .other
    }

    private static func parseSdesChunk(_ c: [UInt8]) -> Control {
        var i = 8
        var nameItem = ""
        while i + 2 <= c.count {
            let type = c[i]
            if type == 0 { break }
            let len = Int(c[i + 1])
            guard i + 2 + len <= c.count else { break }
            if type == 2 {
                nameItem = String(data: Data(c[(i + 2)..<(i + 2 + len)]), encoding: .isoLatin1) ?? ""
            }
            i += 2 + len
        }
        let parts = nameItem.split(maxSplits: 1, omittingEmptySubsequences: true, whereSeparator: { $0.isWhitespace })
        let call = parts.first.map { sanitizeCallsign(String($0)) } ?? ""
        let name = parts.count > 1 ? parts[1].trimmingCharacters(in: .whitespacesAndNewlines) : ""
        return .sdes(callsign: call, name: name)
    }

    static func sanitizeCallsign(_ s: String) -> String {
        String(s.unicodeScalars.filter {
            ($0.value < 128 && CharacterSet.alphanumerics.contains($0)) || "-/*_".unicodeScalars.contains($0)
        }.prefix(32).map(Character.init))
    }

    // MARK: Audio channel

    public static let framesPerPacket = 4
    public static let samplesPerPacket = 640
    static let voiceHeader = 12
    static let gsmPayloadType: UInt8 = 3

    public static func voice(sequence: UInt16, gsm: [UInt8]) -> Data {
        var d = Data([0xC0, gsmPayloadType, UInt8(sequence >> 8), UInt8(sequence & 0xFF), 0, 0, 0, 0, 0, 0, 0, 0])
        d.append(contentsOf: gsm)
        return d
    }

    public static func info(_ text: String) -> Data {
        var d = Data("oNDATA\r".utf8)
        d.append(text.replacingOccurrences(of: "\n", with: "\r").data(using: .isoLatin1, allowLossyConversion: true) ?? Data())
        d.append(0)
        return d
    }

    public static func chat(callsign: String, message: String) -> Data {
        var d = Data("oNDATA".utf8)
        d.append("\(callsign)>\(message)\r\n".data(using: .isoLatin1, allowLossyConversion: true) ?? Data())
        d.append(0)
        return d
    }

    public enum Audio: Equatable {
        case gsm(sequence: UInt16, frames: [UInt8])
        case unsupportedVoice(payloadType: UInt8)
        case info(String)
        case chat(String)
        case other
    }

    public static func classifyAudio(_ data: Data) -> Audio {
        let b = [UInt8](data)
        guard let first = b.first else { return .other }
        if first == 0xC0 {
            guard b.count >= voiceHeader else { return .other }
            guard b[1] == gsmPayloadType else { return .unsupportedVoice(payloadType: b[1]) }
            guard b.count >= voiceHeader + framesPerPacket * 33 else { return .other }
            let seq = UInt16(b[2]) << 8 | UInt16(b[3])
            return .gsm(sequence: seq, frames: Array(b[voiceHeader..<(voiceHeader + framesPerPacket * 33)]))
        }
        guard b.count >= 7, Array(b[1...5]) == Array("NDATA".utf8) else { return .other }
        let isInfo = b[6] == 0x0D
        let start = isInfo ? 7 : 6
        guard let nul = b[start...].firstIndex(of: 0) else { return .other }
        let text = (String(data: Data(b[start..<nul]), encoding: .isoLatin1) ?? "")
            .replacingOccurrences(of: "\r\n", with: "\n")
            .replacingOccurrences(of: "\r", with: "\n")
        return isInfo ? .info(text) : .chat(text.trimmingCharacters(in: .newlines))
    }
}
