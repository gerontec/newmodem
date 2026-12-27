//! Finds the LTE and 5G NR cells in plain recordings, and reads the LTE
//! broadcast block (MIB). Receives only.
//!
//! One recording of 8192 samples at 16 MS/s holds 0.5 ms of 16 MHz. Its
//! spectrum is made once; every channel of the raster is then a slice of it,
//! which is compared with the primary signals of LTE (62 subcarriers) or NR
//! (127). What stands out is recorded again, right on time, and identified by
//! its secondary signal. An LTE cell that sends its broadcast block in that
//! recording also has it decoded.
//!
//! What takes time is done in whole numbers, as the ESP32-C6 has no others;
//! the rest, unlike the rest of the library, in `f32`. LTE: frequency duplex (FDD) and normal cyclic prefix only.

use super::Pci;
use super::gold::Gold;
use super::ssb::{self, Sss};

/// Samples per second of the recordings.
pub const RATE_HZ: f32 = 16.0e6;
/// Samples that [`Finder::load`] takes.
pub const LOOK: usize = 8_192;
/// Samples after which a next look has to start so that nothing is missed.
pub const LOOK_STEP: u64 = 7_000;
/// Samples that [`Finder::identify`] wants before the primary signal.
pub const BEFORE: usize = 1_600;
/// Samples that it wants in all.
pub const WANTED: usize = BEFORE + 7_200;
/// Spacing of the subcarriers.
pub(super) const SPACING: f32 = 15_000.0;
/// Samples of a symbol without its prefix, and with it.
pub(super) const USEFUL: f32 = 3_200.0 / 3.0;
pub(super) const STEP: f32 = USEFUL + 75.0;
const TAU: f32 = core::f32::consts::TAU;

/// Which kind of cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// 4G.
    Lte,
    /// 5G with 15 kHz between subcarriers.
    Nr,
}

impl Kind {
    /// Samples between two primary signals.
    pub const fn period(self) -> u64 {
        match self {
            Kind::Lte => 80_000,
            Kind::Nr => 320_000,
        }
    }
    /// Points of the slice that holds the primary signal.
    const fn points(self) -> usize {
        match self {
            Kind::Lte => 512,
            Kind::Nr => 1_024,
        }
    }
    /// Subcarriers on each side of the middle.
    const fn side(self) -> i32 {
        match self {
            Kind::Lte => 31,
            Kind::Nr => 63,
        }
    }
    /// Least [`Hit::quality`] that is worth another look: noise reaches it
    /// rarely, and the secondary signal settles it.
    pub const fn threshold(self) -> f32 {
        match self {
            Kind::Lte => 0.24,
            Kind::Nr => 0.16,
        }
    }
}

/// A complex number.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct C(pub f32, pub f32);

impl C {
    pub(super) const ZERO: Self = Self(0.0, 0.0);
    pub(super) fn turn(cycles: f32) -> Self {
        let (s, c) = sin_cos(cycles);
        Self(c, s)
    }
    #[inline(always)]
    pub(super) fn conj(self) -> Self {
        Self(self.0, -self.1)
    }
    #[inline(always)]
    pub(super) fn power(self) -> f32 {
        self.0 * self.0 + self.1 * self.1
    }
    #[inline(always)]
    pub(super) fn scale(self, by: f32) -> Self {
        Self(self.0 * by, self.1 * by)
    }
}
impl core::ops::Add for C {
    type Output = Self;
    #[inline(always)]
    fn add(self, o: Self) -> Self {
        Self(self.0 + o.0, self.1 + o.1)
    }
}
impl core::ops::Sub for C {
    type Output = Self;
    #[inline(always)]
    fn sub(self, o: Self) -> Self {
        Self(self.0 - o.0, self.1 - o.1)
    }
}
impl core::ops::Mul for C {
    type Output = Self;
    #[inline(always)]
    fn mul(self, o: Self) -> Self {
        Self(self.0 * o.0 - self.1 * o.1, self.0 * o.1 + self.1 * o.0)
    }
}

/// A complex number of whole parts.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Whole(pub(super) i32, pub(super) i32);

impl Whole {
    pub(super) const ZERO: Self = Self(0, 0);
    /// Rounded, `scale` being 1.
    fn from(x: C, scale: f32) -> Self {
        Self((x.0 * scale) as i32, (x.1 * scale) as i32)
    }
    #[inline(always)]
    fn plus(self, o: Self) -> Self {
        Self(self.0 + o.0, self.1 + o.1)
    }
    #[inline(always)]
    fn minus(self, o: Self) -> Self {
        Self(self.0 - o.0, self.1 - o.1)
    }
    /// The product by 2^-32.
    #[inline(always)]
    fn by(self, o: Self) -> Self {
        let high = |a: i32, b: i32| ((a as i64 * b as i64) >> 32) as i32;
        Self(high(self.0, o.0) - high(self.1, o.1), high(self.0, o.1) + high(self.1, o.0))
    }
    #[inline(always)]
    fn doubled(self, times: u32) -> Self {
        Self(self.0 << times, self.1 << times)
    }
    /// Keeps an exact number in this kind of memory.
    pub(super) fn keep(x: C) -> Self {
        Self(x.0.to_bits() as i32, x.1.to_bits() as i32)
    }
    /// The number that was kept.
    pub(super) fn kept(self) -> C {
        C(f32::from_bits(self.0 as u32), f32::from_bits(self.1 as u32))
    }
}

/// 1 in the turns of the transforms, nearly.
const ONE: f32 = 2_147_483_520.0;
/// 1 in the replicas.
const REPLICA_ONE: f32 = 536_870_912.0;

