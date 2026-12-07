//! GSM 06.10 full-rate speech codec (13 kbit/s, 160 samples -> 33 bytes).
//!
//! Written from the published algorithm (ETSI EN 300 961). Fixed-point maths is done in `i64`
//! with explicit 16-bit saturation, matching the reference behaviour.

pub const SAMPLES_PER_FRAME: usize = 160;
pub const BYTES_PER_FRAME: usize = 33;

fn sat(x: i64) -> i64 {
    x.clamp(-32768, 32767)
}
fn lsat(x: i64) -> i64 {
    x.clamp(-2147483648, 2147483647)
}
fn add(a: i64, b: i64) -> i64 {
    sat(a + b)
}
fn sub(a: i64, b: i64) -> i64 {
    sat(a - b)
}
fn mult(a: i64, b: i64) -> i64 {
    if a == -32768 && b == -32768 { 32767 } else { (a * b) >> 15 }
}
fn mult_r(a: i64, b: i64) -> i64 {
    if a == -32768 && b == -32768 { 32767 } else { (a * b + 16384) >> 15 }
}
fn gabs(a: i64) -> i64 {
    if a < 0 { if a == -32768 { 32767 } else { -a } } else { a }
}
fn word(a: i64) -> i64 {
    a as i16 as i64
}

/// Left shifts needed to normalise a non-zero 32-bit value.
fn norm(value: i64) -> i64 {
    let mut a = value;
    if a < 0 {
        if a <= -1073741824 {
            return 0;
        }
        a = !a;
    }
    if a == 0 {
        return 31;
    }
    (a as u32).leading_zeros() as i64 - 1
}

/// 15-bit fractional division, 0 <= num <= denum.
fn div(num: i64, denum: i64) -> i64 {
    if num == 0 {
        return 0;
    }
    let (mut d, mut n) = (0, num);
    for _ in 0..15 {
        d <<= 1;
        n <<= 1;
        if n >= denum {
            n -= denum;
            d += 1;
        }
    }
    d
}

fn asr(a: i64, n: i64) -> i64 {
    if n >= 16 {
        return if a < 0 { -1 } else { 0 };
    }
    if n <= -16 {
        return 0;
    }
    if n < 0 { word(a << -n) } else { a >> n }
}

fn asl(a: i64, n: i64) -> i64 {
    if n >= 16 {
        return 0;
    }
    if n <= -16 {
        return if a < 0 { -1 } else { 0 };
    }
    if n < 0 { asr(a, -n) } else { word(a << n) }
}

const A: [i64; 8] = [20480, 20480, 20480, 20480, 13964, 15360, 8534, 9036];
const B: [i64; 8] = [0, 0, 2048, -2560, 94, -1792, -341, -1144];
const MIC: [i64; 8] = [-32, -32, -16, -16, -8, -8, -4, -4];
const MAC: [i64; 8] = [31, 31, 15, 15, 7, 7, 3, 3];
const INVA: [i64; 8] = [13107, 13107, 13107, 13107, 19223, 17476, 31454, 29708];
const DLB: [i64; 4] = [6554, 16384, 26214, 32767];
const QLB: [i64; 4] = [3277, 11469, 21299, 32767];
const H: [i64; 11] = [-134, -374, 0, 2054, 5741, 8192, 5741, 2054, 0, -374, -134];
const NRFAC: [i64; 8] = [29128, 26215, 23832, 21846, 20165, 18725, 17476, 16384];
const FAC: [i64; 8] = [18431, 20479, 22527, 24575, 26623, 28671, 30719, 32767];
const LAR_BITS: [u32; 8] = [6, 6, 5, 5, 4, 4, 3, 3];
/// (start, count) of the four interpolation segments in a frame.
const SEGMENTS: [(usize, usize); 4] = [(0, 13), (13, 14), (27, 13), (40, 120)];

fn decode_lar(larc: &[i64; 8]) -> [i64; 8] {
    let mut out = [0; 8];
    for i in 0..8 {
        let mut t = add(larc[i], MIC[i]) << 10;
        t = sub(t, B[i] << 1);
        t = mult_r(INVA[i], t);
        out[i] = add(t, t);
    }
    out
}

