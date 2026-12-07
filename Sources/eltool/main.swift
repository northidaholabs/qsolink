// Developer tool: codec checks against other implementations.
//   eltool encode in.s16le out.gsm     (8 kHz mono signed 16-bit little-endian)
//   eltool decode in.gsm out.s16le
//   eltool links page.html -            (parse a saved echolink.org/links.jsp page)

import Foundation
import EchoLinkKit

func readSamples(_ path: String) throws -> [Int16] {
    let data = try Data(contentsOf: URL(fileURLWithPath: path))
    return data.withUnsafeBytes { raw in
        Array(raw.bindMemory(to: Int16.self)).map { Int16(littleEndian: $0) }
    }
}

func writeSamples(_ samples: [Int16], _ path: String) throws {
    var data = Data(capacity: samples.count * 2)
    for s in samples { withUnsafeBytes(of: s.littleEndian) { data.append(contentsOf: $0) } }
    try data.write(to: URL(fileURLWithPath: path))
}

let args = CommandLine.arguments
guard args.count == 4 else {
    FileHandle.standardError.write("usage: eltool encode|decode <in> <out>\n".data(using: .utf8)!)
    exit(2)
}

do {
    switch args[1] {
    case "encode":
        let pcm = try readSamples(args[2])
        let enc = GSMEncoder()
        var out = Data()
        var i = 0
        while i + 160 <= pcm.count {
            out.append(contentsOf: enc.encode(Array(pcm[i..<(i + 160)])))
            i += 160
        }
        try out.write(to: URL(fileURLWithPath: args[3]))
        print("encoded \(i / 160) frames")
    case "decode":
        let bytes = [UInt8](try Data(contentsOf: URL(fileURLWithPath: args[2])))
        let dec = GSMDecoder()
        var pcm: [Int16] = []
        var i = 0
        var bad = 0
        while i + 33 <= bytes.count {
            if let s = dec.decode(bytes[i..<(i + 33)]) { pcm += s } else { bad += 1 }
            i += 33
        }
        try writeSamples(pcm, args[3])
        print("decoded \(pcm.count / 160) frames, \(bad) rejected")
    case "links":
        let links = LinkStatusPage.parse(try String(contentsOfFile: args[2], encoding: .utf8))
        print("\(links.count) links, other pages at offsets \(LinkStatusPage.offsets(try String(contentsOfFile: args[2], encoding: .utf8)))")
        for l in links.prefix(3) { print(l) }
    default:
        exit(2)
    }
} catch {
    FileHandle.standardError.write("error: \(error)\n".data(using: .utf8)!)
    exit(1)
}