/// Sine and cosine of an angle in cycles.
fn sin_cos(cycles: f32) -> (f32, f32) {
    // To the nearest quarter, and series for what is left.
    let q = (cycles * 4.0 + if cycles < 0.0 { -0.5 } else { 0.5 }) as i32;
    let x = (cycles - q as f32 * 0.25) * TAU;
    let y = x * x;
    let s = x * (1.0 + y * (-1.0 / 6.0 + y * (1.0 / 120.0 - y / 5_040.0)));
    let c = 1.0 + y * (-0.5 + y * (1.0 / 24.0 + y * (-1.0 / 720.0 + y / 40_320.0)));
    match q & 3 {
        0 => (s, c),
        1 => (c, -s),
        2 => (-s, -c),
        _ => (-c, s),
    }
}

/// Angle of a number, in cycles, -0.5 to 0.5, to a thousandth.
pub(super) fn cycles(z: C) -> f32 {
    let (a, b) = (z.0.abs(), z.1.abs());
    if a + b == 0.0 {
        return 0.0;
    }
    let t = if a > b { b / a } else { a / b };
    let u = t * t;
    let r = t * (0.999_866 + u * (-0.330_299_5 + u * (0.180_141 + u * (-0.085_156_3 + u * 0.020_845_1)))) / TAU;
    let r = if a > b { r } else { 0.25 - r };
    let r = if z.0 < 0.0 { 0.5 - r } else { r };
    if z.1 < 0.0 { -r } else { r }
}

/// Decibels of a ratio of powers.
pub fn decibels(ratio: f32) -> f32 {
    if ratio <= 0.0 {
        return -99.0;
    }
    let bits = ratio.to_bits();
    let m = f32::from_bits(bits & 0x7f_ffff | 0x3f80_0000);
    let ln = -1.741_793_9 + (2.821_202_6 + (-1.469_956_8 + (0.447_179_55 - 0.056_570_85 * m) * m) * m) * m;
    3.010_3 * ((bits >> 23) as f32 - 127.0) + 4.342_945 * ln
}

/// The converter's output: the imaginary part lowest, the real one above.
#[inline(always)]
fn sample(word: u32) -> Whole {
    Whole((word << 12) as i32 >> 22, (word << 22) as i32 >> 22)
}

/// Something like a primary signal.
#[derive(Clone, Copy, Debug)]
pub struct Hit {
    /// Share of the power that is the signal, 0 to 1.
    pub quality: f32,
    /// Which of the three it is.
    pub nid2: u8,
    /// Where its useful part starts, in samples of the recording.
    pub at: usize,
}

/// The LTE broadcast block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mib {
    /// Width of the cell in resource blocks.
    pub blocks: u8,
    /// Antenna ports.
    pub ports: u8,
    /// Number of the frame.
    pub frame: u16,
    /// Whether the channel of the acknowledgements (PHICH) takes 3 symbols.
    pub phich_long: bool,
    /// Its size: 0 to 3 for a sixth, a half, one and two.
    pub phich_size: u8,
}

/// A cell whose identity is known.
#[derive(Clone, Copy, Debug)]
pub struct Found {
    /// Physical identity.
    pub pci: u16,
    /// How well the secondary signal fits, 0 to 1.
    pub fit: f32,
    /// Signal to noise in the primary signal, in decibels.
    pub snr_db: f32,
    /// Power of one subcarrier relative to a full scale tone, in decibels.
    pub power_db: f32,
    /// How much higher than expected the cell is, in hertz.
    pub offset_hz: f32,
    /// LTE: whether this was subframe 0, which has the broadcast block.
    pub first_half: bool,
    /// The broadcast block, if it was there and right.
    pub mib: Option<Mib>,
}

/// Tables and working memory, 134 KB. For a `static`.
pub struct Finder {
    ready: bool,
    turns: Turns,
    spectrum: [Whole; LOOK],
    lte: [[Whole; 512]; 3],
    nr: [[Whole; 1_024]; 3],
    work: [Whole; 1_024],
    energy: [u64; 1_025],
}

impl Finder {
    /// Memory; the tables are made at first use.
    pub const fn new() -> Self {
        Self {
            ready: false,
            turns: Turns::EMPTY,
            spectrum: [Whole::ZERO; LOOK],
            lte: [[Whole::ZERO; 512]; 3],
            nr: [[Whole::ZERO; 1_024]; 3],
            work: [Whole::ZERO; 1_024],
            energy: [0; 1_025],
        }
    }

    fn prepare(&mut self) {
        if self.ready {
            return;
        }
        self.turns.prepare();
        for nid2 in 0..3 {
            replica(Kind::Lte, nid2, &mut self.lte[nid2]);
            transform(&mut self.lte[nid2], &self.turns);
            replica(Kind::Nr, nid2, &mut self.nr[nid2]);
            transform(&mut self.nr[nid2], &self.turns);
        }
        self.ready = true;
    }

    /// Takes a recording of [`LOOK`] words of the converter.
    ///
    /// # Panics
    /// If it is shorter.
    pub fn load(&mut self, words: &[u32]) {
        self.prepare();
        let words = &words[..LOOK];
        let mean = Whole::from(mean(words), 64.0);
        for (s, &w) in self.spectrum.iter_mut().zip(words) {
            *s = sample(w).doubled(6).minus(mean);
        }
        transform(&mut self.spectrum, &self.turns);
    }

    /// Memory for others between two recordings.
    pub(super) fn scratch(&mut self) -> &mut [Whole; LOOK] {
        &mut self.spectrum
    }