/// Interpolated LARs for one segment of a frame, converted to reflection coefficients.
fn reflection(prev: &[i64; 8], cur: &[i64; 8], segment: usize) -> [i64; 8] {
    let mut rp = [0; 8];
    for i in 0..8 {
        let lar = match segment {
            0 => add(add(prev[i] >> 2, cur[i] >> 2), prev[i] >> 1),
            1 => add(prev[i] >> 1, cur[i] >> 1),
            2 => add(add(prev[i] >> 2, cur[i] >> 2), cur[i] >> 1),
            _ => cur[i],
        };
        let mut t = gabs(lar);
        if t < 11059 {
            t <<= 1;
        } else if t < 20070 {
            t += 11059;
        } else {
            t = add(t >> 2, 26112);
        }
        rp[i] = if lar < 0 { -t } else { t };
    }
    rp
}

fn exp_mant(xmaxc: i64) -> (i64, i64) {
    let mut exp = 0;
    if xmaxc > 15 {
        exp = (xmaxc >> 3) - 1;
    }
    let mut mant = xmaxc - (exp << 3);
    if mant == 0 {
        exp = -4;
        mant = 7;
    } else {
        while mant <= 7 {
            mant = (mant << 1) | 1;
            exp -= 1;
        }
        mant -= 8;
    }
    (exp, mant)
}

fn inverse_apcm(xmc: &[i64], exp: i64, mant: i64) -> [i64; 13] {
    let t1 = FAC[mant as usize];
    let t2 = sub(6, exp);
    let t3 = asl(1, sub(t2, 1));
    let mut out = [0; 13];
    for (i, &c) in xmc.iter().enumerate().take(13) {
        let mut t = (c << 1) - 7;
        t <<= 12;
        t = mult_r(t1, t);
        t = add(t, t3);
        out[i] = asr(t, t2);
    }
    out
}

/// One coded frame, unpacked.
#[derive(Default)]
struct Frame {
    larc: [i64; 8],
    nc: [i64; 4],
    bc: [i64; 4],
    mc: [i64; 4],
    xmaxc: [i64; 4],
    xmc: Vec<i64>,
}

impl Frame {
    fn new() -> Self {
        Frame { xmc: vec![0; 52], ..Default::default() }
    }

    fn pack(&self) -> [u8; 33] {
        let mut out = [0u8; 33];
        let mut pos = 0usize;
        let mut put = |value: i64, bits: u32| {
            for b in (0..bits).rev() {
                if (value >> b) & 1 == 1 {
                    out[pos >> 3] |= 0x80 >> (pos & 7);
                }
                pos += 1;
            }
        };
        put(0xD, 4);
        for i in 0..8 {
            put(self.larc[i], LAR_BITS[i]);
        }
        for k in 0..4 {
            put(self.nc[k], 7);
            put(self.bc[k], 2);
            put(self.mc[k], 2);
            put(self.xmaxc[k], 6);
            for i in 0..13 {
                put(self.xmc[k * 13 + i], 3);
            }
        }
        out
    }

    fn unpack(b: &[u8]) -> Option<Frame> {
        if b.len() != 33 || b[0] >> 4 != 0xD {
            return None;
        }
        let mut pos = 4usize;
        let mut get = |bits: u32| -> i64 {
            let mut v = 0i64;
            for _ in 0..bits {
                v = (v << 1) | ((b[pos >> 3] >> (7 - (pos & 7))) & 1) as i64;
                pos += 1;
            }
            v
        };
        let mut f = Frame::new();
        for i in 0..8 {
            f.larc[i] = get(LAR_BITS[i]);
        }
        for k in 0..4 {
            f.nc[k] = get(7);
            f.bc[k] = get(2);
            f.mc[k] = get(2);
            f.xmaxc[k] = get(6);
            for i in 0..13 {
                f.xmc[k * 13 + i] = get(3);
            }
        }
        Some(f)
    }
}

pub struct Encoder {
    dp0: [i64; 280],
    e: [i64; 50],
    z1: i64,
    lz2: i64,
    mp: i64,
    u: [i64; 8],
    larpp: [[i64; 8]; 2],
    j: usize,
}

impl Default for Encoder {
    fn default() -> Self {
        Self::new()
    }
}

