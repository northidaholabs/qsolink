// GSM 06.10 full-rate speech codec (13 kbit/s, 160 samples -> 33 bytes).
// Written from the published algorithm (ETSI EN 300 961). Fixed-point maths is
// done in Int with explicit 16-bit saturation, matching the reference behaviour.

import Foundation

enum G {
    @inline(__always) static func sat(_ x: Int) -> Int { x > 32767 ? 32767 : (x < -32768 ? -32768 : x) }
    @inline(__always) static func lsat(_ x: Int) -> Int {
        x > 2147483647 ? 2147483647 : (x < -2147483648 ? -2147483648 : x)
    }
    @inline(__always) static func add(_ a: Int, _ b: Int) -> Int { sat(a + b) }
    @inline(__always) static func sub(_ a: Int, _ b: Int) -> Int { sat(a - b) }
    @inline(__always) static func mult(_ a: Int, _ b: Int) -> Int {
        (a == -32768 && b == -32768) ? 32767 : (a * b) >> 15
    }
    @inline(__always) static func multR(_ a: Int, _ b: Int) -> Int {
        (a == -32768 && b == -32768) ? 32767 : (a * b + 16384) >> 15
    }
    @inline(__always) static func abs(_ a: Int) -> Int { a < 0 ? (a == -32768 ? 32767 : -a) : a }
    @inline(__always) static func word(_ a: Int) -> Int { Int(Int16(truncatingIfNeeded: a)) }

    /// Left shifts needed to normalise a non-zero 32-bit value.
    static func norm(_ value: Int) -> Int {
        var a = value
        if a < 0 {
            if a <= -1073741824 { return 0 }
            a = ~a
        }
        if a == 0 { return 31 }
        return UInt32(truncatingIfNeeded: a).leadingZeroBitCount - 1
    }

    /// 15-bit fractional division, 0 <= num <= denum.
    static func div(_ num: Int, _ denum: Int) -> Int {
        if num == 0 { return 0 }
        var d = 0
        var n = num
        for _ in 0..<15 {
            d <<= 1
            n <<= 1
            if n >= denum { n -= denum; d += 1 }
        }
        return d
    }

    static func asr(_ a: Int, _ n: Int) -> Int {
        if n >= 16 { return a < 0 ? -1 : 0 }
        if n <= -16 { return 0 }
        if n < 0 { return word(a << -n) }
        return a >> n
    }
    static func asl(_ a: Int, _ n: Int) -> Int {
        if n >= 16 { return 0 }
        if n <= -16 { return a < 0 ? -1 : 0 }
        if n < 0 { return asr(a, -n) }
        return word(a << n)
    }

    static let A: [Int] = [20480, 20480, 20480, 20480, 13964, 15360, 8534, 9036]
    static let B: [Int] = [0, 0, 2048, -2560, 94, -1792, -341, -1144]
    static let MIC: [Int] = [-32, -32, -16, -16, -8, -8, -4, -4]
    static let MAC: [Int] = [31, 31, 15, 15, 7, 7, 3, 3]
    static let INVA: [Int] = [13107, 13107, 13107, 13107, 19223, 17476, 31454, 29708]
    static let DLB: [Int] = [6554, 16384, 26214, 32767]
    static let QLB: [Int] = [3277, 11469, 21299, 32767]
    static let H: [Int] = [-134, -374, 0, 2054, 5741, 8192, 5741, 2054, 0, -374, -134]
    static let NRFAC: [Int] = [29128, 26215, 23832, 21846, 20165, 18725, 17476, 16384]
    static let FAC: [Int] = [18431, 20479, 22527, 24575, 26623, 28671, 30719, 32767]

    // MARK: shared short-term pieces

    static func decodeLAR(_ larc: [Int]) -> [Int] {
        var out = [Int](repeating: 0, count: 8)
        for i in 0..<8 {
            var t = add(larc[i], MIC[i]) << 10
            t = sub(t, B[i] << 1)
            t = multR(INVA[i], t)
            out[i] = add(t, t)
        }
        return out
    }