    /// Looks for a primary signal around `offset_hz` from the radio's tuning.
    pub fn primary(&mut self, kind: Kind, offset_hz: f32) -> Hit {
        let points = kind.points();
        let middle = round(offset_hz * LOOK as f32 / RATE_HZ);
        // Half a subcarrier more than the signal has.
        let side = round((kind.side() as f32 + 0.5) * SPACING * LOOK as f32 / RATE_HZ);
        // Samples of the slice per symbol.
        let long = USEFUL * points as f32 / LOOK as f32;
        let whole = long as usize + 1;
        let lags = points - whole;
        // Only magnitudes count, so a forward transform of what is conjugated
        // does for a backward one.
        let Self { turns, spectrum, lte, nr, work, energy, .. } = self;
        let work = &mut work[..points];
        let slice = |i: i32| spectrum[(middle + i) as usize & (LOOK - 1)];
        // As large as leaves room for the sums of the transform.
        let top = (-side..=side).map(slice).fold(0, |a, x| a | x.0.unsigned_abs() | x.1.unsigned_abs());
        let up = top.leading_zeros() as i32 - 12;
        let slice = |i: i32| {
            let x = slice(i);
            if up >= 0 { Whole(x.0 << up, -(x.1 << up)) } else { Whole(x.0 >> -up, -(x.1 >> -up)) }
        };
        let power = |x: &Whole| {
            let (a, b) = (x.0 >> 12, x.1 >> 12);
            // Squares come out right without a sign, too.
            let square = |x: i32| (x as i64 as u64).wrapping_mul(x as i64 as u64);
            square(a) + square(b)
        };
        work.fill(Whole::ZERO);
        for i in -side..=side {
            work[i as usize & (points - 1)] = slice(i);
        }
        transform(work, turns);
        let mut sum = 0;
        for (e, w) in energy[1..].iter_mut().zip(work.iter()) {
            sum += power(w);
            *e = sum;
        }
        // Silence is no signal.
        let floor = sum * whole as u64 / (20 * points as u64);
        // Quality in parts of 2^15.
        let (mut top, mut best) = (0, Hit { quality: 0.0, nid2: 0, at: 0 });
        for nid2 in 0..3 {
            let replica: &[Whole] = match kind {
                Kind::Lte => &lte[nid2],
                Kind::Nr => &nr[nid2],
            };
            work.fill(Whole::ZERO);
            for i in -side..=side {
                let k = i as usize & (points - 1);
                work[k] = slice(i).by(replica[k]).doubled(3);
            }
            transform(work, turns);
            for (at, w) in work[..lags].iter().enumerate() {
                let there = energy[at + whole] - energy[at];
                let p = power(w) << 15;
                if there > floor && p > top * there {
                    top = p / there;
                    best = Hit { quality: top as f32 / 32_768.0, nid2: nid2 as u8, at };
                }
            }
        }
        best.at *= LOOK / points;
        best
    }

    /// Identifies the cell whose primary signal `nid2` starts at `at` in
    /// `words`, `offset_hz` from the radio's tuning.
    pub fn identify(&mut self, words: &[u32], at: usize, kind: Kind, nid2: u8, offset_hz: f32) -> Option<Found> {
        self.prepare();
        if at < 1_300 || at + 7_000 > words.len() {
            return None;
        }
        // A little into the prefix, as the time is only known to 1 us.
        let start = at as f32 - 24.0;
        let mean = mean(words);
        let tones = |start: f32, hz: f32, out: &mut [C]| spectrum_at(words, mean, start, hz, out);
        match kind {
            Kind::Nr => {
                let (mut p, mut s) = ([C::ZERO; 127], [C::ZERO; 127]);
                tones(start, offset_hz, &mut p);
                tones(start + 2.0 * STEP, offset_hz, &mut s);
                let power = p.iter().map(|x| x.power()).sum::<f32>() / 127.0;
                for (x, d) in p.iter_mut().zip(ssb::pss(nid2 as u16)) {
                    *x = x.scale(d as f32);
                }
                let snr = coherence(&p);
                smooth(&mut p);
                let mut total = 0.0;
                for (s, p) in s.iter_mut().zip(&p) {
                    *s = *s * p.conj();
                    total += s.power();
                }
                let sequences = Sss::new();
                let mut best = (0.0, C::ZERO, 0);
                for pci in (nid2 as u16..1_008).step_by(3) {
                    let sum =
                        sequences.sequence(Pci::new(pci)?).zip(&s).fold(C::ZERO, |a, (d, s)| a + s.scale(d as f32));
                    if sum.power() > best.0 {
                        best = (sum.power(), sum, pci);
                    }
                }
                let fit = best.0 / (127.0 * total);
                let offset_hz = cycles(best.1) * RATE_HZ / (2.0 * STEP);
                let known = Found {
                    pci: best.2,
                    fit,
                    snr_db: snr,
                    power_db: tone_db(power),
                    offset_hz,
                    first_half: true,
                    mib: None,
                };
                (fit > 0.25).then_some(known)
            }
            Kind::Lte => {
                let (mut p, mut s) = ([C::ZERO; 63], [C::ZERO; 63]);
                tones(start, offset_hz, &mut p);
                tones(start - STEP, offset_hz, &mut s);
                let power = p.iter().map(|x| x.power()).sum::<f32>() / 62.0;
                for (n, x) in p.iter_mut().enumerate() {
                    *x = *x * zadoff_chu(nid2 as usize, n).conj();
                }
                // Nothing is sent in the middle.
                p[31] = (p[30] + p[32]).scale(0.5);
                let snr = coherence(&p);
                smooth(&mut p);
                s[31] = C::ZERO;
                let mut total = 0.0;
                for (s, p) in s.iter_mut().zip(&p) {
                    *s = *s * p.conj();
                    total += s.power();
                }
                let sequences = Secondary::new();
                let mut best = (0.0, C::ZERO, 0, false);
                for nid1 in 0..168 {
                    for first in [true, false] {
                        let mut sum = C::ZERO;
                        sequences.each(nid1, nid2 as usize, first, |n, d| {
                            sum = sum + s[n + (n >= 31) as usize].scale(d as f32);
                        });
                        if sum.power() > best.0 {
                            best = (sum.power(), sum, 3 * nid1 as u16 + nid2 as u16, first);
                        }
                    }
                }
                let fit = best.0 / (62.0 * total);
                if fit < 0.38 {
                    return None;
                }
                // The secondary signal comes first here.
                let error = -cycles(best.1) * RATE_HZ / STEP;
                let mib = if best.3 { self.broadcast(words, mean, start, offset_hz + error, best.2) } else { None };
                Some(Found {
                    pci: best.2,
                    fit,
                    snr_db: snr,
                    power_db: tone_db(power),
                    offset_hz: error,
                    first_half: best.3,
                    mib,
                })
            }
        }
    }