impl Encoder {
    pub fn new() -> Self {
        Encoder { dp0: [0; 280], e: [0; 50], z1: 0, lz2: 0, mp: 0, u: [0; 8], larpp: [[0; 8]; 2], j: 0 }
    }

    /// Encode exactly 160 samples of 8 kHz signed 16-bit audio into one 33-byte frame.
    pub fn encode(&mut self, pcm: &[i16]) -> [u8; 33] {
        assert_eq!(pcm.len(), SAMPLES_PER_FRAME);
        let mut f = Frame::new();
        let mut so = self.preprocess(pcm);
        f.larc = Self::lpc(&mut so);
        self.short_term_analysis(&f.larc, &mut so);

        for k in 0..4 {
            let base = 120 + k * 40;
            let d = &so[k * 40..k * 40 + 40];
            let (nc, bc) = self.ltp_parameters(d, base);
            f.nc[k] = nc;
            f.bc[k] = bc;
            let bp = QLB[bc as usize];
            for i in 0..40 {
                let dpp = mult_r(bp, self.dp0[base + i - nc as usize]);
                self.dp0[base + i] = dpp;
                self.e[5 + i] = sub(d[i], dpp);
            }
            let (xmaxc, mc, xmc) = self.rpe_encode();
            f.xmaxc[k] = xmaxc;
            f.mc[k] = mc;
            f.xmc[k * 13..k * 13 + 13].copy_from_slice(&xmc);
            for i in 0..40 {
                self.dp0[base + i] = add(self.e[5 + i], self.dp0[base + i]);
            }
        }
        self.dp0.copy_within(160..280, 0);
        f.pack()
    }

    fn preprocess(&mut self, s: &[i16]) -> [i64; 160] {
        let mut so = [0i64; 160];
        for k in 0..160 {
            let s_o = ((s[k] as i64) >> 3) << 2;
            let s1 = s_o - self.z1;
            self.z1 = s_o;
            let mut ls2 = s1 << 15;
            let msp = self.lz2 >> 15;
            let lsp = self.lz2 - (msp << 15);
            ls2 += mult_r(lsp, 32735);
            self.lz2 = lsat(msp * 32735 + ls2);
            let lt = lsat(self.lz2 + 16384);
            let m = mult_r(self.mp, -28180);
            self.mp = word(lt >> 15);
            so[k] = add(self.mp, m);
        }
        so
    }

    fn lpc(s: &mut [i64; 160]) -> [i64; 8] {
        // Autocorrelation
        let smax = s.iter().fold(0, |m, &v| m.max(gabs(v)));
        let scal = if smax == 0 { 0 } else { 4 - norm(smax << 16) };
        if scal > 0 {
            let f = 16384 >> (scal - 1);
            for v in s.iter_mut() {
                *v = mult_r(*v, f);
            }
        }
        let mut lacf = [0i64; 9];
        for (k, slot) in lacf.iter_mut().enumerate() {
            let mut acc = 0;
            for i in k..160 {
                acc += s[i] * s[i - k];
            }
            *slot = acc << 1;
        }
        if scal > 0 {
            for v in s.iter_mut() {
                *v = word(*v << scal);
            }
        }

        // Reflection coefficients (Schur recursion)
        let mut r = [0i64; 8];
        if lacf[0] != 0 {
            let t = norm(lacf[0]);
            let mut acf = [0i64; 9];
            for i in 0..9 {
                acf[i] = word((lacf[i] << t) >> 16);
            }
            let mut kk = [0i64; 9];
            kk[1..8].copy_from_slice(&acf[1..8]);
            let mut p = acf;
            for n in 1..=8 {
                let t1 = gabs(p[1]);
                if p[0] < t1 {
                    break;
                }
                let mut rn = div(t1, p[0]);
                if p[1] > 0 {
                    rn = -rn;
                }
                r[n - 1] = rn;
                if n == 8 {
                    break;
                }
                p[0] = add(p[0], mult_r(p[1], rn));
                for m in 1..=(8 - n) {
                    let pm1 = p[m + 1];
                    p[m] = add(pm1, mult_r(kk[m], rn));
                    kk[m] = add(kk[m], mult_r(pm1, rn));
                }
            }
        }

        // Log area ratios, quantised
        let mut larc = [0i64; 8];
        for i in 0..8 {
            let mut t = gabs(r[i]);
            if t < 22118 {
                t >>= 1;
            } else if t < 31130 {
                t -= 11059;
            } else {
                t -= 26112;
                t <<= 2;
            }
            let lar = if r[i] < 0 { -t } else { t };
            let mut q = mult(A[i], lar);
            q = add(q, B[i]);
            q = add(q, 256);
            q >>= 9;
            larc[i] = if q > MAC[i] {
                MAC[i] - MIC[i]
            } else if q < MIC[i] {
                0
            } else {
                q - MIC[i]
            };
        }
        larc
    }

