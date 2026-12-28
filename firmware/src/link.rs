//! The waveform and the messages of our own small link at 2475 MHz, in the
//! manner of a 5 MHz LTE cell: 288 subcarriers, 15 kHz apart, with QPSK. A burst
//! is one known symbol and ten with data. There is no error correction: a burst
//! is right or it is lost.
//!
//! The transforms and filters are those of newmodem, which has vector code for
//! the ESP32-S3; on a PC the same runs without, to check it.

use nrwave::phy::fft::{self, Symbol};
use nrwave::phy::{resample, upsample};
use nrwave::radio::Sample;

/// Subcarriers on each side of the middle.
const SIDE: usize = 144;
const USED: usize = 2 * SIDE;
/// Every so many a pilot.
const PILOTS: usize = 24;
const DATA: usize = 10;
/// Bytes that a burst carries, with 4 of checksum.
pub const BYTES: usize = (USED - USED / PILOTS) * 2 * DATA / 8;
pub const ROOM: usize = BYTES - 4;

/// Samples of a symbol at 7.68 MHz, of its prefix, and of a burst.
const POINTS: usize = 512;
const PREFIX: usize = 40;
const ALL: usize = POINTS + PREFIX;
const LEN: usize = ALL * (DATA + 1);
/// Samples of a burst for the receiver at 16 MHz, a little more than it takes,
/// and for the sender at 40 MHz.
pub const RX_BURST: usize = LEN * 25 / 12 + 32;
const GROUPS: usize = (LEN * 125 / 24).div_ceil(upsample::GROUP);
pub const TX_BURST: usize = GROUPS * upsample::GROUP;

/// Silence around a burst, which the filter looks at.
const LEAD: usize = upsample::BEFORE;
const TAIL: usize = 16 - LEAD;
/// Words that are converted at a time, and what comes of them.
const PIECE: usize = 800;
const PIECE_OUT: usize = PIECE / 25 * 12;

#[repr(C, align(16))]
pub struct Modem {
    symbol: Symbol,
    burst: [Sample; LEAD + LEN + TAIL],
    piece: [Sample; PIECE + 16],
    channel: [Sample; USED],
    /// How strong the last burst came in: its power, 1 for a tone of full scale
    /// (both parts up to 512).
    pub level: f32,
}

/// Bin of a transform for used subcarrier `i`.
#[inline(always)]
fn bin(i: usize) -> usize {
    if i < SIDE { POINTS - SIDE + i } else { i - SIDE + 1 }
}

/// The known symbol, and what the data is mixed with.
#[inline(always)]
fn noise(state: &mut u32) -> u32 {
    *state ^= *state << 13;
    *state ^= *state >> 17;
    *state ^= *state << 5;
    *state
}
const SEED: u32 = 0x6865_6973;

#[inline(never)]
fn checksum(bytes: &[u8]) -> u32 {
    let step = |mut c: u32| {
        for _ in 0..4 {
            c = c >> 1 ^ (0xedb8_8320 & (c & 1).wrapping_neg());
        }
        c
    };
    // Four bits at a time.
    let table: [u32; 16] = core::array::from_fn(|i| step(i as u32));
    !bytes.iter().fold(!0u32, |c, &b| {
        let c = c >> 4 ^ table[((c ^ b as u32) & 15) as usize];
        c >> 4 ^ table[((c ^ b as u32 >> 4) & 15) as usize]
    })
}

/// `a` times `b`, or times its conjugate.
#[inline(always)]
fn mul(a: Sample, b: Sample, conjugate: bool) -> (i32, i32) {
    let [ar, ai, br, bi] = [a.re as i32, a.im as i32, b.re as i32, b.im as i32];
    let (x, y) = if conjugate { (ar * br, ai * br) } else { (ar * br, ai * br) };
    if conjugate { (x + (ai * bi), y - (ar * bi)) } else { (x - ai * bi, y + ar * bi) }
}