    /// Decodes the broadcast block that follows the primary signal.
    fn broadcast(&self, words: &[u32], mean: C, start: f32, offset_hz: f32, pci: u16) -> Option<Mib> {
        const WIDTH: usize = 72;
        // Symbols 0 to 4 of the slot after the primary signal, the first of
        // which has a longer prefix. The middle one is left out of `rows`.
        let mut rows = [[C::ZERO; WIDTH]; 5];
        for (l, row) in rows.iter_mut().enumerate() {
            let mut wide = [C::ZERO; WIDTH + 1];
            spectrum_at(words, mean, start + USEFUL + 83.333 + l as f32 * STEP, offset_hz, &mut wide);
            row[..36].copy_from_slice(&wide[..36]);
            row[36..].copy_from_slice(&wide[37..]);
        }
        let shift = pci as usize % 6;
        let mut channel = [[C::ZERO; WIDTH]; 4];
        let known = |l: usize, v: usize, out: &mut [C; WIDTH]| pilots(pci, l, (v + shift) % 6, &rows[l], out);
        // Ports 0 and 1 are sent in symbols 0 and 4, 2 and 3 in symbol 1.
        for (port, (first, last)) in [(0, 3), (3, 0)].into_iter().enumerate() {
            let mut other = [C::ZERO; WIDTH];
            known(0, first, &mut channel[port]);
            known(4, last, &mut other);
            // What is left of the frequency error turns the later one.
            let turn = channel[port].iter().zip(&other).fold(C::ZERO, |a, (x, y)| a + *y * x.conj());
            let back = C::turn(-cycles(turn));
            for (x, y) in channel[port].iter_mut().zip(&other) {
                *x = (*x + *y * back).scale(0.5);
            }
        }
        known(1, 3, &mut channel[2]);
        known(1, 0, &mut channel[3]);
        // Elements of the block: those of all pilots are left out, whether
        // they are sent or not.
        let mut elements = [(C::ZERO, 0u8); 240];
        let mut n = 0;
        for (l, row) in rows[..4].iter().enumerate() {
            for (k, &y) in row.iter().enumerate() {
                if l > 1 || k % 3 != shift % 3 {
                    elements[n] = (y, k as u8);
                    n += 1;
                }
            }
        }
        for ports in [1u8, 2, 4] {
            let mut soft = [0.0f32; 480];
            for (i, (two, out)) in elements.chunks_exact(2).zip(soft.chunks_exact_mut(4)).enumerate() {
                let [(y0, k0), (y1, k1)] = [two[0], two[1]];
                let h = |port: usize| (channel[port][k0 as usize] + channel[port][k1 as usize]).scale(0.5);
                let (x0, x1) = match ports {
                    1 => (channel[0][k0 as usize].conj() * y0, channel[0][k1 as usize].conj() * y1),
                    _ => {
                        // Alamouti's scheme over two subcarriers.
                        let (a, b) = if ports == 2 { (h(0), h(1)) } else { (h(i % 2), h(2 + i % 2)) };
                        (a.conj() * y0 + b * y1.conj(), a.conj() * y1 - b * y0.conj())
                    }
                };
                out.copy_from_slice(&[x0.0, x0.1, x1.0, x1.1]);
            }
            // The block is sent in four parts, one a frame; which one this is
            // shows in the scrambling.
            let mut scrambling = Gold::new(pci as u32);
            for quarter in 0..4u16 {
                let mut coded = [0.0f32; 120];
                for (i, &x) in soft.iter().enumerate() {
                    coded[i % 120] += if scrambling.next_bit() == 1 { -x } else { x };
                }
                if let Some(mib) = message(&coded, ports, quarter) {
                    return Some(mib);
                }
            }
        }
        None
    }
}

impl Default for Finder {
    fn default() -> Self {
        Self::new()
    }
}

pub(super) fn round(x: f32) -> i32 {
    (x + if x < 0.0 { -0.5 } else { 0.5 }) as i32
}

pub(super) fn mean(words: &[u32]) -> C {
    let sum = words.iter().fold(Whole::ZERO, |a, &w| a.plus(sample(w)));
    C(sum.0 as f32, sum.1 as f32).scale(1.0 / words.len() as f32)
}

/// Power of a tone, from the sum over a symbol, relative to full scale.
fn tone_db(power: f32) -> f32 {
    decibels(power / (USEFUL * 512.0 * USEFUL * 512.0))
}

/// Signal to noise, in decibels, of neighbours that should be nearly equal.
fn coherence(h: &[C]) -> f32 {
    let (mut same, mut all) = (C::ZERO, 0.0);
    for pair in h.windows(2) {
        same = same + pair[1] * pair[0].conj();
        all += 0.5 * (pair[0].power() + pair[1].power());
    }
    let share = (sqrt(same.power()) / all).min(0.999);
    decibels(share / (1.0 - share))
}

fn sqrt(x: f32) -> f32 {
    if x <= 0.0 {
        return 0.0;
    }
    let mut y = f32::from_bits((x.to_bits() >> 1) + 0x1fbd_1df5);
    for _ in 0..3 {
        y = 0.5 * (y + x / y);
    }
    y
}

/// Mean over five neighbours, for less noise.
fn smooth(h: &mut [C]) {
    let mut last = [h[0]; 2];
    for i in 0..h.len() {
        let next = |d: usize| h[(i + d).min(h.len() - 1)];
        let new = (last[0] + last[1] + h[i] + next(1) + next(2)).scale(0.2);
        last = [last[1], h[i]];
        h[i] = new;
    }
}

/// Subcarriers around `hz` of the symbol that starts at `start`: as many as
/// `out` is long, which is odd.
fn spectrum_at(words: &[u32], mean: C, start: f32, hz: f32, out: &mut [C]) {
    let half = (out.len() / 2) as i32;
    for (k, out) in out.iter_mut().enumerate() {
        *out = tone(words, mean, start, hz, (k as i32 - half) as f32 * SPACING);
    }
}