    /// Interpolated LARs for the four segments of a frame, converted to reflection coefficients.
    static func reflection(prev: [Int], cur: [Int], segment: Int) -> [Int] {
        var rp = [Int](repeating: 0, count: 8)
        for i in 0..<8 {
            var lar: Int
            switch segment {
            case 0: lar = add(add(prev[i] >> 2, cur[i] >> 2), prev[i] >> 1)
            case 1: lar = add(prev[i] >> 1, cur[i] >> 1)
            case 2: lar = add(add(prev[i] >> 2, cur[i] >> 2), cur[i] >> 1)
            default: lar = cur[i]
            }
            var t = abs(lar)
            if t < 11059 { t <<= 1 } else if t < 20070 { t += 11059 } else { t = add(t >> 2, 26112) }
            rp[i] = lar < 0 ? -t : t
        }
        return rp
    }

    static let segments: [(start: Int, count: Int)] = [(0, 13), (13, 14), (27, 13), (40, 120)]

    // MARK: RPE pieces shared by encoder and decoder

    static func expMant(_ xmaxc: Int) -> (exp: Int, mant: Int) {
        var exp = 0
        if xmaxc > 15 { exp = (xmaxc >> 3) - 1 }
        var mant = xmaxc - (exp << 3)
        if mant == 0 {
            exp = -4
            mant = 7
        } else {
            while mant <= 7 {
                mant = (mant << 1) | 1
                exp -= 1
            }
            mant -= 8
        }
        return (exp, mant)
    }

    static func inverseAPCM(_ xMc: ArraySlice<Int>, exp: Int, mant: Int) -> [Int] {
        let t1 = FAC[mant]
        let t2 = sub(6, exp)
        let t3 = asl(1, sub(t2, 1))
        var out = [Int](repeating: 0, count: 13)
        var i = 0
        for c in xMc {
            var t = (c << 1) - 7
            t <<= 12
            t = multR(t1, t)
            t = add(t, t3)
            out[i] = asr(t, t2)
            i += 1
        }
        return out
    }
}

/// One coded frame, unpacked.
struct GSMFrame {
    var LARc = [Int](repeating: 0, count: 8)
    var Nc = [Int](repeating: 0, count: 4)
    var bc = [Int](repeating: 0, count: 4)
    var Mc = [Int](repeating: 0, count: 4)
    var xmaxc = [Int](repeating: 0, count: 4)
    var xMc = [Int](repeating: 0, count: 52)

    static let larBits = [6, 6, 5, 5, 4, 4, 3, 3]

    func pack() -> [UInt8] {
        var out = [UInt8](repeating: 0, count: 33)
        var pos = 0
        func put(_ value: Int, _ bits: Int) {
            for b in stride(from: bits - 1, through: 0, by: -1) {
                if (value >> b) & 1 == 1 { out[pos >> 3] |= UInt8(0x80 >> (pos & 7)) }
                pos += 1
            }
        }
        put(0xD, 4)
        for i in 0..<8 { put(LARc[i], GSMFrame.larBits[i]) }
        for k in 0..<4 {
            put(Nc[k], 7); put(bc[k], 2); put(Mc[k], 2); put(xmaxc[k], 6)
            for i in 0..<13 { put(xMc[k * 13 + i], 3) }
        }
        return out
    }

    init() {}

    init?(bytes: ArraySlice<UInt8>) {
        guard bytes.count == 33 else { return nil }
        let b = Array(bytes)
        guard b[0] >> 4 == 0xD else { return nil }
        var pos = 4
        func get(_ bits: Int) -> Int {
            var v = 0
            for _ in 0..<bits {
                v = (v << 1) | Int((b[pos >> 3] >> (7 - UInt8(pos & 7))) & 1)
                pos += 1
            }
            return v
        }
        for i in 0..<8 { LARc[i] = get(GSMFrame.larBits[i]) }
        for k in 0..<4 {
            Nc[k] = get(7); bc[k] = get(2); Mc[k] = get(2); xmaxc[k] = get(6)
            for i in 0..<13 { xMc[k * 13 + i] = get(3) }
        }
    }
}