impl Modem {
    #[allow(clippy::new_without_default)]
    pub const fn new() -> Self {
        Self {
            symbol: Symbol::ZERO,
            burst: [Sample::ZERO; LEAD + LEN + TAIL],
            piece: [Sample::ZERO; PIECE + 16],
            channel: [Sample::ZERO; USED],
            level: 0.0,
        }
    }

    /// Makes the burst for `payload`, as words for the converter at 40 MHz. The
    /// sender reads them from two places, one after the other. `rms` is what a
    /// part of a word has on average, out of 511.
    #[inline(never)]
    pub fn send(&mut self, payload: &[u8; ROOM], rms: i32, out: [&mut [[u32; upsample::GROUP]]; 2]) {
        const A: i16 = 4_000;
        let sum = checksum(payload).to_le_bytes();
        let mut bytes = payload.iter().chain(&sum).copied();
        let mut known = SEED;
        for n in 0..=DATA {
            self.symbol.0.fill(Sample::ZERO);
            let (mut left, mut now) = (0, 0u32);
            for i in 0..USED {
                let mut b = noise(&mut known);
                if n > 0 && i % PILOTS != 0 {
                    if left == 0 {
                        (now, left) = (bytes.next().unwrap_or(0) as u32, 4);
                    }
                    b ^= now & 3;
                    now >>= 2;
                    left -= 1;
                }
                let v = |b: u32| if b & 1 == 0 { A } else { -A };
                self.symbol.0[bin(i)] = Sample::new(v(b), v(b >> 1));
            }
            let halved = fft::inverse(&mut self.symbol, POINTS);
            // The parts of 288 subcarriers add up as noise does, to 17 times one.
            // The filter takes 64 times what comes out.
            let gain = ((rms * 64) << 12 << halved) / (A as i32 * 17);
            let scale = |v: i16| (v as i32 * gain >> 12).clamp(-26_000, 26_000) as i16;
            let to = &mut self.burst[LEAD + n * ALL..][..ALL];
            for (to, s) in to[PREFIX..].iter_mut().zip(&self.symbol.0) {
                *to = Sample::new(scale(s.re), scale(s.im));
            }
            to.copy_within(POINTS.., 0);
        }
        self.burst[..LEAD].fill(Sample::ZERO);
        self.burst[LEAD + LEN..].fill(Sample::ZERO);
        let [first, second] = out;
        let half = first.len().min(GROUPS);
        upsample::fill(&self.burst, 0, &mut first[..half]);
        upsample::fill(&self.burst[upsample::used(half)..], half, &mut second[..GROUPS - half]);
    }

    /// Where a burst starts in `words`, by its power: within 1 us.
    #[inline(never)]
    pub fn edge(words: &[u32], from: usize, to: usize) -> Option<usize> {
        let part = |w: u32, up: u32| (w << up) as i32 >> 22;
        let (mut i, mut q) = (0, 0);
        let first = &words[from..from + 512];
        first.iter().for_each(|&w| (i, q) = (i + part(w, 22), q + part(w, 12)));
        let (i, q) = (i / 512, q / 512);
        let power = |at: usize| words[at..at + 16].iter().map(|&w| (part(w, 22) - i).pow(2) + (part(w, 12) - q).pow(2)).sum::<i32>();
        let quiet = (0..32).map(|n| power(from + 16 * n)).sum::<i32>() / 32;
        let at = |n: usize| from + 16 * n;
        (32..(to - from) / 16).map(at).find(|&a| (0..4).all(|k| power(a + 16 * k) > 6 * quiet + 200))
    }