    fn short_term_analysis(&mut self, larc: &[i64; 8], s: &mut [i64; 160]) {
        let cur = decode_lar(larc);
        self.larpp[self.j] = cur;
        self.j ^= 1;
        let prev = self.larpp[self.j];
        for (seg, &(start, count)) in SEGMENTS.iter().enumerate() {
            let rp = reflection(&prev, &cur, seg);
            for sample in s.iter_mut().skip(start).take(count) {
                let mut di = *sample;
                let mut sav = di;
                for i in 0..8 {
                    let ui = self.u[i];
                    self.u[i] = sav;
                    sav = add(ui, mult_r(rp[i], di));
                    di = add(di, mult_r(rp[i], ui));
                }
                *sample = di;
            }
        }
    }

    fn ltp_parameters(&self, d: &[i64], base: usize) -> (i64, i64) {
        let dmax = d.iter().fold(0, |m, &v| m.max(gabs(v)));
        let mut scal = 0;
        if dmax != 0 {
            let t = norm(dmax << 16);
            scal = if t > 6 { 0 } else { 6 - t };
        }
        let mut wt = [0i64; 40];
        for k in 0..40 {
            wt[k] = d[k] >> scal;
        }

        let (mut lmax, mut nc) = (0i64, 40usize);
        for lambda in 40..=120 {
            let mut acc = 0;
            for k in 0..40 {
                acc += wt[k] * self.dp0[base + k - lambda];
            }
            if acc > lmax {
                nc = lambda;
                lmax = acc;
            }
        }
        lmax <<= 1;
        lmax >>= 6 - scal;

        let mut lpower = 0;
        for k in 0..40 {
            let t = self.dp0[base + k - nc] >> 3;
            lpower += t * t;
        }
        lpower <<= 1;

        if lmax <= 0 {
            return (nc as i64, 0);
        }
        if lmax >= lpower {
            return (nc as i64, 3);
        }
        let t = norm(lpower);
        let r = word((lmax << t) >> 16);
        let s = word((lpower << t) >> 16);
        let mut bc = 0;
        while bc <= 2 {
            if r <= mult(s, DLB[bc]) {
                break;
            }
            bc += 1;
        }
        (nc as i64, bc as i64)
    }

    /// RPE-encodes e[5..45] and replaces it with the locally decoded residual.
    fn rpe_encode(&mut self) -> (i64, i64, [i64; 13]) {
        // Weighting filter; e[0..5] and e[45..50] stay zero.
        let mut x = [0i64; 40];
        for k in 0..40 {
            let mut acc = 4096;
            for i in 0..=10 {
                acc += self.e[k + i] * H[i];
            }
            x[k] = sat(acc >> 13);
        }

        // Grid selection
        let (mut em, mut mc) = (0i64, 0usize);
        for m in 0..=3 {
            let mut acc = 0;
            for i in 0..=12 {
                let t = x[m + 3 * i] >> 2;
                acc += t * t;
            }
            acc <<= 1;
            if acc > em {
                mc = m;
                em = acc;
            }
        }
        let mut xm = [0i64; 13];
        for i in 0..13 {
            xm[i] = x[mc + 3 * i];
        }

        // APCM quantisation
        let xmax = xm.iter().fold(0, |m, &v| m.max(gabs(v)));
        let mut exp = 0;
        let mut t = xmax >> 9;
        let mut itest = false;
        for _ in 0..=5 {
            if t <= 0 {
                itest = true;
            }
            t >>= 1;
            if !itest {
                exp += 1;
            }
        }
        let xmaxc = add(xmax >> (exp + 5), exp << 3);
        let (e2, mant) = exp_mant(xmaxc);
        let t1 = 6 - e2;
        let t2 = NRFAC[mant as usize];
        let mut xmc = [0i64; 13];
        for i in 0..13 {
            let mut q = word(xm[i] << t1);
            q = mult(q, t2);
            q >>= 12;
            xmc[i] = q + 4;
        }

        // Local decode back into e
        let xmp = inverse_apcm(&xmc, e2, mant);
        for v in self.e[5..45].iter_mut() {
            *v = 0;
        }
        for i in 0..13 {
            self.e[5 + mc + 3 * i] = xmp[i];
        }
        (xmaxc, mc as i64, xmc)
    }
}

