//! Reads the control field (A-field) at the beginning of a DECT packet: who
//! sends, and what the two sides tell each other about the connection. What
//! follows it, speech or data, is left alone.

/// Samples that [`read`] wants: before the packet, and in all.
pub const LEAD: usize = 320;
pub const SAMPLES: usize = 1_900;
/// Outputs of the filter, one every 2 samples; 16 MS/s and 1.152 Mbit/s make
/// 6.944 of them a bit.
const OUTPUTS: usize = SAMPLES / 2;
const BIT: f32 = 16_000.0 / 1_152.0 / 2.0;
/// 12 samples wide: zero at 1.33 MHz.
const WIDE: usize = 6;
/// One bit, for the difference of the phase.
const APART: usize = 7;
/// The base station begins like this, a phone with the opposite of it.
const SYNC: u32 = 0xaaaa_e98a;

/// A control field with the right checksum.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Field {
    pub base: bool,
    /// Header (8 bits) and message (40).
    pub bits: u64,
    /// The sample at which the packet began.
    pub start: usize,
}

/// The checksum of 48 bits; its last bit is sent inverted.
pub fn checksum(bits: u64) -> u16 {
    let mut rest = 0u16;
    for i in (0..48).rev() {
        let top = rest >> 15 ^ (bits >> i & 1) as u16;
        rest = rest << 1 ^ if top != 0 { 0x0589 } else { 0 };
    }
    rest ^ 1
}

/// Reads the control field of the packet that begins somewhere in `words`, on
/// a carrier `khz` from where the radio is tuned to. It should begin at the
/// sample `expected`, or up to `near` before or after that.
#[inline(never)]
pub fn read(words: &[u32], khz: i32, expected: usize, near: usize) -> Option<Field> {
    let words = &words[..words.len().min(SAMPLES)];
    // The imaginary part is the lowest, the real one above it.
    let half = |w: u32, up: u32| ((w << up) as i32 >> 22) as f32;
    let n = words.len() as f32;
    let (i0, q0) = words.iter().fold((0.0, 0.0), |s, &w| (s.0 + half(w, 12), s.1 + half(w, 22)));
    let (i0, q0) = (i0 / n, q0 / n);
    // Down to the carrier, two samples at a time.
    let turns = -khz as f32 / 16_000.0;
    let (cos, sin) = turn(turns);
    let mut osc = (1.0f32, 0.0f32);
    let mut pairs = [(0.0f32, 0.0f32); OUTPUTS];
    let count = words.len() / 2;
    for (pair, two) in pairs.iter_mut().zip(words.chunks_exact(2)) {
        for &w in two {
            let (a, b) = (half(w, 12) - i0, half(w, 22) - q0);
            pair.0 += a * osc.0 - b * osc.1;
            pair.1 += a * osc.1 + b * osc.0;
            osc = (osc.0 * cos - osc.1 * sin, osc.0 * sin + osc.1 * cos);
        }
    }
    if count < WIDE + APART + (96.0 * BIT) as usize + 2 {
        return None;
    }
    // In place: each output only needs what comes later.
    let outputs = count - WIDE + 1;
    for k in 0..outputs {
        pairs[k] = pairs[k..k + WIDE].iter().fold((0.0, 0.0), |s, p| (s.0 + p.0, s.1 + p.1));
    }
    let mut change = [0.0f32; OUTPUTS];
    let changes = outputs - APART;
    for k in 0..changes {
        let ((a, b), (c, d)) = (pairs[k], pairs[k + APART]);
        change[k] = part_of_turn(a * c + b * d, a * d - b * c);
    }
    let mut places = [0usize; 96];
    for (bit, place) in places.iter_mut().enumerate() {
        *place = (bit as f32 * BIT + 0.5) as usize;
    }
    let at = |start: usize, bit: usize| change[start + places[bit]];
    let last = changes.saturating_sub(places[95]);
    let mut best = (0.0f32, 0usize);
    for start in (expected.saturating_sub(near) / 2)..((expected + near) / 2 + 1).min(last) {
        let mut sum = 0.0;
        for bit in 0..32 {
            let c = at(start, bit);
            sum += if SYNC << bit >> 31 != 0 { c } else { -c };
        }
        if sum.abs() > best.0.abs() {
            best = (sum, start);
        }
    }
    let base = best.0 > 0.0;
    // As many ones as zeros: the mean is how far the carrier is off.
    for step in [0usize, 1, 1usize.wrapping_neg(), 2, 2usize.wrapping_neg(), 3, 3usize.wrapping_neg()] {
        let start = best.1.wrapping_add(step);
        if start >= last {
            continue;
        }
        let mean = (0..32).map(|bit| at(start, bit)).sum::<f32>() / 32.0;
        let wrong = (0..32).filter(|&b| (at(start, b) > mean) != ((SYNC << b >> 31 != 0) == base)).count();
        if wrong > 3 {
            continue;
        }
        let all = (32..96).fold(0u64, |s, bit| s << 1 | (at(start, bit) > mean) as u64);
        if checksum(all >> 16) == all as u16 {
            return Some(Field { base, bits: all >> 16, start: start * 2 });
        }
    }
    None
}

/// Grows with the angle like it, from -2 to 2, but is not quite proportional:
/// good enough to tell which side of the mean it is on.
fn part_of_turn(re: f32, im: f32) -> f32 {
    let sum = re.abs() + im.abs();
    if sum == 0.0 {
        return 0.0;
    }
    let part = im / sum;
    if re >= 0.0 { part } else if im >= 0.0 { 2.0 - part } else { -2.0 - part }
}

/// Cosine and sine of a part of a turn, at most half of one.
pub fn turn(turns: f32) -> (f32, f32) {
    // Of a 16th of the angle, then doubled four times.
    let x = turns * core::f32::consts::TAU / 16.0;
    let (mut c, mut s) = (1.0 - x * x / 2.0 + x * x * x * x / 24.0, x - x * x * x / 6.0 + x * x * x * x * x / 120.0);
    for _ in 0..4 {
        (c, s) = (c * c - s * s, 2.0 * c * s);
    }
    (c, s)
}