    /// Reads the burst that starts at `start`. Returns whether it is right, and
    /// the signal to noise ratio (as a power).
    #[inline(never)]
    pub fn receive(&mut self, words: &[u32], start: usize, payload: &mut [u8; ROOM]) -> (bool, f32) {
        // To 7.68 MHz, without the converter's zero.
        let part = |w: u32, up: u32| (w << up) as i32 >> 22;
        let all = &words[start - 3..start + RX_BURST];
        let (mut re, mut im) = (0, 0);
        all.iter().step_by(4).for_each(|&w| (re, im) = (re + part(w, 12), im + part(w, 22)));
        let count = all.len().div_ceil(4) as i32;
        let (re, im) = (re / count, im / count);
        let power = all.iter().step_by(4).map(|&w| (part(w, 12) - re).pow(2) + (part(w, 22) - im).pow(2)).sum::<i32>();
        self.level = power as f32 / count as f32 / (512.0 * 512.0);
        for (n, out) in self.burst[..LEN].chunks_mut(PIECE_OUT).enumerate() {
            let from = &all[n * PIECE..];
            let take = from.len().min(PIECE + 16);
            for (to, &w) in self.piece.iter_mut().zip(from) {
                *to = Sample::new(((part(w, 12) - re) << 5) as i16, ((part(w, 22) - im) << 5) as i16);
            }
            self.piece[take..].fill(Sample::ZERO);
            resample::resample(&self.piece, out);
        }
        let (mut known, mut place) = (SEED, 0);
        let mut bytes = [0u8; BYTES];
        let (mut good, mut bad) = (0.0f32, 1e-9f32);
        let sign = |b: u32| if b & 1 == 0 { 1i16 } else { -1 };
        for n in 0..=DATA {
            // From the middle of the prefix.
            self.symbol.0[..POINTS].copy_from_slice(&self.burst[n * ALL + PREFIX / 2..][..POINTS]);
            fft::forward(&mut self.symbol, POINTS);
            if n == 0 {
                for i in 0..USED {
                    let r = noise(&mut known);
                    let y = self.symbol.0[bin(i)];
                    // Halved, so that nothing overflows.
                    let h = mul(Sample::new(y.re / 2, y.im / 2), Sample::new(sign(r), sign(r >> 1)), true);
                    self.channel[i] = Sample::new(h.0 as i16, h.1 as i16);
                }
                // The mean of three neighbours has less noise.
                let mut last = self.channel[0];
                for i in 1..USED - 1 {
                    let (this, next) = (self.channel[i], self.channel[i + 1]);
                    let mean = |a: i16, b: i16, c: i16| ((a as i32 + b as i32 + c as i32) * 21_845 >> 16) as i16;
                    self.channel[i] = Sample::new(mean(last.re, this.re, next.re), mean(last.im, this.im, next.im));
                    last = this;
                }
                continue;
            }
            // What is left of the frequency error turns all alike.
            let (mut signs, mut a, mut b) = (known, 0i64, 0i64);
            for i in 0..USED {
                let r = noise(&mut signs);
                if i % PILOTS == 0 {
                    let y = self.symbol.0[bin(i)];
                    let h = mul(Sample::new(y.re / 2, y.im / 2), Sample::new(sign(r), sign(r >> 1)), true);
                    let t = mul(Sample::new(h.0 as i16, h.1 as i16), self.channel[i], true);
                    (a, b) = (a + t.0 as i64, b + t.1 as i64);
                }
            }
            // As one of length 1: the root by Newton's steps, in floating point.
            let (a, b) = (a as f32, b as f32);
            let power = (a * a + b * b).max(1.0);
            let mut size = a.abs() + b.abs() + 1.0;
            for _ in 0..4 {
                size = 0.5 * (size + power / size);
            }
            let turn = Sample::new((a / size * 32_000.0) as i16, (b / size * 32_000.0) as i16);
            let y = &self.symbol.0;
            for i in 0..USED {
                let r = noise(&mut known);
                if i % PILOTS == 0 {
                    continue;
                }
                let h = mul(self.channel[i], turn, false);
                let h = Sample::new((h.0 >> 15) as i16, (h.1 >> 15) as i16);
                let z = mul(y[bin(i)], h, true);
                let symbol = (z.0 < 0) as u32 | ((z.1 < 0) as u32) << 1;
                // What was sent shows the channel anew, which changes as the
                // crystals differ. Half of them each time, to save time.
                if (i ^ n) & 1 == 0 {
                    let y = y[bin(i)];
                    let now = mul(Sample::new(y.re / 2, y.im / 2), Sample::new(sign(symbol), sign(symbol >> 1)), true);
                    let back = mul(Sample::new(now.0 as i16, now.1 as i16), turn, true);
                    let c = &mut self.channel[i];
                    c.re += (((back.0 >> 15) - c.re as i32) >> 2) as i16;
                    c.im += (((back.1 >> 15) - c.im as i32) >> 2) as i16;
                }
                let b = ((z.0 < 0) as u32 | ((z.1 < 0) as u32) << 1) ^ r & 3;
                bytes[place / 4] |= (b << (2 * (place % 4))) as u8;
                place += 1;
                if i % PILOTS == PILOTS / 2 {
                    // Both parts should be equally large.
                    let (a, b) = (z.0.unsigned_abs() as f32, z.1.unsigned_abs() as f32);
                    good += (a + b) * (a + b);
                    bad += 2.0 * (a - b) * (a - b);
                }
            }
        }
        payload.copy_from_slice(&bytes[..ROOM]);
        (checksum(payload).to_le_bytes() == bytes[ROOM..], good / bad)
    }
}