pub struct Decoder {
    dp0: [i64; 280],
    v: [i64; 9],
    larpp: [[i64; 8]; 2],
    j: usize,
    nrp: i64,
    msr: i64,
}

impl Default for Decoder {
    fn default() -> Self {
        Self::new()
    }
}

impl Decoder {
    pub fn new() -> Self {
        Decoder { dp0: [0; 280], v: [0; 9], larpp: [[0; 8]; 2], j: 0, nrp: 40, msr: 0 }
    }

    /// Decode one 33-byte frame into 160 samples. Returns `None` if the frame is not GSM.
    pub fn decode(&mut self, frame: &[u8]) -> Option<[i16; 160]> {
        let f = Frame::unpack(frame)?;
        let mut wt = [0i64; 160];
        for k in 0..4 {
            let (exp, mant) = exp_mant(f.xmaxc[k]);
            let xmp = inverse_apcm(&f.xmc[k * 13..k * 13 + 13], exp, mant);
            let mut erp = [0i64; 40];
            for i in 0..13 {
                let idx = f.mc[k] as usize + 3 * i;
                if idx < 40 {
                    erp[idx] = xmp[i];
                }
            }
            let ncr = f.nc[k];
            let nr = if !(40..=120).contains(&ncr) { self.nrp } else { ncr };
            self.nrp = nr;
            let brp = QLB[f.bc[k] as usize];
            for i in 0..40 {
                self.dp0[120 + i] = add(erp[i], mult_r(brp, self.dp0[120 + i - nr as usize]));
                wt[k * 40 + i] = self.dp0[120 + i];
            }
            self.dp0.copy_within(40..160, 0);
        }

        // Short-term synthesis, de-emphasis, upscale, truncate
        let cur = decode_lar(&f.larc);
        self.larpp[self.j] = cur;
        self.j ^= 1;
        let prev = self.larpp[self.j];
        let mut out = [0i16; 160];
        for (seg, &(start, count)) in SEGMENTS.iter().enumerate() {
            let rrp = reflection(&prev, &cur, seg);
            for k in start..start + count {
                let mut sri = wt[k];
                for i in (0..8).rev() {
                    sri = sub(sri, mult_r(rrp[i], self.v[i]));
                    self.v[i + 1] = add(self.v[i], mult_r(rrp[i], sri));
                }
                self.v[0] = sri;
                self.msr = add(sri, mult_r(self.msr, 28180));
                out[k] = (add(self.msr, self.msr) & 0xFFF8) as i16;
            }
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Shared with the Swift implementation; vector.dec also matches ffmpeg's GSM decoder.
    const PCM: &[u8] = include_bytes!("../../../testdata/vector.pcm");
    const GSM: &[u8] = include_bytes!("../../../testdata/vector.gsm");
    const DEC: &[u8] = include_bytes!("../../../testdata/vector.dec");

    fn samples(bytes: &[u8]) -> Vec<i16> {
        bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect()
    }

    #[test]
    fn encoder_matches_shared_vector() {
        let mut enc = Encoder::new();
        let mut out = Vec::new();
        for frame in samples(PCM).chunks_exact(160) {
            out.extend_from_slice(&enc.encode(frame));
        }
        assert_eq!(out, GSM);
    }

    #[test]
    fn decoder_matches_shared_vector() {
        let mut dec = Decoder::new();
        let mut out = Vec::new();
        for frame in GSM.chunks_exact(33) {
            out.extend_from_slice(&dec.decode(frame).expect("valid frame"));
        }
        assert_eq!(out, samples(DEC));
    }

    #[test]
    fn rejects_non_gsm_frame() {
        assert!(Decoder::new().decode(&[0u8; 33]).is_none());
    }
}