public final class GSMEncoder {
    public static let samplesPerFrame = 160
    public static let bytesPerFrame = 33

    private var dp0 = [Int](repeating: 0, count: 280)
    private var e = [Int](repeating: 0, count: 50)
    private var z1 = 0
    private var Lz2 = 0
    private var mp = 0
    private var u = [Int](repeating: 0, count: 8)
    private var LARpp = [[Int]](repeating: [Int](repeating: 0, count: 8), count: 2)
    private var j = 0

    public init() {}

    /// Encode exactly 160 samples of 8 kHz signed 16-bit audio into one 33-byte frame.
    public func encode(_ pcm: [Int16]) -> [UInt8] {
        precondition(pcm.count == 160)
        var f = GSMFrame()
        var so = preprocess(pcm)
        f.LARc = lpc(&so)
        shortTermAnalysis(f.LARc, &so)

        for k in 0..<4 {
            let base = 120 + k * 40
            let d = so[(k * 40)..<(k * 40 + 40)]
            let (Nc, bc) = ltpParameters(d, base)
            f.Nc[k] = Nc
            f.bc[k] = bc
            let bp = G.QLB[bc]
            for i in 0..<40 {
                let dpp = G.multR(bp, dp0[base + i - Nc])
                dp0[base + i] = dpp
                e[5 + i] = G.sub(d[d.startIndex + i], dpp)
            }
            let (xmaxc, Mc, xMc) = rpeEncode()
            f.xmaxc[k] = xmaxc
            f.Mc[k] = Mc
            for i in 0..<13 { f.xMc[k * 13 + i] = xMc[i] }
            for i in 0..<40 { dp0[base + i] = G.add(e[5 + i], dp0[base + i]) }
        }
        for i in 0..<120 { dp0[i] = dp0[i + 160] }
        return f.pack()
    }

    private func preprocess(_ s: [Int16]) -> [Int] {
        var so = [Int](repeating: 0, count: 160)
        for k in 0..<160 {
            let SO = (Int(s[k]) >> 3) << 2
            let s1 = SO - z1
            z1 = SO
            var Ls2 = s1 << 15
            let msp = Lz2 >> 15
            let lsp = Lz2 - (msp << 15)
            Ls2 += G.multR(lsp, 32735)
            Lz2 = G.lsat(msp * 32735 + Ls2)
            let Lt = G.lsat(Lz2 + 16384)
            let m = G.multR(mp, -28180)
            mp = G.word(Lt >> 15)
            so[k] = G.add(mp, m)
        }
        return so
    }