// ---- The messages. All numbers with the lowest byte first.

pub const MAGIC: u32 = 0x7373_6965;
/// What a burst is, its byte 4. 5 is free, 6 and 7 are a number, 8 on the rest.
pub const REQUEST: u8 = 1; // 8: identity
pub const CHALLENGE: u8 = 2; // 8: TAC, 10: RAND, 26: AUTN, 42: error of the crystal
pub const RESPONSE: u8 = 3; // 8: RES
pub const ACCEPT: u8 = 4; // 8: TAC
pub const START: u8 = 5;
pub const TEST: u8 = 6; // 8 on: noise that follows from the number
pub const REPORT: u8 = 7; // 8: right, 12: wrong, 16: us to make a burst, 20: us to read one
pub const REJECT: u8 = 8;
/// The phone leaves; the cell says the same and waits for the next one.
pub const BYE: u8 = 9;
/// The phone sends the cell home, to the program from before.
pub const QUIT: u8 = 10;

/// What can be changed without building anything: each board is given lines
/// like `mhz=2475`.
#[derive(Clone, Copy)]
pub struct Settings {
    /// The middle of the channel, of which 2.25 MHz to each side are in use. Only
    /// within 2400 to 2483.5 MHz, which need no licence at up to 10 mW. 2475
    /// stays clear of Wi-Fi channel 11, whose end is 2472 MHz.
    pub mhz: u32,
    /// Area code of the cell: "heiss" on the keys of a telephone.
    pub tac: u16,
    /// The transmitter's power step, 0 to 6.
    pub step: u32,
    /// The receiver's gain to begin with.
    pub gain: u8,
    /// The mean part of a sample out of 511, and the largest of the broadcast.
    pub rms: i32,
    pub peak: i32,
    /// How long the phone tests, and how long the cell waits for one.
    pub seconds: u32,
    pub wait: u32,
    /// How much the crystal is fast, in 1e-9.
    pub xtal: i32,
    /// Where the cell's sequence numbers begin: seconds since 1970.
    pub sequence: u32,
    /// Identity, key and OPc of the test card, with a space between. The network
    /// 001-01 is for tests.
    pub sim: [u8; 81],
}