/// A sine in 1024 steps, and a quarter more for the cosine; 4096 is 1.
static WAVE: [i16; 1_280] = {
    let mut t = [0; 1_280];
    let mut i = 0;
    while i < 1_280 {
        let x = super::math::const_sin(i as f64 / 1_024.0) * 4_096.0;
        t[i] = (x + if x < 0.0 { -0.5 } else { 0.5 }) as i16;
        i += 1;
    }
    t
};

/// The subcarrier `from_middle` hertz from the middle of the cell, which is at
/// `hz`, of the symbol that starts at `start`.
pub(super) fn tone(words: &[u32], mean: C, start: f32, hz: f32, from_middle: f32) -> C {
    let first = round(start) as usize;
    let mean = Whole(round(mean.0), round(mean.1));
    // A cycle is 2^32 here.
    let step = (-(hz + from_middle) / RATE_HZ * 4_294_967_296.0) as i64 as u32;
    let mut angle = 1u32 << 21;
    let (mut re, mut im) = (0i64, 0i64);
    // Blocks as long as fit into 32 bits.
    for block in words[first..first + 1_067].chunks(128) {
        let mut sum = Whole::ZERO;
        for &word in block {
            let x = sample(word).minus(mean);
            let at = (angle >> 22) as usize;
            let (s, c) = (WAVE[at] as i32, WAVE[at + 256] as i32);
            sum = sum.plus(Whole(x.0 * c - x.1 * s, x.0 * s + x.1 * c));
            angle = angle.wrapping_add(step);
        }
        re += sum.0 as i64;
        im += sum.1 as i64;
    }
    let sum = C(re as f32, im as f32).scale(1.0 / 4_096.0);
    // The middle turns on between symbols, the subcarriers start anew: at
    // `start`, which is between two samples.
    let at = first as f32 * (hz / RATE_HZ) + (first as f32 - start) * (from_middle / RATE_HZ);
    sum * C::turn(-(at - at as i32 as f32))
}

/// Element `n` of 63 of LTE's primary signal, the one in the middle included.
fn zadoff_chu(nid2: usize, n: usize) -> C {
    const ROOTS: [usize; 3] = [25, 29, 34];
    C::turn(-((ROOTS[nid2] * n * (n + 1) % 126) as f32) / 126.0)
}

/// A primary signal in time, with a power of 1 in all.
fn replica(kind: Kind, nid2: usize, out: &mut [Whole]) {
    let rate = RATE_HZ * out.len() as f32 / LOOK as f32;
    let side = kind.side();
    let long = USEFUL * out.len() as f32 / LOOK as f32;
    let nr = ssb::pss(nid2 as u16);
    let mut power = 0.0;
    out.fill(Whole::ZERO);
    let mut time = [C::ZERO; 134];
    let time = &mut time[..long as usize + 1];
    for (t, x) in time.iter_mut().enumerate() {
        for k in -side..=side {
            let n = (k + side) as usize;
            let d = match kind {
                Kind::Lte if k == 0 => continue,
                Kind::Lte => zadoff_chu(nid2, n),
                Kind::Nr => C(nr[n] as f32, 0.0),
            };
            let at = k as f32 * SPACING / rate * t as f32;
            *x = *x + d * C::turn(at - at as i32 as f32);
        }
        power += x.power();
    }
    // The transforms add up over all points.
    let scale = REPLICA_ONE / sqrt(power);
    out.iter_mut().zip(time).for_each(|(o, x)| *o = Whole::from(*x, scale));
}

/// Turns for the transforms, in the order in which they are needed.
struct Turns {
    /// Quarter of a cosine for the largest transform.
    quarter: [i32; LOOK / 4 + 1],
    /// Those of all transforms up to 1024 points: for blocks of 4 `half`
    /// points, 3 for each of `half` places.
    small: [[Whole; 3]; 341],
}

impl Turns {
    const EMPTY: Self = Self { quarter: [0; LOOK / 4 + 1], small: [[Whole::ZERO; 3]; 341] };

    fn prepare(&mut self) {
        for (i, q) in self.quarter.iter_mut().enumerate() {
            *q = (sin_cos(i as f32 / LOOK as f32).1 * ONE) as i32;
        }
        let (mut half, mut n) = (1, 0);
        while half <= 256 {
            for i in 0..half {
                self.small[n] = [1, 2, 3].map(|k| Whole::from(C::turn(-((k * i) as f32) / (4 * half) as f32), ONE));
                n += 1;
            }
            half *= 4;
        }
    }

    /// Turn by `at` of [`LOOK`] parts, up to half of them.
    #[inline(always)]
    fn at(&self, at: usize) -> Whole {
        let q = &self.quarter;
        if at <= LOOK / 4 { Whole(q[at], -q[LOOK / 4 - at]) } else { Whole(-q[LOOK / 2 - at], -q[at - LOOK / 4]) }
    }
}