    private func lpc(_ s: inout [Int]) -> [Int] {
        // Autocorrelation
        var smax = 0
        for v in s { smax = max(smax, G.abs(v)) }
        let scal = smax == 0 ? 0 : 4 - G.norm(smax << 16)
        if scal > 0 {
            let f = 16384 >> (scal - 1)
            for k in 0..<160 { s[k] = G.multR(s[k], f) }
        }
        var LACF = [Int](repeating: 0, count: 9)
        for k in 0...8 {
            var acc = 0
            for i in k..<160 { acc += s[i] * s[i - k] }
            LACF[k] = acc << 1
        }
        if scal > 0 { for k in 0..<160 { s[k] = G.word(s[k] << scal) } }

        // Reflection coefficients (Schur recursion)
        var r = [Int](repeating: 0, count: 8)
        if LACF[0] != 0 {
            let t = G.norm(LACF[0])
            var ACF = [Int](repeating: 0, count: 9)
            for i in 0...8 { ACF[i] = G.word((LACF[i] << t) >> 16) }
            var K = [Int](repeating: 0, count: 9)
            for i in 1...7 { K[i] = ACF[i] }
            var P = ACF
            for n in 1...8 {
                let t1 = G.abs(P[1])
                if P[0] < t1 { break }
                var rn = G.div(t1, P[0])
                if P[1] > 0 { rn = -rn }
                r[n - 1] = rn
                if n == 8 { break }
                P[0] = G.add(P[0], G.multR(P[1], rn))
                for m in 1...(8 - n) {
                    let pm1 = P[m + 1]
                    P[m] = G.add(pm1, G.multR(K[m], rn))
                    K[m] = G.add(K[m], G.multR(pm1, rn))
                }
            }
        }

        // Log area ratios, quantised
        var larc = [Int](repeating: 0, count: 8)
        for i in 0..<8 {
            var t = G.abs(r[i])
            if t < 22118 { t >>= 1 } else if t < 31130 { t -= 11059 } else { t -= 26112; t <<= 2 }
            let lar = r[i] < 0 ? -t : t
            var q = G.mult(G.A[i], lar)
            q = G.add(q, G.B[i])
            q = G.add(q, 256)
            q >>= 9
            larc[i] = q > G.MAC[i] ? G.MAC[i] - G.MIC[i] : (q < G.MIC[i] ? 0 : q - G.MIC[i])
        }
        return larc
    }

    private func shortTermAnalysis(_ larc: [Int], _ s: inout [Int]) {
        let cur = G.decodeLAR(larc)
        LARpp[j] = cur
        j ^= 1
        let prev = LARpp[j]
        for (seg, range) in G.segments.enumerated() {
            let rp = G.reflection(prev: prev, cur: cur, segment: seg)
            for k in range.start..<(range.start + range.count) {
                var di = s[k]
                var sav = di
                for i in 0..<8 {
                    let ui = u[i]
                    u[i] = sav
                    sav = G.add(ui, G.multR(rp[i], di))
                    di = G.add(di, G.multR(rp[i], ui))
                }
                s[k] = di
            }
        }
    }

    private func ltpParameters(_ d: ArraySlice<Int>, _ base: Int) -> (Int, Int) {
        let d0 = d.startIndex
        var dmax = 0
        for v in d { dmax = max(dmax, G.abs(v)) }
        var scal = 0
        if dmax != 0 {
            let t = G.norm(dmax << 16)
            scal = t > 6 ? 0 : 6 - t
        }
        var wt = [Int](repeating: 0, count: 40)
        for k in 0..<40 { wt[k] = d[d0 + k] >> scal }

        var Lmax = 0
        var Nc = 40
        for lambda in 40...120 {
            var acc = 0
            for k in 0..<40 { acc += wt[k] * dp0[base + k - lambda] }
            if acc > Lmax { Nc = lambda; Lmax = acc }
        }
        Lmax <<= 1
        Lmax >>= (6 - scal)

        var Lpower = 0
        for k in 0..<40 {
            let t = dp0[base + k - Nc] >> 3
            Lpower += t * t
        }
        Lpower <<= 1

        if Lmax <= 0 { return (Nc, 0) }
        if Lmax >= Lpower { return (Nc, 3) }
        let t = G.norm(Lpower)
        let R = G.word((Lmax << t) >> 16)
        let S = G.word((Lpower << t) >> 16)
        var bc = 0
        while bc <= 2 {
            if R <= G.mult(S, G.DLB[bc]) { break }
            bc += 1
        }
        return (Nc, bc)
    }