impl Settings {
    /// What worked best over 3.40 m between two boards. The error of the crystal is
    /// that of the author's board.
    pub const fn new() -> Self {
        Self {
            mhz: 2_475,
            tac: 43_477,
            step: 4,
            gain: 48,
            rms: 130,
            peak: 400,
            seconds: 300,
            wait: 600,
            xtal: 7_200,
            sequence: 1,
            sim: *b"001010000000001 92b84ee6d34ea7db37077197fded81b3 17ebc5ec99221316340d87491a909c12",
        }
    }

    /// Takes a line, or refuses it if it does not know it or the value is not
    /// allowed.
    pub fn set(&mut self, line: &[u8]) -> bool {
        let Some((name, value)) = core::str::from_utf8(line).ok().and_then(|l| l.trim().split_once('=')) else { return false };
        let within = |low: i32, high: i32| value.parse::<i32>().ok().filter(|v| (low..=high).contains(v));
        fn put<T>(to: &mut T, value: Option<T>) -> bool {
            value.map(|v| *to = v).is_some()
        }
        match name {
            "mhz" => put(&mut self.mhz, within(2_403, 2_480).map(|v| v as u32)),
            "tac" => put(&mut self.tac, within(1, 65_533).map(|v| v as u16)),
            "step" => put(&mut self.step, within(0, 6).map(|v| v as u32)),
            "gain" => put(&mut self.gain, within(28, 78).map(|v| v as u8)),
            "rms" => put(&mut self.rms, within(1, 130)),
            "peak" => put(&mut self.peak, within(1, 406)),
            "seconds" => put(&mut self.seconds, within(8, 300).map(|v| v as u32)),
            "wait" => put(&mut self.wait, within(10, 3_600).map(|v| v as u32)),
            "xtal" => put(&mut self.xtal, within(-40_000, 40_000)),
            "sequence" => put(&mut self.sequence, value.parse().ok()),
            "sim" => put(&mut self.sim, value.as_bytes().try_into().ok()),
            _ => false,
        }
    }
}

/// The gain that brings bursts to where neither noise nor clipping hurts, a
/// step being about a decibel. `level` is the power of the last one.
pub fn follow(gain: u8, level: f32) -> u8 {
    let off = -18.0 - nrwave::phy::cells::decibels(level);
    // Not for every small change, and not at once.
    if off.abs() < 3.0 { gain } else { (gain as i32 + (off * 0.7) as i32).clamp(28, 78) as u8 }
}

/// Ticks of 16 MHz.
pub const MS: u64 = 16_000;
/// The cell sends its broadcast this often, and a message or silence between.
pub const PERIOD: u64 = 30 * MS;
pub const TALK: u64 = 12 * MS;
/// From the first sample of the broadcast to its primary signal, in ticks of
/// the receiver's samples: 40 of silence at 40 MHz, a symbol and a prefix.
pub const PRIMARY: u64 = 1_232;
/// Between bursts of the speed test, and how many there are each way.
pub const SLOT: u64 = 9 * MS;
pub const BURSTS: u64 = 300;
/// How often the cell says how it was, every other slot.
pub const REPORTS: u64 = 3;

pub fn message(kind: u8, number: u16, rest: &[u8]) -> [u8; ROOM] {
    let mut m = [0; ROOM];
    m[..4].copy_from_slice(&MAGIC.to_le_bytes());
    m[4] = kind;
    m[6..8].copy_from_slice(&number.to_le_bytes());
    m[8..8 + rest.len()].copy_from_slice(rest);
    m
}
pub fn kind(m: &[u8; ROOM]) -> Option<(u8, u16)> {
    (m[..4] == MAGIC.to_le_bytes()).then(|| (m[4], u16::from_le_bytes([m[6], m[7]])))
}
/// A burst of the speed test, with new content for every number.
#[inline(never)]
pub fn test(number: u16) -> [u8; ROOM] {
    let mut m = message(TEST, number, &[]);
    let mut state = number as u32 + 0x1234_5678;
    m[8..].iter_mut().for_each(|b| *b = noise(&mut state) as u8);
    m
}