/// Transform in place of a power of two up to [`LOOK`] points.
fn transform(x: &mut [Whole], turns: &Turns) {
    let n = x.len();
    debug_assert!(n.is_power_of_two() && n <= LOOK);
    let mut j = 0;
    for i in 0..n - 1 {
        if i < j {
            x.swap(i, j);
        }
        // Counts up from the highest bit.
        let mut bit = n / 2;
        while j & bit != 0 {
            j ^= bit;
            bit /= 2;
        }
        j |= bit;
    }
    // Two rounds at a time, as long as there are turns for them.
    let (mut half, mut used) = (1, 0);
    while 4 * half <= n && half <= 256 {
        let turns = &turns.small[used..used + half];
        for block in x.chunks_exact_mut(4 * half) {
            let (ab, cd) = block.split_at_mut(2 * half);
            let ((a, b), (c, d)) = (ab.split_at_mut(half), cd.split_at_mut(half));
            for ((((a, b), c), d), w) in a.iter_mut().zip(b).zip(c).zip(d).zip(turns) {
                // The middle two have changed places in the bits' order.
                let (p, q, r) = if half == 1 {
                    (*b, *c, *d)
                } else {
                    (b.by(w[1]).doubled(1), c.by(w[0]).doubled(1), d.by(w[2]).doubled(1))
                };
                let (s, t, u, v) = (a.plus(p), a.minus(p), q.plus(r), q.minus(r));
                let v = Whole(v.1, -v.0);
                (*a, *b, *c, *d) = (s.plus(u), t.plus(v), s.minus(u), t.minus(v));
            }
        }
        used += half;
        half *= 4;
    }
    while half < n {
        let stride = LOOK / (2 * half);
        for block in x.chunks_exact_mut(2 * half) {
            let (low, high) = block.split_at_mut(half);
            for (i, (a, b)) in low.iter_mut().zip(high).enumerate() {
                let t = b.by(turns.at(i * stride)).doubled(1);
                *b = a.minus(t);
                *a = a.plus(t);
            }
        }
        half *= 2;
    }
}

/// LTE's secondary signals, TS 36.211 section 6.11.2.
struct Secondary {
    s: [i8; 31],
    c: [i8; 31],
    z: [i8; 31],
}

impl Secondary {
    fn new() -> Self {
        // Bits of x(i + 5) that each adds up from.
        let sequence = |taps: &[usize]| {
            let mut x = [0u8; 31];
            x[4] = 1;
            for i in 0..26 {
                x[i + 5] = taps.iter().fold(0, |a, &t| a ^ x[i + t]);
            }
            x.map(|b| 1 - 2 * b as i8)
        };
        Self { s: sequence(&[2, 0]), c: sequence(&[3, 0]), z: sequence(&[4, 2, 1, 0]) }
    }

    /// Calls `with` with the place, 0 to 61, and the value of each element.
    #[inline(always)]
    fn each(&self, nid1: usize, nid2: usize, first_half: bool, mut with: impl FnMut(usize, i8)) {
        let q = nid1 / 30;
        let q = (nid1 + q * (q + 1) / 2) / 30;
        let m = nid1 + q * (q + 1) / 2;
        let (m0, m1) = (m % 31, (m % 31 + m / 31 + 1) % 31);
        let (even, odd) = if first_half { (m0, m1) } else { (m1, m0) };
        for n in 0..31 {
            let (c0, c1) = (self.c[(n + nid2) % 31], self.c[(n + nid2 + 3) % 31]);
            with(2 * n, self.s[(n + even) % 31] * c0);
            with(2 * n + 1, self.s[(n + odd) % 31] * c1 * self.z[(n + even % 8) % 31]);
        }
    }
}

/// Channel on all 72 subcarriers from the pilots of symbol `l` of slot 1,
/// which start at subcarrier `first`.
fn pilots(pci: u16, l: usize, first: usize, row: &[C; 72], out: &mut [C; 72]) {
    // Slot 1 of the frame, normal prefix.
    let init = (1 << 10) * (7 * 2 + l as u32 + 1) * (2 * pci as u32 + 1) + 2 * pci as u32 + 1;
    let mut bits = Gold::new(init);
    // The middle 6 of 110 blocks.
    bits.skip_bits(2 * (110 - 6));
    let mut at = [C::ZERO; 12];
    for (m, h) in at.iter_mut().enumerate() {
        let (re, im) = (bits.next_bit(), bits.next_bit());
        let r = C(1.0 - 2.0 * re as f32, 1.0 - 2.0 * im as f32);
        *h = row[first + 6 * m] * r.conj();
    }
    for (k, o) in out.iter_mut().enumerate() {
        // Straight lines between them, and level beyond.
        let x = (k as f32 - first as f32) / 6.0;
        let x = x.clamp(0.0, 11.0);
        let m = (x as usize).min(10);
        let part = x - m as f32;
        *o = at[m].scale(1.0 - part) + at[m + 1].scale(part);
    }
}

/// Order of the columns of the interleaver for convolutional codes.
pub(super) const COLUMNS: [u8; 32] = [
    1, 17, 9, 25, 5, 21, 13, 29, 3, 19, 11, 27, 7, 23, 15, 31, 0, 16, 8, 24, 4, 20, 12, 28, 2, 18, 10, 26, 6, 22, 14,
    30,
];
/// Bits of the broadcast block with their checksum.
const MESSAGE: usize = 40;
/// Most bits that [`tail_biting`] takes.
const MOST: usize = 48;

/// What the code of rate 1/3 sends, a bit for each stream, for a state with the
/// new bit on top.
static PARITY: [u8; 128] = {
    let mut t = [0; 128];
    let mut i = 0;
    while i < 128 {
        t[i] = ((i as u32 & 0o133).count_ones() & 1
            | ((i as u32 & 0o171).count_ones() & 1) << 1
            | ((i as u32 & 0o165).count_ones() & 1) << 2) as u8;
        i += 1;
    }
    t
};

