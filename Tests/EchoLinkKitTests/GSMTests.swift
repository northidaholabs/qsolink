import XCTest
@testable import EchoLinkKit

final class GSMTests: XCTestCase {
    func testRoundTripKeepsSignal() {
        let enc = GSMEncoder(), dec = GSMDecoder()
        var input: [Int16] = [], output: [Int16] = []
        for n in 0..<(160 * 50) {
            let t = Double(n) / 8000
            input.append(Int16(6000 * sin(2 * .pi * 440 * t) + 3000 * sin(2 * .pi * 1200 * t)))
        }
        for f in 0..<50 {
            let frame = enc.encode(Array(input[(f * 160)..<(f * 160 + 160)]))
            XCTAssertEqual(frame.count, 33)
            XCTAssertEqual(frame[0] >> 4, 0xD)
            output += dec.decode(frame[...])!
        }
        // Compare energy after the codec settles; a working codec keeps level within a few dB.
        func rms(_ a: ArraySlice<Int16>) -> Double { sqrt(a.reduce(0.0) { $0 + Double($1) * Double($1) } / Double(a.count)) }
        let ratio = rms(output[1600...]) / rms(input[1600...])
        XCTAssertGreaterThan(ratio, 0.6)
        XCTAssertLessThan(ratio, 1.6)
    }

    func testRejectsNonGSMFrame() {
        XCTAssertNil(GSMDecoder().decode([UInt8](repeating: 0, count: 33)[...]))
    }
}