    /// RPE-encodes e[5..<45] and replaces it with the locally decoded residual.
    private func rpeEncode() -> (Int, Int, [Int]) {
        // Weighting filter; e[0..<5] and e[45..<50] stay zero.
        var x = [Int](repeating: 0, count: 40)
        for k in 0..<40 {
            var acc = 4096
            for i in 0...10 where G.H[i] != 0 { acc += e[k + i] * G.H[i] }
            x[k] = G.sat(acc >> 13)
        }

        // Grid selection
        var EM = 0
        var Mc = 0
        for m in 0...3 {
            var acc = 0
            for i in 0...12 {
                let t = x[m + 3 * i] >> 2
                acc += t * t
            }
            acc <<= 1
            if acc > EM { Mc = m; EM = acc }
        }
        var xM = [Int](repeating: 0, count: 13)
        for i in 0...12 { xM[i] = x[Mc + 3 * i] }

        // APCM quantisation
        var xmax = 0
        for v in xM { xmax = max(xmax, G.abs(v)) }
        var exp = 0
        var t = xmax >> 9
        var itest = false
        for _ in 0...5 {
            if t <= 0 { itest = true }
            t >>= 1
            if !itest { exp += 1 }
        }
        let xmaxc = G.add(xmax >> (exp + 5), exp << 3)
        let (e2, mant) = G.expMant(xmaxc)
        let t1 = 6 - e2
        let t2 = G.NRFAC[mant]
        var xMc = [Int](repeating: 0, count: 13)
        for i in 0...12 {
            var q = G.word(xM[i] << t1)
            q = G.mult(q, t2)
            q >>= 12
            xMc[i] = q + 4
        }

        // Local decode back into e
        let xMp = G.inverseAPCM(xMc[...], exp: e2, mant: mant)
        for i in 0..<40 { e[5 + i] = 0 }
        for i in 0...12 { e[5 + Mc + 3 * i] = xMp[i] }
        return (xmaxc, Mc, xMc)
    }
}

public final class GSMDecoder {
    private var dp0 = [Int](repeating: 0, count: 280)
    private var v = [Int](repeating: 0, count: 9)
    private var LARpp = [[Int]](repeating: [Int](repeating: 0, count: 8), count: 2)
    private var j = 0
    private var nrp = 40
    private var msr = 0

    public init() {}

    /// Decode one 33-byte frame into 160 samples. Returns nil if the frame is not GSM.
    public func decode(_ frame: ArraySlice<UInt8>) -> [Int16]? {
        guard let f = GSMFrame(bytes: frame) else { return nil }
        var wt = [Int](repeating: 0, count: 160)
        for k in 0..<4 {
            let (exp, mant) = G.expMant(f.xmaxc[k])
            let xMp = G.inverseAPCM(f.xMc[(k * 13)..<(k * 13 + 13)], exp: exp, mant: mant)
            var erp = [Int](repeating: 0, count: 40)
            for i in 0...12 {
                let idx = f.Mc[k] + 3 * i
                if idx < 40 { erp[idx] = xMp[i] }
            }
            let Ncr = f.Nc[k]
            let Nr = (Ncr < 40 || Ncr > 120) ? nrp : Ncr
            nrp = Nr
            let brp = G.QLB[f.bc[k]]
            for i in 0..<40 {
                dp0[120 + i] = G.add(erp[i], G.multR(brp, dp0[120 + i - Nr]))
                wt[k * 40 + i] = dp0[120 + i]
            }
            for i in 0..<120 { dp0[i] = dp0[i + 40] }
        }

        // Short-term synthesis
        let cur = G.decodeLAR(f.LARc)
        LARpp[j] = cur
        j ^= 1
        let prev = LARpp[j]
        var out = [Int16](repeating: 0, count: 160)
        for (seg, range) in G.segments.enumerated() {
            let rrp = G.reflection(prev: prev, cur: cur, segment: seg)
            for k in range.start..<(range.start + range.count) {
                var sri = wt[k]
                for i in stride(from: 7, through: 0, by: -1) {
                    sri = G.sub(sri, G.multR(rrp[i], v[i]))
                    v[i + 1] = G.add(v[i], G.multR(rrp[i], sri))
                }
                v[0] = sri
                // De-emphasis, upscale, truncate
                msr = G.add(sri, G.multR(msr, 28180))
                out[k] = Int16(truncatingIfNeeded: G.add(msr, msr) & 0xFFF8)
            }
        }
        return out
    }
}