/// Decodes `n` bits of LTE's code that bites its tail, TS 36.212 sections
/// 5.1.3.1 and 5.1.4.2, from their `3 n` coded ones in the order in which they
/// are sent. Positive values are zeros; only their ratios count.
pub(super) fn tail_biting(coded: &[f32], n: usize) -> u64 {
    let top = coded.iter().fold(1e-30f32, |a, x| a.max(x.abs()));
    let scale = 4_096.0 / top;
    let mut soft = [[0i32; 3]; MOST];
    let rows = n.div_ceil(32);
    let mut values = coded.iter();
    for stream in 0..3 {
        for &column in &COLUMNS {
            for row in 0..rows {
                // The places at the start are empty.
                if let Some(bit) = (32 * row + column as usize).checked_sub(32 * rows - n) {
                    soft[bit][stream] = (values.next().copied().unwrap_or(0.0) * scale) as i32;
                }
            }
        }
    }
    // Viterbi's algorithm three times round.
    const ROUNDS: usize = 3;
    let mut from = [0u64; ROUNDS * MOST];
    let from = &mut from[..ROUNDS * n];
    let mut score = [0i32; 64];
    for (t, from) in from.iter_mut().enumerate() {
        // What each of the 8 combinations of coded bits adds.
        let now = &soft[t % n];
        let gain: [i32; 8] =
            core::array::from_fn(|p| (0..3).map(|i| if p >> i & 1 == 1 { -now[i] } else { now[i] }).sum());
        let old = score;
        for (state, score) in score.iter_mut().enumerate() {
            // The newest bit is the highest of a state.
            let way = |lost: usize| old[state << 1 & 63 | lost] + gain[PARITY[state << 1 | lost] as usize];
            let (one, two) = (way(0), way(1));
            *score = one.max(two);
            *from |= ((two > one) as u64) << state;
        }
    }
    let mut state = (0..64).fold(0, |best, s| if score[s] > score[best] { s } else { best });
    let mut bits = 0u64;
    for t in (0..from.len()).rev() {
        if t / n == 1 {
            bits |= ((state >> 5) as u64) << (n - 1 - t % n);
        }
        state = state << 1 & 63 | (from[t] >> state & 1) as usize;
    }
    bits
}

/// Decodes the broadcast block, positive values being zeros, and checks it.
fn message(coded: &[f32; 120], ports: u8, quarter: u16) -> Option<Mib> {
    let bits = tail_biting(coded, MESSAGE);
    let data = (bits >> 16) as u32;
    let mask = match ports {
        1 => 0,
        2 => 0xffff,
        _ => 0x5555,
    };
    let crc = super::crc::crc16(&data.to_be_bytes()[1..]);
    // The spare bits are zeros in every cell so far; those of later releases
    // are the lowest five here.
    if crc ^ mask != bits as u16 || data & 0x1f != 0 {
        return None;
    }
    let blocks = *[6, 15, 25, 50, 75, 100].get((data >> 21) as usize)?;
    Some(Mib {
        blocks,
        ports,
        frame: (data >> 10 & 0xff) as u16 * 4 + quarter,
        phich_long: data >> 20 & 1 == 1,
        phich_size: (data >> 18 & 3) as u8,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sends a cell as the converter would show it.
    struct Sender {
        out: Vec<C>,
    }
    impl Sender {
        fn symbol(&mut self, at: f32, hz: f32, prefix: f32, tones: &[(i32, C)]) {
            let from = (at - prefix).ceil() as usize;
            for t in from..(at + USEFUL).ceil() as usize {
                let turn = C::turn((hz as f64 / 16e6 * t as f64).fract() as f32);
                let sum = tones.iter().fold(C::ZERO, |a, &(k, d)| {
                    a + d * C::turn((k as f64 * 15e3 / 16e6 * (t as f64 - at as f64)).fract() as f32)
                });
                self.out[t] = self.out[t] + sum * turn;
            }
        }
        fn words(&self, noise: f32) -> Vec<u32> {
            let mut seed = 1u32;
            let mut random = || {
                (0..12).fold(-6.0, |a, _| {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    a + (seed >> 8) as f32 / 16_777_216.0
                })
            };
            self.out
                .iter()
                .map(|x| {
                    let q = |v: f32| v.round().clamp(-511.0, 511.0) as i32 as u32 & 0x3ff;
                    q(x.0 + noise * random() + 20.0) << 10 | q(x.1 + noise * random() - 9.0) | 0x24e0_0000
                })
                .collect()
        }
    }

    /// Place of coded bit `i` of the 120 that are sent: stream and number.
    fn places() -> [(u8, u8); 120] {
        let mut out = [(0, 0); 120];
        let all = (0..3).flat_map(|s| COLUMNS.iter().flat_map(move |&c| [c as i32 - 24, c as i32 + 8].map(|b| (s, b))));
        for (out, (stream, bit)) in out.iter_mut().zip(all.filter(|p| p.1 >= 0)) {
            *out = (stream, bit as u8);
        }
        out
    }

    fn encode(data: u32, ports: u8) -> [u8; 120] {
        let mask = [0, 0, 0xffffu16, 0, 0x5555][ports as usize];
        let bits = (data as u64) << 16 | (crate::phy::crc::crc16(&data.to_be_bytes()[1..]) ^ mask) as u64;
        let bit = |i: usize| (bits >> (39 - i % 40) & 1) as usize;
        places().map(|(stream, i)| {
            let register = (0..7).fold(0, |a, d| a | bit(i as usize + 40 - d) << (6 - d));
            PARITY[register] >> stream & 1
        })
    }

    fn lte(pci: u16, hz: f32, at: f32, ports: usize, data: u32, quarter: usize) -> Sender {
        let mut s = Sender { out: vec![C::ZERO; WANTED + 200] };
        let nid2 = pci as usize % 3;
        let h = [C(9.0, 3.0), C(-4.0, 7.0), C(2.0, -8.0), C(6.0, 5.0)];
        let sync = |n: usize| if n < 31 { n as i32 - 31 } else { n as i32 - 30 };
        let first: Vec<_> = (0..62).map(|n| (sync(n), zadoff_chu(nid2, n + (n >= 31) as usize) * h[0])).collect();
        s.symbol(at, hz, 75.0, &first);
        let mut second = vec![];
        Secondary::new().each(pci as usize / 3, nid2, true, |n, d| second.push((sync(n), h[0].scale(d as f32))));
        s.symbol(at - STEP, hz, 75.0, &second);
        // The block.
        let coded = encode(data, ports as u8);
        let mut scrambling = Gold::new(pci as u32);
        scrambling.skip_bits(480 * quarter);
        let mut sent: Vec<C> = vec![];
        for i in 0..240 {
            let mut b = |j: usize| 1.0 - 2.0 * (coded[j % 120] ^ scrambling.next_bit()) as f32;
            sent.push(C(b(2 * i), b(2 * i + 1)).scale(core::f32::consts::FRAC_1_SQRT_2));
        }
        let shift = pci as usize % 6;
        let mut grid = [[C::ZERO; 72]; 5];
        let mut places = vec![];
        for l in 0..4 {
            (0..72).filter(|k| l > 1 || k % 3 != shift % 3).for_each(|k| places.push((l, k)));
        }
        for (i, (place, x)) in places.chunks(2).zip(sent.chunks(2)).enumerate() {
            let ((l, k0), (_, k1)) = (place[0], place[1]);
            let (a, b) = match ports {
                1 => {
                    (grid[l][k0], grid[l][k1]) = (h[0] * x[0], h[0] * x[1]);
                    continue;
                }
                2 => (h[0], h[1]),
                _ => (h[i % 2], h[2 + i % 2]),
            };
            grid[l][k0] = a * x[0] - b * x[1].conj();
            grid[l][k1] = a * x[1] + b * x[0].conj();
        }
        for (port, l, v) in [(0, 0, 0), (0, 4, 3), (1, 0, 3), (1, 4, 0), (2, 1, 3), (3, 1, 0)] {
            if port < ports {
                let init = 1024 * (15 + l as u32) * (2 * pci as u32 + 1) + 2 * pci as u32 + 1;
                let mut bits = Gold::new(init);
                bits.skip_bits(208);
                for m in 0..12 {
                    let r = C(1.0 - 2.0 * bits.next_bit() as f32, 1.0 - 2.0 * bits.next_bit() as f32);
                    grid[l][6 * m + (v + shift) % 6] = h[port] * r.scale(core::f32::consts::FRAC_1_SQRT_2);
                }
            }
        }
        for (l, row) in grid.iter().enumerate() {
            let tones: Vec<_> = row.iter().enumerate().map(|(k, &d)| (k as i32 - 36 + (k >= 36) as i32, d)).collect();
            s.symbol(at + USEFUL + 83.333 + l as f32 * STEP, hz, 75.0, &tones);
        }
        s
    }

    #[test]
    fn finds_lte_and_reads_its_broadcast() {
        let mut finder = Box::new(Finder::new());
        // 100 blocks, some frame number.
        for (pci, ports, quarter, hz) in [(166, 2, 3, -2.0e6), (244, 4, 1, 3.3e6), (503, 1, 0, 0.0), (0, 2, 2, 5.9e6)] {
            let data = 5 << 21 | 0b101 << 18 | 0xa7 << 10;
            let sender = lte(pci, hz + 900.0, 2_000.0, ports, data, quarter);
            let words = sender.words(60.0);
            finder.load(&words);
            let hit = finder.primary(Kind::Lte, hz);
            assert_eq!(hit.nid2 as u16, pci % 3, "{hit:?}");
            assert!(hit.quality > Kind::Lte.threshold() && hit.at.abs_diff(2_000) <= 16, "{hit:?}");
            let found = finder.identify(&words, hit.at, Kind::Lte, hit.nid2, hz).expect("a cell");
            assert_eq!(found.pci, pci);
            assert!((found.offset_hz - 900.0).abs() < 200.0, "{found:?}");
            assert_eq!(
                found.mib,
                Some(Mib {
                    blocks: 100,
                    ports: ports as u8,
                    frame: 0xa7 * 4 + quarter as u16,
                    phich_long: true,
                    phich_size: 1
                })
            );
        }
    }

    #[test]
    fn finds_nr() {
        let mut finder = Box::new(Finder::new());
        let sequences = Sss::new();
        for (pci, hz) in [(1_007u16, -4.0e6), (77, 1.25e6)] {
            let mut s = Sender { out: vec![C::ZERO; WANTED + 200] };
            let tones = |d: Vec<i8>| -> Vec<_> {
                d.iter().enumerate().map(|(n, &d)| (n as i32 - 63, C(d as f32 * 4.0, d as f32 * 5.0))).collect()
            };
            s.symbol(2_000.0, hz + 500.0, 75.0, &tones(ssb::pss(pci % 3).to_vec()));
            s.symbol(
                2_000.0 + 2.0 * STEP,
                hz + 500.0,
                75.0,
                &tones(sequences.sequence(Pci::new(pci).unwrap()).collect()),
            );
            let words = s.words(60.0);
            finder.load(&words);
            let hit = finder.primary(Kind::Nr, hz);
            assert!(hit.quality > Kind::Nr.threshold() && hit.nid2 as u16 == pci % 3, "{hit:?}");
            let found = finder.identify(&words, hit.at, Kind::Nr, hit.nid2, hz).expect("a cell");
            assert_eq!(found.pci, pci);
            assert!((found.offset_hz - 500.0).abs() < 150.0, "{found:?}");
        }
    }

    #[test]
    fn finds_nothing_in_noise() {
        let mut finder = Box::new(Finder::new());
        let words = Sender { out: vec![C::ZERO; WANTED] }.words(40.0);
        finder.load(&words);
        for kind in [Kind::Lte, Kind::Nr] {
            for i in -60..=60 {
                let hit = finder.primary(kind, i as f32 * 1e5);
                assert!(hit.quality < kind.threshold(), "{hit:?}");
                assert!(
                    finder.identify(&words, hit.at.max(1_300).min(1_700), kind, hit.nid2, i as f32 * 1e5).is_none()
                );
            }
        }
    }

    #[test]
    fn mathematics() {
        for i in -50..50 {
            let x = i as f32 * 0.037;
            let (s, c) = sin_cos(x);
            assert!((s - (x * TAU).sin()).abs() < 1e-4 && (c - (x * TAU).cos()).abs() < 1e-4);
            assert!((cycles(C(c, s)) - (x - x.round())).abs() < 1e-3);
        }
        for r in [1e-9f32, 0.5, 1.0, 3.7, 4e6] {
            assert!((decibels(r) - 10.0 * r.log10()).abs() < 0.02);
            assert!((sqrt(r) / r.sqrt() - 1.0).abs() < 1e-4);
        }
    }
}
